//! The owner's phones (spec §5.3, `tessera-sync`): the Phones screen's API,
//! and how what they send is taken in.
//!
//! A phone pairs by scanning the QR code this screen shows — a one-time
//! invite, good for ten minutes — and sends its new photos to the library
//! from then on, over the hub's own endpoint. What it sends is kept under
//! the library's `phones/` (sealed, in an encrypted library) and taken in
//! like a photo from a watched folder: hashed, filed, thumbnailed, looked
//! at by whatever brains the owner added.
//!
//! - `GET /api/phones` — the paired phones, whether the library can be
//!   reached by them at all (sharing running), the UDP port they reach it
//!   on, and the firewall known to be on here, if any — one that drops
//!   what it was not asked for keeps phones on the local network out
//!   until that port is let in.
//! - `POST /api/phones/invite` — a one-time invite, and its QR code.
//! - `DELETE /api/phones/:id` — unpair: it sends no more; what it sent stays.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use axum::extract::{Path as UrlPath, State};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde_json::{json, Value};
use tessera_core::{Phone, PhoneId, PhoneStore};
use tessera_index::{Indexer, Outcome};
use tessera_store::SqliteStore;
use tessera_sync::{Intake, Taken};

use crate::events::ServerEvent;
use crate::share_api::{blocking, hub, ApiResult, ShareApiError};
use crate::state::AppState;

/// The library's desk for its phones.
pub type PhoneDesk = tessera_sync::Desk<SqliteStore, PhoneIntake>;

/// How long a phone invite stays good.
pub const INVITE_TTL: Duration = Duration::from_secs(10 * 60);

/// How long a photo begun and not finished waits for its phone.
pub const UNFINISHED_KEPT: Duration = Duration::from_secs(14 * 24 * 60 * 60);

/// Takes in what a phone sends, as a watched folder's new file is.
pub struct PhoneIntake(pub AppState);

impl std::fmt::Debug for PhoneIntake {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("PhoneIntake")
    }
}

impl Intake for PhoneIntake {
    fn take_in(&self, _phone: &Phone, path: &Path) -> Result<Taken, String> {
        let st = &self.0;
        let indexer = Indexer::new(st.store.as_ref()).with_thumbnails(st.thumbs.clone());
        let taken = match indexer.ingest_file(path).map_err(|e| e.to_string())? {
            Outcome::Imported(id) => {
                let _ = st.events.send(ServerEvent::PhotoImported {
                    id: id.0,
                    path: path.to_string_lossy().to_string(),
                });
                Taken::Photo(id.0)
            }
            Outcome::Unreadable(id) => {
                let _ = st.events.send(ServerEvent::PhotoUnreadable {
                    id: id.0,
                    path: path.to_string_lossy().to_string(),
                });
                Taken::Photo(id.0)
            }
            Outcome::Moved(id) => Taken::Photo(id.0),
            Outcome::SkippedDuplicate => Taken::Had,
        };
        st.nudge_enrichment();
        Ok(taken)
    }
}

/// The desk for `st`'s phones, its folder sealed when the library is.
pub fn desk(st: &AppState, library_root: &Path, hub_name: &str) -> Arc<PhoneDesk> {
    let root = library_root.join("phones");
    if let Some(key) = st.store.file_key() {
        tessera_core::sealed::seal_folder(&root, Arc::new(key));
    }
    tessera_sync::Desk::new(st.store.clone(), PhoneIntake(st.clone()), root, hub_name)
}

pub(crate) fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/phones", get(list))
        .route("/api/phones/invite", post(invite))
        .route("/api/phones/:id", delete(unpair))
}

/// The firewall on this computer known to drop what it did not ask for,
/// if one is on: a phone on the local network reaches the library only once
/// the hub's port is let in. Only ufw is told apart, by its setting, which
/// anyone can read; macOS and Windows ask the owner themselves the first
/// time the library listens.
pub fn firewall() -> Option<&'static str> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    let conf = std::fs::read_to_string("/etc/ufw/ufw.conf").ok()?;
    // Its policy for what comes in: drop, unless set to accept.
    let policy = std::fs::read_to_string("/etc/default/ufw").unwrap_or_default();
    let accepts = setting(&policy, "DEFAULT_INPUT_POLICY").is_some_and(|v| v == "ACCEPT");
    (setting(&conf, "ENABLED") == Some("yes") && !accepts).then_some("ufw")
}

/// `name`'s value in a shell-style settings file, unquoted.
fn setting<'a>(text: &'a str, name: &str) -> Option<&'a str> {
    // The last one counts, as in the shell.
    text.lines()
        .rev()
        .map(str::trim)
        .filter(|l| !l.starts_with('#'))
        .find_map(|l| l.strip_prefix(name)?.strip_prefix('='))
        .map(|v| v.trim().trim_matches(|c| c == '"' || c == '\''))
}

/// What to run to let phones in through `firewall` on `port`.
pub fn let_in(firewall: &str, port: u16) -> Option<String> {
    (firewall == "ufw").then(|| format!("sudo ufw allow {port}/udp comment Tessera"))
}

fn phone_json(p: &Phone) -> Value {
    json!({
        "id": p.id.0,
        "name": p.name,
        "model": p.model,
        "paired_at": p.paired_at.0,
        "last_seen": p.last_seen.map(|t| t.0),
        "photos": p.photos,
        "bytes": p.bytes,
    })
}

async fn list(State(st): State<AppState>) -> ApiResult<Json<Value>> {
    let store = st.store.clone();
    let phones = blocking(move || store.phones()).await?;
    let reachable = st.phones.get().is_some() && st.hub.get().is_some();
    let port = st.hub.get().and_then(|h| h.port());
    let firewall = firewall();
    let let_in = firewall.zip(port).and_then(|(f, p)| let_in(f, p));
    Ok(Json(json!({
        "phones": phones.iter().map(phone_json).collect::<Vec<_>>(),
        "reachable": reachable,
        "port": port,
        "firewall": firewall,
        "let_in": let_in,
    })))
}

/// A one-time invite for a phone, and its QR code to scan.
async fn invite(State(st): State<AppState>) -> ApiResult<Json<Value>> {
    let hub = hub(&st)?;
    let desk = st.phones.get().cloned().ok_or(ShareApiError::Offline)?;
    // A relay kept for named owners is told a newcomer is coming, and the
    // invite says which relay this hub is reachable through, if any.
    hub.open_for(INVITE_TTL).await;
    let (addr, relay_tls) = hub.reach();
    let text = desk
        .invite(addr, relay_tls, INVITE_TTL)
        .map_err(|e| ShareApiError::Internal(e.to_string()))?;
    let svg = qrcode::QrCode::with_error_correction_level(text.as_bytes(), qrcode::EcLevel::M)
        .map_err(|e| ShareApiError::Internal(e.to_string()))?
        .render::<qrcode::render::svg::Color<'_>>()
        .min_dimensions(240, 240)
        .quiet_zone(true)
        .build();
    Ok(Json(json!({
        "invite": text,
        "qr_svg": svg,
        "minutes": INVITE_TTL.as_secs() / 60,
    })))
}

async fn unpair(State(st): State<AppState>, UrlPath(id): UrlPath<i64>) -> ApiResult<Json<Value>> {
    let store = st.store.clone();
    let gone = blocking(move || store.unpair_phone(PhoneId(id))).await?;
    if !gone {
        return Err(ShareApiError::NotFound("no such phone".into()));
    }
    Ok(Json(json!({ "unpaired": id })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ufw_settings_are_read() {
        let on = |t| setting(t, "ENABLED") == Some("yes");
        assert!(on("# ufw.conf\nENABLED=yes\nLOGLEVEL=low\n"));
        assert!(on("ENABLED=\"yes\"\n"));
        assert!(!on("ENABLED=no\n"));
        assert!(!on("#ENABLED=yes\n"));
        assert!(!on(""));
        assert!(!on("ENABLED_FOR=yes\n"));
        assert!(on("ENABLED=no\nENABLED=yes\n"));
        assert_eq!(
            setting("DEFAULT_INPUT_POLICY=\"DROP\"\n", "DEFAULT_INPUT_POLICY"),
            Some("DROP")
        );
        assert_eq!(
            let_in("ufw", 57229).as_deref(),
            Some("sudo ufw allow 57229/udp comment Tessera")
        );
        assert_eq!(let_in("other", 57229), None);
    }
}
