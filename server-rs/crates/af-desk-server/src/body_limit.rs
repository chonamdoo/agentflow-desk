use http::Method;

pub const DEFAULT_API_BODY_LIMIT_BYTES: usize = 1024 * 1024;
pub const AUTOMATION_IMPORT_BODY_LIMIT_BYTES: usize = 2 * 1024 * 1024;
pub const FILE_WRITE_BODY_LIMIT_BYTES: usize = 4 * 1024 * 1024;
pub const QA_ARTIFACT_UPLOAD_BODY_LIMIT_BYTES: usize = 20 * 1024 * 1024;
pub const BOT_ATTACHMENT_API_BODY_LIMIT_BYTES: usize = 20 * 1024 * 1024;
pub const AUDIO_UPLOAD_BODY_LIMIT_BYTES: usize = 27 * 1024 * 1024;
pub const ATTACHMENT_API_BODY_LIMIT_BYTES: usize = 64 * 1024 * 1024;

pub fn resolve_request_body_limit(method: &Method, decoded_path: &str) -> usize {
    if !decoded_path.starts_with("/api/") && decoded_path != "/api" {
        return ATTACHMENT_API_BODY_LIMIT_BYTES;
    }
    resolve_api_body_limit(method, decoded_path)
}

pub fn resolve_api_body_limit(method: &Method, pathname: &str) -> usize {
    let trimmed = pathname.strip_suffix('/').unwrap_or(pathname);
    let normalized = if trimmed == "/api" || trimmed.starts_with("/api/") {
        trimmed.to_string()
    } else if trimmed.starts_with('/') {
        format!("/api{trimmed}")
    } else {
        format!("/api/{trimmed}")
    };

    let Some(rest) = normalized.strip_prefix("/api/") else {
        return DEFAULT_API_BODY_LIMIT_BYTES;
    };
    let segments: Vec<&str> = rest.split('/').collect();
    if segments.iter().any(|s| s.is_empty()) {
        return DEFAULT_API_BODY_LIMIT_BYTES;
    }

    if *method == Method::POST && segments.as_slice() == ["stt"] {
        return AUDIO_UPLOAD_BODY_LIMIT_BYTES;
    }

    if *method == Method::PUT
        && matches!(
            segments.as_slice(),
            ["qa-node", "jobs", _, _, _, "artifacts", _]
        )
    {
        return QA_ARTIFACT_UPLOAD_BODY_LIMIT_BYTES;
    }

    if (*method == Method::PUT
        && matches!(segments.as_slice(), ["files"] | ["agent-config", "file"]))
        || (*method == Method::POST
            && matches!(segments.as_slice(), ["agent-config", "file" | "diff"]))
    {
        return FILE_WRITE_BODY_LIMIT_BYTES;
    }

    if *method == Method::POST
        && matches!(
            segments.as_slice(),
            ["automations", "import"] | ["automations", "import", "preview"]
        )
    {
        return AUTOMATION_IMPORT_BODY_LIMIT_BYTES;
    }

    if *method == Method::POST
        && matches!(
            segments.as_slice(),
            ["bots", _, "messages"] | ["bots", "rooms", _, "messages"]
        )
    {
        return BOT_ATTACHMENT_API_BODY_LIMIT_BYTES;
    }

    let is_attachment_route = (*method == Method::POST
        && matches!(
            segments.as_slice(),
            ["sessions"]
                | ["sessions", _, "messages"]
                | ["sessions", _, "steer"]
                | ["orchestration", "orchestrator", "messages"]
                | ["orchestration", "projects", _, "pm", "messages"]
        ))
        || (*method == Method::PATCH && matches!(segments.as_slice(), ["sessions", _, "queue", _]));

    if is_attachment_route {
        return ATTACHMENT_API_BODY_LIMIT_BYTES;
    }

    DEFAULT_API_BODY_LIMIT_BYTES
}
