//! Photos Tessera keeps itself, sealed like the rest of the library.
//!
//! The owner's own photos stay where they are, as they are: Tessera reads
//! them and never rewrites them. But some photos have no other home than
//! the library's folder — sent by peers (`received/`), kept from their
//! shares for looking at offline (`mirror/`), cut from screenshots
//! (`rescued/`), drafted or committed in the workshop (`tessera-edits/`),
//! and sent by the owner's phones (`phones/`). In an encrypted library each of those folders is
//! sealed (`tessera_core::sealed`): what is written there is encrypted
//! under the library key, named so the name says nothing, and opened again
//! wherever a photo is read.
//!
//! A library encrypted before this — or files written before it — are
//! sealed at the next start, before anything else reads them: each photo
//! moved to a sealed copy under a keyed name, its record pointed there,
//! and the plain file overwritten; everything else sealed where it lies.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use tessera_core::sealed;
use tessera_core::PhotoStore;
use tessera_store::SqliteStore;

/// The folders of photos the library keeps itself, under its root.
pub fn folders(library_root: &Path) -> [PathBuf; 5] {
    ["received", "mirror", "rescued", "tessera-edits", "phones"].map(|d| library_root.join(d))
}

/// Seal the library's own folders, when the library is encrypted.
pub fn seal_folders(store: &SqliteStore, library_root: &Path) {
    if let Some(key) = store.file_key().map(Arc::new) {
        for dir in folders(library_root) {
            sealed::seal_folder(&dir, key.clone());
        }
    }
}

/// Seal what the library's own folders hold from before. Returns how many
/// files were sealed. Does nothing in a library that is not encrypted.
pub fn seal_earlier(store: &SqliteStore, library_root: &Path) -> std::io::Result<usize> {
    if store.file_key().is_none() {
        return Ok(0);
    }
    seal_folders(store, library_root);
    let mut sealed = 0;
    for dir in folders(library_root) {
        let mut files = Vec::new();
        walk(&dir, &mut files);
        for path in files {
            if seal_one(store, &path)? {
                sealed += 1;
            }
        }
    }
    Ok(sealed)
}

/// Every file under `dir`, but the markers that say nothing (when a peer
/// was last collected from; which shares are kept offline) and files half
/// written.
fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let name = entry.file_name().to_string_lossy().into_owned();
        if kind.is_dir() {
            walk(&path, out);
        } else if kind.is_file()
            && name != "synced-at"
            && !name.starts_with("offline-")
            && !name.starts_with('.')
            && !name.ends_with(".partial")
        {
            out.push(path);
        }
    }
}

fn seal_one(store: &SqliteStore, path: &Path) -> std::io::Result<bool> {
    let mut head = [0u8; 4];
    let read = {
        use std::io::Read;
        let mut file = std::fs::File::open(path)?;
        let mut n = 0;
        while n < head.len() {
            match file.read(&mut head[n..])? {
                0 => break,
                k => n += k,
            }
        }
        n
    };
    if sealed::is_sealed(&head[..read]) {
        return Ok(false);
    }
    let text = path.to_string_lossy();
    let photo = store
        .find_by_path(&text)
        .map_err(|e| std::io::Error::other(e.to_string()))?;
    let Some(photo) = photo else {
        // Not a photo of the library's: a draft, its note, a peer's share
        // and what was collected of it. Its name says nothing already.
        return sealed::seal_in_place(path);
    };
    // A photo: a sealed copy under a name that says nothing, the record
    // pointed at it, and only then the plain file overwritten.
    let dir = path.parent().unwrap_or(Path::new("."));
    let Some(name) = sealed::name_in(dir, &format!("photo {}", photo.content_hash.to_hex())) else {
        return Ok(false);
    };
    let name = match path.extension().and_then(|e| e.to_str()) {
        Some(ext) => format!("{name}.{}", ext.to_ascii_lowercase()),
        None => name,
    };
    let target = dir.join(name);
    if target == path {
        return sealed::seal_in_place(path);
    }
    let bytes = std::fs::read(path)?;
    sealed::write(&target, &bytes)?;
    store
        .set_file_path(photo.id, &target.to_string_lossy())
        .map_err(|e| std::io::Error::other(e.to_string()))?;
    sealed::shred(path)?;
    Ok(true)
}
