use neardesk_protocol::ConnectionTicket;
use serde::{Deserialize, Serialize};
use std::{env, fs, io, path::PathBuf};

#[derive(Serialize, Deserialize)]
pub struct Entry {
    pub alias: String,
    pub fingerprint: String,
    pub timestamp: String,
    #[serde(default)]
    pub device: Option<String>,
    #[serde(default)]
    pub saved: bool,
    #[serde(skip)]
    pub ticket: Option<String>,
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
    Store,
    Forget,
    Remove,
}
pub struct Job {
    pub id: String,
    pub action: Action,
    pub result: std::sync::mpsc::Receiver<Result<Option<String>, ()>>,
}
impl Job {
    pub fn start(id: String, action: Action, raw: Option<String>) -> Self {
        let (tx, result) = std::sync::mpsc::channel();
        let account = id.clone();
        std::thread::spawn(move || {
            let _ = tx.send(access(&account, action, raw).map_err(|_| ()));
        });
        Self { id, action, result }
    }
}

fn access(id: &str, action: Action, raw: Option<String>) -> keyring::Result<Option<String>> {
    #[cfg(test)]
    let entry =
        keyring::Entry::new_with_credential(Box::new(keyring::mock::MockCredential::default()));
    #[cfg(not(test))]
    let entry = keyring::Entry::new("NearDesk.remote.v1", id)?;
    operate(&entry, id, action, raw)
}

fn operate(
    entry: &keyring::Entry,
    id: &str,
    action: Action,
    raw: Option<String>,
) -> keyring::Result<Option<String>> {
    use keyring::Error::NoEntry;
    match action {
        Action::Connect => {
            let code = entry.get_password()?;
            if device(&code).as_deref() != Some(id) {
                return Err(NoEntry);
            }
            return Ok(Some(code));
        }
        Action::Store => {
            let code = raw
                .filter(|r| device(r).as_deref() == Some(id))
                .ok_or(NoEntry)?;
            entry.set_password(&code)?;
        }
        Action::Forget | Action::Remove => match entry.delete_credential() {
            Ok(()) | Err(NoEntry) => (),
            Err(e) => return Err(e),
        },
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
    pub fn remember(&mut self, raw: &str) -> io::Result<()> {
        let Some(id) = device(raw) else { return Ok(()) };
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
        let now = time::OffsetDateTime::now_utc();
        self.entries.insert(
            0,
            Entry {
                alias,
                saved,
                device: Some(id),
                fingerprint,
                timestamp: format!("{} {:02}:{:02} UTC", now.date(), now.hour(), now.minute()),
                ticket: Some(raw.into()),
            },
        );
        // Never orphan a vault item during history eviction.
        if self.entries.len() > 30
            && let Some(i) = self.entries.iter().rposition(|e| !e.saved)
            && i > 0
        {
            self.entries.remove(i);
        }
        self.save()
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
    h.remember("invalid").unwrap();
    assert!(h.entries.is_empty());
    h.remember(&raw).unwrap();
    h.entries[0].alias = "办公".into();
    h.remember(&raw).unwrap();
    assert_eq!(h.entries.len(), 1);
    assert!(h.entries[0].ticket.as_ref() == Some(&raw));
    let json = fs::read_to_string(&path).unwrap();
    assert!(!json.contains("ra3:") && !json.contains("ticket"));
    let loaded = History::load(Some(path.clone()));
    assert!(loaded.entries[0].ticket.is_none());
    assert!(!loaded.entries[0].can_reconnect());
    assert!(h.entries[0].can_reconnect());
    h.entries[0].saved = true;
    h.save().unwrap();
    let restarted = History::load(Some(path.clone()));
    assert!(restarted.entries[0].can_reconnect());
    assert!(restarted.entries[0].ticket.is_none());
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
    assert!(operate(&entry, &wrong, Action::Store, Some(raw.clone())).is_err());
    operate(&entry, &id, Action::Store, Some(raw.clone())).unwrap();
    assert!(operate(&entry, &wrong, Action::Connect, None).is_err());
    assert!(operate(&entry, &id, Action::Connect, None).unwrap() == Some(raw));
    operate(&entry, &id, Action::Forget, None).unwrap();
    assert!(operate(&entry, &id, Action::Connect, None).is_err());
    operate(&entry, &id, Action::Remove, None).unwrap();
}
