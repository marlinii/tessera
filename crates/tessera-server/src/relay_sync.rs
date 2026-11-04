//! Keeping the relay current, in the background (spec §9.3).
//!
//! One loop per daemon. On each turn it leaves what this library shares on
//! its relay (and imports what contributors left there), then collects what
//! each peer left for it on theirs. It turns on a timer, and early whenever
//! something changes what is shared — so a revocation reaches the relay in
//! seconds, not at the next tick.
//!
//! Nothing here decides anything. What goes up is what `tessera-share`'s
//! policy would answer a live request with; this module only says when.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{json, Value};
use tessera_core::{ShareStore, Timestamp};
use tokio::sync::Notify;

use crate::state::AppState;

/// How often the loop turns when nothing nudges it.
pub(crate) fn interval() -> Duration {
    let secs = std::env::var("TESSERA_RELAY_INTERVAL")
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(300);
    Duration::from_secs(secs.max(5))
}

/// The loop's handle: a way to nudge it, and what it last did.
#[derive(Debug, Default)]
pub struct RelaySync {
    nudge: Notify,
    status: Mutex<Value>,
}

impl RelaySync {
    /// Ask for a turn as soon as possible.
    pub fn nudge(&self) {
        self.nudge.notify_one();
    }

    /// What the last turn did, for the Sharing screen.
    pub fn status(&self) -> Value {
        self.status
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    fn set_status(&self, status: Value) {
        *self.status.lock().unwrap_or_else(|e| e.into_inner()) = status;
    }
}

/// One turn: publish, then collect from every peer that has a relay.
/// Returns what happened; failures are reported, not raised — one peer's
/// relay being down does not stop the others.
pub(crate) async fn turn(state: &AppState) -> Value {
    let Some(hub) = state.hub.get().cloned() else {
        return json!({ "at": Timestamp::now().0, "error": "sharing is not running" });
    };
    // Say a turn is under way, keeping what the last one did: importing a
    // contribution or sending an album's originals can take a while.
    let mut running = state.relay.status();
    if running.is_null() {
        running = json!({});
    }
    running["running"] = json!(true);
    state.relay.set_status(running);
    let publish = match hub.publish().await {
        Ok(Some(report)) => json!({ "ok": true, "report": report }),
        Ok(None) => json!(null),
        Err(e) => json!({ "ok": false, "error": e.to_string() }),
    };
    // Live connections through the same relay, when it carries them: this
    // hub is then reachable through it by peers whose routers, or its own,
    // block a direct path. Asked every turn, so a relay that starts
    // carrying them — or moves — is followed with no setting.
    let live = match hub.carry_through_relay().await {
        Ok(Some(url)) => {
            json!({ "ok": true, "url": url.to_string(), "home": hub.home_relay().map(|u| u.to_string()) })
        }
        Ok(None) => json!(null),
        Err(e) => json!({ "ok": false, "error": e.to_string() }),
    };
    let store = state.store.clone();
    let peers = tokio::task::spawn_blocking(move || store.list_peers())
        .await
        .ok()
        .and_then(Result::ok)
        .unwrap_or_default();
    let mut collected = Vec::new();
    for peer in peers
        .iter()
        .filter(|p| !p.endpoint.starts_with("unpaired:") && p.relay_hint.is_some())
    {
        let outcome = match hub.sync(peer).await {
            Ok(Some(report)) => json!({ "peer": peer.id.0, "ok": true, "report": report }),
            Ok(None) => continue,
            Err(e) => json!({ "peer": peer.id.0, "ok": false, "error": e.to_string() }),
        };
        collected.push(outcome);
    }
    let status = json!({
        "at": Timestamp::now().0,
        "publish": publish,
        "live": live,
        "collected": collected,
    });
    state.relay.set_status(status.clone());
    status
}

/// Run the loop for the life of the daemon.
pub(crate) fn start(state: AppState) {
    tokio::spawn(async move {
        let every = interval();
        loop {
            turn(&state).await;
            tokio::select! {
                _ = tokio::time::sleep(every) => {}
                _ = state.relay.nudge.notified() => {
                    // A burst of changes — several revocations in a row —
                    // is one turn, not several.
                    tokio::time::sleep(Duration::from_millis(500)).await;
                }
            }
        }
    });
}

/// Shared handle type kept in [`AppState`].
pub type RelayHandle = Arc<RelaySync>;
