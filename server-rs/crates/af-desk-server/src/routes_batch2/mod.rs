pub mod af_cli;
pub mod automations_github_qa;
pub mod network_mobile_config;
pub mod projects_settings;
pub mod providers_secrets;

use std::collections::HashMap;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use af_desk_db::DeskDb;
use af_desk_db::write::new_uuid;
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::Value;

use crate::routes_batch1::Batch1Context;
use crate::routes_wave0::{HostRuntimeState, json_error_opts};

const GRANT_TTL: Duration = Duration::from_secs(60);

#[derive(Default)]
pub struct DiagnosticsState {
    pub enabled: bool,
    pub traces: Vec<Value>,
}

#[derive(Default)]
pub struct Batch2State {
    pub remote_image_grants: Mutex<HashMap<String, (String, Instant)>>,
    pub ws_tickets: Mutex<HashMap<String, Instant>>,
    pub diagnostics: Mutex<DiagnosticsState>,
}

impl Batch2State {
    pub fn issue_remote_image_grant(&self, url: String) -> String {
        let id = new_uuid();
        let now = Instant::now();
        if let Ok(mut map) = self.remote_image_grants.lock() {
            map.retain(|_, (_, exp)| *exp > now);
            map.insert(id.clone(), (url, now + GRANT_TTL));
        }
        id
    }

    pub fn take_remote_image_grant(&self, id: &str) -> Option<String> {
        let now = Instant::now();
        let mut map = self.remote_image_grants.lock().ok()?;
        map.retain(|_, (_, exp)| *exp > now);
        map.remove(id).map(|(url, _)| url)
    }

    pub fn issue_ws_ticket(&self) -> String {
        let ticket = new_uuid();
        let now = Instant::now();
        if let Ok(mut map) = self.ws_tickets.lock() {
            map.retain(|_, exp| *exp > now);
            map.insert(ticket.clone(), now + GRANT_TTL);
        }
        ticket
    }

    pub fn take_ws_ticket(&self, ticket: &str) -> bool {
        let now = Instant::now();
        let Ok(mut map) = self.ws_tickets.lock() else {
            return false;
        };
        map.retain(|_, exp| *exp > now);
        map.remove(ticket).is_some()
    }
}

pub struct Batch2Context<'a> {
    pub db: &'a Arc<DeskDb>,
    pub state: &'a Arc<Batch2State>,
    pub data_dir: &'a Path,
    pub host_state: &'a HostRuntimeState,
    pub install_token: &'a str,
    pub version: &'a str,
    pub port: u16,
    pub csp_host: Option<&'a str>,
    pub skip_csp: bool,
    pub raw_query: Option<&'a str>,
    pub body: &'a [u8],
}

impl<'a> Batch2Context<'a> {
    pub fn as_batch1(&self) -> Batch1Context<'a> {
        Batch1Context {
            db: self.db,
            data_dir: self.data_dir,
            version: self.version,
            started_at: Instant::now(),
            host_state: self.host_state,
            csp_host: self.csp_host,
            skip_csp: self.skip_csp,
            host_mode: self.host_state.current_mode(),
            raw_query: self.raw_query,
        }
    }
}

pub fn parse_json_body(
    body: &[u8],
    ctx: &Batch2Context<'_>,
) -> Result<Value, Box<Response<Full<Bytes>>>> {
    if body.is_empty() {
        return Err(Box::new(json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Expected JSON request body",
            ctx.csp_host,
            ctx.skip_csp,
        )));
    }
    match serde_json::from_slice::<Value>(body) {
        Ok(val) => Ok(val),
        Err(err) => Err(Box::new(json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_json",
            &format!("Invalid JSON: {err}"),
            ctx.csp_host,
            ctx.skip_csp,
        ))),
    }
}

pub fn parse_json_body_or_empty_obj(
    body: &[u8],
    ctx: &Batch2Context<'_>,
) -> Result<Value, Box<Response<Full<Bytes>>>> {
    if body.is_empty() {
        return Ok(Value::Object(Default::default()));
    }
    parse_json_body(body, ctx)
}

pub async fn try_handle_batch2(
    method: &Method,
    decoded_path: &str,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    let trimmed = decoded_path.strip_prefix("/api")?;

    if trimmed.starts_with("/af/") || trimmed == "/af" {
        return af_cli::handle(method, trimmed, ctx).await;
    }
    if trimmed == "/projects"
        || trimmed.starts_with("/projects/")
            && !trimmed.contains("/automations")
            && !trimmed.contains("/github")
        || trimmed == "/settings"
        || trimmed == "/shutdown"
        || trimmed == "/files"
        || trimmed == "/files/walkthrough"
    {
        return projects_settings::handle(method, trimmed, ctx).await;
    }
    if trimmed.starts_with("/provider-accounts")
        || trimmed.starts_with("/providers")
        || trimmed.starts_with("/setup")
        || trimmed.starts_with("/secrets")
        || trimmed.starts_with("/updates")
    {
        return providers_secrets::handle(method, trimmed, ctx).await;
    }
    if trimmed.starts_with("/network")
        || trimmed.starts_with("/auth")
        || trimmed.starts_with("/mobile")
        || trimmed.starts_with("/agent-config")
        || trimmed.ends_with("/agent-config/loaded")
        || trimmed.starts_with("/mcp-marketplace")
    {
        return network_mobile_config::handle(method, trimmed, ctx).await;
    }
    automations_github_qa::handle(method, trimmed, ctx).await
}
