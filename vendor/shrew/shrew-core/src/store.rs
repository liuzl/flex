//! Saved servers, persisted as JSON in the app's data directory.

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Profile {
    pub id: String,
    pub name: String,
    /// Anything `Endpoint::parse` accepts: a URL, host:port, MagicDNS name, or socket path.
    pub address: String,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct File {
    #[serde(default)]
    servers: Vec<Profile>,
    #[serde(default)]
    settings: serde_json::Map<String, serde_json::Value>,
}

pub(crate) struct Store {
    path: Option<PathBuf>,
    file: File,
}

impl Store {
    pub fn open(dir: Option<&Path>) -> Self {
        let path = dir.map(|d| d.join("shrew.json"));
        let file = path
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Self { path, file }
    }

    pub fn profiles(&self) -> &[Profile] {
        &self.file.servers
    }

    pub fn set_profiles(&mut self, profiles: Vec<Profile>) -> io::Result<()> {
        self.update(|disk| {
            if disk.servers != self.file.servers {
                return Err(io::Error::other(
                    "Server list changed in another instance. Reopen Flex before editing it.",
                ));
            }
            disk.servers.clone_from(&profiles);
            Ok(())
        })?;
        self.file.servers = profiles;
        Ok(())
    }

    pub fn setting(&self, key: &str) -> Option<&serde_json::Value> {
        self.file.settings.get(key)
    }

    pub fn set_setting(&mut self, key: &str, value: serde_json::Value) -> io::Result<()> {
        self.set_settings([(key.to_owned(), value)].into_iter().collect())
    }

    pub fn set_settings(
        &mut self,
        changes: serde_json::Map<String, serde_json::Value>,
    ) -> io::Result<()> {
        if changes.is_empty() {
            return Ok(());
        }
        self.update(|disk| {
            disk.settings.extend(changes.clone());
            Ok(())
        })?;
        // Keep this instance's baseline for fields it did not edit.
        self.file.settings.extend(changes);
        Ok(())
    }

    fn update(&self, edit: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
        }
        // The lock lives on a stable sidecar because rename replaces the JSON file.
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(path.with_extension("lock"))?;
        lock.try_lock().map_err(io::Error::from)?;
        let mut latest: File = match std::fs::read(path) {
            Ok(bytes) => serde_json::from_slice(&bytes)?,
            Err(e) if e.kind() == io::ErrorKind::NotFound => File::default(),
            Err(e) => return Err(e),
        };
        edit(&mut latest)?;
        let tmp = path.with_extension(format!("{}.tmp", uuid::Uuid::new_v4()));
        let mut file = std::fs::File::create_new(&tmp)?;
        let result = (move || {
            file.write_all(&serde_json::to_vec_pretty(&latest)?)?;
            file.sync_all()?;
            Ok::<_, io::Error>(())
        })()
        .and_then(|()| std::fs::rename(&tmp, path));
        if result.is_err() {
            let _ = std::fs::remove_file(tmp);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn multiple_instances_merge_settings_and_detect_profile_conflicts() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let mut a = Store::open(Some(&dir));
        let mut b = Store::open(Some(&dir));
        let p = Profile {
            id: "one".into(),
            name: "box".into(),
            address: "ssh://box".into(),
        };
        a.set_profiles(vec![p.clone()]).unwrap();
        b.set_setting("workspace", json!("s")).unwrap();
        a.set_setting("theme", json!("dark")).unwrap();
        assert!(b.set_profiles(vec![]).is_err());
        let disk = Store::open(Some(&dir));
        assert_eq!(disk.profiles(), &[p]);
        assert_eq!(disk.setting("workspace"), Some(&json!("s")));
        assert_eq!(disk.setting("theme"), Some(&json!("dark")));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn failed_writes_can_retry_and_never_overwrite_invalid_json() {
        let dir = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        let mut store = Store::open(Some(&dir));
        store.set_setting("workspace", json!("old")).unwrap();
        let lock = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(dir.join("shrew.lock"))
            .unwrap();
        lock.lock().unwrap();
        assert!(store.set_setting("workspace", json!("new")).is_err());
        assert_eq!(store.setting("workspace"), Some(&json!("old")));
        drop(lock);
        store.set_setting("workspace", json!("new")).unwrap();
        let path = dir.join("shrew.json");
        std::fs::write(&path, b"{").unwrap();
        assert!(store.set_setting("workspace", json!("other")).is_err());
        assert_eq!(std::fs::read(path).unwrap(), b"{");
        std::fs::remove_dir_all(dir).unwrap();
    }
}
