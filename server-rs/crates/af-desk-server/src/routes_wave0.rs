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

use crate::auth::{enforce_cors_credentials_guard, with_csp_header};
use crate::config::HostMode;

const RESUME_WAIT_BUDGET: Duration = Duration::from_millis(14_500);
const RESUME_KILL_BUDGET: Duration = Duration::from_millis(500);
const MAX_RESUME_BUFFER_BYTES: usize = 1024 * 1024;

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

pub use af_protocol::host_mode::{HostResumeResponse, HostStatusResponse};

#[derive(Debug, Serialize)]
pub struct ErrorBody<'a> {
    pub code: &'a str,
    pub message: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub capability: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<&'a str>,
    #[serde(rename = "botId", skip_serializing_if = "Option::is_none")]
    pub bot_id: Option<&'a str>,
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

enum PipeOrWaitErr {
    MaxBuffer(&'static str),
    Wait(std::io::Error),
}

async fn read_pipe_step<R: tokio::io::AsyncRead + Unpin>(
    pipe: &mut Option<R>,
    buf: &mut Vec<u8>,
    chunk: &mut [u8],
    name: &'static str,
) -> Result<(), &'static str> {
    let Some(reader) = pipe.as_mut() else {
        return std::future::pending().await;
    };
    match reader.read(chunk).await {
        Ok(0) | Err(_) => {
            *pipe = None;
            Ok(())
        }
        Ok(n) => {
            if buf.len().saturating_add(n) > MAX_RESUME_BUFFER_BYTES {
                return Err(name);
            }
            buf.extend_from_slice(&chunk[..n]);
            Ok(())
        }
    }
}

pub fn command_resume_handler(cmd: String) -> ResumeHandler {
    command_resume_handler_with_budgets(cmd, RESUME_WAIT_BUDGET, RESUME_KILL_BUDGET)
}

pub fn command_resume_handler_with_budgets(
    cmd: String,
    wait_budget: Duration,
    kill_budget: Duration,
) -> ResumeHandler {
    Arc::new(move || {
        let cmd = cmd.clone();
        Box::pin(async move {
            let start = tokio::time::Instant::now();
            let wait_deadline = start + wait_budget;
            let hard_deadline = wait_deadline + kill_budget;

            let mut command = tokio::process::Command::new("/bin/sh");
            crate::publish_credential::strip_publish_credential_env(&mut command);
            let mut child = command
                .args(["-c", &cmd])
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true)
                .spawn()
                .map_err(|err| ResumeError {
                    status: StatusCode::BAD_GATEWAY,
                    code: "host_resume_failed".to_string(),
                    message: format!("Failed to invoke host resume helper: {err}"),
                })?;

            let mut stdout = child.stdout.take();
            let mut stderr = child.stderr.take();
            let mut stdout_buf = Vec::new();
            let mut stderr_buf = Vec::new();
            let mut out_chunk = [0u8; 4096];
            let mut err_chunk = [0u8; 4096];
            let mut exit_status: Option<std::process::ExitStatus> = None;

            let wait_res: Result<Result<std::process::ExitStatus, PipeOrWaitErr>, _> =
                tokio::time::timeout_at(wait_deadline, async {
                    loop {
                        if let Some(status) = exit_status
                            && stdout.is_none()
                            && stderr.is_none()
                        {
                            break Ok(status);
                        }
                        tokio::select! {
                            res = read_pipe_step(&mut stdout, &mut stdout_buf, &mut out_chunk, "stdout"), if stdout.is_some() => {
                                if let Err(name) = res {
                                    break Err(PipeOrWaitErr::MaxBuffer(name));
                                }
                            }
                            res = read_pipe_step(&mut stderr, &mut stderr_buf, &mut err_chunk, "stderr"), if stderr.is_some() => {
                                if let Err(name) = res {
                                    break Err(PipeOrWaitErr::MaxBuffer(name));
                                }
                            }
                            res = child.wait(), if exit_status.is_none() => {
                                match res {
                                    Ok(status) => exit_status = Some(status),
                                    Err(err) => break Err(PipeOrWaitErr::Wait(err)),
                                }
                            }
                        }
                    }
                })
                .await;

            let status = match wait_res {
                Ok(Ok(status)) => status,
                Ok(Err(PipeOrWaitErr::MaxBuffer(stream_name))) => {
                    let _ = child.start_kill();
                    let _ = tokio::time::timeout_at(hard_deadline, child.wait()).await;
                    return Err(ResumeError {
                        status: StatusCode::BAD_GATEWAY,
                        code: "host_resume_failed".to_string(),
                        message: format!(
                            "Failed to invoke host resume helper: {stream_name} maxBuffer length exceeded"
                        ),
                    });
                }
                Ok(Err(PipeOrWaitErr::Wait(err))) => {
                    return Err(ResumeError {
                        status: StatusCode::BAD_GATEWAY,
                        code: "host_resume_failed".to_string(),
                        message: format!("Failed to invoke host resume helper: {err}"),
                    });
                }
                Err(_) => {
                    let _ = child.start_kill();
                    let _ = tokio::time::timeout_at(hard_deadline, child.wait()).await;
                    let drain_res = tokio::time::timeout_at(hard_deadline, async {
                        while stderr.is_some() {
                            read_pipe_step(&mut stderr, &mut stderr_buf, &mut err_chunk, "stderr")
                                .await?;
                        }
                        Ok::<(), &'static str>(())
                    })
                    .await;
                    if matches!(drain_res, Ok(Err(_))) {
                        return Err(ResumeError {
                            status: StatusCode::BAD_GATEWAY,
                            code: "host_resume_failed".to_string(),
                            message:
                                "Failed to invoke host resume helper: stderr maxBuffer length exceeded"
                                    .to_string(),
                        });
                    }
                    let err_raw = String::from_utf8_lossy(&stderr_buf);
                    return Err(ResumeError {
                        status: StatusCode::BAD_GATEWAY,
                        code: "host_resume_failed".to_string(),
                        message: format!(
                            "Failed to invoke host resume helper: Command failed: /bin/sh -c {cmd}\n{err_raw}"
                        ),
                    });
                }
            };

            if !status.success() {
                let err_raw = String::from_utf8_lossy(&stderr_buf);
                return Err(ResumeError {
                    status: StatusCode::BAD_GATEWAY,
                    code: "host_resume_failed".to_string(),
                    message: format!(
                        "Failed to invoke host resume helper: Command failed: /bin/sh -c {cmd}\n{err_raw}"
                    ),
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

#[derive(Clone)]
pub struct HostModeHandle {
    mode: Arc<RwLock<HostMode>>,
    mode_tx: Arc<tokio::sync::watch::Sender<HostMode>>,
}

impl HostModeHandle {
    pub fn current_mode(&self) -> HostMode {
        self.mode.read().map(|g| *g).unwrap_or(HostMode::Normal)
    }

    pub fn subscribe_mode(&self) -> tokio::sync::watch::Receiver<HostMode> {
        self.mode_tx.subscribe()
    }
}

pub struct HostRuntimeState {
    mode: Arc<RwLock<HostMode>>,
    mode_tx: Arc<tokio::sync::watch::Sender<HostMode>>,
    resuming: AtomicBool,
    host_id: Option<String>,
}

impl HostRuntimeState {
    pub fn new(initial_mode: HostMode) -> Self {
        let (mode_tx, _) = tokio::sync::watch::channel(initial_mode);
        Self {
            mode: Arc::new(RwLock::new(initial_mode)),
            mode_tx: Arc::new(mode_tx),
            resuming: AtomicBool::new(false),
            host_id: None,
        }
    }

    pub fn with_host_id(mut self, host_id: String) -> Self {
        let trimmed = host_id.trim();
        self.host_id = (!trimmed.is_empty()).then(|| trimmed.to_string());
        self
    }

    pub fn host_id(&self) -> Option<&str> {
        self.host_id.as_deref()
    }

    pub fn mode_handle(&self) -> HostModeHandle {
        HostModeHandle {
            mode: Arc::clone(&self.mode),
            mode_tx: Arc::clone(&self.mode_tx),
        }
    }

    pub fn from_mode_handle(handle: HostModeHandle) -> Self {
        Self {
            mode: handle.mode,
            mode_tx: handle.mode_tx,
            resuming: AtomicBool::new(false),
            host_id: None,
        }
    }

    pub fn current_mode(&self) -> HostMode {
        self.mode.read().map(|g| *g).unwrap_or(HostMode::Normal)
    }

    pub fn subscribe_mode(&self) -> tokio::sync::watch::Receiver<HostMode> {
        self.mode_tx.subscribe()
    }

    pub fn mark_resumed(&self, new_mode: HostMode) {
        if let Ok(mut guard) = self.mode.write() {
            *guard = new_mode;
            self.mode_tx.send_replace(new_mode);
        }
        self.resuming.store(false, Ordering::SeqCst);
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
        self.state.mark_resumed(new_mode);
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
    pub has_upstream: bool,
    pub host_resources: Option<crate::host_resources::HostResourcesBundle>,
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
        let (host_resources, servers) = match &ctx.host_resources {
            Some(bundle) => (Some(bundle.host_resources.clone()), bundle.servers.clone()),
            None => (None, None),
        };
        let body = HostStatusResponse {
            mode,
            headless_host: ctx.headless_host,
            can_resume: mode == HostMode::BootHold,
            instance_id: ctx.instance_id.to_string(),
            reason: None,
            host_resources,
            servers,
        };
        return Some(json_response_opts(
            StatusCode::OK,
            &body,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if *method == Method::POST && path == "/api/host/resume" && !ctx.has_upstream {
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
        enforce_cors_credentials_guard(resp)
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
            error: ErrorBody {
                code,
                message,
                capability: None,
                reason: None,
                bot_id: None,
            },
        },
        csp_host,
        skip_csp,
    )
}

pub fn json_error_for_bot_opts(
    status: StatusCode,
    code: &str,
    message: &str,
    bot_id: &str,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Response<Full<Bytes>> {
    json_response_opts(
        status,
        &ErrorEnvelope {
            error: ErrorBody {
                code,
                message,
                capability: None,
                reason: None,
                bot_id: Some(bot_id),
            },
        },
        csp_host,
        skip_csp,
    )
}
