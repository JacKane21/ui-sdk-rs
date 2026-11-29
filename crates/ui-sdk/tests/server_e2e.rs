use std::sync::Arc;

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::header::{AUTHORIZATION, CONTENT_TYPE};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tempfile::TempDir;
use tokio::net::TcpStream;
use tokio_util::sync::CancellationToken;
use ui_sdk::{AgentBridge, AgentConnectionInfo, AgentServer, AgentServerConfig, ChangeSource, MAX_BODY_BYTES, NumberInput, OptionItem, Registry, Select, allow_all};

async fn send_http(port: u16, method: Method, path: &str, auth: Option<&str>, body: Bytes) -> (StatusCode, Bytes) {
    let stream = TcpStream::connect(("127.0.0.1", port)).await.expect("connect");
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io).await.expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });

    let mut builder = Request::builder().method(method).uri(format!("http://127.0.0.1:{port}{path}")).header(CONTENT_TYPE, "application/json");
    if let Some(auth_val) = auth {
        builder = builder.header(AUTHORIZATION, auth_val);
    }
    let req = builder.body(Full::new(body)).expect("build request");
    let res = sender.send_request(req).await.expect("send request");
    let status = res.status();
    let bytes = res.into_body().collect().await.expect("collect body").to_bytes();
    (status, bytes)
}

async fn post_json(port: u16, token: &str, method: &str, payload: &Value) -> (StatusCode, Value) {
    let auth = format!("Bearer {token}");
    let raw = serde_json::to_vec(payload).expect("serialize payload");
    let (status, body) = send_http(port, Method::POST, &format!("/{method}"), Some(&auth), Bytes::from(raw)).await;
    let parsed: Value = serde_json::from_slice(&body).expect("parse json response");
    (status, parsed)
}

#[tokio::test]
async fn server_e2e_auth_limits_wire_protocol_and_cleanup() {
    let dir = TempDir::new().expect("tempdir");
    let agent_json_path = dir.path().join("window").join("agent.json");

    // Pre-populate a stale agent.json to verify startup cleanly overwrites existing files across platforms.
    std::fs::create_dir_all(agent_json_path.parent().expect("parent")).expect("mkdir");
    std::fs::write(&agent_json_path, br#"{"port":1,"token":"stale"}"#).expect("seed stale agent.json");

    let registry = Registry::new();
    let qty = NumberInput::new("qty", "Quantity").with_min(1.0).with_max(20.0).with_value(Some(2.0));
    let _h_qty = qty.register(&registry);

    let store = Select::new("store", "Store", vec![OptionItem::new("alpha", "Alpha"), OptionItem::new("beta", "Beta")]);
    let _h_store = store.register(&registry);

    let bridge = AgentBridge::with_allow(registry, allow_all());

    let png_magic = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let png_for_handler = png_magic.clone();

    let config = AgentServerConfig::new(&agent_json_path)
        .with_call_handler(Arc::new(|name, input| {
            Box::pin(async move {
                Ok(json!({
                    "ok": true,
                    "echoName": name,
                    "echoInput": input
                }))
            })
        }))
        .with_picture_handler(Arc::new(move || {
            let bytes = png_for_handler.clone();
            Box::pin(async move { Ok(bytes) })
        }));

    let cancel = CancellationToken::new();
    let server = AgentServer::start(bridge, config, cancel).await.expect("start server");

    // 1. Verify agent.json contents replaced stale file and have Unix 0600 permissions.
    assert!(agent_json_path.exists());
    let raw_json = std::fs::read_to_string(&agent_json_path).expect("read agent.json");
    let info: AgentConnectionInfo = serde_json::from_str(&raw_json).expect("parse agent.json");
    assert_eq!(info.port, server.port());
    assert_eq!(info.token, server.token());
    assert_eq!(info.token.len(), 48);
    assert!(info.token.chars().all(|c| c.is_ascii_hexdigit()));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = std::fs::metadata(&agent_json_path).expect("metadata").permissions().mode() & 0o777;
        assert_eq!(mode, 0o600, "agent.json must be 0600");
    }

    let auth = format!("Bearer {}", info.token);

    // 2. Auth, method, and unknown route rejections return 404.
    let (status, _) = send_http(info.port, Method::POST, "/snapshot", None, Bytes::new()).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _) = send_http(info.port, Method::POST, "/snapshot", Some("Bearer wrong"), Bytes::new()).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _) = send_http(info.port, Method::GET, "/snapshot", Some(&auth), Bytes::new()).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    let (status, _) = send_http(info.port, Method::POST, "/nope", Some(&auth), Bytes::new()).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // 3. 1 MiB body limit rejection returns 500 { "error": "Too large" }.
    let huge = Bytes::from(vec![b'a'; MAX_BODY_BYTES + 16]);
    let (status, body) = send_http(info.port, Method::POST, "/query", Some(&auth), huge).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    let err_json: Value = serde_json::from_slice(&body).expect("parse error");
    assert_eq!(err_json["error"], json!("Too large"));

    // Invalid JSON returns 500 { "error": ... }.
    let (status, body) = send_http(info.port, Method::POST, "/query", Some(&auth), Bytes::from_static(b"{not-json")).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    let invalid_json: Value = serde_json::from_slice(&body).expect("parse invalid json err");
    assert!(invalid_json["error"].as_str().is_some_and(|s| !s.is_empty()));

    // 4. Exercise all 7 endpoints using exact CLI wire shapes (both empty body and `{}`).
    let (status, body) = send_http(info.port, Method::POST, "/snapshot", Some(&auth), Bytes::new()).await;
    assert_eq!(status, StatusCode::OK);
    let empty_body_snap: Value = serde_json::from_slice(&body).expect("snap json");
    assert_eq!(empty_body_snap.as_array().map(Vec::len), Some(2));

    let (status, snap) = post_json(info.port, &info.token, "snapshot", &json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(snap.as_array().map(Vec::len), Some(2));

    let (status, queried) = post_json(info.port, &info.token, "query", &json!({ "text": "Alpha" })).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(queried[0]["label"], json!("Store"));

    let (status, queried_kind) = post_json(info.port, &info.token, "query", &json!({ "kind": "select" })).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(queried_kind[0]["label"], json!("Store"));

    let (status, acted) = post_json(
        info.port,
        &info.token,
        "act",
        &json!({
            "steps": [
                { "ref": "Quantity", "action": "setValue", "args": [7] },
                { "ref": "Store", "action": "setValue", "args": ["Beta"] }
            ]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(acted["ok"], json!(true));
    assert_eq!(qty.value(), Some(7.0));
    assert_eq!(store.value().as_deref(), Some("beta"));

    // Chained step without explicit args (matches CLI `act` shorthand shape).
    let (status, acted_next) = post_json(
        info.port,
        &info.token,
        "act",
        &json!({
            "steps": [
                { "ref": "Quantity", "action": "increment" },
                { "ref": "Store", "action": "setValue", "args": ["Alpha"] }
            ]
        }),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(acted_next["ok"], json!(true));
    assert_eq!(qty.value(), Some(8.0));
    assert_eq!(store.value().as_deref(), Some("alpha"));

    // Emit one user change so /changes drains and returns it.
    qty.increment(ChangeSource::Mouse);
    let (status, changes) = post_json(info.port, &info.token, "changes", &json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(changes.as_array().map(Vec::len), Some(1));
    assert_eq!(changes[0]["value"], json!(9));
    assert_eq!(changes[0]["source"], json!("mouse"));

    let (status, changes_empty) = post_json(info.port, &info.token, "changes", &json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(changes_empty, json!([]));

    let (status, tools) = post_json(info.port, &info.token, "tools", &json!({})).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(tools.as_array().map(Vec::len), Some(3));

    // /call with object input and null input, plus missing name error.
    let (status, call_res) = post_json(info.port, &info.token, "call", &json!({ "name": "snapshot.view", "input": { "x": 1 } })).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(call_res["echoName"], json!("snapshot.view"));
    assert_eq!(call_res["echoInput"], json!({ "x": 1 }));

    let (status, call_null) = post_json(info.port, &info.token, "call", &json!({ "name": "ping", "input": null })).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(call_null["echoName"], json!("ping"));
    assert_eq!(call_null["echoInput"], Value::Null);

    let (status, call_err) = post_json(info.port, &info.token, "call", &json!({})).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert!(call_err["error"].as_str().is_some_and(|s| s.contains("name")));

    // /picture rejects relative paths and non-.png paths, and writes PNG for absolute .png path.
    let (status, _) = post_json(info.port, &info.token, "picture", &json!({ "path": "relative.png" })).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);

    let bad_ext = dir.path().join("capture.jpg");
    let (status, _) = post_json(info.port, &info.token, "picture", &json!({ "path": bad_ext })).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);

    let png_path = dir.path().join("capture.png");
    let (status, pic_res) = post_json(info.port, &info.token, "picture", &json!({ "path": png_path })).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(pic_res["path"], json!(png_path.to_string_lossy()));
    assert_eq!(std::fs::read(&png_path).expect("read png"), png_magic);

    // 5. Cooperative shutdown deletes agent.json.
    server.shutdown().await;
    assert!(!agent_json_path.exists(), "agent.json must be removed on shutdown");
}

#[tokio::test]
async fn agent_server_drop_deletes_agent_json_and_atomic_write_leaves_no_tmp() {
    let dir = TempDir::new().expect("tempdir");
    let window_dir = dir.path().join("window");
    let agent_json_path = window_dir.join("agent.json");

    let registry = Registry::new();
    let bridge = AgentBridge::new(registry);
    let config = AgentServerConfig::new(&agent_json_path);
    let cancel = CancellationToken::new();

    let server = AgentServer::start(bridge, config, cancel).await.expect("start server");
    assert!(agent_json_path.exists(), "agent.json must exist after start");

    // Verify atomic rename left no sibling `.tmp` files behind.
    let entries: Vec<String> = std::fs::read_dir(&window_dir)
        .expect("read window dir")
        .filter_map(Result::ok)
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert_eq!(entries, vec!["agent.json".to_owned()]);

    // Drop without calling `.shutdown().await` -> must delete agent.json synchronously.
    drop(server);
    assert!(!agent_json_path.exists(), "dropping AgentServer without shutdown must delete agent.json");
}
