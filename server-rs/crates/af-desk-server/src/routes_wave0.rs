use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::time::Instant;

use bytes::Bytes;
use http::header::CONTENT_TYPE;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde::Serialize;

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

pub struct Wave0Context<'a> {
    pub version: &'a str,
    pub started_at: Instant,
    pub instance_id: &'a str,
    pub host_mode: HostMode,
    pub headless_host: bool,
    pub resume_handler: Option<&'a ResumeHandler>,
}

pub async fn try_handle_wave0(
    method: &Method,
    path: &str,
    ctx: &Wave0Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    if method == Method::GET && path == "/api/health" {
        let body = HealthResponse {
            ok: true,
            name: "agentflow",
            version: ctx.version.to_string(),
            uptime_sec: ctx.started_at.elapsed().as_secs_f64(),
            instance_id: ctx.instance_id.to_string(),
            host_mode: ctx.host_mode,
        };
        return Some(json_response(StatusCode::OK, &body));
    }

    if method == Method::GET && path == "/api/host/status" {
        let body = HostStatusResponse {
            mode: ctx.host_mode,
            headless_host: ctx.headless_host,
            can_resume: ctx.host_mode == HostMode::BootHold,
            instance_id: ctx.instance_id.to_string(),
        };
        return Some(json_response(StatusCode::OK, &body));
    }

    if method == Method::POST && path == "/api/host/resume" {
        if ctx.host_mode != HostMode::BootHold {
            let message = format!("Host cannot resume from mode \"{}\"", ctx.host_mode.as_str());
            return Some(json_error(
                StatusCode::CONFLICT,
                "host_resume_forbidden",
                &message,
            ));
        }
        let Some(handler) = ctx.resume_handler else {
            return Some(json_error(
                StatusCode::INTERNAL_SERVER_ERROR,
                "host_resume_unavailable",
                "Host resume handler is not configured",
            ));
        };
        return match handler().await {
            Ok(resumed) => Some(json_response(StatusCode::OK, &resumed)),
            Err(err) => Some(json_error(err.status, &err.code, &err.message)),
        };
    }

    None
}

pub fn json_response<T: Serialize>(status: StatusCode, payload: &T) -> Response<Full<Bytes>> {
    let encoded = serde_json::to_vec(payload)
        .unwrap_or_else(|_| b"{\"error\":{\"code\":\"internal\",\"message\":\"Serialization error\"}}".to_vec());
    Response::builder()
        .status(status)
        .header(CONTENT_TYPE, "application/json")
        .body(Full::new(Bytes::from(encoded)))
        .unwrap_or_else(|_| Response::new(Full::new(Bytes::new())))
}

pub fn json_error(status: StatusCode, code: &str, message: &str) -> Response<Full<Bytes>> {
    json_response(
        status,
        &ErrorEnvelope {
            error: ErrorBody { code, message },
        },
    )
}
