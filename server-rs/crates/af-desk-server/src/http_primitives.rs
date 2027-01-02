use std::collections::BTreeMap;
use std::fs;
use std::net::{IpAddr, ToSocketAddrs};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use af_desk_db::{DbError, DeskDb, InboxItemRecord};
use bytes::Bytes;
use http::StatusCode;
use http::header::{CACHE_CONTROL, HeaderValue};
use http_body_util::Full;
use hyper::Response;
use serde_json::Value;
use url::{Host, Url};

use crate::routes_wave0::{json_error_for_bot_opts, json_error_opts};

pub const AF_INBOX_ID_PREFIX: &str = "af:";

pub const SCOPE_MOBILE_STANDARD: &str = "mobile:standard";
pub const SCOPE_MOBILE_READONLY: &str = "mobile:readonly";
pub const SCOPE_QA_NODE: &str = "qa:node";

pub trait AfAttachReadView: Send + Sync {
    fn attach_state(&self) -> serde_json::Value;
    fn computed_inbox(&self, project_id: Option<&str>) -> Vec<InboxItemRecord>;
    fn versioned_inbox(&self) -> (Vec<InboxItemRecord>, serde_json::Value);
    fn snapshot_state_digest(&self) -> Option<String> {
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedMobileSession {
    pub session_id: String,
    pub label: String,
    pub scope: String,
    pub bound_host: String,
    pub node_id: Option<String>,
    pub allowed_project_ids: Vec<String>,
    pub project_scope_restricted: bool,
    pub allowed_platforms: Vec<String>,
}

impl VerifiedMobileSession {
    pub fn project_scope(&self) -> crate::recall_scope::RecallProjectScope {
        if self.project_scope_restricted || !self.allowed_project_ids.is_empty() {
            crate::recall_scope::RecallProjectScope::Projects(self.allowed_project_ids.clone())
        } else {
            crate::recall_scope::RecallProjectScope::Unrestricted
        }
    }
}

pub fn is_valid_mobile_scope(scope: &str) -> bool {
    matches!(scope, SCOPE_MOBILE_STANDARD | SCOPE_MOBILE_READONLY)
}

pub fn is_owner_approval_actor(actor: &str) -> bool {
    actor.starts_with("desktop_owner:") || actor.starts_with("ssh_attach:")
}

pub fn with_no_store(mut resp: Response<Full<Bytes>>) -> Response<Full<Bytes>> {
    resp.headers_mut()
        .insert(CACHE_CONTROL, HeaderValue::from_static("no-store"));
    resp
}

pub fn parse_query_map(raw_query: Option<&str>) -> BTreeMap<String, String> {
    let mut map = BTreeMap::new();
    let Some(q) = raw_query else {
        return map;
    };
    for (k, v) in url::form_urlencoded::parse(q.as_bytes()) {
        map.insert(k.into_owned(), v.into_owned());
    }
    map
}

pub fn db_error_response_opts(
    err: DbError,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Response<Full<Bytes>> {
    match err {
        DbError::NotFound { code, message } => {
            json_error_opts(StatusCode::NOT_FOUND, code, &message, csp_host, skip_csp)
        }
        DbError::InvalidInput { code, message } if code == "invariant_violation" => {
            json_error_opts(
                StatusCode::UNPROCESSABLE_ENTITY,
                code,
                &message,
                csp_host,
                skip_csp,
            )
        }
        DbError::InvalidInput { code, message } if code == "attachment_too_large" => {
            json_error_opts(
                StatusCode::PAYLOAD_TOO_LARGE,
                code,
                &message,
                csp_host,
                skip_csp,
            )
        }
        DbError::InvalidInput { code, message } => {
            json_error_opts(StatusCode::BAD_REQUEST, code, &message, csp_host, skip_csp)
        }
        DbError::Conflict { code, message } if code == "worktree_inspection_failed" => {
            json_error_opts(
                StatusCode::SERVICE_UNAVAILABLE,
                code,
                &message,
                csp_host,
                skip_csp,
            )
        }
        DbError::Conflict { code, message } => {
            json_error_opts(StatusCode::CONFLICT, code, &message, csp_host, skip_csp)
        }
        DbError::Forbidden { code, message } => {
            json_error_opts(StatusCode::FORBIDDEN, code, &message, csp_host, skip_csp)
        }
        DbError::ForbiddenForBot {
            code,
            message,
            bot_id,
        } => json_error_for_bot_opts(
            StatusCode::FORBIDDEN,
            code,
            &message,
            &bot_id,
            csp_host,
            skip_csp,
        ),
        DbError::Gone { code, message } => {
            json_error_opts(StatusCode::GONE, code, &message, csp_host, skip_csp)
        }
        DbError::InsufficientStorage { code, message } => json_error_opts(
            StatusCode::INSUFFICIENT_STORAGE,
            code,
            &message,
            csp_host,
            skip_csp,
        ),
        DbError::CapabilityUnavailable {
            capability,
            reason,
            message,
        } => crate::capability::unavailable_response_with_message(
            capability, reason, &message, csp_host, skip_csp,
        ),
        other => json_error_opts(
            StatusCode::INTERNAL_SERVER_ERROR,
            "database_error",
            &other.to_string(),
            csp_host,
            skip_csp,
        ),
    }
}

pub async fn run_db<T, F>(db: &Arc<DeskDb>, f: F) -> Result<T, DbError>
where
    T: Send + 'static,
    F: FnOnce(&DeskDb) -> Result<T, DbError> + Send + 'static,
{
    let db_clone = Arc::clone(db);
    tokio::task::spawn_blocking(move || f(&db_clone))
        .await
        .map_err(|err| DbError::Io(std::io::Error::other(err.to_string())))?
}

pub fn resolve_contained_path(root: &Path, rel: &str) -> Result<PathBuf, (&'static str, String)> {
    let canon_root = fs::canonicalize(root).map_err(|_| {
        (
            "folder_not_found",
            format!("Folder not found: {}", root.display()),
        )
    })?;
    let rel_path = Path::new(rel.trim_start_matches(['/', '\\']));
    let mut joined = canon_root.clone();
    for comp in rel_path.components() {
        match comp {
            Component::Normal(seg) => joined.push(seg),
            Component::CurDir => {}
            Component::ParentDir | Component::RootDir | Component::Prefix(_) => {
                return Err(("invalid_path", "Path escapes root directory".to_string()));
            }
        }
    }
    if joined.exists() {
        let canon_target = fs::canonicalize(&joined)
            .map_err(|_| ("file_not_found", "No such file".to_string()))?;
        if !canon_target.starts_with(&canon_root) {
            return Err(("invalid_path", "Path escapes root directory".to_string()));
        }
        Ok(canon_target)
    } else {
        Ok(joined)
    }
}

pub fn parse_json_body_opts(
    body: &[u8],
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Result<Value, Box<Response<Full<Bytes>>>> {
    if body.is_empty() {
        return Err(Box::new(json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Expected JSON request body",
            csp_host,
            skip_csp,
        )));
    }
    match serde_json::from_slice::<Value>(body) {
        Ok(val) => Ok(val),
        Err(err) => Err(Box::new(json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_json",
            &format!("Invalid JSON: {err}"),
            csp_host,
            skip_csp,
        ))),
    }
}

pub fn parse_json_body_or_empty_obj_opts(
    body: &[u8],
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Result<Value, Box<Response<Full<Bytes>>>> {
    if body.is_empty() {
        return Ok(Value::Object(Default::default()));
    }
    parse_json_body_opts(body, csp_host, skip_csp)
}

pub fn is_forbidden_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_multicast()
                || v4.is_broadcast()
                || (v4.octets()[0] == 100 && (v4.octets()[1] & 0b1100_0000) == 64)
                || v4.octets()[0] == 0
                || (v4.octets()[0] == 198 && (v4.octets()[1] & 0xfe) == 18)
                || v4.octets()[0] >= 240
        }
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_forbidden_ip(IpAddr::V4(mapped));
            }
            let segs = v6.segments();
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (segs[0] & 0xfe00) == 0xfc00
                || (segs[0] & 0xffc0) == 0xfe80
                || (segs[0] == 0x64 && segs[1] == 0xff9b && segs[2..6].iter().all(|s| *s == 0))
                || (segs[0] == 0x64 && segs[1] == 0xff9b && segs[2] == 1)
                || segs[0] == 0x2002
        }
    }
}

pub fn validate_ssrf_remote_image_url(raw: &str) -> Result<(), String> {
    let parsed = Url::parse(raw).map_err(|_| "Invalid URL".to_string())?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err("Only http and https URLs are allowed".to_string());
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err("Credentials in image URL are not allowed".to_string());
    }
    let Some(host) = parsed.host() else {
        return Err("URL missing host".to_string());
    };
    match host {
        Host::Ipv4(v4) => {
            if is_forbidden_ip(IpAddr::V4(v4)) {
                return Err("Blocked private/loopback IPv4 host".to_string());
            }
        }
        Host::Ipv6(v6) => {
            if is_forbidden_ip(IpAddr::V6(v6)) {
                return Err("Blocked private/loopback IPv6 host".to_string());
            }
        }
        Host::Domain(dom) => {
            let lower = dom.trim_end_matches('.').to_ascii_lowercase();
            if lower == "localhost"
                || lower.ends_with(".localhost")
                || lower.ends_with(".local")
                || lower.ends_with(".internal")
            {
                return Err("Blocked local hostname".to_string());
            }
            let port = parsed.port_or_known_default().unwrap_or(443);
            if let Ok(addrs) = (dom, port).to_socket_addrs() {
                for sa in addrs {
                    if is_forbidden_ip(sa.ip()) {
                        return Err("Blocked resolved private/loopback IP".to_string());
                    }
                }
            }
        }
    }
    Ok(())
}

pub struct RouteRequest<'a> {
    pub db: &'a std::sync::Arc<af_desk_db::DeskDb>,
    pub realtime: &'a std::sync::Arc<crate::event_hub::Batch4State>,
    pub data_dir: &'a std::path::Path,
    pub host_state: &'a crate::routes_wave0::HostRuntimeState,
    pub actor: &'a str,
    pub body: &'a [u8],
    pub raw_query: Option<&'a str>,
    pub csp_host: Option<&'a str>,
    pub skip_csp: bool,
}

impl RouteRequest<'_> {
    pub fn parse_json(&self) -> Result<serde_json::Value, Box<Response<Full<Bytes>>>> {
        parse_json_body_opts(self.body, self.csp_host, self.skip_csp)
    }

    pub fn parse_json_or_empty(&self) -> Result<serde_json::Value, Box<Response<Full<Bytes>>>> {
        parse_json_body_or_empty_obj_opts(self.body, self.csp_host, self.skip_csp)
    }

    pub fn err(&self, status: http::StatusCode, code: &str, msg: &str) -> Response<Full<Bytes>> {
        crate::routes_wave0::json_error_opts(status, code, msg, self.csp_host, self.skip_csp)
    }

    pub fn db_error(&self, err: af_desk_db::DbError) -> Response<Full<Bytes>> {
        db_error_response_opts(err, self.csp_host, self.skip_csp)
    }
}
