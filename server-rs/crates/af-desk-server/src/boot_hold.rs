use bytes::Bytes;
use http::StatusCode;
use http_body_util::Full;
use hyper::Response;

use crate::routes_wave0::json_error_opts;

pub fn is_boot_hold_blocked_start_path(method: &str, path: &str) -> bool {
    let is_post = method.eq_ignore_ascii_case("POST");
    let is_put = method.eq_ignore_ascii_case("PUT");
    if !is_post && !is_put {
        return false;
    }

    let normalized = path
        .strip_prefix("/api")
        .filter(|rest| rest.starts_with('/'))
        .unwrap_or(path);

    if is_put {
        let Some(rest) = normalized.strip_prefix('/') else {
            return false;
        };
        let segments: Vec<&str> = rest.split('/').collect();
        if segments.iter().any(|segment| segment.is_empty()) {
            return false;
        }
        return matches!(segments.as_slice(), ["projects", _, "autonomy"]);
    }

    if normalized == "/sessions" || normalized == "/sessions/" {
        return true;
    }
    if normalized == "/af/start" || normalized == "/af/publish" {
        return true;
    }
    if normalized == "/bots/tickets/dispatch" {
        return true;
    }
    if normalized == "/bots/workflows" || normalized == "/bots/watches" {
        return true;
    }

    let Some(rest) = normalized.strip_prefix('/') else {
        return false;
    };
    let segments: Vec<&str> = rest.split('/').collect();
    if segments.iter().any(|segment| segment.is_empty()) {
        return false;
    }

    matches!(
        segments.as_slice(),
        ["automations", _, "run"]
            | ["projects", _, "factory", "tick" | "scout" | "admit" | "resume"]
            | [
                "sessions",
                _,
                "fork" | "handoff" | "review" | "side-chat" | "messages" | "compact",
            ]
            | ["sessions", _, "queue", _, "send-now"]
            | ["bots", _, "runs" | "messages"]
            | ["bots", _, "routines" | "workflows", _, "run"]
            | ["bots", _, "approvals", _, "execute"]
            | ["orchestration", "orchestrator"]
            | ["orchestration", "orchestrator", "messages" | "start-fresh"]
            | ["orchestration", "home", "project-request"]
            | ["orchestration", "projects", _, "pm"]
            | [
                "orchestration",
                "projects",
                _,
                "pm",
                "messages" | "start-fresh"
            ]
    )
}

pub fn boot_hold_response(csp_host: Option<&str>, skip_csp: bool) -> Response<Full<Bytes>> {
    json_error_opts(
        StatusCode::CONFLICT,
        "host_boot_hold",
        "Host is in boot-hold mode; resume the host before starting new work.",
        csp_host,
        skip_csp,
    )
}
