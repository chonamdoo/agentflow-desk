use std::collections::BTreeMap;
use std::convert::Infallible;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http::header::{ALLOW, AUTHORIZATION, HOST, ORIGIN};
use http::{Method, Request, Response, StatusCode};
use http_body_util::{BodyExt, Full, LengthLimitError, Limited};
use hyper::body::{Body as _, Incoming};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::Semaphore;
use tokio::task::JoinSet;
use uuid::Uuid;

use crate::auth::tokens_equal;

/// Environment variable name used by Codex to pass the per-turn bearer token without exposing it in argv.
pub const READONLY_BRIEF_TOKEN_ENV_VAR: &str = "AFDESK_RO_TOKEN";

pub const MCP_PATH: &str = "/mcp";
const MCP_PROTOCOL_VERSION_HEADER: &str = "mcp-protocol-version";
pub const MAX_REQUEST_BODY_BYTES: usize = 64 * 1024;
pub(crate) const MAX_CONCURRENT_CONNECTIONS: usize = 32;
const HEADER_READ_TIMEOUT: Duration = Duration::from_secs(5);
const BODY_READ_TIMEOUT: Duration = Duration::from_secs(5);
const ACCEPT_RETRY_DELAY: Duration = Duration::from_millis(10);
pub const PROTOCOL_VERSIONS: [&str; 2] = ["2025-06-18", "2025-11-25"];
pub const LATEST_PROTOCOL_VERSION: &str = "2025-11-25";

/// Health and freshness status of a single project brief source.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceStatus {
    Ok,
    Empty,
    Stale,
    Error,
    Unknown,
}

/// Boxed future type returned by async `ProjectBriefBackend` methods.
pub type BoxBackendFuture<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// Ground-truth server-side audit record for a single `afdesk_ro` tool invocation.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReadOnlyMcpCallRecord {
    pub tool_name: String,
    pub project_id: Option<String>,
    pub outcome: String,
    pub duration_ms: u64,
    pub source_statuses: BTreeMap<String, SourceStatus>,
}

/// RAII handle for a Desk-generated `0600` Claude `--mcp-config` file that deletes itself on drop.
#[derive(Debug)]
pub struct TempMcpConfigFile {
    path: PathBuf,
}

impl TempMcpConfigFile {
    /// Creates a `0600` temporary MCP config JSON file pointing to `server_name`, `url`, and `token`.
    pub fn create(dir: &Path, server_name: &str, url: &str, token: &str) -> std::io::Result<Self> {
        Self::create_with_prefix(dir, "afdesk-ro-mcp", server_name, url, token)
    }

    /// Creates a `0600` temporary MCP config JSON file with a custom filename prefix.
    pub fn create_with_prefix(
        dir: &Path,
        file_prefix: &str,
        server_name: &str,
        url: &str,
        token: &str,
    ) -> std::io::Result<Self> {
        Self::create_with_call_limit(dir, file_prefix, server_name, (url, token), None)
    }

    pub fn create_with_call_limit(
        dir: &Path,
        file_prefix: &str,
        server_name: &str,
        (url, token): (&str, &str),
        call_limit: Option<Duration>,
    ) -> std::io::Result<Self> {
        let mut server = json!({
            "type": "http",
            "url": url,
            "headers": {
                "Authorization": format!("Bearer {token}"),
            },
        });
        if let Some(limit) = call_limit {
            server["timeout"] = json!(u64::try_from(limit.as_millis()).unwrap_or(u64::MAX));
        }
        let payload = json!({ "mcpServers": { server_name: server } });
        Self::create_json_with_prefix(dir, file_prefix, &payload)
    }

    /// Creates a `0600` temporary MCP config JSON file from an arbitrary JSON payload.
    pub fn create_json_with_prefix(
        dir: &Path,
        file_prefix: &str,
        payload: &Value,
    ) -> std::io::Result<Self> {
        std::fs::create_dir_all(dir)?;
        let file_name = format!("{file_prefix}-{}.json", Uuid::new_v4());
        let path = dir.join(file_name);
        let bytes = serde_json::to_vec(payload)
            .map_err(|err| std::io::Error::new(std::io::ErrorKind::InvalidData, err))?;

        let mut opts = std::fs::OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = opts.open(&path)?;
        use std::io::Write as _;
        file.write_all(&bytes)?;
        file.sync_all()?;
        Ok(Self { path })
    }

    /// Returns the filesystem path of the temporary MCP config file.
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempMcpConfigFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Removes stale `<file_prefix>-*.json` temporary config files left in `<data_dir>/tmp`.
pub fn cleanup_stale_tmp_mcp_files_with_prefix(data_dir: &Path, file_prefix: &str) -> usize {
    let tmp_dir = data_dir.join("tmp");
    let Ok(entries) = std::fs::read_dir(&tmp_dir) else {
        return 0;
    };
    let prefix = format!("{file_prefix}-");
    let mut removed = 0usize;
    for entry in entries.flatten() {
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        if !name.starts_with(&prefix) || !name.ends_with(".json") {
            continue;
        }
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if !file_type.is_file() {
            continue;
        }
        if std::fs::remove_file(entry.path()).is_ok() {
            removed += 1;
        }
    }
    removed
}

pub async fn accept_connections<S, H, Fut>(listener: TcpListener, shared: Arc<S>, handler: H)
where
    S: Send + Sync + 'static,
    H: Fn(Request<Incoming>, Arc<S>) -> Fut + Copy + Send + Sync + 'static,
    Fut: Future<Output = Result<McpResponse, Infallible>> + Send + 'static,
{
    let permits = Arc::new(Semaphore::new(MAX_CONCURRENT_CONNECTIONS));
    let mut connections = JoinSet::new();
    loop {
        let Ok(permit) = Arc::clone(&permits).acquire_owned().await else {
            return;
        };
        let stream = loop {
            tokio::select! {
                accepted = listener.accept() => match accepted {
                    Ok((stream, _)) => break stream,
                    Err(_) => tokio::time::sleep(ACCEPT_RETRY_DELAY).await,
                },
                Some(_) = connections.join_next(), if !connections.is_empty() => {}
            }
        };
        let shared = Arc::clone(&shared);
        connections.spawn(async move {
            let service =
                hyper::service::service_fn(move |request| handler(request, Arc::clone(&shared)));
            let _ = hyper::server::conn::http1::Builder::new()
                .timer(TokioTimer::new())
                .header_read_timeout(HEADER_READ_TIMEOUT)
                .serve_connection(TokioIo::new(stream), service)
                .await;
            drop(permit);
        });
    }
}

pub type McpResponse = Response<Full<Bytes>>;

pub async fn handle_mcp_request<R, Fut>(
    request: Request<Incoming>,
    port: u16,
    token: &str,
    respond: R,
) -> Result<McpResponse, Infallible>
where
    R: FnOnce(Bytes) -> Fut,
    Fut: Future<Output = McpResponse>,
{
    handle_mcp_request_with_limit(request, port, token, MAX_REQUEST_BODY_BYTES, respond).await
}

pub async fn handle_mcp_request_with_limit<R, Fut>(
    request: Request<Incoming>,
    port: u16,
    token: &str,
    max_body_bytes: usize,
    respond: R,
) -> Result<McpResponse, Infallible>
where
    R: FnOnce(Bytes) -> Fut,
    Fut: Future<Output = McpResponse>,
{
    if let Err(status) = admit_request(&request, port, token, max_body_bytes) {
        if status != StatusCode::PAYLOAD_TOO_LARGE {
            discard_body(request.into_body()).await;
        }
        let mut rejection = status_response(status);
        if status == StatusCode::METHOD_NOT_ALLOWED {
            rejection
                .headers_mut()
                .insert(ALLOW, http::HeaderValue::from_static("POST"));
        }
        return Ok(rejection);
    }
    Ok(match read_request_body(request, max_body_bytes).await {
        Ok(body) => respond(body).await,
        Err(status) => status_response(status),
    })
}

pub async fn read_request_body(
    request: Request<Incoming>,
    max_bytes: usize,
) -> Result<Bytes, StatusCode> {
    let limited = Limited::new(request.into_body(), max_bytes).collect();
    match tokio::time::timeout(BODY_READ_TIMEOUT, limited).await {
        Err(_) => Err(StatusCode::REQUEST_TIMEOUT),
        Ok(Ok(collected)) => Ok(collected.to_bytes()),
        Ok(Err(err)) if err.downcast_ref::<LengthLimitError>().is_some() => {
            Err(StatusCode::PAYLOAD_TOO_LARGE)
        }
        Ok(Err(_)) => Err(StatusCode::BAD_REQUEST),
    }
}

async fn discard_body(body: Incoming) {
    let mut limited = Limited::new(body, MAX_REQUEST_BODY_BYTES);
    let drain = async { while let Some(Ok(_)) = limited.frame().await {} };
    let _ = tokio::time::timeout(BODY_READ_TIMEOUT, drain).await;
}

pub(crate) fn is_loopback_host(host: &str, port: u16) -> bool {
    let Some((name, host_port)) = host.rsplit_once(':') else {
        return false;
    };
    host_port.parse::<u16>() == Ok(port)
        && (name == "127.0.0.1" || name.eq_ignore_ascii_case("localhost"))
}

pub fn admit_loopback_caller(
    request: &Request<Incoming>,
    port: u16,
    token: &str,
) -> Result<(), StatusCode> {
    if request.uri().path() != MCP_PATH {
        return Err(StatusCode::NOT_FOUND);
    }
    let headers = request.headers();
    let mut hosts = headers.get_all(HOST).iter();
    let host = hosts.next().and_then(|value| value.to_str().ok());
    let single_loopback_host =
        hosts.next().is_none() && host.is_some_and(|host| is_loopback_host(host, port));
    if !single_loopback_host || headers.contains_key(ORIGIN) {
        return Err(StatusCode::FORBIDDEN);
    }
    let bearer = headers
        .get(AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "));
    if !bearer.is_some_and(|candidate| tokens_equal(candidate, token)) {
        return Err(StatusCode::UNAUTHORIZED);
    }
    Ok(())
}

fn admit_request(
    request: &Request<Incoming>,
    port: u16,
    token: &str,
    max_body_bytes: usize,
) -> Result<(), StatusCode> {
    admit_loopback_caller(request, port, token)?;
    if request.method() != Method::POST {
        return Err(StatusCode::METHOD_NOT_ALLOWED);
    }
    let unsupported_version = request
        .headers()
        .get(MCP_PROTOCOL_VERSION_HEADER)
        .is_some_and(|value| {
            !value
                .to_str()
                .is_ok_and(|version| PROTOCOL_VERSIONS.contains(&version))
        });
    if unsupported_version {
        return Err(StatusCode::BAD_REQUEST);
    }
    if request.body().size_hint().lower() > max_body_bytes as u64 {
        return Err(StatusCode::PAYLOAD_TOO_LARGE);
    }
    Ok(())
}

pub fn status_response(status: StatusCode) -> McpResponse {
    let mut response = Response::new(Full::new(Bytes::new()));
    *response.status_mut() = status;
    response
}
