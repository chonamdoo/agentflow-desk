use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use af_desk_db::ProjectionReader;
use af_desk_db::write::{new_uuid, now_iso, sha256_lower_hex, write_json_atomic};
use af_redact::{
    SecretVerdict, inspect_text_for_persistence, is_sensitive_json_key,
    redact_text_secrets_untruncated_json, redacted_marker,
};
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;
use serde_json::{Value, json};
use tokio::io::AsyncReadExt;
use tokio::process::Command;

use crate::routes_batch1::parse_query_map;
use crate::routes_batch2::{Batch2Context, parse_json_body, parse_json_body_or_empty_obj};
use crate::routes_wave0::{json_error_opts, json_response_opts};

const AF_READ_TIMEOUT: Duration = Duration::from_secs(10);
const AF_WRITE_TIMEOUT: Duration = Duration::from_secs(60);
const AF_LONG_WRITE_TIMEOUT: Duration = Duration::from_secs(600);
const AF_KILL_GRACE: Duration = Duration::from_secs(2);

static AF_CALLS_LOG_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfCallKind {
    Read,
    Write,
}

impl AfCallKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
        }
    }
}

#[derive(Debug, Clone)]
pub struct AfInvokeOptions<'a> {
    pub home_dir: &'a Path,
    pub cwd: &'a Path,
    pub argv: &'a [String],
    pub kind: AfCallKind,
    pub human: bool,
    pub timeout_override: Option<Duration>,
    pub kill_grace_override: Option<Duration>,
    pub state_root_override: Option<&'a Path>,
}

#[derive(Debug, Clone)]
pub struct AfInvokeResult {
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
    pub timed_out: bool,
    pub exe: String,
}

#[derive(Debug, Clone)]
pub struct AfInvokeError {
    pub code: &'static str,
    pub message: String,
}

pub async fn handle(
    method: &Method,
    path: &str,
    ctx: &Batch2Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    if path == "/af/diagnostics" && *method == Method::GET {
        let payload = if let Ok(guard) = ctx.state.diagnostics.lock() {
            json!({
                "enabled": guard.enabled,
                "traces": guard.traces,
            })
        } else {
            json!({ "enabled": false, "traces": [] })
        };
        return Some(json_response_opts(
            StatusCode::OK,
            &payload,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/af/diagnostics/toggle" && *method == Method::POST {
        let body = match parse_json_body(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let enabled = body
            .get("enabled")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        if let Ok(mut guard) = ctx.state.diagnostics.lock() {
            guard.enabled = enabled;
        }
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "enabled": enabled }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/af/diagnostics/render" && *method == Method::POST {
        let body = match parse_json_body(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let trace = json!({
            "id": new_uuid(),
            "ts": now_iso(),
            "payload": body,
        });
        if let Ok(mut guard) = ctx.state.diagnostics.lock() {
            if guard.traces.len() >= 200 {
                guard.traces.remove(0);
            }
            guard.traces.push(trace.clone());
        }
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true, "trace": trace }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/af/diagnostics/compare" && *method == Method::POST {
        let body = match parse_json_body(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let project_id = body
            .get("projectId")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let cwd = resolve_af_project_cwd(ctx.data_dir, project_id)
            .unwrap_or_else(|| ctx.data_dir.to_path_buf());
        let res = invoke_af_with_options(AfInvokeOptions {
            home_dir: ctx.data_dir,
            cwd: &cwd,
            argv: &["board".to_string(), "--json".to_string()],
            kind: AfCallKind::Read,
            human: false,
            timeout_override: None,
            kill_grace_override: None,
            state_root_override: None,
        })
        .await;
        return Some(af_result_response(res, ctx));
    }

    if path == "/af/compositions" && *method == Method::GET {
        let dir = compositions_dir(ctx.data_dir);
        let list = list_compositions(&dir);
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "compositions": list }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/af/compositions/check" && *method == Method::POST {
        let body = match parse_json_body(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let valid = body.get("steps").and_then(Value::as_array).is_some()
            || body.get("nodes").and_then(Value::as_array).is_some()
            || body.is_object();
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ok": valid, "issues": [] }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if let Some(id) = path.strip_prefix("/af/compositions/") {
        if id.is_empty() || id.contains('/') || id.contains("..") {
            return Some(json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "Invalid composition id",
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        let dir = compositions_dir(ctx.data_dir);
        let file = dir.join(format!("{id}.json"));
        return match *method {
            Method::GET => {
                let Ok(raw) = fs::read(&file) else {
                    return Some(json_error_opts(
                        StatusCode::NOT_FOUND,
                        "composition_not_found",
                        "Composition not found",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                };
                let val: Value = serde_json::from_slice(&raw).unwrap_or(json!({}));
                let sha = sha256_lower_hex(&raw);
                Some(json_response_opts(
                    StatusCode::OK,
                    &json!({ "id": id, "sha256": sha, "composition": val }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ))
            }
            Method::PUT => {
                let body = match parse_json_body(ctx.body, ctx) {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                let expected = body.get("expectedSha256").and_then(Value::as_str);
                if let Some(exp) = expected
                    && let Ok(cur_raw) = fs::read(&file)
                {
                    let cur_sha = sha256_lower_hex(&cur_raw);
                    if cur_sha != exp {
                        return Some(json_error_opts(
                            StatusCode::CONFLICT,
                            "composition_conflict",
                            "Composition changed concurrently",
                            ctx.csp_host,
                            ctx.skip_csp,
                        ));
                    }
                }
                let content = body.get("composition").unwrap_or(&body);
                if write_json_atomic(&file, content).is_err() {
                    return Some(json_error_opts(
                        StatusCode::INTERNAL_SERVER_ERROR,
                        "write_failed",
                        "Failed to save composition",
                        ctx.csp_host,
                        ctx.skip_csp,
                    ));
                }
                let saved_raw = fs::read(&file).unwrap_or_default();
                let sha = sha256_lower_hex(&saved_raw);
                Some(json_response_opts(
                    StatusCode::OK,
                    &json!({ "id": id, "sha256": sha, "composition": content }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ))
            }
            Method::DELETE => {
                let _ = fs::remove_file(&file);
                Some(json_response_opts(
                    StatusCode::OK,
                    &json!({ "ok": true }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ))
            }
            _ => None,
        };
    }

    if path == "/af/incidents" && *method == Method::GET {
        let store = read_incidents_store(ctx.data_dir);
        return Some(json_response_opts(
            StatusCode::OK,
            &store,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if let Some(draft_id) = path.strip_prefix("/af/incidents/drafts/")
        && *method == Method::GET
    {
        let store = read_incidents_store(ctx.data_dir);
        let found = store.get("drafts").and_then(|d| d.get(draft_id)).cloned();
        return Some(match found {
            Some(v) => json_response_opts(StatusCode::OK, &v, ctx.csp_host, ctx.skip_csp),
            None => json_error_opts(
                StatusCode::NOT_FOUND,
                "draft_not_found",
                "Incident draft not found",
                ctx.csp_host,
                ctx.skip_csp,
            ),
        });
    }

    if let Some(action) = path.strip_prefix("/af/incidents/")
        && *method == Method::POST
        && matches!(
            action,
            "report"
                | "forward-diagnostic"
                | "reassign"
                | "merge"
                | "split"
                | "link"
                | "publish-config"
                | "approve"
                | "publish"
                | "evaluate-reopen"
                | "tracking"
        )
    {
        let body = match parse_json_body_or_empty_obj(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let mut store = read_incidents_store(ctx.data_dir);
        let id = body
            .get("id")
            .or_else(|| body.get("draftId"))
            .and_then(Value::as_str)
            .map(ToString::to_string)
            .unwrap_or_else(new_uuid);
        let record = json!({
            "id": id,
            "action": action,
            "updatedAt": now_iso(),
            "data": body,
        });
        if action == "tracking" {
            let mut tracking = read_json_object(&ctx.data_dir.join("af-incidents-tracking.json"));
            if let Some(obj) = tracking.as_object_mut() {
                obj.insert(id.clone(), record.clone());
            }
            let _ = write_json_atomic(&ctx.data_dir.join("af-incidents-tracking.json"), &tracking);
        }
        if let Some(drafts) = store.get_mut("drafts").and_then(Value::as_object_mut) {
            drafts.insert(id.clone(), record.clone());
        }
        let _ = write_json_atomic(&ctx.data_dir.join("af-incidents.json"), &store);
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({ "ok": true, "id": id, "record": record }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/af/retro/proposals" {
        return match *method {
            Method::GET => {
                let q = parse_query_map(ctx.raw_query);
                let project = q.get("project").cloned().unwrap_or_default();
                let cwd = resolve_af_project_cwd(ctx.data_dir, &project)
                    .unwrap_or_else(|| ctx.data_dir.to_path_buf());
                let res = invoke_af_with_options(AfInvokeOptions {
                    home_dir: ctx.data_dir,
                    cwd: &cwd,
                    argv: &["retro".to_string(), "--json".to_string()],
                    kind: AfCallKind::Read,
                    human: false,
                    timeout_override: None,
                    kill_grace_override: None,
                    state_root_override: None,
                })
                .await;
                Some(af_result_response(res, ctx))
            }
            Method::POST => {
                let body = match parse_json_body(ctx.body, ctx) {
                    Ok(v) => v,
                    Err(r) => return Some(*r),
                };
                Some(json_response_opts(
                    StatusCode::OK,
                    &json!({
                        "projectId": body.get("projectId").cloned().unwrap_or(Value::Null),
                        "proposals": [],
                    }),
                    ctx.csp_host,
                    ctx.skip_csp,
                ))
            }
            _ => None,
        };
    }

    if path == "/af/retro/incident-cohort" && *method == Method::POST {
        let body = match parse_json_body(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let tracking = read_json_object(&ctx.data_dir.join("af-incidents-tracking.json"));
        let count = tracking.as_object().map(|m| m.len()).unwrap_or(0);
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({
                "links": [],
                "input": body,
                "trackedIncidentStoreCount": count,
            }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if let Some(op) = path.strip_prefix("/af/")
        && *method == Method::POST
        && !op.is_empty()
        && !op.contains('/')
    {
        let body = match parse_json_body_or_empty_obj(ctx.body, ctx) {
            Ok(v) => v,
            Err(r) => return Some(*r),
        };
        let Some((argv, needs_project)) = build_af_op_argv(op, &body) else {
            return Some(json_error_opts(
                StatusCode::BAD_REQUEST,
                "unknown_af_op",
                &format!("Unsupported af operation: {op}"),
                ctx.csp_host,
                ctx.skip_csp,
            ));
        };
        let cwd = if needs_project {
            let pid = body.get("project").and_then(Value::as_str).unwrap_or("");
            match resolve_af_project_cwd(ctx.data_dir, pid) {
                Some(p) => p,
                None if !pid.is_empty() => PathBuf::from(pid),
                None => ctx.data_dir.to_path_buf(),
            }
        } else {
            ctx.data_dir.to_path_buf()
        };
        let kind = if matches!(op, "board" | "doctor") {
            AfCallKind::Read
        } else {
            AfCallKind::Write
        };
        let human = body.get("human").and_then(Value::as_bool).unwrap_or(false);
        let res = invoke_af_with_options(AfInvokeOptions {
            home_dir: ctx.data_dir,
            cwd: &cwd,
            argv: &argv,
            kind,
            human,
            timeout_override: None,
            kill_grace_override: None,
            state_root_override: None,
        })
        .await;
        return Some(af_result_response(res, ctx));
    }

    None
}

fn build_af_op_argv(op: &str, body: &Value) -> Option<(Vec<String>, bool)> {
    let mut args = vec![op.to_string()];
    let mut needs_project = true;
    match op {
        "hold-global" | "install" | "reconcile" | "doctor" | "board" => {
            needs_project = false;
        }
        "start" | "pm-start" | "publish" | "abort" | "pause" | "resume" | "hold" | "unhold"
        | "approve" | "decide" | "act" | "merge" | "project-add" | "project-remove" | "retro" => {}
        _ => return None,
    }
    if op == "hold" && body.get("global").and_then(Value::as_bool) == Some(true) {
        args.push("--global".to_string());
        needs_project = false;
    }
    if let Some(run) = body.get("run").and_then(Value::as_str) {
        args.push("--run".to_string());
        args.push(run.to_string());
    }
    if let Some(card) = body.get("card").and_then(Value::as_str) {
        args.push("--card".to_string());
        args.push(card.to_string());
    }
    if let Some(reason) = body.get("reason").and_then(Value::as_str) {
        args.push("--reason".to_string());
        args.push(reason.to_string());
    }
    if let Some(decision) = body.get("decision").and_then(Value::as_str) {
        args.push("--decision".to_string());
        args.push(decision.to_string());
    }
    if let Some(extra) = body.get("argv").and_then(Value::as_array) {
        for item in extra {
            if let Some(s) = item.as_str() {
                args.push(s.to_string());
            }
        }
    }
    Some((args, needs_project))
}

fn resolve_af_verb(argv: &[String]) -> Option<&str> {
    let mut i = 0usize;
    while i < argv.len() {
        let tok = argv[i].as_str();
        if tok.is_empty() || tok == "--" {
            return None;
        }
        if tok == "--project" {
            i += 2;
            continue;
        }
        if tok.starts_with('-') {
            i += 1;
            continue;
        }
        return Some(tok);
    }
    None
}

pub fn default_af_timeout(kind: AfCallKind, argv: &[String]) -> Duration {
    if kind == AfCallKind::Read {
        return AF_READ_TIMEOUT;
    }
    let verb = resolve_af_verb(argv);
    if matches!(verb, Some("start") | Some("hold-global")) {
        return AF_LONG_WRITE_TIMEOUT;
    }
    let dash_idx = argv.iter().position(|a| a == "--").unwrap_or(argv.len());
    let flag_args = &argv[..dash_idx];
    if verb == Some("hold") && flag_args.iter().any(|a| a == "--global") {
        return AF_LONG_WRITE_TIMEOUT;
    }
    AF_WRITE_TIMEOUT
}

fn verify_locked_executable(path: &Path) -> Result<(), AfInvokeError> {
    if !path.is_absolute() {
        return Err(AfInvokeError {
            code: "tools_lock_invalid",
            message: format!("Locked af path must be absolute: {}", path.display()),
        });
    }
    let lstat = fs::symlink_metadata(path).map_err(|_| AfInvokeError {
        code: "af_not_executable",
        message: format!("Locked af executable missing: {}", path.display()),
    })?;
    if lstat.file_type().is_symlink() {
        return Err(AfInvokeError {
            code: "tools_lock_invalid",
            message: format!("Locked af path must not be a symlink: {}", path.display()),
        });
    }
    if let Some(parent) = path.parent()
        && parent.file_name().and_then(|s| s.to_str()) == Some("current")
        && let Ok(pmeta) = fs::symlink_metadata(parent)
        && pmeta.file_type().is_symlink()
    {
        return Err(AfInvokeError {
            code: "tools_lock_invalid",
            message: format!(
                "Locked af parent 'current' must not be a symlink: {}",
                parent.display()
            ),
        });
    }
    let meta = fs::metadata(path).map_err(|_| AfInvokeError {
        code: "af_not_executable",
        message: format!("Locked af executable not accessible: {}", path.display()),
    })?;
    if !meta.is_file() {
        return Err(AfInvokeError {
            code: "af_not_executable",
            message: format!("Locked af path is not a regular file: {}", path.display()),
        });
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o111 == 0 {
            return Err(AfInvokeError {
                code: "af_not_executable",
                message: format!("Locked af path is not executable: {}", path.display()),
            });
        }
    }
    Ok(())
}

fn read_tools_lock_af_path(lock_file: &Path) -> Result<PathBuf, AfInvokeError> {
    let raw = fs::read_to_string(lock_file).map_err(|err| AfInvokeError {
        code: if err.kind() == std::io::ErrorKind::NotFound {
            "tools_lock_missing"
        } else {
            "tools_lock_invalid"
        },
        message: format!("Failed to read {}: {err}", lock_file.display()),
    })?;
    let val: Value = serde_json::from_str(&raw).map_err(|err| AfInvokeError {
        code: "tools_lock_invalid",
        message: format!("Invalid JSON in {}: {err}", lock_file.display()),
    })?;
    if val.get("schema").and_then(Value::as_i64) != Some(1) {
        return Err(AfInvokeError {
            code: "tools_lock_invalid",
            message: format!(
                "tools.lock.json schema must equal 1 in {}",
                lock_file.display()
            ),
        });
    }
    let af_path_str = val
        .get("af")
        .and_then(|a| a.get("path"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| AfInvokeError {
            code: "tools_lock_invalid",
            message: format!("Missing af.path in {}", lock_file.display()),
        })?;
    let af_path = PathBuf::from(af_path_str);
    verify_locked_executable(&af_path)?;
    Ok(af_path)
}

pub fn resolve_af_executable(
    home_dir: &Path,
    state_root_hint: Option<&Path>,
) -> Result<PathBuf, AfInvokeError> {
    if let Ok(explicit) = std::env::var("AF_BIN") {
        let trimmed = explicit.trim();
        if !trimmed.is_empty() {
            return Ok(PathBuf::from(trimmed));
        }
    }
    let home_lock = home_dir.join("tools.lock.json");
    if home_lock.exists() {
        return read_tools_lock_af_path(&home_lock);
    }
    if let Some(root) = state_root_hint {
        let root_lock = root.join("tools.lock.json");
        if root_lock.exists() {
            return read_tools_lock_af_path(&root_lock);
        }
    }
    if let Ok(env_root) = std::env::var("AGENT_FLOW_STATE_ROOT") {
        let trimmed = env_root.trim();
        if !trimmed.is_empty() {
            let root_lock = Path::new(trimmed).join("tools.lock.json");
            if root_lock.exists() {
                return read_tools_lock_af_path(&root_lock);
            }
        }
    }
    Err(AfInvokeError {
        code: "tools_lock_missing",
        message: format!(
            "Missing tools.lock.json at {} and AF_BIN is not set",
            home_lock.display()
        ),
    })
}

fn resolve_explicit_state_root(override_root: Option<&Path>) -> Option<PathBuf> {
    if let Some(p) = override_root
        && p.is_absolute()
    {
        return Some(p.to_path_buf());
    }
    if let Ok(raw) = std::env::var("AGENT_FLOW_STATE_ROOT") {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            let p = PathBuf::from(trimmed);
            if p.is_absolute() {
                return Some(p);
            }
        }
    }
    None
}

async fn probe_state_root_from_af(af_exe: &Path, cwd: &Path) -> Option<PathBuf> {
    let mut cmd = Command::new(af_exe);
    cmd.arg("state-root")
        .current_dir(cwd)
        .env_remove("AF_HUMAN_SURFACE")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let child = cmd.spawn().ok()?;
    let out = tokio::time::timeout(Duration::from_secs(5), child.wait_with_output())
        .await
        .ok()?
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    let val: Value = serde_json::from_str(text.trim()).ok()?;
    let resolved = val.get("resolved").and_then(Value::as_str)?.trim();
    let p = PathBuf::from(resolved);
    if p.is_absolute() { Some(p) } else { None }
}

fn is_secret_start_refusal(code: Option<i32>, stdout: &str) -> bool {
    if code != Some(2) {
        return false;
    }
    serde_json::from_str::<Value>(stdout.trim())
        .ok()
        .and_then(|v| {
            v.get("refused")
                .and_then(Value::as_str)
                .map(ToString::to_string)
        })
        .as_deref()
        == Some("secret_shaped")
}

fn is_sensitive_cli_flag(flag: &str) -> bool {
    let lower = flag.trim().to_ascii_lowercase();
    matches!(
        lower.as_str(),
        "--token"
            | "--auth-token"
            | "--api-key"
            | "--apikey"
            | "--secret"
            | "--password"
            | "--passwd"
            | "--passphrase"
            | "--credential"
    )
}

fn redact_cli_arg(arg: &str, prev_was_secret_flag: bool) -> String {
    if prev_was_secret_flag {
        return redacted_marker(arg);
    }
    if let Some((flag, val)) = arg.split_once('=')
        && flag.starts_with('-')
    {
        let key_name = flag.trim_start_matches('-').replace('-', "_");
        if is_sensitive_cli_flag(flag) || is_sensitive_json_key(&key_name) {
            return format!("{flag}={}", redacted_marker(val));
        }
    }
    let redacted = redact_text_secrets_untruncated_json(arg);
    if inspect_text_for_persistence(&redacted) != SecretVerdict::Clean {
        return redacted_marker(arg);
    }
    redacted
}

fn redact_cli_argv(argv: &[String], code: Option<i32>, stdout: &str) -> Vec<String> {
    if resolve_af_verb(argv) == Some("start") && is_secret_start_refusal(code, stdout) {
        return vec!["start".to_string(), "[redacted]".to_string()];
    }
    let mut out = Vec::with_capacity(argv.len());
    let mut prev_secret_flag = false;
    for arg in argv {
        out.push(redact_cli_arg(arg, prev_secret_flag));
        prev_secret_flag = is_sensitive_cli_flag(arg);
    }
    out
}

fn append_af_call_audit(
    home_dir: &Path,
    kind: AfCallKind,
    argv: &[String],
    exe: &str,
    code: Option<i32>,
    stdout: &str,
    human: bool,
) {
    let lock = AF_CALLS_LOG_LOCK.get_or_init(|| Mutex::new(()));
    let Ok(_guard) = lock.lock() else {
        return;
    };
    let log_path = home_dir.join("af-calls.jsonl");
    if let Some(parent) = log_path.parent() {
        let _ = fs::create_dir_all(parent);
    }
    let existing_count = fs::read_to_string(&log_path)
        .map(|s| s.lines().filter(|l| !l.is_empty()).count() as u64)
        .unwrap_or(0);
    let seq = existing_count + 1;
    let redacted_argv = redact_cli_argv(argv, code, stdout);
    let redacted_exe = redact_text_secrets_untruncated_json(exe);
    let entry = json!({
        "seq": seq,
        "kind": kind.as_str(),
        "argv": redacted_argv,
        "exe": redacted_exe,
        "code": code,
        "human": human,
    });
    if let Ok(line) = serde_json::to_string(&entry)
        && let Ok(mut f) = OpenOptions::new().create(true).append(true).open(&log_path)
    {
        let _ = writeln!(f, "{line}");
    }
}

pub async fn invoke_af_with_options(
    opts: AfInvokeOptions<'_>,
) -> Result<AfInvokeResult, AfInvokeError> {
    let explicit_root = resolve_explicit_state_root(opts.state_root_override);
    let exe_path = resolve_af_executable(opts.home_dir, explicit_root.as_deref())?;
    let exe_str = exe_path.display().to_string();
    let state_root = match explicit_root {
        Some(r) => Some(r),
        None => probe_state_root_from_af(&exe_path, opts.cwd).await,
    };

    let mut cmd = Command::new(&exe_path);
    cmd.args(opts.argv)
        .current_dir(opts.cwd)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    if let Some(ref root) = state_root {
        cmd.env("AGENT_FLOW_STATE_ROOT", root);
    }
    if opts.human {
        cmd.env("AF_HUMAN_SURFACE", "1");
    } else {
        cmd.env_remove("AF_HUMAN_SURFACE");
    }

    let mut child = cmd.spawn().map_err(|err| AfInvokeError {
        code: "af_invoke_failed",
        message: format!("Failed to invoke {exe_str}: {err}"),
    })?;

    let mut stdout_pipe = child.stdout.take();
    let mut stderr_pipe = child.stderr.take();
    let stdout_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        if let Some(ref mut pipe) = stdout_pipe {
            let _ = pipe.read_to_end(&mut buf).await;
        }
        String::from_utf8_lossy(&buf).into_owned()
    });
    let stderr_task = tokio::spawn(async move {
        let mut buf = Vec::new();
        if let Some(ref mut pipe) = stderr_pipe {
            let _ = pipe.read_to_end(&mut buf).await;
        }
        String::from_utf8_lossy(&buf).into_owned()
    });

    let timeout_dur = opts
        .timeout_override
        .unwrap_or_else(|| default_af_timeout(opts.kind, opts.argv));
    let kill_grace = opts.kill_grace_override.unwrap_or(AF_KILL_GRACE);

    let (code, timed_out) = match tokio::time::timeout(timeout_dur, child.wait()).await {
        Ok(Ok(status)) => (status.code(), false),
        Ok(Err(err)) => {
            return Err(AfInvokeError {
                code: "af_invoke_failed",
                message: format!("af process error: {err}"),
            });
        }
        Err(_) => {
            if let Some(pid) = child.id() {
                let _ = Command::new("kill")
                    .args(["-TERM", &pid.to_string()])
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .status()
                    .await;
            }
            match tokio::time::timeout(kill_grace, child.wait()).await {
                Ok(Ok(status)) => (status.code(), true),
                _ => {
                    let _ = child.kill().await;
                    let status = child.wait().await.ok();
                    (status.and_then(|s| s.code()), true)
                }
            }
        }
    };

    let stdout = stdout_task.await.unwrap_or_default();
    let stderr = if timed_out {
        let collected = stderr_task.await.unwrap_or_default();
        if collected.is_empty() {
            "Timed out".to_string()
        } else {
            collected
        }
    } else {
        stderr_task.await.unwrap_or_default()
    };

    append_af_call_audit(
        opts.home_dir,
        opts.kind,
        opts.argv,
        &exe_str,
        code,
        &stdout,
        opts.human,
    );

    Ok(AfInvokeResult {
        code,
        stdout,
        stderr,
        timed_out,
        exe: exe_str,
    })
}

fn af_result_response(
    res: Result<AfInvokeResult, AfInvokeError>,
    ctx: &Batch2Context<'_>,
) -> Response<Full<Bytes>> {
    match res {
        Ok(out) => {
            let status = if out.timed_out {
                StatusCode::GATEWAY_TIMEOUT
            } else {
                StatusCode::OK
            };
            json_response_opts(
                status,
                &json!({
                    "code": out.code,
                    "stdout": out.stdout,
                    "stderr": out.stderr,
                    "timedOut": out.timed_out,
                }),
                ctx.csp_host,
                ctx.skip_csp,
            )
        }
        Err(err) => json_error_opts(
            StatusCode::BAD_GATEWAY,
            err.code,
            &err.message,
            ctx.csp_host,
            ctx.skip_csp,
        ),
    }
}

fn resolve_af_project_cwd(data_dir: &Path, project_id: &str) -> Option<PathBuf> {
    if project_id.is_empty() {
        return None;
    }
    let reader = ProjectionReader::for_data_dir(data_dir);
    let conn = reader.open_readonly()?;
    let path: Option<String> = conn
        .query_row(
            "SELECT path FROM projects WHERE id = ?1 LIMIT 1",
            [project_id],
            |r| r.get(0),
        )
        .ok();
    path.map(PathBuf::from).filter(|p| p.is_dir())
}

fn compositions_dir(data_dir: &Path) -> PathBuf {
    data_dir.join("compositions")
}

fn list_compositions(dir: &Path) -> Vec<Value> {
    let mut out = Vec::new();
    let Ok(rd) = fs::read_dir(dir) else {
        return out;
    };
    for entry in rd.flatten() {
        let p = entry.path();
        if p.extension().and_then(|s| s.to_str()) == Some("json")
            && let Some(id) = p.file_stem().and_then(|s| s.to_str())
            && let Ok(raw) = fs::read(&p)
        {
            let val: Value = serde_json::from_slice(&raw).unwrap_or(json!({}));
            out.push(json!({
                "id": id,
                "sha256": sha256_lower_hex(&raw),
                "composition": val,
            }));
        }
    }
    out
}

fn read_json_object(path: &Path) -> Value {
    if let Ok(raw) = fs::read_to_string(path)
        && let Ok(val) = serde_json::from_str::<Value>(&raw)
        && val.is_object()
    {
        return val;
    }
    json!({})
}

fn read_incidents_store(data_dir: &Path) -> Value {
    let path = data_dir.join("af-incidents.json");
    if let Ok(raw) = fs::read_to_string(path)
        && let Ok(val) = serde_json::from_str::<Value>(&raw)
        && val.is_object()
    {
        return val;
    }
    json!({ "incidents": [], "drafts": {} })
}
