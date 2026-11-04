//! The login (see `tessera_server::login`): nothing of the library to a
//! request that is not signed in; a one-time code, spent once, for a
//! cookie no script and no other site gets; the token for agents; and,
//! where the computer can say, no other account's connection at all.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{header, Request, StatusCode};
use tower::ServiceExt;

use tessera_server::login::{Login, Peer};
use tessera_server::{
    app, AppState, MockCaptioner, MockEmbedder, MockObjectDetector, MockOcrReader, ThumbnailCache,
};
use tessera_store::SqliteStore;

const TOKEN: &str = "5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a5a";

fn state(login: Login) -> AppState {
    let dir = std::env::temp_dir().join("tessera-login-tests");
    AppState::new(
        Arc::new(SqliteStore::open_in_memory().unwrap()),
        ThumbnailCache::new(dir, 64),
        Arc::new(MockEmbedder::new()),
        Arc::new(MockCaptioner::new()),
        Arc::new(MockOcrReader::new()),
        Arc::new(MockObjectDetector::new()),
    )
    .with_login(login)
}

fn get(uri: &str) -> axum::http::request::Builder {
    Request::get(uri)
}

#[tokio::test]
async fn nothing_of_the_library_without_signing_in() {
    let login = Login::with_token(TOKEN);
    let router = app(state(login.clone()));
    let status = |req: Request<Body>| {
        let router = router.clone();
        async move { router.oneshot(req).await.unwrap() }
    };

    for uri in [
        "/api/people",
        "/api/overview",
        "/api/faces",
        "/api/photos/1/thumb",
        "/mcp",
    ] {
        let resp = status(get(uri).body(Body::empty()).unwrap()).await;
        assert_eq!(resp.status(), StatusCode::UNAUTHORIZED, "{uri}");
    }
    // That the daemon is up is all anyone is told.
    assert_eq!(
        status(get("/api/health").body(Body::empty()).unwrap())
            .await
            .status(),
        StatusCode::OK
    );
    // An agent signs in with the token.
    let resp = status(
        get("/api/people")
            .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::OK);
    let wrong = status(
        get("/api/people")
            .header(header::AUTHORIZATION, format!("Bearer {}", &TOKEN[1..]))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(wrong.status(), StatusCode::UNAUTHORIZED);

    // The browser signs in with the one-time code the launcher opened.
    let sign_in = |body: serde_json::Value| {
        Request::post("/api/login")
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body.to_string()))
            .unwrap()
    };
    let bad = status(sign_in(serde_json::json!({ "code": "0123" }))).await;
    assert_eq!(bad.status(), StatusCode::UNAUTHORIZED);
    let code = login.code();
    let resp = status(sign_in(serde_json::json!({ "code": code }))).await;
    assert_eq!(resp.status(), StatusCode::OK);
    let cookie = resp.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .to_string();
    assert!(cookie.contains("HttpOnly"), "{cookie}");
    assert!(cookie.contains("SameSite=Strict"), "{cookie}");
    let pair = cookie.split(';').next().unwrap().to_string();
    let resp = status(
        get("/api/people")
            .header(header::COOKIE, &pair)
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(resp.status(), StatusCode::OK);
    // Spent: the same link a second time signs nobody in.
    let again = status(sign_in(serde_json::json!({ "code": code }))).await;
    assert_eq!(again.status(), StatusCode::UNAUTHORIZED);
    assert_ne!(login.code(), code, "a fresh code for the next sign-in");
    // The owner may paste the token instead.
    let pasted = status(sign_in(serde_json::json!({ "token": TOKEN }))).await;
    assert_eq!(pasted.status(), StatusCode::OK);
    // Signing out clears the cookie.
    let out = status(Request::post("/api/logout").body(Body::empty()).unwrap()).await;
    assert!(out.headers()[header::SET_COOKIE]
        .to_str()
        .unwrap()
        .contains("Max-Age=0"));
}

#[cfg(target_os = "linux")]
#[tokio::test]
async fn a_connection_from_this_account_is_let_in_and_an_untraced_one_is_not() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let login = Login::with_token(TOKEN).tracing_accounts();
    assert!(login.same_user(), "this computer can trace connections");
    let router = app(state(login));

    // With no trace of who connected, refused — even signed in.
    let resp = router
        .clone()
        .oneshot(
            get("/api/people")
                .header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(resp.status(), StatusCode::FORBIDDEN);

    // Served for real: this test's own connection is this account's.
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move {
        axum::serve(
            listener,
            router.into_make_service_with_connect_info::<Peer>(),
        )
        .await
        .unwrap();
    });
    let mut stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let request = format!(
        "GET /api/people HTTP/1.1\r\nHost: {addr}\r\nAuthorization: Bearer {TOKEN}\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut reply = String::new();
    stream.read_to_string(&mut reply).await.unwrap();
    assert!(reply.starts_with("HTTP/1.1 200"), "{reply}");
}

/// Each agent's own sign-in: it is that agent, whatever it calls itself; it
/// reaches MCP and nothing else; another agent's session is not its to use;
/// the library keeps only a hash; and revoking it locks it out at once.
#[tokio::test]
async fn an_agent_signed_in_as_itself_cannot_borrow_another_agents_grants() {
    use tessera_core::PolicyStore;

    let login = Login::with_token(TOKEN);
    let st = state(login);
    let store = st.store.clone();
    // The owner let `trusted` see people; `reader`, nothing of the sort.
    store
        .set_grant("trusted", "get_person_clusters", true)
        .unwrap();
    let router = app(st);
    let send = |req: Request<Body>| {
        let router = router.clone();
        async move {
            let resp = router.oneshot(req).await.unwrap();
            let status = resp.status();
            let headers = resp.headers().clone();
            let bytes = axum::body::to_bytes(resp.into_body(), usize::MAX)
                .await
                .unwrap();
            (
                status,
                headers,
                serde_json::from_slice::<serde_json::Value>(&bytes).unwrap_or_default(),
            )
        }
    };
    let owner = |req: axum::http::request::Builder| {
        req.header(header::AUTHORIZATION, format!("Bearer {TOKEN}"))
            .header(header::CONTENT_TYPE, "application/json")
    };
    let issue = |agent: &str| {
        owner(Request::post("/api/mcp/tokens"))
            .body(Body::from(
                serde_json::json!({ "agent": agent }).to_string(),
            ))
            .unwrap()
    };
    let (_, _, reader) = send(issue("reader")).await;
    let reader = reader["token"].as_str().unwrap().to_string();
    let (_, _, trusted) = send(issue("trusted")).await;
    let trusted = trusted["token"].as_str().unwrap().to_string();
    // Kept as a hash: the list names agents, never tokens; the store holds
    // no token.
    let (_, _, listed) = send(owner(get("/api/mcp/tokens")).body(Body::empty()).unwrap()).await;
    assert!(!listed.to_string().contains(&reader));
    assert!(store
        .agent_tokens()
        .unwrap()
        .iter()
        .all(|(_, hash, _)| hash != &reader && hash != &trusted));

    let mcp = |token: &str, agent: Option<&str>, session: Option<&str>, body: serde_json::Value| {
        let mut req = Request::post("/mcp")
            .header(header::AUTHORIZATION, format!("Bearer {token}"))
            .header(header::CONTENT_TYPE, "application/json");
        if let Some(a) = agent {
            req = req.header("x-tessera-agent", a);
        }
        if let Some(s) = session {
            req = req.header("mcp-session-id", s);
        }
        req.body(Body::from(body.to_string())).unwrap()
    };
    let init = serde_json::json!({
        "jsonrpc": "2.0", "id": 1, "method": "initialize",
        "params": { "protocolVersion": "2025-03-26", "capabilities": {}, "clientInfo": { "name": "t", "version": "1" } },
    });
    let people = serde_json::json!({
        "jsonrpc": "2.0", "id": 2, "method": "tools/call",
        "params": { "name": "get_person_clusters", "arguments": {} },
    });

    // The owner's screen is not an agent's way in.
    let (status, _, _) = send(
        get("/api/people")
            .header(header::AUTHORIZATION, format!("Bearer {reader}"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // Calling itself `trusted` gets `reader` nothing but a refusal.
    let (status, _, _) = send(mcp(&reader, Some("trusted"), None, init.clone())).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    // As itself, it is `reader` — and `reader` was not let see people.
    let (status, headers, _) = send(mcp(&reader, None, None, init.clone())).await;
    assert_eq!(status, StatusCode::OK);
    let reader_session = headers["mcp-session-id"].to_str().unwrap().to_string();
    let (_, _, answer) = send(mcp(&reader, None, Some(&reader_session), people.clone())).await;
    assert!(answer.to_string().contains("permission denied"), "{answer}");
    // `trusted`'s session is `trusted`'s alone.
    let (_, headers, _) = send(mcp(&trusted, Some("trusted"), None, init.clone())).await;
    let trusted_session = headers["mcp-session-id"].to_str().unwrap().to_string();
    let (status, _, _) = send(mcp(&reader, None, Some(&trusted_session), people.clone())).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _, answer) = send(mcp(&trusted, None, Some(&trusted_session), people)).await;
    assert_eq!(status, StatusCode::OK);
    assert!(
        !answer.to_string().contains("permission denied"),
        "{answer}"
    );

    // Revoked: refused from the next request on.
    let (status, _, _) = send(
        owner(Request::delete("/api/mcp/tokens/reader"))
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _, _) = send(mcp(&reader, None, Some(&reader_session), init)).await;
    assert_eq!(status, StatusCode::UNAUTHORIZED);
}
