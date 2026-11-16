//! Where the library's keys live: never in the library's folder.
//!
//! Two keys, kept apart from the database that backups and sync tools copy,
//! in the system keychain — Keychain on macOS, Credential Manager on
//! Windows, the Secret Service (GNOME Keyring, KWallet) on Linux — where
//! each is itself encrypted under the owner's login:
//!
//! - **The library key** (see `library_key`): the whole database and every
//!   file the library makes are encrypted under it. It is the owner's
//!   recovery words, so the keychain only saves typing them: a library
//!   whose keychain lost it, or a backup restored on another computer,
//!   opens with the words.
//! - **The face key** (see `seal`): face templates are sealed under it
//!   too. It has no words — turning faces off destroys it first, so every
//!   copy of the database anywhere, backups included, holds templates
//!   nobody can open again.
//!
//! A computer with no keychain (a headless server) can name key files
//! instead, with `TESSERA_LIBRARY_KEY_FILE` and `TESSERA_FACE_KEY_FILE` —
//! the owner's explicit choice of where each key lives, ideally somewhere
//! the database's backups are not.

use std::path::PathBuf;
use std::sync::Mutex;

use zeroize::Zeroizing;

use crate::library_key::LibrarySecret;
use crate::seal::FaceKey;

/// Something that keeps keys — 32 bytes each, as hex — each under a name
/// the library chose.
pub trait Keyring: Send + Sync {
    /// Where keys are kept, in the owner's words.
    fn place(&self) -> String;
    /// The key kept under `id`, as hex; `None` when there is none.
    fn load_hex(&self, id: &str) -> Result<Option<Zeroizing<String>>, String>;
    /// Keep `hex` under `id`.
    fn keep_hex(&self, id: &str, hex: &str) -> Result<(), String>;
    /// Destroy the key kept under `id`; nothing to destroy is not an error.
    fn destroy(&self, id: &str) -> Result<(), String>;
}

impl dyn Keyring + '_ {
    /// The face key kept under `id`.
    pub fn load_face_key(&self, id: &str) -> Result<Option<FaceKey>, String> {
        self.load_hex(id)?
            .map(|hex| FaceKey::from_hex(&hex).map_err(|e| e.to_string()))
            .transpose()
    }

    /// Keep the face key under `id`.
    pub fn keep_face_key(&self, id: &str, key: &FaceKey) -> Result<(), String> {
        self.keep_hex(id, &key.to_hex())
    }

    /// The library key kept under `id`.
    pub fn load_library(&self, id: &str) -> Result<Option<LibrarySecret>, String> {
        self.load_hex(id)?
            .map(|hex| LibrarySecret::from_hex(&hex).map_err(|e| e.to_string()))
            .transpose()
    }

    /// Keep the library key under `id`.
    pub fn keep_library(&self, id: &str, secret: &LibrarySecret) -> Result<(), String> {
        self.keep_hex(id, &secret.to_hex())?;
        // Read back: a keychain that took it but cannot give it back would
        // leave the next start asking for the words.
        match self.load_library(id)? {
            Some(kept) if kept.to_hex().as_str() == secret.to_hex().as_str() => Ok(()),
            _ => Err(format!("{} did not keep the library key", self.place())),
        }
    }
}

/// The operating system's keychain, keeping one kind of key.
pub struct SystemKeychain {
    /// What the keys are called there, beside the library's random name
    /// for each — so the owner can find them.
    service: &'static str,
}

impl SystemKeychain {
    /// Where face keys are kept.
    pub fn faces() -> Self {
        SystemKeychain {
            service: "Tessera face key",
        }
    }

    /// Where library keys are kept.
    pub fn brains() -> Self {
        SystemKeychain {
            service: "Tessera brain keys",
        }
    }

    pub fn library() -> Self {
        SystemKeychain {
            service: "Tessera library key",
        }
    }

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

    fn entry(&self, id: &str) -> Result<keyring::Entry, String> {
        keyring::Entry::new(self.service, id).map_err(|e| e.to_string())
    }
}

impl Keyring for SystemKeychain {
    fn place(&self) -> String {
        "the system keychain".into()
    }

    fn load_hex(&self, id: &str) -> Result<Option<Zeroizing<String>>, String> {
        Self::on_own_thread(|| match self.entry(id)?.get_password() {
            Ok(hex) => Ok(Some(Zeroizing::new(hex))),
            Err(keyring::Error::NoEntry) => Ok(None),
            Err(e) => Err(e.to_string()),
        })
    }

    fn keep_hex(&self, id: &str, hex: &str) -> Result<(), String> {
        Self::on_own_thread(|| self.entry(id)?.set_password(hex).map_err(|e| e.to_string()))
    }

    fn destroy(&self, id: &str) -> Result<(), String> {
        Self::on_own_thread(|| match self.entry(id)?.delete_credential() {
            Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
            Err(e) => Err(e.to_string()),
        })
    }
}

/// A key file the owner named, for a computer with no keychain: one line,
/// `<name> <key>`, readable only by them.
pub struct KeyFile(pub PathBuf);

impl Keyring for KeyFile {
    fn place(&self) -> String {
        format!("the key file {}", self.0.display())
    }

    fn load_hex(&self, id: &str) -> Result<Option<Zeroizing<String>>, String> {
        let text = match std::fs::read_to_string(&self.0) {
            Ok(t) => Zeroizing::new(t),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(e.to_string()),
        };
        match text.split_once(' ') {
            Some((name, hex)) if name == id => Ok(Some(Zeroizing::new(hex.trim().to_string()))),
            _ => Ok(None),
        }
    }

    fn keep_hex(&self, id: &str, hex: &str) -> Result<(), String> {
        let line = Zeroizing::new(format!("{id} {hex}\n"));
        write_private(&self.0, line.as_bytes())
    }

    fn destroy(&self, id: &str) -> Result<(), String> {
        if self.load_hex(id)?.is_none() {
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
pub fn write_private(path: &std::path::Path, bytes: &[u8]) -> Result<(), String> {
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

impl Keyring for MemoryKeyring {
    fn place(&self) -> String {
        "memory".into()
    }

    fn load_hex(&self, id: &str) -> Result<Option<Zeroizing<String>>, String> {
        self.check()?;
        let keys = self.keys.lock().unwrap_or_else(|e| e.into_inner());
        Ok(keys.get(id).map(|hex| Zeroizing::new(hex.clone())))
    }

    fn keep_hex(&self, id: &str, hex: &str) -> Result<(), String> {
        self.check()?;
        self.keys
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(id.to_string(), hex.to_string());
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

fn configured(var: &str, system: SystemKeychain) -> std::sync::Arc<dyn Keyring> {
    match std::env::var_os(var).filter(|v| !v.is_empty()) {
        Some(path) => std::sync::Arc::new(KeyFile(PathBuf::from(path))),
        None => std::sync::Arc::new(system),
    }
}

/// Where this computer keeps the API keys of service brains: the system
/// keychain, always — a key to someone's paid service does not belong in a
/// file beside the library.
pub fn configured_brains() -> std::sync::Arc<dyn Keyring> {
    std::sync::Arc::new(SystemKeychain::brains())
}

/// Where this computer keeps face keys: the key file the owner named
/// (`TESSERA_FACE_KEY_FILE`), else the system keychain.
pub fn configured_faces() -> std::sync::Arc<dyn Keyring> {
    configured("TESSERA_FACE_KEY_FILE", SystemKeychain::faces())
}

/// Where this computer keeps library keys: the key file the owner named
/// (`TESSERA_LIBRARY_KEY_FILE`), else the system keychain.
pub fn configured_library() -> std::sync::Arc<dyn Keyring> {
    configured("TESSERA_LIBRARY_KEY_FILE", SystemKeychain::library())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_file_keeps_one_key_privately_and_destroys_it() {
        let dir = tempfile::tempdir().unwrap();
        let file = KeyFile(dir.path().join("face.key"));
        let file: &dyn Keyring = &file;
        assert!(file.load_face_key("a").unwrap().is_none());
        let key = FaceKey::generate().unwrap();
        file.keep_face_key("a", &key).unwrap();
        let path = dir.path().join("face.key");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600);
        }
        assert_eq!(
            file.load_face_key("a").unwrap().unwrap().to_hex().as_str(),
            key.to_hex().as_str()
        );
        assert!(
            file.load_face_key("b").unwrap().is_none(),
            "another library's name"
        );
        file.destroy("a").unwrap();
        assert!(!path.exists());
        file.destroy("a").unwrap();
    }
}
