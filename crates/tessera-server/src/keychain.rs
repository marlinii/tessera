//! Where the face key lives (Design Law 7): never in the library's folder.
//!
//! Face templates are sealed under a key (`tessera_store::FaceKey`). The
//! database is the file backups and sync tools copy; the key is kept apart
//! from it, in the system keychain — Keychain on macOS, Credential Manager
//! on Windows, the Secret Service (GNOME Keyring, KWallet) on Linux — where
//! it is itself encrypted under the owner's login. Turning faces off
//! destroys it first, so every copy of the database anywhere holds
//! templates nobody can open again.
//!
//! A computer with no keychain (a headless server) can name a key file
//! instead, with `TESSERA_FACE_KEY_FILE` — the owner's explicit choice of
//! where the key lives, ideally somewhere the database's backups are not.
//! With neither, faces cannot be turned on.

use std::path::PathBuf;
use std::sync::Mutex;

use tessera_store::FaceKey;

/// Something that keeps face keys, each under a name the library chose.
pub trait FaceKeyring: Send + Sync {
    /// Where keys are kept, in the owner's words.
    fn place(&self) -> String;
    /// The key kept under `id`; `None` when there is none.
    fn load(&self, id: &str) -> Result<Option<FaceKey>, String>;
    /// Keep `key` under `id`.
    fn keep(&self, id: &str, key: &FaceKey) -> Result<(), String>;
    /// Destroy the key kept under `id`; nothing to destroy is not an error.
    fn destroy(&self, id: &str) -> Result<(), String>;
}

/// The operating system's keychain.
pub struct SystemKeychain;

/// What a face key is called in the keychain, beside the library's random
/// name for it — so the owner can find it there.
const SERVICE: &str = "Tessera face key";

impl SystemKeychain {
    /// Run a keychain call on a thread of its own: the Secret Service is
    /// spoken over D-Bus on a runtime of its own, which must not be started
    /// from inside the daemon's.
    fn on_own_thread<T: Send>(f: impl FnOnce() -> Result<T, String> + Send) -> Result<T, String> {
        std::thread::scope(|s| {
            s.spawn(f)
                .join()
                .unwrap_or_else(|_| Err("the keychain call failed".into()))
        })
    }

    fn entry(id: &str) -> Result<keyring::Entry, String> {
        keyring::Entry::new(SERVICE, id).map_err(|e| e.to_string())
    }
}

impl FaceKeyring for SystemKeychain {
    fn place(&self) -> String {
        "the system keychain".into()
    }

    fn load(&self, id: &str) -> Result<Option<FaceKey>, String> {
        Self::on_own_thread(|| match Self::entry(id)?.get_password() {
            Ok(hex) => {
                let hex = zeroize::Zeroizing::new(hex);
                FaceKey::from_hex(&hex).map(Some).map_err(|e| e.to_string())
            }
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(e.to_string()),
        })
    }

    fn keep(&self, id: &str, key: &FaceKey) -> Result<(), String> {
        let hex = key.to_hex();
        Self::on_own_thread(|| {
            Self::entry(id)?
                .set_password(&hex)
                .map_err(|e| e.to_string())
        })
    }

    fn destroy(&self, id: &str) -> Result<(), String> {
        Self::on_own_thread(|| match Self::entry(id)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e.to_string()),
        })
    }
}

/// A key file the owner named, for a computer with no keychain: one line,
/// `<name> <key>`, readable only by them.
pub struct KeyFile(pub PathBuf);

impl FaceKeyring for KeyFile {
    fn place(&self) -> String {
        format!("the key file {}", self.0.display())
    }

    fn load(&self, id: &str) -> Result<Option<FaceKey>, String> {
        let text = match std::fs::read_to_string(&self.0) {
            Ok(t) => zeroize::Zeroizing::new(t),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.to_string()),
        };
        match text.split_once(' ') {
            Some((name, hex)) if name == id => {
                FaceKey::from_hex(hex).map(Some).map_err(|e| e.to_string())
            }
            _ => Ok(None),
        }
    }

    fn keep(&self, id: &str, key: &FaceKey) -> Result<(), String> {
        let line = zeroize::Zeroizing::new(format!("{id} {}\n", key.to_hex().as_str()));
        write_private(&self.0, line.as_bytes())
    }

    fn destroy(&self, id: &str) -> Result<(), String> {
        if self.load(id)?.is_none() {
            return Ok(());
        }
        // Overwritten before it is unlinked, for what that is worth on the
        // file system it is on.
        let len = std::fs::metadata(&self.0).map_err(|e| e.to_string())?.len();
        write_private(&self.0, &vec![0u8; len as usize])?;
        std::fs::remove_file(&self.0).map_err(|e| e.to_string())
    }
}

/// Write `bytes` to `path`, readable and writable by this user alone.
pub(crate) fn write_private(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
    use std::io::Write;
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create(true).truncate(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
        options.mode(0o600);
        // An existing file keeps its mode through `open`; make it ours.
        if path.exists() {
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))
                .map_err(|e| e.to_string())?;
        }
    }
    let mut file = options.open(path).map_err(|e| e.to_string())?;
    file.write_all(bytes).map_err(|e| e.to_string())?;
    file.sync_all().map_err(|e| e.to_string())
}

/// Keys kept in memory — for tests, and nothing else. `unavailable` plays
/// a keychain that is locked or missing.
#[derive(Default)]
pub struct MemoryKeyring {
    keys: Mutex<std::collections::HashMap<String, String>>,
    /// While set, every call fails as a locked keychain would.
    pub unavailable: std::sync::atomic::AtomicBool,
}

impl MemoryKeyring {
    fn check(&self) -> Result<(), String> {
        if self.unavailable.load(std::sync::atomic::Ordering::SeqCst) {
            Err("the keychain is locked".into())
        } else {
            Ok(())
        }
    }

    /// How many keys it holds.
    pub fn len(&self) -> usize {
        self.keys.lock().unwrap_or_else(|e| e.into_inner()).len()
    }

    /// Whether it holds none.
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Lose every key, as a keychain reset would.
    pub fn clear(&self) {
        self.keys.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

impl FaceKeyring for MemoryKeyring {
    fn place(&self) -> String {
        "memory".into()
    }

    fn load(&self, id: &str) -> Result<Option<FaceKey>, String> {
        self.check()?;
        let keys = self.keys.lock().unwrap_or_else(|e| e.into_inner());
        keys.get(id)
            .map(|hex| FaceKey::from_hex(hex).map_err(|e| e.to_string()))
            .transpose()
    }

    fn keep(&self, id: &str, key: &FaceKey) -> Result<(), String> {
        self.check()?;
        self.keys
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id.to_string(), key.to_hex().to_string());
        Ok(())
    }

    fn destroy(&self, id: &str) -> Result<(), String> {
        self.check()?;
        self.keys
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(id);
        Ok(())
    }
}

/// The keyring this daemon uses: the key file the owner named, else the
/// system keychain.
pub fn configured() -> std::sync::Arc<dyn FaceKeyring> {
    match std::env::var_os("TESSERA_FACE_KEY_FILE").filter(|v| !v.is_empty()) {
        Some(path) => std::sync::Arc::new(KeyFile(PathBuf::from(path))),
        None => std::sync::Arc::new(SystemKeychain),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_file_keeps_one_key_privately_and_destroys_it() {
        let dir = tempfile::tempdir().unwrap();
        let file = KeyFile(dir.path().join("face.key"));
        assert!(file.load("a").unwrap().is_none());
        let key = FaceKey::generate().unwrap();
        file.keep("a", &key).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&file.0).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        assert_eq!(
            file.load("a").unwrap().unwrap().to_hex().as_str(),
            key.to_hex().as_str()
        );
        assert!(file.load("b").unwrap().is_none(), "another library's name");
        file.destroy("a").unwrap();
        assert!(!file.0.exists());
        file.destroy("a").unwrap();
    }
}
