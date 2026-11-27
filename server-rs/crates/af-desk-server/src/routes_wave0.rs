use std::future::Future;
use std::pin::Pin;
use std::process::Stdio;
use std::sync::Arc;
use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use bytes::Bytes;
use http::header::CONTENT_TYPE;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde::Serialize;
use tokio::io::AsyncReadExt;

use crate::auth::with_csp_header;
use crate::config::HostMode;

const RESUME_WAIT_BUDGET: Duration = Duration::from_millis(14_500);
const RESUME_KILL_BUDGET: Duration = Duration::from_millis(500);
const MAX_RESUME_STDERR_BYTES: usize = 64 * 1024;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HealthResponse {
    pub ok: bool,
    pub name: &'static str,
    pub version: String,
    pub uptime_sec: f64,
    pub instance_id: String,
    pub host_mode: HostMode,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostStatusResponse {
    pub mode: HostMode,
    pub headless_host: bool,
    pub can_resume: bool,
    pub instance_id: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct HostResumeResponse {
    pub ok: bool,
    pub mode: HostMode,
    pub restarting: bool,
}

#[derive(Debug, Serialize)]
pub struct ErrorBody<'a> {
    pub code: &'a str,
    pub message: &'a str,
}

#[derive(Debug, Serialize)]
pub struct ErrorEnvelope<'a> {
    pub error: ErrorBody<'a>,
}

#[derive(Debug, Clone)]
pub struct ResumeError {
    pub status: StatusCode,
    pub code: String,
    pub message: String,
}

pub type ResumeHandler = Arc<
    dyn Fn() -> Pin<Box<dyn Future<Output = Result<HostResumeResponse, ResumeError>> + Send>>
        + Send
        + Sync,
>;

async fn read_bounded_stderr(mut pipe: tokio::process::ChildStderr) -> Vec<u8> {
    let mut out = Vec::new();
    let mut chunk = [0u8; 4096];
    loop {
        match pipe.read(&mut chunk).await {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let remaining = MAX_RESUME_STDERR_BYTES.saturating_sub(out.len());
                if remaining == 0 {
                    continue;
                }
                let take = n.min(remaining);
                out.extend_from_slice(&chunk[..take]);
            }
        }
    }
    out
}

pub fn command_resume_handler(cmd: String) -> ResumeHandler {
    Arc::new(move || {
        let cmd = cmd.clone();
        Box::pin(async move {
            let start = tokio::time::Instant::now();
            let wait_deadline = start + RESUME_WAIT_BUDGET;
            let hard_deadline = start + RESUME_WAIT_BUDGET + RESUME_KILL_BUDGET;

            let mut child = tokio::process::Command::new("/bin/sh")
                .args(["-c", &cmd])
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .kill_on_drop(true)
                .spawn()
                .map_err(|err| ResumeError {
                    status: StatusCode::BAD_GATEWAY,
                    code: "host_resume_failed".to_string(),
                    message: format!("Failed to invoke host resume helper: {err}"),
                })?;

            let mut stderr_handle = child
                .stderr
                .take()
                .map(|pipe| tokio::spawn(read_bounded_stderr(pipe)));

            let wait_res = tokio::time::timeout_at(wait_deadline, async {
                let status = child.wait().await;
                let err_bytes = match stderr_handle.as_mut() {
                    Some(handle) => handle.await.unwrap_or_default(),
                    None => Vec::new(),
                };
                (status, err_bytes)
            })
            .await;

            let (status, err_bytes) = match wait_res {
                Ok((Ok(status), bytes)) => (status, bytes),
                Ok((Err(err), _)) => {
                    if let Some(handle) = stderr_handle.take() {
                        handle.abort();
                    }
                    return Err(ResumeError {
                        status: StatusCode::BAD_GATEWAY,
                        code: "host_resume_failed".to_string(),
                        message: format!("Failed to invoke host resume helper: {err}"),
                    });
                }
                Err(_) => {
                    if let Some(handle) = stderr_handle.take() {
                        handle.abort();
                    }
                    let _ = child.start_kill();
                    let _ = tokio::time::timeout_at(hard_deadline, child.wait()).await;
                    return Err(ResumeError {
                        status: StatusCode::BAD_GATEWAY,
                        code: "host_resume_failed".to_string(),
                        message: "Failed to invoke host resume helper: timed out after 15000ms"
                            .to_string(),
                    });
                }
            };

            if !status.success() {
                let err_raw = String::from_utf8_lossy(&err_bytes);
                let detail = if err_raw.is_empty() {
                    format!("Command failed: /bin/sh -c {cmd}")
                } else {
                    format!("Command failed: /bin/sh -c {cmd}\n{err_raw}")
                };
                return Err(ResumeError {
                    status: StatusCode::BAD_GATEWAY,
                    code: "host_resume_failed".to_string(),
                    message: format!("Failed to invoke host resume helper: {detail}"),
                });
            }

            Ok(HostResumeResponse {
                ok: true,
                mode: HostMode::Normal,
                restarting: true,
            })
        })
    })
}

pub struct HostRuntimeState {
    mode: RwLock<HostMode>,
    resuming: AtomicBool,
}

impl HostRuntimeState {
    pub fn new(initial_mode: HostMode) -> Self {
        Self {
            mode: RwLock::new(initial_mode),
            resuming: AtomicBool::new(false),
        }
    }

    pub fn current_mode(&self) -> HostMode {
        self.mode.read().map(|g| *g).unwrap_or(HostMode::Normal)
    }

    pub fn try_begin_resume(&self) -> Result<ResumeGuard<'_>, HostMode> {
        let mode = self.current_mode();
        if mode != HostMode::BootHold {
            return Err(mode);
        }
        if self
            .resuming
            .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
            .is_err()
        {
            return Err(mode);
        }
        let recheck = self.current_mode();
        if recheck != HostMode::BootHold {
            self.resuming.store(false, Ordering::SeqCst);
            return Err(recheck);
        }
        Ok(ResumeGuard {
            state: self,
            settled: false,
        })
    }
}

pub struct ResumeGuard<'a> {
    state: &'a HostRuntimeState,
    settled: bool,
}

impl ResumeGuard<'_> {
    pub fn complete(mut self, new_mode: HostMode) {
        if let Ok(mut guard) = self.state.mode.write() {
            *guard = new_mode;
        }
        self.state.resuming.store(false, Ordering::SeqCst);
        self.settled = true;
    }
}

impl Drop for ResumeGuard<'_> {
    fn drop(&mut self) {
        if !self.settled {
            self.state.resuming.store(false, Ordering::SeqCst);
        }
    }
}

pub struct Wave0Context<'a> {
    pub version: &'a str,
    pub started_at: Instant,
    pub instance_id: &'a str,
    pub host_state: &'a HostRuntimeState,
    pub headless_host: bool,
    pub resume_handler: Option<&'a ResumeHandler>,
    pub csp_host: Option<&'a str>,
    pub skip_csp: bool,
    pub proxy_only: bool,
}

pub async fn try_handle_wave0(
    method: &Method,
    path: &str,
    ctx: &Wave0Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    if ctx.proxy_only {
        return None;
    }

    if (*method == Method::GET || *method == Method::HEAD) && path == "/api/health" {
        let body = HealthResponse {
            ok: true,
            name: "agentflow",
            version: ctx.version.to_string(),
            uptime_sec: ctx.started_at.elapsed().as_secs_f64(),
            instance_id: ctx.instance_id.to_string(),
            host_mode: ctx.host_state.current_mode(),
        };
        return Some(json_response_opts(
            StatusCode::OK,
            &body,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if (*method == Method::GET || *method == Method::HEAD) && path == "/api/host/status" {
        let mode = ctx.host_state.current_mode();
        let body = HostStatusResponse {
            mode,
            headless_host: ctx.headless_host,
            can_resume: mode == HostMode::BootHold,
            instance_id: ctx.instance_id.to_string(),
        };
        return Some(json_response_opts(
            StatusCode::OK,
            &body,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if *method == Method::POST && path == "/api/host/resume" {
        let guard = match ctx.host_state.try_begin_resume() {
            Ok(guard) => guard,
            Err(mode) => {
                let message = format!("Host cannot resume from mode \"{}\"", mode.as_str());
                return Some(json_error_opts(
                    StatusCode::CONFLICT,
                    "host_resume_forbidden",
                    &message,
                    ctx.csp_host,
                    ctx.skip_csp,
                ));
            }
        };

        let Some(handler) = ctx.resume_handler else {
            return Some(json_error_opts(
                StatusCode::INTERNAL_SERVER_ERROR,
                "host_resume_unavailable",
                "Host resume handler is not configured",
                ctx.csp_host,
                ctx.skip_csp,
            ));
        };

        return match handler().await {
            Ok(resumed) => {
                guard.complete(resumed.mode);
                Some(json_response_opts(
                    StatusCode::OK,
                    &resumed,
                    ctx.csp_host,
                    ctx.skip_csp,
                ))
            }
            Err(err) => Some(json_error_opts(
                err.status,
                &err.code,
                &err.message,
                ctx.csp_host,
                ctx.skip_csp,
            )),
        };
    }

    None
}

pub fn json_response_opts<T: Serialize>(
    status: StatusCode,
    payload: &T,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Response<Full<Bytes>> {
    let encoded = serde_json::to_vec(payload).unwrap_or_else(|_| {
        b"{\"error\":{\"code\":\"internal\",\"message\":\"Serialization error\"}}".to_vec()
    });
    let resp = Response::builder()
        .status(status)
        .header(CONTENT_TYPE, "application/json")
        .body(Full::new(Bytes::from(encoded)))
        .unwrap_or_else(|_| Response::new(Full::new(Bytes::new())));
    if skip_csp {
        resp
    } else {
        with_csp_header(resp, csp_host)
    }
}

pub fn json_error_opts(
    status: StatusCode,
    code: &str,
    message: &str,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Response<Full<Bytes>> {
    json_response_opts(
        status,
        &ErrorEnvelope {
            error: ErrorBody { code, message },
        },
        csp_host,
        skip_csp,
    )
}

pub fn json_error(
    status: StatusCode,
    code: &str,
    message: &str,
    csp_host: Option<&str>,
) -> Response<Full<Bytes>> {
    json_error_opts(status, code, message, csp_host, false)
}
