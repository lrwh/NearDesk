//! Only use the stable release from the official repository. No shell commands
//! or server-provided paths. Verify the bytes again before opening an installer.
use anyhow::{Result, bail, ensure};
use semver::Version;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
    process::Command,
    sync::mpsc,
    time::{Duration, Instant},
};

const LATEST: &str = "https://api.github.com/repos/lrwh/NearDesk/releases/latest";
const LIMIT: u64 = 256 * 1024 * 1024;
const INTERVAL: Duration = Duration::from_secs(24 * 3600);

#[derive(Deserialize, Serialize)]
#[serde(default)]
pub struct Preferences {
    pub remember: bool,
    pub auto: bool,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            remember: true,
            auto: true,
        }
    }
}
fn directory() -> Result<PathBuf> {
    let dir = crate::history::config()
        .filter(|p| p.is_absolute())
        .and_then(|p| p.parent().map(Path::to_owned))
        .ok_or_else(|| anyhow::anyhow!("missing config directory"))?;
    fs::create_dir_all(&dir)?;
    ensure!(dir.symlink_metadata()?.is_dir());
    Ok(dir)
}
impl Preferences {
    fn load() -> Result<Self> {
        Ok(serde_json::from_slice(&fs::read(
            directory()?.join("preferences.json"),
        )?)?)
    }
    pub fn save(&self) -> Result<()> {
        let dir = directory()?;
        let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
        serde_json::to_writer(&mut tmp, self)?;
        tmp.persist(dir.join("preferences.json"))?;
        Ok(())
    }
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}
#[derive(Deserialize)]
struct Asset {
    name: String,
    size: u64,
    digest: Option<String>,
}
#[derive(Clone, Debug)]
pub struct Package {
    pub version: Version,
    name: String,
    digest: String,
    size: u64,
}
fn filename(version: &Version, os: &str, arch: &str) -> Result<String> {
    let suffix = match (os, arch) {
        ("linux", "x86_64") => "linux-x64.deb",
        ("macos", "x86_64") => "macos-x64.dmg",
        ("macos", "aarch64") => "macos-arm64.dmg",
        ("windows", "x86_64") => "windows-x64-setup.exe",
        _ => bail!("unsupported platform"),
    };
    Ok(format!("NearDesk-{version}-{suffix}"))
}
fn select(release: Release, current: &Version) -> Result<Option<Package>> {
    ensure!(!release.draft && !release.prerelease);
    let version = Version::parse(release.tag_name.strip_prefix('v').unwrap_or_default())?;
    ensure!(version.pre.is_empty() && version.build.is_empty());
    if version <= *current {
        return Ok(None);
    }
    let name = filename(&version, std::env::consts::OS, std::env::consts::ARCH)?;
    let asset = release
        .assets
        .into_iter()
        .find(|a| a.name == name)
        .ok_or_else(|| anyhow::anyhow!("missing installer"))?;
    let digest = asset.digest.unwrap_or_default();
    ensure!(
        digest
            .strip_prefix("sha256:")
            .is_some_and(|hex| hex.len() == 64 && hex.bytes().all(|c| c.is_ascii_hexdigit()))
    );
    ensure!((1..=LIMIT).contains(&asset.size));
    Ok(Some(Package {
        version,
        name,
        digest,
        size: asset.size,
    }))
}
fn client() -> Result<reqwest::Client> {
    let _ = iroh::tls::default_provider()
        .as_ref()
        .clone()
        .install_default();
    Ok(reqwest::Client::builder()
        .https_only(true)
        .user_agent(concat!("NearDesk/", env!("CARGO_PKG_VERSION")))
        .connect_timeout(Duration::from_secs(10))
        .timeout(Duration::from_secs(180))
        .build()?)
}
async fn latest() -> Result<Option<Package>> {
    let mut response = client()?
        .get(LATEST)
        .timeout(Duration::from_secs(20))
        .send()
        .await?
        .error_for_status()?;
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await? {
        ensure!(bytes.len() + chunk.len() <= 2 * 1024 * 1024);
        bytes.extend_from_slice(&chunk);
    }
    select(
        serde_json::from_slice(&bytes)?,
        &Version::parse(env!("CARGO_PKG_VERSION"))?,
    )
}
impl Package {
    fn verify(&self, path: &Path) -> Result<()> {
        let meta = path.symlink_metadata()?;
        ensure!(meta.is_file() && meta.len() == self.size);
        let mut hash = Sha256::new();
        let size = std::io::copy(&mut fs::File::open(path)?, &mut hash)?;
        ensure!(size == self.size && format!("sha256:{:x}", hash.finalize()) == self.digest);
        Ok(())
    }
    fn path(&self) -> Result<PathBuf> {
        let root = directory()?.join("updates");
        fs::create_dir_all(&root)?;
        ensure!(root.symlink_metadata()?.is_dir());
        Ok(root.join(&self.name))
    }
    async fn download(&self) -> Result<()> {
        self.download_to(self.path()?).await
    }
    async fn download_to(&self, path: PathBuf) -> Result<()> {
        if self.verify(&path).is_ok() {
            return Ok(());
        }
        let url = format!(
            "https://github.com/lrwh/NearDesk/releases/download/v{}/{}",
            self.version, self.name
        );
        let mut response = client()?.get(url).send().await?.error_for_status()?;
        let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
        let mut size = 0;
        while let Some(chunk) = response.chunk().await? {
            size += chunk.len() as u64;
            ensure!(size <= self.size);
            tmp.write_all(&chunk)?;
        }
        tmp.flush()?;
        self.verify(tmp.path())?;
        tmp.persist(&path)?;
        Ok(())
    }
    fn open(&self) -> Result<()> {
        let path = self.path()?;
        self.verify(&path)?;
        #[cfg(target_os = "windows")]
        Command::new(path).spawn()?;
        #[cfg(target_os = "macos")]
        ensure!(Command::new("/usr/bin/open").arg(path).status()?.success());
        #[cfg(not(any(target_os = "windows", target_os = "macos")))]
        ensure!(Command::new("xdg-open").arg(path).status()?.success());
        Ok(())
    }
}

#[derive(Default)]
pub enum Phase {
    #[default]
    Idle,
    Checking,
    Current,
    Available(Package),
    Downloading,
    Ready(Package),
    Opening,
    Opened,
    Failed,
}
pub struct Updates {
    pub preferences: Preferences,
    pub phase: Phase,
    pending: Option<mpsc::Receiver<Result<Phase>>>,
    last: Option<Instant>,
}
impl Default for Updates {
    fn default() -> Self {
        Self {
            preferences: Preferences::load().unwrap_or_default(),
            phase: Phase::Idle,
            pending: None,
            last: None,
        }
    }
}
impl Updates {
    pub fn poll(&mut self, handle: &tokio::runtime::Handle, ctx: &eframe::egui::Context) {
        if let Some(rx) = &self.pending {
            self.phase = match rx.try_recv() {
                Ok(Ok(phase)) => phase,
                Err(mpsc::TryRecvError::Empty) => return,
                _ => Phase::Failed,
            };
            self.pending = None;
            if matches!(self.phase, Phase::Available(_)) && self.preferences.auto {
                self.run(handle, ctx);
            }
        } else if !cfg!(test)
            && self.preferences.auto
            && self.last.is_none_or(|t| t.elapsed() >= INTERVAL)
            && !matches!(self.phase, Phase::Ready(_) | Phase::Available(_))
        {
            self.run(handle, ctx);
        }
    }
    pub fn run(&mut self, handle: &tokio::runtime::Handle, ctx: &eframe::egui::Context) {
        if self.pending.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        self.last = Some(Instant::now());
        let prev = std::mem::take(&mut self.phase);
        self.phase = match prev {
            Phase::Ready(_) => Phase::Opening,
            Phase::Available(_) => Phase::Downloading,
            _ => Phase::Checking,
        };
        let ctx = ctx.clone();
        let handle = handle.clone();
        std::thread::spawn(move || {
            let result = match prev {
                Phase::Ready(pkg) => pkg.open().map(|_| Phase::Opened),
                Phase::Available(pkg) => handle.block_on(pkg.download()).map(|_| Phase::Ready(pkg)),
                _ => handle
                    .block_on(latest())
                    .map(|p| p.map_or(Phase::Current, Phase::Available)),
            };
            let _ = tx.send(result);
            ctx.request_repaint();
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stable_asset_selection() {
        let current = Version::new(0, 1, 9);
        let next = Version::new(0, 1, 10);
        let name = filename(&next, std::env::consts::OS, std::env::consts::ARCH).unwrap();
        let release = || Release {
            tag_name: "v0.1.10".into(),
            draft: false,
            prerelease: false,
            assets: vec![Asset {
                name: name.clone(),
                size: 3,
                digest: Some(format!("sha256:{:x}", Sha256::digest(b"abc"))),
            }],
        };
        assert!(select(release(), &next).unwrap().is_none());
        assert!(select(release(), &Version::new(1, 0, 0)).unwrap().is_none());
        let mut r = release();
        r.prerelease = true;
        assert!(select(r, &current).is_err());
        let mut r = release();
        r.assets[0].name = "../payload".into();
        assert!(select(r, &current).is_err());
        let mut r = release();
        r.assets[0].digest = None;
        assert!(select(r, &current).is_err());
        let pkg = select(release(), &current).unwrap().unwrap();
        let f = tempfile::NamedTempFile::new().unwrap();
        fs::write(f.path(), b"abc").unwrap();
        pkg.verify(f.path()).unwrap();
        fs::write(f.path(), b"xyz").unwrap();
        assert!(pkg.verify(f.path()).is_err());
    }
    #[test]
    fn updates_match_workflow_packages() {
        let workflow = include_str!("../../../.github/workflows/release.yml");
        for (os, cpu) in [
            ("linux", "x86_64"),
            ("windows", "x86_64"),
            ("macos", "x86_64"),
            ("macos", "aarch64"),
        ] {
            let name = filename(&Version::new(1, 2, 3), os, cpu).unwrap();
            assert!(
                workflow.contains(&name.replace("1.2.3", "${{ needs.version.outputs.version }}"))
            );
        }
        assert!(filename(&Version::new(1, 2, 3), "linux", "aarch64").is_err());
    }
    #[tokio::test]
    #[ignore = "downloads the historical 0.1.1 DEB to a temporary folder"]
    async fn verify_release_download() {
        let pkg = Package {
            version: Version::new(0, 1, 1),
            name: "neardesk_0.1.1_amd64.deb".into(),
            size: 12107614,
            digest: "sha256:382e4826d1bd6160f14e3669cbd42ba91cd2140617ab15dca1bf53b80ce911ea"
                .into(),
        };
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join(&pkg.name);
        pkg.download_to(path.clone()).await.unwrap();
        pkg.verify(&path).unwrap();
    }
    #[tokio::test]
    #[ignore = "requires GitHub network access"]
    async fn check_live_release() {
        latest().await.unwrap();
    }
}
