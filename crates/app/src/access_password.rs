//! Salted PBKDF2-HMAC-SHA256 storage, verification, and brute-force rate limiting
//! for host-side unattended access passwords.

use neardesk_protocol::{MAX_ACCESS_PASSWORD_BYTES, is_valid_wire_access_password};
use parking_lot::Mutex;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read},
    path::{Path, PathBuf},
    sync::Arc,
    time::{Duration, Instant},
};

pub const MIN_PASSWORD_CHARS: usize = 6;
pub const MAX_PASSWORD_CHARS: usize = 64;
pub const DEFAULT_ITERATIONS: u32 = 100_000;
const MIN_STORED_ITERATIONS: u32 = 10_000;
const MAX_STORED_ITERATIONS: u32 = 2_000_000;
pub const MAX_FAILED_ATTEMPTS: u32 = 5;
pub const LOCKOUT_DURATION: Duration = Duration::from_secs(60);
pub const MAX_CONCURRENT_PBKDF2: usize = 2;

// Ambiguous characters (0, O, 1, I, l) are excluded for human readability.
const GENERATED_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789";
const GENERATED_LEN: usize = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PasswordValidationError {
    TooShort,
    TooLong,
    InvalidChars,
}

fn is_invisible_format_char(c: char) -> bool {
    matches!(
        c,
        '\u{00AD}'
            | '\u{034F}'
            | '\u{061C}'
            | '\u{115F}'..='\u{1160}'
            | '\u{17B4}'..='\u{17B5}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{202A}'..='\u{202E}'
            | '\u{2060}'..='\u{206F}'
            | '\u{3164}'
            | '\u{FEFF}'
            | '\u{FFA0}'
            | '\u{FFF9}'..='\u{FFFB}'
            | '\u{E0000}'..='\u{E007F}'
    )
}

/// Validates a newly configured host access password (6–64 visible characters,
/// at most 128 UTF-8 bytes, no whitespace, control, or invisible format characters).
pub fn validate_new_password(password: &str) -> Result<(), PasswordValidationError> {
    if password
        .chars()
        .any(|c| c.is_control() || c.is_whitespace() || is_invisible_format_char(c))
    {
        return Err(PasswordValidationError::InvalidChars);
    }
    let chars = password.chars().count();
    if chars < MIN_PASSWORD_CHARS {
        return Err(PasswordValidationError::TooShort);
    }
    if chars > MAX_PASSWORD_CHARS || password.len() > MAX_ACCESS_PASSWORD_BYTES {
        return Err(PasswordValidationError::TooLong);
    }
    Ok(())
}

/// Generates an 8-character random password excluding visually confusing characters (`0O1Il`).
pub fn generate_password() -> String {
    let limit = (256 / GENERATED_ALPHABET.len()) * GENERATED_ALPHABET.len();
    let mut out = String::with_capacity(GENERATED_LEN);
    while out.len() < GENERATED_LEN {
        let byte: u8 = rand::random();
        if (byte as usize) < limit {
            out.push(GENERATED_ALPHABET[byte as usize % GENERATED_ALPHABET.len()] as char);
        }
    }
    out
}

/// RFC 2898 PBKDF2-HMAC-SHA256 key derivation into `out`.
pub fn pbkdf2_hmac_sha256_into(password: &[u8], salt: &[u8], iterations: u32, out: &mut [u8]) {
    assert!(iterations > 0, "PBKDF2 iterations must be non-zero");
    let mut key_block = [0u8; 64];
    if password.len() > 64 {
        let digest = Sha256::digest(password);
        key_block[..32].copy_from_slice(&digest);
    } else {
        key_block[..password.len()].copy_from_slice(password);
    }
    let mut ipad = [0x36u8; 64];
    let mut opad = [0x5cu8; 64];
    for i in 0..64 {
        ipad[i] ^= key_block[i];
        opad[i] ^= key_block[i];
    }
    let inner_base = Sha256::new().chain_update(ipad);
    let outer_base = Sha256::new().chain_update(opad);

    let hmac_block = |data: &[u8]| -> [u8; 32] {
        let mut inner = inner_base.clone();
        inner.update(data);
        let inner_digest = inner.finalize();
        let mut outer = outer_base.clone();
        outer.update(inner_digest);
        outer.finalize().into()
    };

    for (block_idx, chunk) in out.chunks_mut(32).enumerate() {
        let block_num = (block_idx as u32 + 1).to_be_bytes();
        let mut inner = inner_base.clone();
        inner.update(salt);
        inner.update(block_num);
        let inner_digest = inner.finalize();
        let mut outer = outer_base.clone();
        outer.update(inner_digest);
        let mut u: [u8; 32] = outer.finalize().into();
        let mut t = u;
        for _ in 1..iterations {
            u = hmac_block(&u);
            for (acc, byte) in t.iter_mut().zip(u.iter()) {
                *acc ^= *byte;
            }
        }
        chunk.copy_from_slice(&t[..chunk.len()]);
    }
}

pub fn pbkdf2_hmac_sha256(password: &[u8], salt: &[u8], iterations: u32) -> [u8; 32] {
    let mut out = [0u8; 32];
    pbkdf2_hmac_sha256_into(password, salt, iterations, &mut out);
    out
}

/// Compares two 32-byte digests by accumulating XOR differences across all bytes
/// without early exit. `black_box` acts as a best-effort compiler barrier against
/// short-circuit optimization (not a hardware microarchitectural guarantee).
fn constant_time_eq(a: &[u8; 32], b: &[u8; 32]) -> bool {
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= std::hint::black_box(x ^ y);
    }
    std::hint::black_box(diff) == 0
}

#[derive(Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Record {
    enabled: bool,
    salt: Option<[u8; 16]>,
    iterations: Option<u32>,
    hash: Option<[u8; 32]>,
}

impl Record {
    fn has_password(&self) -> bool {
        self.salt.is_some() && self.iterations.is_some() && self.hash.is_some()
    }

    fn valid(&self) -> bool {
        match (self.salt, self.iterations, self.hash) {
            (None, None, None) => !self.enabled,
            (Some(salt), Some(iterations), Some(hash)) => {
                salt != [0; 16]
                    && hash != [0; 32]
                    && (MIN_STORED_ITERATIONS..=MAX_STORED_ITERATIONS).contains(&iterations)
            }
            _ => false,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VerifyOutcome {
    Accepted,
    WrongPassword,
    Disabled,
    RateLimited,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AccessPasswordStatus {
    pub has_password: bool,
    pub enabled: bool,
    pub unavailable: bool,
}

struct State {
    record: Record,
    storage_error: Option<String>,
    generation: u64,
    failed_attempts: u32,
    locked_until: Option<Instant>,
}

pub struct AccessPasswordStore {
    state: Mutex<State>,
    path: Option<PathBuf>,
    iterations: u32,
    lockout_duration: Duration,
    /// Caps concurrent PBKDF2 `spawn_blocking` tasks so rapid connect/drop bursts
    /// cannot queue unbounded CPU work.
    pub verify_permits: Arc<tokio::sync::Semaphore>,
}

impl std::fmt::Debug for AccessPasswordStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let status = self.status();
        f.debug_struct("AccessPasswordStore")
            .field("has_password", &status.has_password)
            .field("enabled", &status.enabled)
            .field("unavailable", &status.unavailable)
            .finish()
    }
}

impl Default for AccessPasswordStore {
    fn default() -> Self {
        Self::in_memory()
    }
}

impl AccessPasswordStore {
    pub fn in_memory() -> Self {
        Self {
            state: Mutex::new(State {
                record: Record::default(),
                storage_error: None,
                generation: 0,
                failed_attempts: 0,
                locked_until: None,
            }),
            path: None,
            iterations: DEFAULT_ITERATIONS,
            lockout_duration: LOCKOUT_DURATION,
            verify_permits: Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_PBKDF2)),
        }
    }

    #[cfg(test)]
    pub fn in_memory_with_params(iterations: u32, lockout_duration: Duration) -> Arc<Self> {
        Arc::new(Self {
            state: Mutex::new(State {
                record: Record::default(),
                storage_error: None,
                generation: 0,
                failed_attempts: 0,
                locked_until: None,
            }),
            path: None,
            iterations,
            lockout_duration,
            verify_permits: Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_PBKDF2)),
        })
    }

    /// Opens the password store under an already-acquired `Identity` exclusive lock.
    /// Real filesystem I/O errors are never silently downgraded to an in-memory store:
    /// they place the store in a fail-closed unavailable state where reads stay disabled
    /// and writes return `Err` until `reload()` succeeds.
    pub fn open_locked(path: Option<PathBuf>) -> Arc<Self> {
        match Self::open(path.clone()) {
            Ok(store) => store,
            Err(e) => {
                tracing::warn!("访问密码配置读取失败（安全关闭且禁止写入）: {e}");
                Arc::new(Self {
                    state: Mutex::new(State {
                        record: Record::default(),
                        storage_error: Some(e.to_string()),
                        generation: 0,
                        failed_attempts: 0,
                        locked_until: None,
                    }),
                    path,
                    iterations: DEFAULT_ITERATIONS,
                    lockout_duration: LOCKOUT_DURATION,
                    verify_permits: Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_PBKDF2)),
                })
            }
        }
    }

    pub fn open(path: Option<PathBuf>) -> io::Result<Arc<Self>> {
        let record = if let Some(path) = &path {
            read_record(path)?
        } else {
            Record::default()
        };
        Ok(Arc::new(Self {
            state: Mutex::new(State {
                record,
                storage_error: None,
                generation: 0,
                failed_attempts: 0,
                locked_until: None,
            }),
            path,
            iterations: DEFAULT_ITERATIONS,
            lockout_duration: LOCKOUT_DURATION,
            verify_permits: Arc::new(tokio::sync::Semaphore::new(MAX_CONCURRENT_PBKDF2)),
        }))
    }

    /// Reloads the latest on-disk password state from `access_password.json`.
    /// Must only be called by the instance holding `host_identity.lock`.
    pub fn reload(&self) -> io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        let mut state = self.state.lock();
        match read_record(path) {
            Ok(record) => {
                let hash_changed = state.record.salt != record.salt
                    || state.record.hash != record.hash
                    || state.record.iterations != record.iterations;
                if state.record != record || state.storage_error.is_some() {
                    state.record = record;
                    state.storage_error = None;
                    state.generation = state.generation.wrapping_add(1);
                    if hash_changed {
                        state.failed_attempts = 0;
                        state.locked_until = None;
                    }
                }
                Ok(())
            }
            Err(e) => {
                state.record = Record::default();
                state.storage_error = Some(e.to_string());
                state.generation = state.generation.wrapping_add(1);
                Err(e)
            }
        }
    }

    pub fn status(&self) -> AccessPasswordStatus {
        let state = self.state.lock();
        let unavailable = state.storage_error.is_some();
        AccessPasswordStatus {
            has_password: !unavailable && state.record.has_password(),
            enabled: !unavailable && state.record.enabled && state.record.has_password(),
            unavailable,
        }
    }

    pub fn set_password(&self, password: &str, enabled: bool) -> io::Result<()> {
        validate_new_password(password)
            .map_err(|_| io::Error::new(io::ErrorKind::InvalidInput, "invalid access password"))?;
        let mut salt: [u8; 16] = rand::random();
        while salt == [0; 16] {
            salt = rand::random();
        }
        let hash = pbkdf2_hmac_sha256(password.as_bytes(), &salt, self.iterations);
        let next = Record {
            enabled,
            salt: Some(salt),
            iterations: Some(self.iterations),
            hash: Some(hash),
        };
        let mut state = self.state.lock();
        if let Some(err) = &state.storage_error {
            // Re-validate disk storage before refusing; do not pretend success on broken I/O.
            if let Some(path) = &self.path
                && let Err(e) = read_record(path)
            {
                state.storage_error = Some(e.to_string());
                return Err(e);
            }
            let _ = err;
        }
        self.save(&next)?;
        state.record = next;
        state.storage_error = None;
        state.generation = state.generation.wrapping_add(1);
        state.failed_attempts = 0;
        state.locked_until = None;
        Ok(())
    }

    pub fn set_enabled(&self, enabled: bool) -> io::Result<()> {
        let mut state = self.state.lock();
        if let Some(err) = &state.storage_error {
            return Err(io::Error::other(err.clone()));
        }
        if enabled && !state.record.has_password() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "access password not set",
            ));
        }
        if state.record.enabled == enabled {
            return Ok(());
        }
        let mut next = state.record.clone();
        next.enabled = enabled;
        self.save(&next)?;
        state.record = next;
        state.generation = state.generation.wrapping_add(1);
        Ok(())
    }

    pub fn clear_password(&self) -> io::Result<()> {
        let mut state = self.state.lock();
        if let Some(err) = &state.storage_error {
            return Err(io::Error::other(err.clone()));
        }
        let next = Record::default();
        self.save(&next)?;
        state.record = next;
        state.generation = state.generation.wrapping_add(1);
        state.failed_attempts = 0;
        state.locked_until = None;
        Ok(())
    }

    /// Fast non-blocking check run before acquiring a PBKDF2 concurrency permit.
    /// Returns `Some(outcome)` when the request can be rejected immediately without
    /// spawning blocking CPU work.
    pub fn precheck(&self, candidate: &str) -> Option<VerifyOutcome> {
        let now = Instant::now();
        let mut state = self.state.lock();
        if state.storage_error.is_some() || !state.record.enabled || !state.record.has_password() {
            return Some(VerifyOutcome::Disabled);
        }
        if let Some(until) = state.locked_until {
            if now < until {
                return Some(VerifyOutcome::RateLimited);
            }
            state.locked_until = None;
        }
        if !is_valid_wire_access_password(candidate) {
            self.record_failure(&mut state, now);
            return Some(VerifyOutcome::WrongPassword);
        }
        None
    }

    /// Verifies a candidate password against the stored salted hash.
    /// Call this inside `tokio::task::spawn_blocking` while holding a permit from
    /// [`Self::verify_permits`] to avoid blocking async workers or saturating CPU.
    pub fn verify(&self, candidate: &str) -> VerifyOutcome {
        let now = Instant::now();
        let (salt, iterations, expected_hash, generation) = {
            let mut state = self.state.lock();
            if state.storage_error.is_some()
                || !state.record.enabled
                || !state.record.has_password()
            {
                return VerifyOutcome::Disabled;
            }
            if let Some(until) = state.locked_until {
                if now < until {
                    return VerifyOutcome::RateLimited;
                }
                state.locked_until = None;
            }
            if !is_valid_wire_access_password(candidate) {
                self.record_failure(&mut state, now);
                return VerifyOutcome::WrongPassword;
            }
            (
                state.record.salt.expect("checked"),
                state.record.iterations.expect("checked"),
                state.record.hash.expect("checked"),
                state.generation,
            )
        };

        let computed = pbkdf2_hmac_sha256(candidate.as_bytes(), &salt, iterations);
        let matched = constant_time_eq(&computed, &expected_hash);

        let mut state = self.state.lock();
        if state.storage_error.is_some() || !state.record.enabled || !state.record.has_password() {
            return VerifyOutcome::Disabled;
        }
        if state.generation != generation {
            return VerifyOutcome::WrongPassword;
        }
        let finish = Instant::now();
        if let Some(until) = state.locked_until {
            if finish < until {
                return VerifyOutcome::RateLimited;
            }
            state.locked_until = None;
        }
        if matched {
            state.failed_attempts = 0;
            state.locked_until = None;
            VerifyOutcome::Accepted
        } else {
            self.record_failure(&mut state, finish);
            VerifyOutcome::WrongPassword
        }
    }

    fn record_failure(&self, state: &mut State, now: Instant) {
        state.failed_attempts = state.failed_attempts.saturating_add(1);
        if state.failed_attempts >= MAX_FAILED_ATTEMPTS {
            state.failed_attempts = 0;
            state.locked_until = Some(now + self.lockout_duration);
        }
    }

    fn save(&self, record: &Record) -> io::Result<()> {
        if let Some(path) = &self.path {
            let dir = ensure_private_dir(path)?;
            check_target_before_replace(path)?;
            let mut tmp = tempfile::NamedTempFile::new_in(dir)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                tmp.as_file()
                    .set_permissions(fs::Permissions::from_mode(0o600))?;
            }
            serde_json::to_writer(&mut tmp, record)?;
            tmp.as_file().sync_all()?;
            tmp.persist(path)?;
        }
        Ok(())
    }
}

#[cfg(unix)]
fn open_no_follow(path: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt;
    let mut opts = File::options();
    opts.read(true);
    // Exact OS/architecture O_NOFOLLOW | O_NONBLOCK flags (verified against libc):
    // O_NOFOLLOW rejects symlinks atomically with ELOOP; O_NONBLOCK prevents
    // hanging if an attacker replaces the path with a named pipe (FIFO).
    #[cfg(all(
        target_os = "linux",
        any(
            target_arch = "x86_64",
            target_arch = "x86",
            target_arch = "riscv64",
            target_arch = "loongarch64",
            target_arch = "s390x",
        )
    ))]
    opts.custom_flags(0o400_000 | 0o4_000);
    #[cfg(all(
        target_os = "linux",
        any(
            target_arch = "aarch64",
            target_arch = "arm",
            target_arch = "powerpc64"
        )
    ))]
    opts.custom_flags(0o100_000 | 0o4_000);
    #[cfg(any(
        target_os = "macos",
        target_os = "freebsd",
        target_os = "openbsd",
        target_os = "netbsd"
    ))]
    opts.custom_flags(0x0100 | 0x0004);
    opts.open(path)
}

#[cfg(not(unix))]
fn open_no_follow(path: &Path) -> io::Result<File> {
    if !path.symlink_metadata()?.is_file() {
        return Err(io::Error::other("无效访问密码文件"));
    }
    File::open(path)
}

fn read_record(path: &Path) -> io::Result<Record> {
    ensure_private_dir(path)?;
    let file = match open_no_follow(path) {
        Ok(file) => file,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Record::default()),
        Err(e) => return Err(e),
    };
    let meta = file.metadata()?;
    if !meta.is_file() {
        return Err(io::Error::other("无效访问密码文件"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        if meta.nlink() != 1 {
            return Err(io::Error::other("访问密码文件存在硬链接"));
        }
        // Verify the opened descriptor still matches the non-symlink directory entry
        // (guards architectures without a compile-time O_NOFOLLOW constant too).
        let lmeta = path.symlink_metadata()?;
        if !lmeta.is_file() || lmeta.dev() != meta.dev() || lmeta.ino() != meta.ino() {
            return Err(io::Error::other("无效访问密码文件"));
        }
        file.set_permissions(fs::Permissions::from_mode(0o600))?;
    }
    let mut bytes = Vec::new();
    file.take(4097).read_to_end(&mut bytes)?;
    let loaded = (bytes.len() <= 4096)
        .then(|| serde_json::from_slice::<Record>(&bytes).ok())
        .flatten()
        .filter(Record::valid);
    if let Some(valid) = loaded {
        Ok(valid)
    } else {
        tracing::warn!("访问密码配置损坏，已重置为未开启状态");
        Ok(Record::default())
    }
}

fn ensure_private_dir(path: &Path) -> io::Result<&Path> {
    let dir = path
        .parent()
        .ok_or_else(|| io::Error::other("无效访问密码路径"))?;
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
    Ok(dir)
}

fn check_target_before_replace(path: &Path) -> io::Result<()> {
    match path.symlink_metadata() {
        Ok(meta) if meta.is_file() => {
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if meta.nlink() != 1 {
                    return Err(io::Error::other("访问密码文件存在硬链接"));
                }
            }
            Ok(())
        }
        Ok(_) => Err(io::Error::other("无效访问密码文件")),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn to_hex(bytes: &[u8]) -> String {
        let mut s = String::with_capacity(bytes.len() * 2);
        for b in bytes {
            use std::fmt::Write;
            let _ = write!(&mut s, "{b:02x}");
        }
        s
    }

    #[test]
    fn pbkdf2_hmac_sha256_matches_standard_vectors() {
        type Vector = (&'static [u8], &'static [u8], u32, usize, &'static str);
        let vectors: &[Vector] = &[
            (
                b"password",
                b"salt",
                1,
                32,
                "120fb6cffcf8b32c43e7225256c4f837a86548c92ccc35480805987cb70be17b",
            ),
            (
                b"password",
                b"salt",
                2,
                32,
                "ae4d0c95af6b46d32d0adff928f06dd02a303f8ef3c251dfd6e2d85a95474c43",
            ),
            (
                b"password",
                b"salt",
                4096,
                32,
                "c5e478d59288c841aa530db6845c4c8d962893a001ce4e11a4963873aa98134a",
            ),
            (
                b"passwordPASSWORDpassword",
                b"saltSALTsaltSALTsaltSALTsaltSALTsalt",
                4096,
                40,
                "348c89dbcbd32b2f32d814b8116e84cf2b17347ebc1800181c4e2a1fb8dd53e1c635518c7dac47e9",
            ),
            (
                b"pass\0word",
                b"sa\0lt",
                4096,
                16,
                "89b69d0516f829893c696226650a8687",
            ),
            (
                &[b'a'; 80],
                b"long-key-salt",
                3,
                32,
                "3af93abb3d8960dc6509846d9f6d9c6818b706b7480462aea21231bec46f90d0",
            ),
        ];
        for &(password, salt, iterations, dk_len, expected) in vectors {
            let mut dk = vec![0u8; dk_len];
            pbkdf2_hmac_sha256_into(password, salt, iterations, &mut dk);
            assert_eq!(to_hex(&dk), expected);
        }
    }

    #[test]
    fn validation_and_random_password_generation() {
        assert_eq!(
            validate_new_password("12345"),
            Err(PasswordValidationError::TooShort)
        );
        assert_eq!(
            validate_new_password(&"x".repeat(65)),
            Err(PasswordValidationError::TooLong)
        );
        assert_eq!(
            validate_new_password(&"你".repeat(43)), // 129 UTF-8 bytes
            Err(PasswordValidationError::TooLong)
        );
        for bad in [
            "abc def",
            " abc123",
            "abc123 ",
            "abc\x00123",
            "abc\n123",
            "abc\u{200B}123",
            "abc\u{200F}123",
            "abc\u{202E}123",
            "\u{FEFF}abc123",
            "abc\u{00AD}123",
        ] {
            assert_eq!(
                validate_new_password(bad),
                Err(PasswordValidationError::InvalidChars)
            );
        }
        assert_eq!(validate_new_password("Ab3#xy9!"), Ok(()));

        let mut seen = std::collections::HashSet::new();
        for _ in 0..32 {
            let pwd = generate_password();
            assert_eq!(pwd.len(), 8);
            assert_eq!(validate_new_password(&pwd), Ok(()));
            assert!(!pwd.chars().any(|c| "0O1Il".contains(c)));
            seen.insert(pwd);
        }
        assert!(seen.len() > 28);
    }

    #[test]
    fn constant_time_eq_and_random_salts() -> io::Result<()> {
        let a = [0x42u8; 32];
        let mut b = a;
        assert!(constant_time_eq(&a, &b));
        b[31] ^= 1;
        assert!(!constant_time_eq(&a, &b));

        let dir = tempfile::tempdir()?;
        let path = dir.path().join("app/access_password.json");
        let store = AccessPasswordStore::open(Some(path.clone()))?;
        store.set_password("SamePass123", true)?;
        let first_disk = fs::read_to_string(&path)?;
        assert!(!first_disk.contains("SamePass123"));
        let first_salt = store.state.lock().record.salt.unwrap();

        store.set_password("SamePass123", true)?;
        let second_salt = store.state.lock().record.salt.unwrap();
        assert_ne!(first_salt, second_salt);
        Ok(())
    }

    #[test]
    fn private_atomic_storage_corrupt_fallback_and_link_protection() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("cfg/access_password.json");
        let store = AccessPasswordStore::open(Some(path.clone()))?;
        assert_eq!(
            store.status(),
            AccessPasswordStatus {
                has_password: false,
                enabled: false,
                unavailable: false,
            }
        );
        assert!(store.set_enabled(true).is_err());

        store.set_password("DeskPass!88", true)?;
        assert_eq!(
            store.status(),
            AccessPasswordStatus {
                has_password: true,
                enabled: true,
                unavailable: false,
            }
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::MetadataExt;
            assert_eq!(path.metadata()?.mode() & 0o777, 0o600);
            assert_eq!(path.parent().unwrap().metadata()?.mode() & 0o777, 0o700);
        }
        let disk = fs::read_to_string(&path)?;
        assert!(!disk.contains("DeskPass!88"));

        let reopened = AccessPasswordStore::open(Some(path.clone()))?;
        assert_eq!(reopened.verify("DeskPass!88"), VerifyOutcome::Accepted);
        assert_eq!(reopened.verify("WrongPass!"), VerifyOutcome::WrongPassword);
        reopened.set_enabled(false)?;
        assert_eq!(reopened.verify("DeskPass!88"), VerifyOutcome::Disabled);
        reopened.clear_password()?;
        assert_eq!(
            reopened.status(),
            AccessPasswordStatus {
                has_password: false,
                enabled: false,
                unavailable: false,
            }
        );

        // Corrupt or invalid JSON falls back to disabled/unset without marking unavailable.
        let invalid = Record {
            enabled: true,
            salt: None,
            iterations: None,
            hash: None,
        };
        for bad in [vec![0xff], b"{".to_vec(), serde_json::to_vec(&invalid)?] {
            fs::write(&path, bad)?;
            let loaded = AccessPasswordStore::open(Some(path.clone()))?;
            assert_eq!(
                loaded.status(),
                AccessPasswordStatus {
                    has_password: false,
                    enabled: false,
                    unavailable: false,
                }
            );
            assert_eq!(loaded.verify("anything"), VerifyOutcome::Disabled);
        }

        // Real filesystem I/O failures (directory, symlink, hardlink) return Err
        // and open_locked enters unavailable fail-closed state (never silent in-memory Ok).
        fs::remove_file(&path)?;
        fs::create_dir(&path)?;
        assert!(AccessPasswordStore::open(Some(path.clone())).is_err());
        let broken = AccessPasswordStore::open_locked(Some(path.clone()));
        assert!(broken.status().unavailable);
        assert_eq!(broken.verify("DeskPass!88"), VerifyOutcome::Disabled);
        assert!(broken.set_password("DeskPass!88", true).is_err());
        assert!(broken.set_enabled(true).is_err());
        assert!(broken.clear_password().is_err());
        fs::remove_dir(&path)?;
        assert!(broken.reload().is_ok());
        assert!(!broken.status().unavailable);

        #[cfg(unix)]
        {
            let other = dir.path().join("other.json");
            fs::write(&other, b"unchanged")?;
            std::os::unix::fs::symlink(&other, &path)?;
            let err = AccessPasswordStore::open(Some(path.clone())).unwrap_err();
            #[cfg(target_os = "linux")]
            assert_eq!(err.raw_os_error(), Some(40)); // ELOOP via O_NOFOLLOW
            fs::remove_file(&path)?;
            fs::hard_link(&other, &path)?;
            assert!(AccessPasswordStore::open(Some(path.clone())).is_err());
            fs::remove_file(&path)?;
            // Named pipe (FIFO) must fail immediately without blocking (O_NONBLOCK + is_file).
            let status = std::process::Command::new("mkfifo").arg(&path).status()?;
            assert!(status.success());
            let started = Instant::now();
            assert!(AccessPasswordStore::open(Some(path.clone())).is_err());
            assert!(started.elapsed() < Duration::from_millis(500));
            assert_eq!(fs::read(&other)?, b"unchanged");
        }
        Ok(())
    }

    #[test]
    fn brute_force_lockout_after_five_failures_and_reset() {
        let store = AccessPasswordStore::in_memory_with_params(10_000, Duration::from_millis(120));
        store.set_password("Secret99", true).unwrap();

        // 4 failures followed by success resets the counter.
        for _ in 0..4 {
            assert_eq!(store.verify("wrong1"), VerifyOutcome::WrongPassword);
        }
        assert_eq!(store.verify("Secret99"), VerifyOutcome::Accepted);

        // 5 consecutive failures trigger lockout for subsequent requests.
        for _ in 0..5 {
            assert_eq!(store.verify("wrong2"), VerifyOutcome::WrongPassword);
        }
        // Even the right password is rejected while locked out.
        assert_eq!(store.precheck("Secret99"), Some(VerifyOutcome::RateLimited));
        assert_eq!(store.verify("Secret99"), VerifyOutcome::RateLimited);

        // Wait for lockout window to expire.
        std::thread::sleep(Duration::from_millis(140));
        assert_eq!(store.precheck("Secret99"), None);
        assert_eq!(store.verify("Secret99"), VerifyOutcome::Accepted);

        // Trigger lockout again, then reset password clears lockout immediately.
        for _ in 0..5 {
            assert_eq!(store.verify("wrong3"), VerifyOutcome::WrongPassword);
        }
        assert_eq!(store.verify("Secret99"), VerifyOutcome::RateLimited);
        store.set_password("NewPass77", true).unwrap();
        assert_eq!(store.verify("NewPass77"), VerifyOutcome::Accepted);
    }

    #[test]
    fn reload_picks_up_disk_rotation_and_precheck_bounds_permits() -> io::Result<()> {
        let dir = tempfile::tempdir()?;
        let path = dir.path().join("access_password.json");
        let a = AccessPasswordStore::open(Some(path.clone()))?;
        let b = AccessPasswordStore::open(Some(path.clone()))?;
        assert_eq!(a.verify_permits.available_permits(), MAX_CONCURRENT_PBKDF2);
        a.set_password("First#11", true)?;
        assert_eq!(b.precheck("First#11"), Some(VerifyOutcome::Disabled));
        b.reload()?;
        assert_eq!(b.precheck("First#11"), None);
        assert_eq!(b.verify("First#11"), VerifyOutcome::Accepted);
        a.set_password("Second#22", true)?;
        b.reload()?;
        assert_eq!(b.verify("First#11"), VerifyOutcome::WrongPassword);
        assert_eq!(b.verify("Second#22"), VerifyOutcome::Accepted);
        // Invalid wire password fails fast in precheck without needing PBKDF2 permits.
        let _p1 = b.verify_permits.try_acquire().unwrap();
        let _p2 = b.verify_permits.try_acquire().unwrap();
        assert!(b.verify_permits.try_acquire().is_err());
        assert_eq!(b.precheck("bad\npass"), Some(VerifyOutcome::WrongPassword));
        Ok(())
    }
}
