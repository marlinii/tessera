//! A library whose key is not here — restored from a backup, moved from
//! another computer, or one whose keychain lost it — waits, locked, for
//! its recovery words (see `tessera_store::library`).
//!
//! Until then the daemon serves only the app, the owner's sign-in, and the
//! one question: what are the words? Nothing of the library is read, since
//! nothing of it can be. Once the words open it, the keychain keeps its key
//! and the daemon starts in full on the same address, the owner still
//! signed in.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use axum::extract::{Request, State};
use axum::http::StatusCode;
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use serde::Deserialize;
use serde_json::json;
use tokio::sync::Notify;

use tessera_store::keychain::Keyring;
use tessera_store::SqliteStore;

use crate::login::{Login, Peer, SignIn};

/// The library, opened with its words.
pub struct Unlocked {
    pub store: SqliteStore,
    /// Why the keychain could not keep its key, when it could not.
    pub note: Option<String>,
}

#[derive(Clone)]
struct Locked {
    db: PathBuf,
    keys: Arc<dyn Keyring>,
    login: Login,
    why: Arc<String>,
    opened: Arc<Mutex<Option<Unlocked>>>,
    done: Arc<Notify>,
}

/// Serve the locked library on `addr` until its recovery words open it.
pub async fn wait_for_words(
    addr: &str,
    db: PathBuf,
    keys: Arc<dyn Keyring>,
    login: Login,
    ui: Option<PathBuf>,
    why: String,
) -> std::io::Result<Unlocked> {
    let state = Locked {
        db,
        keys,
        login,
        why: Arc::new(why),
        opened: Arc::default(),
        done: Arc::new(Notify::new()),
    };
    let router = Router::new()
        .route("/api/health", get(health))
        .route("/api/login", post(sign_in))
        .route("/api/session", get(session))
        .route("/api/unlock", post(unlock))
        .route("/api/*rest", axum::routing::any(still_locked))
        .layer(axum::middleware::from_fn_with_state(state.clone(), guard))
        .with_state(state.clone());
    let router = match ui {
        Some(dir) => {
            let index = dir.join("index.html");
            router.fallback_service(
                tower_http::services::ServeDir::new(dir)
                    .fallback(tower_http::services::ServeFile::new(index)),
            )
        }
        None => router,
    };
    let listener = tokio::net::TcpListener::bind(addr).await?;
    let done = state.done.clone();
    axum::serve(
        listener,
        router.into_make_service_with_connect_info::<Peer>(),
    )
    .with_graceful_shutdown(async move { done.notified().await })
    .await?;
    let opened = state
        .opened
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .take();
    opened.ok_or_else(|| std::io::Error::other("stopped before the library was unlocked"))
}

async fn guard(State(st): State<Locked>, mut req: Request, next: Next) -> Response {
    if let Some(refused) = crate::login::admit(&st.login, &mut req) {
        return refused;
    }
    next.run(req).await
}

async fn health() -> Json<serde_json::Value> {
    Json(json!({ "status": "locked", "service": "tessera-server" }))
}

async fn sign_in(State(st): State<Locked>, Json(req): Json<SignIn>) -> Response {
    crate::login::sign_in_with(&st.login, req)
}

async fn session(State(st): State<Locked>) -> Json<serde_json::Value> {
    Json(json!({ "signed_in": true, "locked": true, "why": st.why.as_str() }))
}

async fn still_locked() -> Response {
    (
        StatusCode::LOCKED,
        Json(json!({ "error": "the library is locked: type its recovery words", "locked": true })),
    )
        .into_response()
}

#[derive(Deserialize)]
struct Words {
    words: String,
}

async fn unlock(State(st): State<Locked>, Json(req): Json<Words>) -> Response {
    let (db, keys) = (st.db.clone(), st.keys.clone());
    let words = zeroize::Zeroizing::new(req.words);
    let opened = tokio::task::spawn_blocking(move || {
        tessera_store::unlock_library(&db, &words, keys.as_ref())
    })
    .await;
    match opened {
        Ok(Ok((store, note))) => {
            let body = json!({ "unlocked": true, "note": note });
            *st.opened.lock().unwrap_or_else(|e| e.into_inner()) = Some(Unlocked { store, note });
            // Served out before the daemon starts in full.
            st.done.notify_one();
            Json(body).into_response()
        }
        Ok(Err(e)) => (
            StatusCode::BAD_REQUEST,
            Json(json!({ "error": e.to_string().trim_start_matches("invalid data: ") })),
        )
            .into_response(),
        Err(e) => (
            StatusCode::INTERNAL_SERVER_ERROR,
            Json(json!({ "error": e.to_string() })),
        )
            .into_response(),
    }
}
