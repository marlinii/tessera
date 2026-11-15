//! Exports and receipts (spec §13.2, §14.1), over HTTP — the owner's.
//!
//! An export is written beside the library and nowhere else: this daemon
//! never sends one anywhere, and takes no destination to write to. The
//! owner moves the folder if they want it moved. What may go into one is
//! decided in `tessera-export`, not here.

use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::{json, Value};
use tessera_core::{PhotoId, ReceiptStore, Timestamp, VaultStore};
use tessera_export::{Kind, Options, Usage};

use crate::share_api::{blocking, ApiResult, ShareApiError};
use crate::state::AppState;

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/exports", get(list).post(make))
        .route("/api/exports/:name", get(check).delete(remove))
        .route("/api/receipts", get(receipts))
        .route("/api/photos/:id/receipt", get(receipt))
}

fn signer(st: &AppState) -> ApiResult<tessera_export::Signer> {
    st.signer().ok_or_else(|| {
        ShareApiError::Bad(
            "This library has no key of its own yet; it is made when sharing first starts.".into(),
        )
    })
}

/// An export's folder name is a time and nothing else — so a name from a
/// request can only ever be a folder directly inside the exports folder.
fn named(st: &AppState, name: &str) -> ApiResult<std::path::PathBuf> {
    let plain = !name.is_empty()
        && name.len() <= 40
        && name.bytes().all(|b| b.is_ascii_digit() || b == b'-');
    let dir = st.exports_dir.join(name);
    if !plain || !dir.is_dir() {
        return Err(ShareApiError::NotFound("no such export".into()));
    }
    Ok(dir)
}

/// `2025-03-22-140509`, from the clock.
fn name_now() -> String {
    let now = Timestamp::now();
    let (y, m, d) = now.civil();
    let s = now.0.rem_euclid(86_400_000) / 1000;
    format!(
        "{y:04}-{m:02}-{d:02}-{:02}{:02}{:02}",
        s / 3600,
        s / 60 % 60,
        s % 60
    )
}

async fn list(State(st): State<AppState>) -> ApiResult<Json<Value>> {
    let root = st.exports_dir.clone();
    let hub = st.signer().map(|s| s.public_hex());
    blocking(move || {
        let exports: Vec<Value> = tessera_export::list(&root)
            .into_iter()
            .map(|(name, manifest)| match manifest {
                Ok(m) => json!({
                    "name": name,
                    "path": root.join(&name),
                    "by_this_hub": hub.as_deref() == Some(m.hub.as_str()),
                    "manifest": m,
                }),
                Err(problem) => {
                    json!({ "name": name, "path": root.join(&name), "problem": problem })
                }
            })
            .collect();
        Ok(Json(json!({ "root": root, "exports": exports })))
    })
    .await
}

#[derive(Deserialize, Default)]
#[serde(default)]
struct Make {
    kinds: Vec<Kind>,
    include_sensitive: bool,
    pictures: bool,
    usage: Usage,
}

async fn make(State(st): State<AppState>, Json(req): Json<Make>) -> ApiResult<Json<Value>> {
    let signer = signer(&st)?;
    let (store, root) = (st.store.clone(), st.exports_dir.clone());
    blocking(move || {
        // Every photo taken in so far gets its receipt before any is
        // written out, so an export made right after an import is whole.
        for owed in store.photos_needing_receipt(usize::MAX >> 1)? {
            store.put_receipt(
                owed.photo,
                &signer.receipt(&owed.content_hash, owed.imported_at),
            )?;
        }
        let mut name = name_now();
        let mut n = 1;
        while root.join(&name).exists() {
            n += 1;
            name = format!("{}-{n}", name_now());
        }
        let dir = root.join(&name);
        let options = Options {
            kinds: req.kinds,
            include_sensitive: req.include_sensitive,
            pictures: req.pictures,
            usage: req.usage,
        };
        match tessera_export::export(store.as_ref(), &signer, &dir, &options) {
            Ok(report) => Ok(Json(json!({
                "name": name,
                "path": dir,
                "report": report,
            }))),
            Err(e) => {
                // Half an export is not one: nothing is left behind.
                let _ = std::fs::remove_dir_all(&dir);
                Err(e)
            }
        }
    })
    .await
}

async fn check(State(st): State<AppState>, Path(name): Path<String>) -> ApiResult<Json<Value>> {
    let dir = named(&st, &name)?;
    let hub = st.signer().map(|s| s.public_hex());
    blocking(move || {
        let checked = tessera_export::verify(&dir)?;
        Ok(Json(json!({
            "name": name,
            "path": dir,
            "ok": checked.ok(),
            "by_this_hub": hub.as_deref() == Some(checked.manifest.hub.as_str()),
            "problems": checked.problems,
            "manifest": checked.manifest,
        })))
    })
    .await
}

async fn remove(State(st): State<AppState>, Path(name): Path<String>) -> ApiResult<Json<Value>> {
    let dir = named(&st, &name)?;
    blocking(move || {
        std::fs::remove_dir_all(&dir)
            .map_err(|e| tessera_core::Error::InvalidData(format!("could not be deleted: {e}")))?;
        Ok(Json(json!({ "deleted": name })))
    })
    .await
}

/// How many photos have a receipt, and the one hash that stands for all
/// of them.
async fn receipts(State(st): State<AppState>) -> ApiResult<Json<Value>> {
    let store = st.store.clone();
    let hub = st.signer().map(|s| s.public_hex());
    blocking(move || {
        let all = store.all_receipts()?;
        Ok(Json(json!({
            "receipts": all.len(),
            "owed": store.count_needing_receipt()?,
            "root": tessera_export::merkle_root(&all),
            "hub": hub,
        })))
    })
    .await
}

/// One photo's receipt, checked: is the signature its hub's, is that hub
/// this one, and is the file still the file that was taken in.
async fn receipt(State(st): State<AppState>, Path(id): Path<i64>) -> ApiResult<Json<Value>> {
    let store = st.store.clone();
    let hub = st.signer().map(|s| s.public_hex());
    blocking(move || {
        let photo = store
            .get_visible_photo(PhotoId(id))?
            .ok_or_else(|| tessera_core::Error::not_found("photo", id))?;
        let Some(receipt) = store.get_receipt(photo.id)? else {
            return Ok(Json(json!({ "receipt": null })));
        };
        let file = match std::fs::File::open(&photo.file_path) {
            Err(_) => "missing",
            Ok(mut f) => {
                let mut hasher = blake3::Hasher::new();
                match std::io::copy(&mut f, &mut hasher) {
                    Ok(_) if hasher.finalize().to_hex().as_str() == receipt.content_hash => "same",
                    Ok(_) => "changed",
                    Err(_) => "missing",
                }
            }
        };
        Ok(Json(json!({
            "signed": tessera_export::verify_receipt(&receipt),
            "by_this_hub": hub.as_deref() == Some(receipt.hub.as_str()),
            "file": file,
            "receipt": receipt,
        })))
    })
    .await
}
