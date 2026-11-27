use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::RwLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use bytes::Bytes;
use http::header::CONTENT_TYPE;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde::Serialize;

use crate::auth::with_csp_header;
use crate::config::HostMode;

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

pub fn command_resume_handler(cmd: String) -> ResumeHandler {
    Arc::new(move || {
        let cmd = cmd.clone();
        Box::pin(async move {
            let output = tokio::process::Command::new("/bin/sh")
                .args(["-c", &cmd])
                .output()
                .await
                .map_err(|err| ResumeError {
                    status: StatusCode::BAD_GATEWAY,
                    code: "host_resume_failed".to_string(),
                    message: format!("Failed to invoke host resume helper: {err}"),
                })?;

            if !output.status.success() {
                let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
                let detail = if stderr.is_empty() {
                    format!("exit status {}", output.status)
                } else {
                    stderr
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

    pub fn try_begin_resume(&self) -> Result<(), HostMode> {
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
        Ok(())
    }

    pub fn complete_resume(&self, new_mode: HostMode) {
        if let Ok(mut guard) = self.mode.write() {
            *guard = new_mode;
        }
        self.resuming.store(false, Ordering::SeqCst);
    }

    pub fn abort_resume(&self) {
        self.resuming.store(false, Ordering::SeqCst);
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
}

pub async fn try_handle_wave0(
    method: &Method,
    path: &str,
    ctx: &Wave0Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    if (*method == Method::GET || *method == Method::HEAD) && path == "/api/health" {
        let body = HealthResponse {
            ok: true,
            name: "agentflow",
            version: ctx.version.to_string(),
            uptime_sec: ctx.started_at.elapsed().as_secs_f64(),
            instance_id: ctx.instance_id.to_string(),
            host_mode: ctx.host_state.current_mode(),
        };
        return Some(json_response(StatusCode::OK, &body, ctx.csp_host));
    }

    if (*method == Method::GET || *method == Method::HEAD) && path == "/api/host/status" {
        let mode = ctx.host_state.current_mode();
        let body = HostStatusResponse {
            mode,
            headless_host: ctx.headless_host,
            can_resume: mode == HostMode::BootHold,
            instance_id: ctx.instance_id.to_string(),
        };
        return Some(json_response(StatusCode::OK, &body, ctx.csp_host));
    }

    if method == Method::POST && path == "/api/host/resume" {
        if let Err(mode) = ctx.host_state.try_begin_resume() {
            let message = format!("Host cannot resume from mode \"{}\"", mode.as_str());
            return Some(json_error(
                StatusCode::CONFLICT,
                "host_resume_forbidden",
                &message,
                ctx.csp_host,
            ));
        }

        let Some(handler) = ctx.resume_handler else {
            ctx.host_state.abort_resume();
            return Some(json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "host_resume_unavailable",
                "Host resume handler is not configured",
                ctx.csp_host,
            ));
        };

        return match handler().await {
            Ok(resumed) => {
                ctx.host_state.complete_resume(resumed.mode);
                Some(json_response(StatusCode::OK, &resumed, ctx.csp_host))
            }
            Err(err) => {
                ctx.host_state.abort_resume();
                Some(json_error(err.status, &err.code, &err.message, ctx.csp_host))
            }
        };
    }

    None
}

pub fn json_response<T: Serialize>(
    status: StatusCode,
    payload: &T,
    csp_host: Option<&str>,
) -> Response<Full<Bytes>> {
    let encoded = serde_json::to_vec(payload).unwrap_or_else(|_| {
        b"{\"error\":{\"code\":\"internal\",\"message\":\"Serialization error\"}}".to_vec()
    });
    let resp = Response::builder()
        .status(status)
        .header(CONTENT_TYPE, "application/json")
        .body(Full::new(Bytes::from(encoded)))
        .unwrap_or_else(|_| Response::new(Full::new(Bytes::new())));
    with_csp_header(resp, csp_host)
}

pub fn json_error(
    status: StatusCode,
    code: &str,
    message: &str,
    csp_host: Option<&str>,
) -> Response<Full<Bytes>> {
    json_response(
        status,
        &ErrorEnvelope {
            error: ErrorBody { code, message },
        },
        csp_host,
    )
}
