//! The lock is on a stable sibling, never on the inode replaced by persist().
use crate::access_password::AccessPasswordStore;
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File},
    io,
    path::{Path, PathBuf},
    sync::Arc,
};

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    secret_key: [u8; 32],
    session_token: [u8; 16],
    preferred_udp_port: Option<u16>,
}
impl Record {
    fn new() -> Self {
        Self {
            secret_key: iroh::SecretKey::generate().to_bytes(),
            session_token: rand::random(),
            preferred_udp_port: None,
        }
    }
    fn valid(&self) -> bool {
        self.secret_key != [0; 32]
            && self.session_token != [0; 16]
            && self.preferred_udp_port != Some(0)
    }
}

pub struct Identity {
    record: Mutex<Record>,
    storage: Option<(PathBuf, File)>,
    // Held through endpoint.close(), including when a toggle races a bind.
    pub listener: Arc<tokio::sync::Mutex<()>>,
    pub fingerprint: String,
    pub access_password: Arc<AccessPasswordStore>,
}

impl Identity {
    pub fn desktop() -> io::Result<Arc<Self>> {
        let path = crate::history::config().map(|p| p.with_file_name("host_identity.json"));
        if !cfg!(test) && path.is_none() {
            return Err(io::Error::other("配置目录不可用"));
        }
        Self::open(path)
    }

    pub fn open(path: Option<PathBuf>) -> io::Result<Arc<Self>> {
        let mut record = None;
        let mut replace = false;
        let storage = if let Some(path) = path {
            let dir = path
                .parent()
                .ok_or_else(|| io::Error::other("无效身份路径"))?;
            let mut builder = fs::DirBuilder::new();
            builder.recursive(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::DirBuilderExt;
                builder.mode(0o700);
            }
            builder.create(dir)?;
            if !dir.symlink_metadata()?.is_dir() {
                return Err(io::Error::other("无效配置目录"));
            }
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                File::open(dir)?.set_permissions(fs::Permissions::from_mode(0o700))?;
            }
            let lock_path = path.with_extension("lock");
            check_file(&lock_path)?;
            let mut opts = File::options();
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opts.mode(0o600);
            }
            let lock = opts
                .create(true)
                .truncate(false)
                .read(true)
                .write(true)
                .open(lock_path)?;
            lock.try_lock()?;
            if check_file(&path)? {
                let file = File::open(&path)?;
                #[cfg(unix)]
                {
                    use std::os::unix::fs::PermissionsExt;
                    file.set_permissions(fs::Permissions::from_mode(0o600))?;
                }
                use std::io::Read;
                let mut bytes = Vec::new();
                file.take(16385).read_to_end(&mut bytes)?;
                if bytes.len() <= 16384 {
                    record = serde_json::from_slice::<Record>(&bytes)
                        .ok()
                        .filter(Record::valid);
                }
                if record.is_none() {
                    tracing::warn!("本机身份数据损坏，正在重新生成身份");
                }
                replace = true;
            }
            Some((path, lock))
        } else {
            None
        };
        let create = record.is_none();
        let record = record.unwrap_or_else(Record::new);
        let fingerprint = iroh::SecretKey::from_bytes(&record.secret_key)
            .public()
            .to_string()
            .chars()
            .take(12)
            .collect();
        let access_password_path = storage
            .as_ref()
            .map(|(path, _)| path.with_file_name("access_password.json"));
        let access_password = AccessPasswordStore::open_locked(access_password_path);
        let id = Arc::new(Self {
            record: Mutex::new(record),
            storage,
            listener: Default::default(),
            fingerprint,
            access_password,
        });
        if create {
            id.save(&id.record.lock(), replace)?;
        }
        Ok(id)
    }
    fn save(&self, record: &Record, replace: bool) -> io::Result<()> {
        if let Some((path, _)) = &self.storage {
            let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
            serde_json::to_writer(&mut tmp, record)?;
            tmp.as_file().sync_all()?;
            if replace {
                tmp.persist(path)?;
            } else {
                tmp.persist_noclobber(path)?;
            }
        }
        Ok(())
    }
    pub fn credentials(&self) -> (iroh::SecretKey, Option<u16>, [u8; 16]) {
        let r = self.record.lock();
        (
            iroh::SecretKey::from_bytes(&r.secret_key),
            r.preferred_udp_port,
            r.session_token,
        )
    }
    pub fn update_port(&self, port: u16) -> io::Result<()> {
        let mut r = self.record.lock();
        if r.preferred_udp_port != Some(port) {
            let mut next = r.clone();
            next.preferred_udp_port = Some(port);
            self.save(&next, true)?;
            *r = next;
        }
        Ok(())
    }
    pub fn refresh(&self) -> io::Result<()> {
        let mut r = self.record.lock();
        let mut next = r.clone();
        next.session_token = rand::random();
        self.save(&next, true)?;
        *r = next;
        Ok(())
    }
}

fn check_file(path: &Path) -> io::Result<bool> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_file() => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if meta.nlink() != 1 {
                    return Err(io::Error::other("身份文件存在硬链接"));
                }
            }
            Ok(true)
        }
        Ok(_) => Err(io::Error::other("无效身份文件")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_atomic_record_and_exclusive_owner() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("app/host_identity.json");
        let open = || Identity::open(Some(path.clone()));
        let first = open()?;
        assert!(open().is_err());
        first.update_port(31415)?;
        let (key, port, token) = first.credentials();
        first.refresh()?;
        drop(first);
        let second = open()?;
        let loaded = second.credentials();
        assert!(
            key.public() == loaded.0.public()
                && port == Some(31415)
                && loaded.1 == port
                && token != loaded.2
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(path.metadata()?.mode() & 0o777, 0o600);
            assert_eq!(path.parent().unwrap().metadata()?.mode() & 0o777, 0o700);
        }
        assert!(Identity::desktop()?.storage.is_none());
        Ok(())
    }

    #[test]
    fn rebuild_invalid_but_preserve_io_failures() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("host_identity.json");
        let open = || Identity::open(Some(path.clone()));
        let mut invalid = Record::new();
        invalid.preferred_udp_port = Some(0);
        for bytes in [vec![0xff], b"{".to_vec(), serde_json::to_vec(&invalid)?] {
            fs::write(&path, bytes)?;
            let id = open()?;
            assert!(id.record.lock().valid());
            assert!(serde_json::from_slice::<Record>(&fs::read(&path)?)?.valid());
        }
        let id = open()?;
        let old = id.credentials().2;
        fs::remove_file(&path)?;
        fs::create_dir(&path)?;
        assert!(id.refresh().is_err());
        assert!(id.credentials().2 == old);
        drop(id);
        assert!(open().is_err() && path.is_dir());
        Ok(())
    }

    #[test]
    fn dual_instance_handover_reloads_latest_access_password() -> io::Result<()> {
        use crate::access_password::VerifyOutcome;
        let root = tempfile::tempdir()?;
        let path = root.path().join("host_identity.json");
        let open = || Identity::open(Some(path.clone()));

        let first = open()?;
        // Second instance cannot acquire the exclusive lock while first is alive.
        assert!(open().is_err());
        first.access_password.set_password("First#11", true)?;
        assert_eq!(
            first.access_password.verify("First#11"),
            VerifyOutcome::Accepted
        );
        // Instance 1 rotates password then exits.
        first.access_password.set_password("Second#22", true)?;
        drop(first);

        // Instance 2 takes over the exclusive lock and sees the rotated password immediately.
        let second = open()?;
        assert_eq!(
            second.access_password.verify("First#11"),
            VerifyOutcome::WrongPassword
        );
        assert_eq!(
            second.access_password.verify("Second#22"),
            VerifyOutcome::Accepted
        );
        // Disabling on Instance 2 persists across next takeover too.
        second.access_password.set_enabled(false)?;
        drop(second);
        let third = open()?;
        assert_eq!(
            third.access_password.verify("Second#22"),
            VerifyOutcome::Disabled
        );
        Ok(())
    }
}
