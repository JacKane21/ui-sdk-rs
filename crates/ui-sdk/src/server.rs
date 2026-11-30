use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use bytes::Bytes;
use http_body_util::{BodyExt, Full, Limited};
use hyper::body::Incoming;
use hyper::header::{AUTHORIZATION, CONTENT_TYPE};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use subtle::ConstantTimeEq;
use tokio::net::TcpListener;
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use crate::agent::AgentBridge;
use crate::error::SdkError;
use crate::types::{ActInput, Query};

/// Maximum accepted HTTP request body size (1 MiB).
pub const MAX_BODY_BYTES: usize = 1024 * 1024;

/// Future returned by a pluggable `/call` handler.
pub type CallFuture = Pin<Box<dyn Future<Output = Result<Value, SdkError>> + Send>>;

/// Pluggable host RPC handler for `POST /call`.
pub type CallHandler = Arc<dyn Fn(String, Value) -> CallFuture + Send + Sync>;

/// Future returned by a pluggable `/picture` handler producing PNG bytes.
pub type PictureFuture = Pin<Box<dyn Future<Output = Result<Vec<u8>, SdkError>> + Send>>;

/// Pluggable window capture handler for `POST /picture`.
pub type PictureHandler = Arc<dyn Fn() -> PictureFuture + Send + Sync>;

/// Credentials written to `agent.json` on startup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AgentConnectionInfo {
    pub port: u16,
    pub token: String,
}

/// Configuration for [`AgentServer`].
#[derive(Clone)]
pub struct AgentServerConfig {
    pub agent_json_path: PathBuf,
    pub on_call: Option<CallHandler>,
    pub on_picture: Option<PictureHandler>,
}

impl AgentServerConfig {
    #[must_use]
    pub fn new(agent_json_path: impl Into<PathBuf>) -> Self {
        Self {
            agent_json_path: agent_json_path.into(),
            on_call: None,
            on_picture: None,
        }
    }

    #[must_use]
    pub fn with_call_handler(mut self, handler: CallHandler) -> Self {
        self.on_call = Some(handler);
        self
    }

    #[must_use]
    pub fn with_picture_handler(mut self, handler: PictureHandler) -> Self {
        self.on_picture = Some(handler);
        self
    }
}

/// Running localhost HTTP dev server handle.
pub struct AgentServer {
    port: u16,
    token: String,
    agent_json_path: PathBuf,
    cancel: CancellationToken,
    cleaned: Arc<AtomicBool>,
    task: Option<JoinHandle<()>>,
}

impl AgentServer {
    /// Starts the localhost dev server on `127.0.0.1:0`, writes `agent.json` (`0600` on Unix),
    /// and serves until `cancel` is triggered.
    pub async fn start(bridge: AgentBridge, config: AgentServerConfig, cancel: CancellationToken) -> Result<Self, SdkError> {
        let listener = TcpListener::bind(("127.0.0.1", 0)).await?;
        let port = listener.local_addr()?.port();
        let token = generate_token()?;
        let info = AgentConnectionInfo { port, token: token.clone() };

        write_agent_json(&config.agent_json_path, &info)?;

        let state = Arc::new(ServerState {
            bridge,
            expected_auth: format!("Bearer {token}"),
            on_call: config.on_call,
            on_picture: config.on_picture,
        });

        let cleaned = Arc::new(AtomicBool::new(false));
        let cleaned_for_task = Arc::clone(&cleaned);
        let agent_json_for_task = config.agent_json_path.clone();
        let cancel_for_task = cancel.clone();

        let task = tokio::spawn(async move {
            let mut connections: Vec<JoinHandle<()>> = Vec::new();
            loop {
                tokio::select! {
                    () = cancel_for_task.cancelled() => {
                        break;
                    }
                    accepted = listener.accept() => {
                        match accepted {
                            Ok((stream, _addr)) => {
                                connections.retain(|handle| !handle.is_finished());
                                let conn_state = Arc::clone(&state);
                                let conn_cancel = cancel_for_task.clone();
                                connections.push(tokio::spawn(async move {
                                    serve_connection(stream, conn_state, conn_cancel).await;
                                }));
                            }
                            Err(_) => {
                                if cancel_for_task.is_cancelled() {
                                    break;
                                }
                            }
                        }
                    }
                }
            }

            remove_agent_json_once(&agent_json_for_task, &cleaned_for_task);
            for handle in connections {
                let _ = handle.await;
            }
        });

        Ok(Self {
            port,
            token,
            agent_json_path: config.agent_json_path,
            cancel,
            cleaned,
            task: Some(task),
        })
    }

    #[must_use]
    pub const fn port(&self) -> u16 {
        self.port
    }

    #[must_use]
    pub fn token(&self) -> &str {
        &self.token
    }

    #[must_use]
    pub fn agent_json_path(&self) -> &Path {
        &self.agent_json_path
    }

    /// Cooperatively stops the server via its [`CancellationToken`], deletes `agent.json`,
    /// and awaits clean task exit.
    pub async fn shutdown(mut self) {
        self.cancel.cancel();
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
        remove_agent_json_once(&self.agent_json_path, &self.cleaned);
    }
}

impl Drop for AgentServer {
    fn drop(&mut self) {
        self.cancel.cancel();
        remove_agent_json_once(&self.agent_json_path, &self.cleaned);
    }
}

struct ServerState {
    bridge: AgentBridge,
    expected_auth: String,
    on_call: Option<CallHandler>,
    on_picture: Option<PictureHandler>,
}

async fn serve_connection(stream: tokio::net::TcpStream, state: Arc<ServerState>, cancel: CancellationToken) {
    let io = TokioIo::new(stream);
    let service = service_fn(move |req: Request<Incoming>| {
        let state = Arc::clone(&state);
        async move { Ok::<_, std::convert::Infallible>(handle_request(req, state).await) }
    });

    let conn = http1::Builder::new().serve_connection(io, service);
    tokio::pin!(conn);

    tokio::select! {
        _ = &mut conn => {}
        () = cancel.cancelled() => {
            conn.as_mut().graceful_shutdown();
            let _ = tokio::time::timeout(std::time::Duration::from_secs(2), conn).await;
        }
    }
}

async fn handle_request(req: Request<Incoming>, state: Arc<ServerState>) -> Response<Full<Bytes>> {
    let method_name = req.uri().path().trim_start_matches('/').to_owned();
    let valid_route = matches!(method_name.as_str(), "snapshot" | "query" | "act" | "changes" | "tools" | "call" | "picture");
    let auth_ok = req.headers().get(AUTHORIZATION).and_then(|val| val.to_str().ok()).is_some_and(|given| {
        let expected = state.expected_auth.as_bytes();
        let actual = given.as_bytes();
        expected.len() == actual.len() && bool::from(expected.ct_eq(actual))
    });

    if req.method() != Method::POST || !auth_ok || !valid_route {
        return empty_response(StatusCode::NOT_FOUND);
    }

    let body_bytes = match read_limited_body(req.into_body()).await {
        Ok(bytes) => bytes,
        Err(err) => return error_response(&err.to_string()),
    };

    let input: Value = if body_bytes.is_empty() {
        Value::Object(serde_json::Map::new())
    } else {
        match serde_json::from_slice(&body_bytes) {
            Ok(val) => val,
            Err(err) => return error_response(&err.to_string()),
        }
    };

    match dispatch(&method_name, input, &state).await {
        Ok(answer) => json_response(StatusCode::OK, &answer),
        Err(err) => error_response(&err.to_string()),
    }
}

async fn read_limited_body(body: Incoming) -> Result<Bytes, SdkError> {
    let collected = Limited::new(body, MAX_BODY_BYTES).collect().await.map_err(|err| {
        let msg = err.to_string();
        if msg.contains("length limit exceeded") {
            SdkError::Server("Too large".to_owned())
        } else {
            SdkError::Server(msg)
        }
    })?;
    Ok(collected.to_bytes())
}

async fn dispatch(method: &str, input: Value, state: &ServerState) -> Result<Value, SdkError> {
    match method {
        "snapshot" => {
            state.bridge.settle().await;
            Ok(serde_json::to_value(state.bridge.snapshot())?)
        }
        "query" => {
            let query: Query = serde_json::from_value(input)?;
            state.bridge.settle().await;
            let found = state.bridge.query(query)?;
            Ok(serde_json::to_value(found)?)
        }
        "act" => {
            let act_input: ActInput = serde_json::from_value(input)?;
            let result = state.bridge.act(act_input.steps).await;
            Ok(serde_json::to_value(result)?)
        }
        "changes" => Ok(serde_json::to_value(state.bridge.changes())?),
        "tools" => Ok(serde_json::to_value(state.bridge.tools())?),
        "call" => {
            let Some(handler) = &state.on_call else {
                return Err(SdkError::Server("No call handler configured".to_owned()));
            };
            let name = input
                .get("name")
                .and_then(Value::as_str)
                .ok_or_else(|| SdkError::InvalidArgument("Expected call name".to_owned()))?
                .to_owned();
            let call_input = input.get("input").cloned().unwrap_or(Value::Null);
            handler(name, call_input).await
        }
        "picture" => {
            let Some(handler) = &state.on_picture else {
                return Err(SdkError::Server("No picture handler configured".to_owned()));
            };
            let target_path = input.get("path").and_then(Value::as_str).unwrap_or_default().to_owned();
            let path = Path::new(&target_path);
            if !path.is_absolute() || !target_path.ends_with(".png") {
                return Err(SdkError::InvalidArgument("A picture takes the absolute path of a .png".to_owned()));
            }
            let png_bytes = handler().await?;
            tokio::fs::write(path, png_bytes).await?;
            Ok(json!({ "path": target_path }))
        }
        _ => Err(SdkError::NotFound(format!("Unknown method {method}"))),
    }
}

fn random_hex<const N: usize>() -> Result<String, SdkError> {
    let mut raw = [0u8; N];
    getrandom::fill(&mut raw).map_err(|err| SdkError::Server(format!("Failed to generate random bytes: {err}")))?;
    let mut hex = String::with_capacity(N * 2);
    for byte in raw {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    Ok(hex)
}

fn generate_token() -> Result<String, SdkError> {
    random_hex::<24>()
}

fn remove_agent_json_once(path: &Path, cleaned: &AtomicBool) {
    if !cleaned.swap(true, Ordering::AcqRel)
        && let Err(err) = std::fs::remove_file(path)
        && err.kind() != std::io::ErrorKind::NotFound
    {
        let _ = err;
    }
}

fn write_agent_json(path: &Path, info: &AgentConnectionInfo) -> Result<(), SdkError> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }

    let payload = serde_json::to_vec(info)?;
    let file_name = path.file_name().and_then(|n| n.to_str()).unwrap_or("agent.json");
    let suffix = random_hex::<8>()?;
    let tmp_name = format!(".{file_name}.{}.{suffix}.tmp", std::process::id());
    let tmp_path = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent.join(tmp_name),
        _ => PathBuf::from(tmp_name),
    };

    let write_res: std::io::Result<()> = (|| {
        use std::io::Write;
        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&tmp_path)?;
        file.write_all(&payload)?;
        file.flush()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            file.set_permissions(std::fs::Permissions::from_mode(0o600))?;
        }
        Ok(())
    })();

    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(SdkError::Io(err));
    }

    if let Err(err) = replace_file(&tmp_path, path) {
        let _ = std::fs::remove_file(&tmp_path);
        return Err(SdkError::Io(err));
    }

    Ok(())
}

/// Replaces `dst` with `tmp`. On Unix, `rename` atomically replaces an existing target;
/// on Windows, `rename` fails when `dst` already exists, so remove any stale file first.
fn replace_file(tmp: &Path, dst: &Path) -> std::io::Result<()> {
    match std::fs::rename(tmp, dst) {
        Ok(()) => Ok(()),
        #[cfg(windows)]
        Err(first_err) => {
            if let Err(rem_err) = std::fs::remove_file(dst)
                && rem_err.kind() != std::io::ErrorKind::NotFound
            {
                return Err(first_err);
            }
            std::fs::rename(tmp, dst)
        }
        #[cfg(not(windows))]
        Err(err) => Err(err),
    }
}

fn empty_response(status: StatusCode) -> Response<Full<Bytes>> {
    let mut res = Response::new(Full::new(Bytes::new()));
    *res.status_mut() = status;
    res
}

fn json_response(status: StatusCode, value: &Value) -> Response<Full<Bytes>> {
    let body = serde_json::to_vec(value).unwrap_or_else(|_| b"null".to_vec());
    let mut res = Response::new(Full::new(Bytes::from(body)));
    *res.status_mut() = status;
    res.headers_mut().insert(CONTENT_TYPE, hyper::header::HeaderValue::from_static("application/json"));
    res
}

fn error_response(message: &str) -> Response<Full<Bytes>> {
    json_response(StatusCode::INTERNAL_SERVER_ERROR, &json!({ "error": message }))
}
