//! Every model file is checked against a fixed fingerprint before it is
//! used — the same care the face models always had, for every model.
//!
//! A model is code in all but name: it decides what the library says about
//! a photo. A file swapped on the server it came from, or on this disk, is
//! refused rather than run. Downloads are pinned to an exact revision, so a
//! publisher changing a model upstream cannot change what runs here either.

use std::io::Read;
use std::path::Path;

use sha2::{Digest, Sha256};
use tessera_core::{Error, Result};

/// The SHA-256 of `path`'s bytes, as hex.
pub fn sha256_file(path: &Path) -> Result<String> {
    let mut file = std::fs::File::open(path)?;
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = file.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// Refuse `path` unless its bytes are the ones pinned.
pub fn check(path: &Path, sha256: &str) -> Result<()> {
    let found = sha256_file(path)?;
    if found == sha256 {
        Ok(())
    } else {
        Err(Error::InvalidData(format!(
            "{} is not the model file Tessera pins (SHA-256 {found}, expected {sha256}); \
             refusing it — delete it to fetch it again",
            path.display()
        )))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_that_is_not_the_pinned_one_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("model.bin");
        std::fs::write(&path, b"abc").unwrap();
        let abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert!(check(&path, abc).is_ok());
        std::fs::write(&path, b"abd").unwrap();
        assert!(check(&path, abc).is_err());
    }
}
