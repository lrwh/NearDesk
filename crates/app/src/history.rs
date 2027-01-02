use neardesk_protocol::ConnectionTicket;
use serde::{Deserialize, Serialize};
use std::{env, fs, io, path::PathBuf};

#[derive(Clone, Serialize, Deserialize)]
pub struct Entry {
    pub alias: String,
    pub fingerprint: String,
    pub timestamp: String,
    #[serde(default)]
    pub device: Option<String>,
    #[serde(default)]
    pub saved: bool,
    #[serde(default)]
    pub has_password: bool,
    #[serde(skip)]
    pub ticket: Option<String>,
    #[serde(skip)]
    pub password: Option<String>,
}

#[derive(Clone, PartialEq, Eq)]
pub struct StoredCredential {
    pub ticket: String,
    pub password: Option<String>,
}

impl std::fmt::Debug for StoredCredential {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StoredCredential")
            .field("ticket", &"<redacted>")
            .field("has_password", &self.password.is_some())
            .finish()
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct VaultPayload {
    ticket: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    password: Option<String>,
}

fn normalize_password(password: Option<String>) -> Option<String> {
    password.filter(|p| !p.is_empty())
}

fn encode_vault_payload(cred: &StoredCredential) -> Result<String, serde_json::Error> {
    match normalize_password(cred.password.clone()) {
        None => Ok(cred.ticket.clone()),
        Some(password) => serde_json::to_string(&VaultPayload {
            ticket: cred.ticket.clone(),
            password: Some(password),
        }),
    }
}

fn decode_vault_payload(raw: String) -> Option<StoredCredential> {
    if raw.starts_with(neardesk_protocol::TICKET_PREFIX) {
        Some(StoredCredential {
            ticket: raw,
            password: None,
        })
    } else {
        let payload: VaultPayload = serde_json::from_str(&raw).ok()?;
        Some(StoredCredential {
            ticket: payload.ticket,
            password: normalize_password(payload.password),
        })
    }
}

pub fn device(raw: &str) -> Option<String> {
    let ticket = ConnectionTicket::decode_string(raw).ok()?;
    Some(
        iroh::EndpointId::from_bytes(&ticket.endpoint_id)
            .ok()?
            .to_string(),
    )
}
impl Entry {
    pub fn can_reconnect(&self) -> bool {
        self.saved || self.ticket.is_some()
    }

    pub fn matches(&self, raw: &str) -> bool {
        device(raw).is_some_and(|id| {
            self.device.as_ref().map_or_else(
                || id.get(..12) == Some(&self.fingerprint),
                |expected| expected == &id,
            )
        })
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Action {
    Connect,
    LoadForPassword,
    RefreshWithTicket,
    Store,
    RollbackStore,
    Forget,
    Remove,
}
pub struct Job {
    pub id: String,
    pub action: Action,
    pub result: std::sync::mpsc::Receiver<Result<Option<StoredCredential>, ()>>,
}
impl Job {
    pub fn start(id: String, action: Action, cred: Option<StoredCredential>) -> Self {
        let (tx, result) = std::sync::mpsc::channel();
        let account = id.clone();
        std::thread::spawn(move || {
            let _ = tx.send(access(&account, action, cred).map_err(|_| ()));
        });
        Self { id, action, result }
    }
}

fn access(
    id: &str,
    action: Action,
    cred: Option<StoredCredential>,
) -> keyring::Result<Option<StoredCredential>> {
    #[cfg(test)]
    let entry =
        keyring::Entry::new_with_credential(Box::new(keyring::mock::MockCredential::default()));
    #[cfg(not(test))]
    let entry = keyring::Entry::new("NearDesk.remote.v1", id)?;
    operate(&entry, id, action, cred)
}

fn operate(
    entry: &keyring::Entry,
    id: &str,
    action: Action,
    cred: Option<StoredCredential>,
) -> keyring::Result<Option<StoredCredential>> {
    use keyring::Error::NoEntry;
    match action {
        Action::Connect | Action::LoadForPassword => {
            let secret = entry.get_password()?;
            let decoded = decode_vault_payload(secret).ok_or(NoEntry)?;
            if device(&decoded.ticket).as_deref() != Some(id) {
                return Err(NoEntry);
            }
            return Ok(Some(decoded));
        }
        Action::RefreshWithTicket => {
            let fresh = cred
                .filter(|c| device(&c.ticket).as_deref() == Some(id))
                .ok_or(NoEntry)?;
            let secret = entry.get_password()?;
            let existing = decode_vault_payload(secret).ok_or(NoEntry)?;
            if device(&existing.ticket).as_deref() != Some(id) {
                return Err(NoEntry);
            }
            return Ok(Some(StoredCredential {
                ticket: fresh.ticket,
                password: existing.password,
            }));
        }
        Action::Store => {
            let mut cred = cred
                .filter(|c| device(&c.ticket).as_deref() == Some(id))
                .ok_or(NoEntry)?;
            cred.password = normalize_password(cred.password);
            let encoded = encode_vault_payload(&cred).map_err(|_| NoEntry)?;
            entry.set_password(&encoded)?;
            return Ok(Some(cred));
        }
        Action::RollbackStore | Action::Forget | Action::Remove => {
            match entry.delete_credential() {
                Ok(()) | Err(NoEntry) => (),
                Err(e) => return Err(e),
            }
        }
    }
    Ok(None)
}
pub struct History {
    pub entries: Vec<Entry>,
    path: Option<PathBuf>,
}
pub(crate) fn config() -> Option<PathBuf> {
    if cfg!(test) {
        return None;
    }
    let home = || env::var_os("HOME").map(PathBuf::from);
    let root = if cfg!(windows) {
        env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        home().map(|p| p.join("Library/Application Support"))
    } else {
        env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| home().map(|p| p.join(".config")))
    }?;
    Some(root.join("neardesk/history.json"))
}
impl Default for History {
    fn default() -> Self {
        Self::load(config())
    }
}
impl History {
    fn load(path: Option<PathBuf>) -> Self {
        let entries = path
            .as_ref()
            .and_then(|p| fs::read(p).ok())
            .and_then(|s| serde_json::from_slice(&s).ok())
            .unwrap_or_default();
        Self { entries, path }
    }
    pub fn remember(&mut self, raw: &str, password: Option<&str>) -> io::Result<()> {
        let Some(id) = device(raw) else { return Ok(()) };
        let snapshot = self.path.is_some().then(|| self.entries.clone());
        let fingerprint: String = id.chars().take(12).collect();
        let existing = self
            .entries
            .iter()
            .position(|e| e.device.as_ref() == Some(&id))
            .or_else(|| {
                self.entries
                    .iter()
                    .position(|e| e.device.is_none() && e.fingerprint == fingerprint)
            });
        let (alias, saved) = existing
            .map(|i| {
                let old = self.entries.remove(i);
                (old.alias, old.saved)
            })
            .unwrap_or_default();
        let password = password.filter(|p| !p.is_empty()).map(str::to_owned);
        let now = time::OffsetDateTime::now_utc();
        self.entries.insert(
            0,
            Entry {
                alias,
                saved,
                has_password: password.is_some(),
                device: Some(id),
                fingerprint,
                timestamp: format!("{} {:02}:{:02} UTC", now.date(), now.hour(), now.minute()),
                ticket: Some(raw.into()),
                password,
            },
        );
        // Never orphan a vault item during history eviction.
        if self.entries.len() > 30
            && let Some(i) = self.entries.iter().rposition(|e| !e.saved)
            && i > 0
        {
            self.entries.remove(i);
        }
        let result = self.save();
        if result.is_err()
            && let Some(prev) = snapshot
        {
            self.entries = prev;
        }
        result
    }
    pub fn save(&mut self) -> io::Result<()> {
        for e in &mut self.entries {
            if e.alias.contains("ra3:") {
                e.alias.clear();
                return Err(io::Error::other("备注不能包含连接码"));
            }
        }
        let path = self
            .path
            .as_ref()
            .ok_or_else(|| io::Error::other("配置目录不可用"))?;
        fs::create_dir_all(path.parent().unwrap())?;
        let mut tmp = tempfile::NamedTempFile::new_in(path.parent().unwrap())?;
        serde_json::to_writer(&mut tmp, &self.entries)?;
        tmp.as_file().sync_all()?;
        tmp.persist(path)?;
        Ok(())
    }
}
#[test]
fn history_keeps_credentials_in_memory_only() {
    let path = env::temp_dir().join(format!("neardesk-{}.json", rand::random::<u64>()));
    let mut h = History::load(Some(path.clone()));
    let id = iroh::SecretKey::generate().public();
    let raw = ConnectionTicket::new(*id.as_bytes(), vec![], vec![], rand::random())
        .encode_string()
        .unwrap();
    h.remember("invalid", None).unwrap();
    assert!(h.entries.is_empty());
    h.remember(&raw, Some("VaultPass!42")).unwrap();
    h.entries[0].alias = "办公".into();
    h.remember(&raw, Some("VaultPass!42")).unwrap();
    assert_eq!(h.entries.len(), 1);
    assert_eq!(h.entries[0].ticket.as_ref(), Some(&raw));
    assert_eq!(h.entries[0].password.as_deref(), Some("VaultPass!42"));
    assert!(h.entries[0].has_password);
    let json = fs::read_to_string(&path).unwrap();
    assert!(!json.contains("ra3:") && !json.contains("ticket") && !json.contains("VaultPass!42"));
    let loaded = History::load(Some(path.clone()));
    assert!(loaded.entries[0].ticket.is_none());
    assert!(loaded.entries[0].password.is_none());
    assert!(loaded.entries[0].has_password);
    assert!(!loaded.entries[0].can_reconnect());
    assert!(h.entries[0].can_reconnect());
    h.entries[0].saved = true;
    h.save().unwrap();
    let restarted = History::load(Some(path.clone()));
    assert!(restarted.entries[0].can_reconnect());
    assert!(restarted.entries[0].ticket.is_none());
    assert!(restarted.entries[0].password.is_none());
    assert_eq!(loaded.entries[0].alias, "办公");
    h.entries[0].alias = "ra3:secret".into();
    assert!(h.save().is_err());
    fs::remove_file(path).unwrap();
}

#[test]
fn vault_is_bound_to_the_entire_identity_and_forget_is_idempotent() {
    let entry =
        keyring::Entry::new_with_credential(Box::new(keyring::mock::MockCredential::default()));
    let raw = ConnectionTicket::new(
        *iroh::SecretKey::generate().public().as_bytes(),
        vec![],
        vec![],
        rand::random(),
    )
    .encode_string()
    .unwrap();
    let id = device(&raw).unwrap();
    let wrong = format!("{}other", &id[..12]);

    // Legacy plain ra3:... vault entry remains readable without password.
    entry.set_password(&raw).unwrap();
    assert_eq!(
        operate(&entry, &id, Action::Connect, None).unwrap(),
        Some(StoredCredential {
            ticket: raw.clone(),
            password: None,
        })
    );

    let without_password = StoredCredential {
        ticket: raw.clone(),
        password: None,
    };
    assert!(
        operate(
            &entry,
            &wrong,
            Action::Store,
            Some(without_password.clone())
        )
        .is_err()
    );
    operate(&entry, &id, Action::Store, Some(without_password.clone())).unwrap();
    assert_eq!(entry.get_password().unwrap(), raw);
    assert!(operate(&entry, &wrong, Action::Connect, None).is_err());
    assert_eq!(
        operate(&entry, &id, Action::Connect, None).unwrap(),
        Some(without_password)
    );

    // JSON vault entry with password round-trips and is redacted in Debug.
    let with_password = StoredCredential {
        ticket: raw.clone(),
        password: Some("DeskKey#99".into()),
    };
    let debug = format!("{with_password:?}");
    assert!(!debug.contains("DeskKey#99") && !debug.contains("ra3:"));
    operate(&entry, &id, Action::Store, Some(with_password.clone())).unwrap();
    assert_eq!(
        operate(&entry, &id, Action::Connect, None).unwrap(),
        Some(with_password.clone())
    );
    assert_eq!(
        operate(&entry, &id, Action::LoadForPassword, None).unwrap(),
        Some(with_password)
    );

    // Updating back to passwordless clears stored password.
    let cleared = StoredCredential {
        ticket: raw.clone(),
        password: None,
    };
    operate(&entry, &id, Action::Store, Some(cleared.clone())).unwrap();
    assert_eq!(
        operate(&entry, &id, Action::Connect, None).unwrap(),
        Some(cleared)
    );

    // Forget and Remove completely clear the credential entry.
    operate(&entry, &id, Action::Forget, None).unwrap();
    assert!(operate(&entry, &id, Action::Connect, None).is_err());
    operate(&entry, &id, Action::Remove, None).unwrap();
}

#[test]
fn refresh_with_ticket_preserves_vault_password_and_rollback_deletes_entry() {
    let entry =
        keyring::Entry::new_with_credential(Box::new(keyring::mock::MockCredential::default()));
    let key = iroh::SecretKey::generate().public();
    let old_ticket = ConnectionTicket::new(*key.as_bytes(), vec![], vec![], rand::random())
        .encode_string()
        .unwrap();
    let new_ticket = ConnectionTicket::new(*key.as_bytes(), vec![], vec![], rand::random())
        .encode_string()
        .unwrap();
    let other_ticket = ConnectionTicket::new(
        *iroh::SecretKey::generate().public().as_bytes(),
        vec![],
        vec![],
        rand::random(),
    )
    .encode_string()
    .unwrap();
    let id = device(&old_ticket).unwrap();

    let stored = StoredCredential {
        ticket: old_ticket,
        password: Some("KeepMe!88".into()),
    };
    assert_eq!(
        operate(&entry, &id, Action::Store, Some(stored)).unwrap(),
        Some(StoredCredential {
            ticket: operate(&entry, &id, Action::Connect, None)
                .unwrap()
                .unwrap()
                .ticket,
            password: Some("KeepMe!88".into()),
        })
    );

    // Mismatched device ticket is rejected.
    assert!(
        operate(
            &entry,
            &id,
            Action::RefreshWithTicket,
            Some(StoredCredential {
                ticket: other_ticket,
                password: None,
            })
        )
        .is_err()
    );

    // Matching new ticket preserves the saved password from the vault.
    let refreshed = operate(
        &entry,
        &id,
        Action::RefreshWithTicket,
        Some(StoredCredential {
            ticket: new_ticket.clone(),
            password: None,
        }),
    )
    .unwrap();
    assert_eq!(
        refreshed,
        Some(StoredCredential {
            ticket: new_ticket,
            password: Some("KeepMe!88".into()),
        })
    );

    // RollbackStore deletes the newly created vault entry cleanly.
    operate(&entry, &id, Action::RollbackStore, None).unwrap();
    assert!(operate(&entry, &id, Action::Connect, None).is_err());
}

#[test]
fn remember_rolls_back_metadata_when_disk_save_fails() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("history.json");
    let mut h = History::load(Some(path.clone()));
    let key = iroh::SecretKey::generate().public();
    let first = ConnectionTicket::new(*key.as_bytes(), vec![], vec![], rand::random())
        .encode_string()
        .unwrap();
    let second = ConnectionTicket::new(*key.as_bytes(), vec![], vec![], rand::random())
        .encode_string()
        .unwrap();
    h.remember(&first, Some("SavedPass!1")).unwrap();
    h.entries[0].saved = true;
    h.save().unwrap();

    // Replace history.json with a directory to force persist() failure.
    fs::remove_file(&path).unwrap();
    fs::create_dir(&path).unwrap();
    assert!(h.remember(&second, None).is_err());
    // In-memory metadata must remain consistent with disk & vault (saved=true, has_password=true).
    assert_eq!(h.entries.len(), 1);
    assert!(h.entries[0].saved);
    assert!(h.entries[0].has_password);
    assert_eq!(h.entries[0].password.as_deref(), Some("SavedPass!1"));
}
