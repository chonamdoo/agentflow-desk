use std::collections::BTreeMap;
use std::fs;
use std::future::Future;
use std::path::{Component, Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use af_desk_db::{
    ArtifactRecord, DbError, DeskDb, is_provider_disabled, normalize_provider_id,
    read_disabled_providers, read_settings_json,
};
use af_protocol::image_engines::ImageEngine;
use af_protocol::is_executable_file;
use af_redact::redact_sensitive_text_untruncated;
use bytes::Bytes;
use chrono::{DateTime, Local};
use http::StatusCode;
use http::header::{CACHE_CONTROL, CONTENT_DISPOSITION, CONTENT_LENGTH, CONTENT_TYPE};
use http_body_util::Full;
use hyper::Response;
use serde::Serialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::registry::Registry;
use crate::approved_recall::RecallProjectScope;
use crate::artifact_security::{
    content_disposition_header, normalize_mime_type, safe_inline_content_type,
    with_sandboxed_artifact_headers,
};
use crate::html_preview::{HtmlResultPreview, MAX_HTML_PREVIEW_BYTES, build_html_result_preview};
use crate::http_primitives::with_no_store;
pub use crate::incident_store::{
    IncidentHttpError, foreign_incident_ids, load_incidents_store_strict,
};
pub use crate::mobile_project_scope::record_in_scope;
use crate::provider_secrets_store::{
    account_probe_status, account_secret_configured, has_configured_secret,
};
use crate::providers::SupportedProvider;
use crate::routes_batch1::{
    Batch1Context, db_error_response, parse_query_map, resolve_contained_path, run_db,
};
use crate::routes_wave0::{json_error_opts, json_response_opts};
pub use crate::setup_status::{SetupProbeEnv, find_executable};

const MAX_DIR_ENTRIES: usize = 2_000;
const DOCKER_DETECT_TIMEOUT: Duration = Duration::from_secs(3);
const MAX_DOCKER_DETAIL_CHARS: usize = 200;
const MAX_DOCKER_VERSION_CHARS: usize = 64;
const DOCKER_INSTALL_FIX: &str = "Docker Desktop 또는 Docker Engine을 설치하세요";
const DOCKER_START_FIX: &str = "Docker Desktop 또는 Docker 서비스를 시작한 뒤 다시 시도하세요";
const DOCKER_UNSUPPORTED_RUNTIME_REASON: &str =
    "Docker가 감지됐지만 컨테이너 실행은 아직 지원하지 않습니다";
const DOCKER_ISOLATED_PASSTHROUGH_KEYS: &[&str] = &[
    "NO_PROXY",
    "no_proxy",
    "HTTP_PROXY",
    "HTTPS_PROXY",
    "ALL_PROXY",
    "http_proxy",
    "https_proxy",
    "all_proxy",
    "TMPDIR",
    "LANG",
    "LC_ALL",
];

#[derive(Debug, Clone, PartialEq, Eq)]
struct DockerBackendStatus {
    available: bool,
    code: &'static str,
    version: Option<String>,
    reason: Option<String>,
    fix: Option<String>,
}

impl DockerBackendStatus {
    fn into_backend_json(self) -> Value {
        json!({
            "id": "docker",
            "backend": "docker",
            "available": self.available,
            "code": self.code,
            "version": self.version,
            "label": "Docker",
            "reason": self.reason,
            "fix": self.fix,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct DockerProbeLaunch {
    program: PathBuf,
    timeout: Duration,
    path: String,
    home: PathBuf,
    isolated: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum DockerProbeOutcome {
    Exited {
        code: Option<i32>,
        stdout: String,
        stderr: String,
    },
    TimedOut,
    SpawnError(String),
}

fn sanitize_docker_detail(raw: &str) -> String {
    let first_line = raw
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())
        .unwrap_or("");
    let redacted = redact_sensitive_text_untruncated(first_line);
    if redacted.chars().count() <= MAX_DOCKER_DETAIL_CHARS {
        redacted
    } else {
        let mut out: String = redacted.chars().take(MAX_DOCKER_DETAIL_CHARS).collect();
        out.push('…');
        out
    }
}

fn parse_docker_server_version(stdout: &str) -> Option<String> {
    let candidate = stdout
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())?;
    if candidate.len() > MAX_DOCKER_VERSION_CHARS
        || !candidate.as_bytes().first().is_some_and(u8::is_ascii_digit)
        || !candidate.contains('.')
        || !candidate
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'+' | b'_'))
    {
        return None;
    }
    let redacted = redact_sensitive_text_untruncated(candidate);
    (redacted == candidate).then_some(redacted)
}

fn effective_probe_search_path(env: &SetupProbeEnv) -> String {
    if !env.use_enriched_home_dirs {
        return env.path.clone();
    }
    let sys_refs: Vec<&Path> = env.system_dirs.iter().map(PathBuf::as_path).collect();
    crate::providers::drivers::build_enriched_path_with_system_dirs(
        Some(&env.home),
        Some(&env.path),
        &sys_refs,
    )
}

fn is_isolated_docker_passthrough_env_key(key: &str) -> bool {
    DOCKER_ISOLATED_PASSTHROUGH_KEYS.contains(&key)
}

fn apply_docker_probe_env(cmd: &mut tokio::process::Command, launch: &DockerProbeLaunch) {
    if launch.isolated {
        cmd.env_clear();
        for (key, value) in std::env::vars() {
            if is_isolated_docker_passthrough_env_key(&key) {
                cmd.env(key, value);
            }
        }
    }
    crate::publish_credential::strip_publish_credential_env_with_isolation(cmd, launch.isolated);
    cmd.env_remove(crate::config::TOKEN_ENV_VAR);
    cmd.env("PATH", &launch.path).env("HOME", &launch.home);
}

fn is_docker_daemon_unreachable(stderr: &str, stdout: &str) -> bool {
    let combined = format!("{stderr}\n{stdout}").to_ascii_lowercase();
    [
        "cannot connect to the docker daemon",
        "is the docker daemon running",
        "docker.sock",
        "dial unix",
        "connection refused",
        "daemon is not running",
        "failed to connect to the docker api",
        "docker engine is not running",
        "pipe/docker",
    ]
    .iter()
    .any(|needle| combined.contains(needle))
}

fn classify_docker_probe_outcome(outcome: DockerProbeOutcome) -> DockerBackendStatus {
    match outcome {
        DockerProbeOutcome::TimedOut => DockerBackendStatus {
            available: false,
            code: "daemon_down",
            version: None,
            reason: Some("Docker 데몬 응답이 시간 초과되었습니다".to_string()),
            fix: Some(DOCKER_START_FIX.to_string()),
        },
        DockerProbeOutcome::SpawnError(err) => DockerBackendStatus {
            available: false,
            code: "detect_failed",
            version: None,
            reason: Some(format!(
                "Docker 상태를 확인하지 못했습니다: {}",
                sanitize_docker_detail(&err)
            )),
            fix: None,
        },
        DockerProbeOutcome::Exited {
            code: Some(0),
            stdout,
            ..
        } => match parse_docker_server_version(&stdout) {
            Some(version) => DockerBackendStatus {
                available: false,
                code: "detect_failed",
                version: Some(version),
                reason: Some(DOCKER_UNSUPPORTED_RUNTIME_REASON.to_string()),
                fix: None,
            },
            None => DockerBackendStatus {
                available: false,
                code: "detect_failed",
                version: None,
                reason: Some("Docker 서버 버전을 확인하지 못했습니다".to_string()),
                fix: Some(DOCKER_START_FIX.to_string()),
            },
        },
        DockerProbeOutcome::Exited {
            code,
            stdout,
            stderr,
        } => {
            if is_docker_daemon_unreachable(&stderr, &stdout) {
                return DockerBackendStatus {
                    available: false,
                    code: "daemon_down",
                    version: None,
                    reason: Some("Docker 데몬에 연결할 수 없습니다".to_string()),
                    fix: Some(DOCKER_START_FIX.to_string()),
                };
            }
            let detail = sanitize_docker_detail(if stderr.trim().is_empty() {
                &stdout
            } else {
                &stderr
            });
            let reason = if !detail.is_empty() {
                format!("Docker 상태를 확인하지 못했습니다: {detail}")
            } else if let Some(exit) = code {
                format!("Docker 상태 확인이 종료 코드 {exit}(으)로 실패했습니다")
            } else {
                "Docker 상태를 확인하지 못했습니다".to_string()
            };
            DockerBackendStatus {
                available: false,
                code: "detect_failed",
                version: None,
                reason: Some(reason),
                fix: None,
            }
        }
    }
}

async fn run_docker_version_probe(launch: DockerProbeLaunch) -> DockerProbeOutcome {
    let mut cmd = tokio::process::Command::new(&launch.program);
    apply_docker_probe_env(&mut cmd, &launch);
    cmd.args(["version", "--format", "{{.Server.Version}}"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);

    let child = match cmd.spawn() {
        Ok(child) => child,
        Err(err) => return DockerProbeOutcome::SpawnError(err.to_string()),
    };

    match tokio::time::timeout(launch.timeout, child.wait_with_output()).await {
        Ok(Ok(output)) => DockerProbeOutcome::Exited {
            code: output.status.code(),
            stdout: String::from_utf8_lossy(&output.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
        },
        Ok(Err(err)) => DockerProbeOutcome::SpawnError(err.to_string()),
        Err(_) => DockerProbeOutcome::TimedOut,
    }
}

async fn detect_docker_backend_with<F, Fut>(
    probe_env: &SetupProbeEnv,
    run_probe: F,
) -> DockerBackendStatus
where
    F: FnOnce(DockerProbeLaunch) -> Fut,
    Fut: Future<Output = DockerProbeOutcome>,
{
    let Some(program) = find_executable("docker", probe_env) else {
        return DockerBackendStatus {
            available: false,
            code: "not_found",
            version: None,
            reason: Some("Docker CLI가 설치되지 않았습니다".to_string()),
            fix: Some(DOCKER_INSTALL_FIX.to_string()),
        };
    };
    let isolated = !probe_env.use_enriched_home_dirs
        || crate::providers::drivers::isolated_bin_dir_from_env().is_some();
    let launch = DockerProbeLaunch {
        program,
        timeout: probe_env.command_timeout.min(DOCKER_DETECT_TIMEOUT),
        path: effective_probe_search_path(probe_env),
        home: probe_env.home.clone(),
        isolated,
    };
    let outcome = run_probe(launch).await;
    classify_docker_probe_outcome(outcome)
}

pub(crate) fn resolve_path_for_guard(path: &Path) -> Option<PathBuf> {
    let abs = if path.is_absolute() {
        path.to_path_buf()
    } else {
        std::env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("/"))
            .join(path)
    };
    af_protocol::policy::resolve_path_for_policy_strict(&abs)
}

pub(crate) fn ensure_no_symlink_components_under(base: &Path, rel: &str) -> Result<(), String> {
    match fs::symlink_metadata(base) {
        Ok(meta) if meta.file_type().is_symlink() => {
            return Err("Symlinked root directory is not allowed".to_string());
        }
        Ok(_) => {}
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(err) => return Err(err.to_string()),
    }
    let mut cursor = base.to_path_buf();
    for comp in Path::new(rel).components() {
        if let Component::Normal(seg) = comp {
            cursor.push(seg);
            match fs::symlink_metadata(&cursor) {
                Ok(meta) if meta.file_type().is_symlink() => {
                    return Err("Symlinked path component is not allowed".to_string());
                }
                Ok(_) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => break,
                Err(err) => return Err(err.to_string()),
            }
        }
    }
    Ok(())
}

pub(crate) fn is_daemon_state_path(resolved: &Path, data_dir: &Path, home: &str) -> bool {
    let Some(canon_data) = resolve_path_for_guard(data_dir) else {
        return true;
    };
    if resolved.starts_with(&canon_data) {
        return true;
    }
    let Some(canon_home_af) = resolve_path_for_guard(&PathBuf::from(home).join(".agent-flow"))
    else {
        return true;
    };
    if resolved.starts_with(&canon_home_af) {
        return true;
    }
    resolved.components().any(|comp| {
        matches!(
            comp,
            Component::Normal(seg) if seg.to_string_lossy().eq_ignore_ascii_case(".agent-flow")
        )
    })
}

pub(crate) use crate::policy_shadow::is_forbidden_config_relative_path;

fn resolve_on_disk_path_components(path: &Path) -> Option<PathBuf> {
    let resolved = resolve_path_for_guard(path)?;
    #[cfg(not(unix))]
    {
        return Some(resolved);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let mut cursor = PathBuf::new();
        for comp in resolved.components() {
            match comp {
                Component::Normal(seg) => {
                    let seg_str = seg.to_string_lossy();
                    let next = cursor.join(seg);
                    if seg_str.is_ascii() {
                        cursor = next;
                        continue;
                    }
                    let Ok(target_meta) = fs::symlink_metadata(&next) else {
                        cursor = next;
                        continue;
                    };
                    let target_id = (target_meta.dev(), target_meta.ino());
                    let mut matched_name = None;
                    if let Ok(entries) = fs::read_dir(&cursor) {
                        for entry in entries.flatten() {
                            if let Ok(meta) = fs::symlink_metadata(entry.path())
                                && (meta.dev(), meta.ino()) == target_id
                            {
                                matched_name = Some(entry.file_name());
                                break;
                            }
                        }
                    }
                    if let Some(real_name) = matched_name {
                        cursor.push(real_name);
                    } else {
                        cursor = next;
                    }
                }
                _ => cursor.push(comp.as_os_str()),
            }
        }
        Some(cursor)
    }
}

fn collect_provider_config_roots(data_dir: &Path, home: &str) -> Vec<(PathBuf, bool)> {
    let home_path = PathBuf::from(home);
    let mut roots: Vec<(PathBuf, bool)> = Vec::new();
    let mut push_unique = |candidate: PathBuf, is_claude: bool| {
        let key = resolve_on_disk_path_components(&candidate).unwrap_or(candidate);
        if let Some((_, existing_claude)) = roots.iter_mut().find(|(r, _)| r == &key) {
            *existing_claude |= is_claude;
        } else {
            roots.push((key, is_claude));
        }
    };
    for provider in SupportedProvider::ALL {
        let desc = provider.descriptor();
        let is_auto_memory_owner = matches!(
            desc.capabilities.cli_memory,
            crate::providers::CliMemory::AutoSaves { .. }
        );
        if let Some(cr) = desc.config_root {
            push_unique(home_path.join(cr.dir), is_auto_memory_owner);
        }
        let env_name = desc.account_env.profile_dir.env_var_name();
        if !env_name.is_empty()
            && let Ok(val) = std::env::var(env_name)
            && !val.trim().is_empty()
        {
            push_unique(PathBuf::from(val.trim()), is_auto_memory_owner);
        }
    }
    if let Ok(extra) =
        crate::providers::runtime_settings::configured_config_dirs(data_dir, &home_path)
    {
        for dir in extra {
            push_unique(dir, false);
        }
    }
    roots
}

fn fold_full_path_for_prefix(path: &Path) -> String {
    let mut parts = Vec::new();
    for comp in path.components() {
        match comp {
            Component::RootDir => {}
            Component::Normal(seg) => {
                parts.push(af_protocol::policy::fold_provider_path_segment(
                    &seg.to_string_lossy(),
                ));
            }
            _ => parts.push(af_protocol::policy::fold_provider_path_segment(
                &comp.as_os_str().to_string_lossy(),
            )),
        }
    }
    format!("/{}", parts.join("/"))
}

fn rel_under_provider_root(resolved_target: &Path, provider_root: &Path) -> Option<String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        if let Ok(root_meta) = fs::symlink_metadata(provider_root) {
            let root_id = (root_meta.dev(), root_meta.ino());
            let mut tail: Vec<String> = Vec::new();
            let mut cursor = resolved_target;
            while let Some(name) = cursor.file_name() {
                tail.push(name.to_string_lossy().to_string());
                let Some(parent) = cursor.parent() else {
                    break;
                };
                if let Ok(meta) = fs::symlink_metadata(parent)
                    && (meta.dev(), meta.ino()) == root_id
                {
                    tail.reverse();
                    return Some(tail.join("/"));
                }
                cursor = parent;
            }
        }
    }
    let target_folded = fold_full_path_for_prefix(resolved_target);
    let root_folded = fold_full_path_for_prefix(provider_root);
    let root_prefix = format!("{}/", root_folded.trim_end_matches('/'));
    if !target_folded.starts_with(&root_prefix) {
        return None;
    }
    let root_len = provider_root
        .components()
        .filter(|c| matches!(c, Component::Normal(_)))
        .count();
    let tail: Vec<String> = resolved_target
        .components()
        .filter_map(|c| match c {
            Component::Normal(seg) => Some(seg.to_string_lossy().to_string()),
            _ => None,
        })
        .skip(root_len)
        .collect();
    if tail.is_empty() {
        None
    } else {
        Some(tail.join("/"))
    }
}

pub(crate) fn is_forbidden_provider_history_target(
    base_dir: &Path,
    normalized_rel: &str,
    data_dir: &Path,
    home: &str,
    allow_claude_auto_memory: bool,
) -> bool {
    let Some(resolved_target) = resolve_on_disk_path_components(&base_dir.join(normalized_rel))
    else {
        return true;
    };
    let roots = collect_provider_config_roots(data_dir, home);
    for (root, is_claude_root) in roots {
        let Some(sub_rel) = rel_under_provider_root(&resolved_target, &root) else {
            continue;
        };
        if allow_claude_auto_memory && is_claude_root {
            let parts: Vec<&str> = sub_rel
                .split('/')
                .filter(|seg| !seg.is_empty() && *seg != ".")
                .collect();
            if parts.len() >= 4
                && af_protocol::policy::fold_provider_path_segment(parts[0]) == "projects"
                && af_protocol::policy::fold_provider_path_segment(parts[2]) == "memory"
            {
                let nested = parts[3..].join("/");
                if af_protocol::policy::is_forbidden_provider_history_rel_path(&nested) {
                    return true;
                }
                continue;
            }
        }
        if af_protocol::policy::is_forbidden_provider_history_rel_path(&sub_rel) {
            return true;
        }
    }
    false
}

pub(crate) fn is_forbidden_read_config_target(
    base_dir: &Path,
    normalized_rel: &str,
    data_dir: &Path,
    home: &str,
) -> bool {
    if is_forbidden_config_relative_path(Path::new(normalized_rel)) {
        return true;
    }
    let Some(resolved_target) = resolve_path_for_guard(&base_dir.join(normalized_rel)) else {
        return true;
    };
    if is_daemon_state_path(&resolved_target, data_dir, home) {
        return true;
    }
    is_forbidden_config_relative_path(&resolved_target)
}

#[derive(Serialize)]
struct ArtifactResponse {
    #[serde(flatten)]
    artifact: ArtifactRecord,
    #[serde(rename = "isExecutable")]
    is_executable: bool,
}

fn safe_artifact_disk_path(rel_or_abs: &str, data_dir: &Path) -> Option<PathBuf> {
    if Path::new(rel_or_abs).is_absolute() {
        return None;
    }
    let normalized_artifact_rel = rel_or_abs
        .trim_start_matches(['/', '\\'])
        .replace('\\', "/");
    if normalized_artifact_rel.is_empty()
        || is_forbidden_config_relative_path(Path::new(&normalized_artifact_rel))
    {
        return None;
    }
    let resolved = resolve_contained_path(data_dir, rel_or_abs).ok()?;
    let resolved_for_guard = resolve_path_for_guard(&resolved)?;
    let canon_data_dir = resolve_path_for_guard(data_dir)?;
    if resolved_for_guard == canon_data_dir || is_forbidden_artifact_target(&resolved, data_dir) {
        return None;
    }
    Some(resolved)
}

fn artifact_response(artifact: ArtifactRecord, data_dir: &Path) -> ArtifactResponse {
    let resolved = safe_artifact_disk_path(&artifact.path, data_dir);
    let is_executable = is_executable_file(&artifact.name, resolved.as_deref())
        || is_executable_file(&artifact.path, None);
    ArtifactResponse {
        artifact,
        is_executable,
    }
}

fn artifact_in_scope(
    db: &DeskDb,
    aliases: &Registry,
    scope: &RecallProjectScope,
    artifact: &ArtifactRecord,
) -> Result<bool, DbError> {
    if !scope.is_restricted() {
        return Ok(true);
    }
    let (project_id, session_id) = (
        artifact.project_id.as_deref(),
        artifact.session_id.as_deref(),
    );
    record_in_scope(db, aliases, scope, project_id, session_id)
}

pub async fn handle(path: &str, ctx: &Batch1Context<'_>) -> Option<Response<Full<Bytes>>> {
    if path == "/execution/backends" {
        let probe_env = ctx
            .model_discovery
            .and_then(|cache| cache.isolated_probe_env(ctx.data_dir))
            .unwrap_or_else(|| SetupProbeEnv::for_production(ctx.data_dir));
        let docker = detect_docker_backend_with(&probe_env, run_docker_version_probe)
            .await
            .into_backend_json();
        let payload = json!({
            "backends": [
                {
                    "id": "local",
                    "backend": "local",
                    "available": true,
                    "code": "ok",
                    "version": ctx.version,
                    "label": "Local",
                    "reason": Value::Null,
                    "fix": Value::Null
                },
                docker
            ]
        });
        return Some(json_response_opts(
            StatusCode::OK,
            &payload,
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/images/engines" {
        return Some(handle_image_engines(ctx).await);
    }

    if path == "/af/retro/incidents" {
        let mut tracking = read_incident_tracking(ctx.data_dir);
        let scope = crate::mobile_project_guard::read_scope(&ctx.recall_scope);
        if scope.is_restricted()
            && let Err(err) = remove_foreign_tracking(ctx, scope, &mut tracking).await
        {
            return Some(json_error_opts(
                err.status,
                err.code,
                &err.message,
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        let count = tracking.as_object().map(|m| m.len()).unwrap_or(0);
        return Some(json_response_opts(
            StatusCode::OK,
            &json!({
                "readOnly": true,
                "trackedCount": count,
                "tracking": tracking,
            }),
            ctx.csp_host,
            ctx.skip_csp,
        ));
    }

    if path == "/artifacts" {
        let scope = crate::mobile_project_guard::read_scope(&ctx.recall_scope);
        let q = parse_query_map(ctx.raw_query);
        let session_id = q.get("sessionId").cloned();
        let project_id = q.get("projectId").cloned();
        let origin = q.get("origin").map(|s| s.trim().to_string());
        if let Some(ref value) = origin
            && value != "turn"
        {
            return Some(json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "origin 값으로는 'turn'만 쓸 수 있어요.",
                ctx.csp_host,
                ctx.skip_csp,
            ));
        }
        let only_turn = origin.as_deref() == Some("turn");
        let data_dir = ctx.data_dir.to_path_buf();
        let res = run_db(ctx.db, move |db| {
            let mut list = if !scope.is_restricted() {
                if only_turn {
                    db.list_turn_artifacts(session_id.as_deref(), project_id.as_deref())?
                } else {
                    db.list_artifacts(session_id.as_deref(), project_id.as_deref())?
                }
            } else {
                let aliases = Registry::aliases(db)?;
                let mut filtered = if only_turn {
                    db.list_turn_artifacts(session_id.as_deref(), None)?
                } else {
                    db.list_artifacts(session_id.as_deref(), None)?
                };
                filtered.retain(|art| {
                    let art_pid = art.project_id.as_deref();
                    let allowed = artifact_in_scope(db, &aliases, &scope, art).unwrap_or(false);
                    let matches_requested = project_id.as_deref().is_none_or(|req_pid| {
                        art_pid.is_some_and(|pid| {
                            RecallProjectScope::same_project_id(req_pid, pid, &aliases)
                        })
                    });
                    allowed && matches_requested
                });
                filtered
            };
            Ok(list
                .drain(..)
                .map(|art| artifact_response(art, &data_dir))
                .collect::<Vec<_>>())
        })
        .await;
        return Some(with_no_store(match res {
            Ok(enriched) => {
                json_response_opts(StatusCode::OK, &enriched, ctx.csp_host, ctx.skip_csp)
            }
            Err(err) => db_error_response(err, ctx),
        }));
    }

    if let Some(rest) = path.strip_prefix("/artifacts/") {
        let scope = crate::mobile_project_guard::read_scope(&ctx.recall_scope);
        if let Some(id) = rest.strip_suffix("/meta") {
            if id.is_empty() || id.contains('/') {
                return None;
            }
            let aid = id.to_string();
            let data_dir = ctx.data_dir.to_path_buf();
            let res = run_db(ctx.db, move |db| {
                let art = db.get_artifact(&aid)?;
                if !artifact_in_scope(db, &Registry::aliases(db)?, &scope, &art)? {
                    return Err(DbError::NotFound {
                        code: "artifact_not_found",
                        message: format!("No artifact {aid}"),
                    });
                }
                Ok(artifact_response(art, &data_dir))
            })
            .await;
            return Some(match res {
                Ok(enriched) => {
                    json_response_opts(StatusCode::OK, &enriched, ctx.csp_host, ctx.skip_csp)
                }
                Err(err) => db_error_response(err, ctx),
            });
        }
        if !rest.is_empty() && !rest.contains('/') {
            let aid = rest.to_string();
            if let Some(view) = parse_strict_query_param(ctx.raw_query, "view") {
                match view {
                    Ok(Some(v)) if v == "html-preview" => {
                        return Some(serve_artifact_html_preview(&aid, ctx).await);
                    }
                    Ok(Some(_)) | Err(_) => {
                        return Some(preview_error_response(
                            StatusCode::BAD_REQUEST,
                            "invalid_request",
                            "Unsupported artifact view parameter",
                            ctx,
                        ));
                    }
                    Ok(None) => {}
                }
            }
            let res = run_db(ctx.db, move |db| {
                let art = db.get_artifact(&aid)?;
                if !artifact_in_scope(db, &Registry::aliases(db)?, &scope, &art)? {
                    return Err(DbError::NotFound {
                        code: "artifact_not_found",
                        message: format!("No artifact {aid}"),
                    });
                }
                Ok(art)
            })
            .await;
            let artifact = match res {
                Ok(a) => a,
                Err(err) => return Some(db_error_response(err, ctx)),
            };
            return Some(serve_artifact_file(
                &artifact.path,
                &artifact.media_type,
                &artifact.name,
                ctx,
            ));
        }
    }

    if path == "/fs/list" {
        let q = parse_query_map(ctx.raw_query);
        let req_path = q.get("path").cloned();
        let show_hidden = q.get("showHidden").is_some_and(|v| v == "1" || v == "true");
        return Some(list_fs_directories(req_path.as_deref(), show_hidden, ctx));
    }

    if path == "/files" {
        let q = parse_query_map(ctx.raw_query);
        return Some(read_config_file(&q, ctx).await);
    }

    None
}

struct ImageEngineDescriptor {
    id: &'static str,
    label: &'static str,
    available: bool,
    reason: Option<String>,
    requires_api_key: bool,
    reference_images: bool,
    exact_size: bool,
    default_model: &'static str,
}

impl ImageEngineDescriptor {
    fn to_json(&self) -> Value {
        json!({
            "id": self.id,
            "label": self.label,
            "available": self.available,
            "reason": self.reason,
            "requiresApiKey": self.requires_api_key,
            "referenceImages": self.reference_images,
            "exactSize": self.exact_size,
            "defaultModel": self.default_model,
        })
    }
}

pub(crate) fn artifact_local_date(created_at: &str) -> Option<String> {
    if let Ok(dt) = DateTime::parse_from_rfc3339(created_at.trim()) {
        return Some(dt.with_timezone(&Local).format("%Y-%m-%d").to_string());
    }
    let prefix = created_at.trim().get(..10)?;
    if prefix.len() == 10 && prefix.as_bytes()[4] == b'-' && prefix.as_bytes()[7] == b'-' {
        Some(prefix.to_string())
    } else {
        None
    }
}

pub(crate) fn evaluate_codex_image_engine(
    data_dir: &Path,
    probe_env: &SetupProbeEnv,
    disabled_providers: &[String],
    accounts: &[Value],
) -> (bool, Option<String>) {
    if is_provider_disabled(ImageEngine::CLI.id(), disabled_providers) {
        return (
            false,
            Some("Settings -> Providers에서 Codex가 비활성화됨".to_string()),
        );
    }

    let codex_accounts: Vec<&Value> = accounts
        .iter()
        .filter(|acc| {
            acc.get("enabled").and_then(Value::as_bool) == Some(true)
                && acc["archivedAt"].is_null()
                && acc
                    .get("providerKind")
                    .and_then(Value::as_str)
                    .is_some_and(|pk| normalize_provider_id(pk) == ImageEngine::CLI.id())
        })
        .collect();

    let mut first_probe_failure: Option<String> = None;
    for acc in &codex_accounts {
        let auth_mode = acc
            .get("authMode")
            .and_then(Value::as_str)
            .unwrap_or("subscription_cli");
        if auth_mode == "api_key" && account_secret_configured(data_dir, acc) {
            return (true, Some("Codex API 키 계정 연결됨".to_string()));
        }
        if let Some(acc_id) = acc.get("id").and_then(Value::as_str)
            && let Some((auth_state, err_msg)) = account_probe_status(data_dir, acc_id)
        {
            if matches!(auth_state.as_str(), "ready" | "expiring" | "unknown") {
                return (true, Some("Codex 계정 연결됨".to_string()));
            }
            if first_probe_failure.is_none() {
                first_probe_failure =
                    err_msg.or_else(|| Some("Codex 로그인이 필요합니다".to_string()));
            }
        }
    }

    let cli_found = find_executable(ImageEngine::CLI.id(), probe_env).is_some();
    if !codex_accounts.is_empty() {
        if let Some(reason) = first_probe_failure {
            return (false, Some(reason));
        }
        if cli_found {
            return (true, Some("Codex CLI 감지됨".to_string()));
        }
        return (false, Some("Codex CLI가 설치되지 않았습니다".to_string()));
    }

    if !cli_found {
        return (false, Some("Codex CLI가 설치되지 않았습니다".to_string()));
    }
    if has_configured_secret(data_dir, &["openai.apiKey", "OPENAI_API_KEY"]) {
        return (true, Some("Codex CLI · OpenAI 키 감지됨".to_string()));
    }
    if probe_env.use_enriched_home_dirs && probe_env.home.join(".codex").is_dir() {
        return (true, Some("Codex CLI 감지됨".to_string()));
    }
    (false, Some("Codex 로그인이 필요합니다".to_string()))
}

fn project_entry<'a>(
    projects: &'a serde_json::Map<String, Value>,
    project_id: &str,
    aliases: &Registry,
    scope: &RecallProjectScope,
) -> Option<&'a Value> {
    if !scope.is_restricted() {
        return projects.get(project_id);
    }
    if !scope.allows(Some(project_id), aliases) {
        return None;
    }
    projects.get(project_id).or_else(|| {
        projects
            .iter()
            .find(|(id, _)| RecallProjectScope::same_project_id(id, project_id, aliases))
            .map(|(_, entry)| entry)
    })
}

async fn handle_image_engines(ctx: &Batch1Context<'_>) -> Response<Full<Bytes>> {
    let q = parse_query_map(ctx.raw_query);
    let project_id = q
        .get("projectId")
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty());

    let scope = crate::mobile_project_guard::read_scope(&ctx.recall_scope);
    let artifact_scope = scope.clone();
    let (accounts, artifacts, aliases) = match run_db(ctx.db, move |db| {
        let accounts = db.list_provider_accounts()?;
        let aliases = artifact_scope.aliases_in(db)?;
        let mut artifacts = Vec::new();
        for artifact in db.list_image_engine_artifacts()? {
            if artifact_in_scope(db, &aliases, &artifact_scope, &artifact)? {
                artifacts.push(artifact);
            }
        }
        Ok((accounts, artifacts, aliases))
    })
    .await
    {
        Ok(found) => found,
        Err(err) => return db_error_response(err, ctx),
    };

    let settings = read_settings_json(ctx.data_dir);
    let disabled_providers = read_disabled_providers(ctx.data_dir);
    let ig = settings.get("imageGeneration").and_then(Value::as_object);
    let proj_ig = project_id.as_deref().and_then(|pid| {
        ig.and_then(|m| m.get("projects"))
            .and_then(Value::as_object)
            .and_then(|projects| project_entry(projects, pid, &aliases, &scope))
            .and_then(Value::as_object)
    });

    let configured_engine = proj_ig
        .and_then(|o| o.get("engine"))
        .and_then(Value::as_str)
        .or_else(|| ig.and_then(|m| m.get("engine")).and_then(Value::as_str))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("auto");

    let daily_cap = proj_ig
        .and_then(|o| o.get("dailyCap"))
        .and_then(Value::as_u64)
        .or_else(|| ig.and_then(|m| m.get("dailyCap")).and_then(Value::as_u64))
        .unwrap_or(50);

    let probe_env = ctx
        .model_discovery
        .and_then(|cache| cache.isolated_probe_env(ctx.data_dir))
        .unwrap_or_else(|| SetupProbeEnv::for_production(ctx.data_dir));
    let (codex_avail, codex_reason) =
        evaluate_codex_image_engine(ctx.data_dir, &probe_env, &disabled_providers, &accounts);
    let (gemini_avail, gemini_reason) = if is_provider_disabled("gemini", &disabled_providers) {
        (
            false,
            Some("Settings -> Providers에서 Gemini가 비활성화됨".to_string()),
        )
    } else if has_configured_secret(
        ctx.data_dir,
        &["gemini.apiKey", "GEMINI_API_KEY", "GOOGLE_API_KEY"],
    ) {
        (true, Some("Google AI API 키 설정됨".to_string()))
    } else {
        (
            false,
            Some("Google AI API 키를 추가하세요 (gemini.apiKey)".to_string()),
        )
    };
    let (openai_avail, openai_reason) =
        if has_configured_secret(ctx.data_dir, &["openai.apiKey", "OPENAI_API_KEY"]) {
            (true, Some("OpenAI API 키 설정됨".to_string()))
        } else {
            (
                false,
                Some("OpenAI API 키를 추가하세요 (openai.apiKey)".to_string()),
            )
        };

    let engines = [
        ImageEngineDescriptor {
            id: ImageEngine::CLI.id(),
            label: ImageEngine::CLI.label(),
            available: codex_avail,
            reason: codex_reason,
            requires_api_key: false,
            reference_images: true,
            exact_size: false,
            default_model: ImageEngine::CLI.default_model(),
        },
        ImageEngineDescriptor {
            id: ImageEngine::Gemini.id(),
            label: ImageEngine::Gemini.label(),
            available: gemini_avail,
            reason: gemini_reason,
            requires_api_key: true,
            reference_images: true,
            exact_size: false,
            default_model: ImageEngine::Gemini.default_model(),
        },
        ImageEngineDescriptor {
            id: ImageEngine::OpenAi.id(),
            label: ImageEngine::OpenAi.label(),
            available: openai_avail,
            reason: openai_reason,
            requires_api_key: true,
            reference_images: true,
            exact_size: true,
            default_model: ImageEngine::OpenAi.default_model(),
        },
    ];

    let normalized_engine = configured_engine.to_ascii_lowercase();
    let active = if normalized_engine == "none" {
        json!({
            "engine": Value::Null,
            "reason": "이미지 생성이 꺼져 있습니다",
        })
    } else if ImageEngine::from_id(&normalized_engine).is_some() {
        if let Some(eng) = engines.iter().find(|e| e.id == normalized_engine) {
            if eng.available {
                json!({ "engine": eng.id })
            } else {
                json!({ "engine": Value::Null, "reason": eng.reason })
            }
        } else {
            json!({ "engine": Value::Null })
        }
    } else if let Some(eng) = engines.iter().find(|e| e.available) {
        json!({ "engine": eng.id })
    } else {
        json!({
            "engine": Value::Null,
            "reason": "사용 가능한 이미지 엔진이 없습니다 (Codex 로그인 또는 Gemini/OpenAI API 키 필요)",
        })
    };

    let today = Local::now().format("%Y-%m-%d").to_string();
    let mut total: u64 = 0;
    let mut by_project: BTreeMap<String, u64> = BTreeMap::new();
    for art in artifacts {
        if art.kind.eq_ignore_ascii_case("image")
            && artifact_local_date(&art.created_at).as_deref() == Some(today.as_str())
        {
            total = total.saturating_add(1);
            if let Some(pid) = art
                .project_id
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                *by_project.entry(pid.to_string()).or_insert(0) += 1;
            }
        }
    }

    let payload = json!({
        "engines": engines.iter().map(ImageEngineDescriptor::to_json).collect::<Vec<_>>(),
        "active": active,
        "usage": {
            "date": today,
            "total": total,
            "byProject": by_project,
        },
        "dailyCap": daily_cap,
    });
    json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp)
}

fn is_forbidden_artifact_target(resolved: &Path, data_dir: &Path) -> bool {
    let (Some(target), Some(data_dir)) = (
        resolve_path_for_guard(resolved),
        resolve_path_for_guard(data_dir),
    ) else {
        return true;
    };
    target
        .strip_prefix(&data_dir)
        .is_ok_and(is_forbidden_config_relative_path)
}

fn clean_rel_segments(rel: &str) -> Option<String> {
    let parts: Vec<&str> = rel
        .trim_start_matches(['/', '\\'])
        .split('/')
        .filter(|seg| !seg.is_empty() && *seg != ".")
        .collect();
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("/"))
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ArtifactHtmlPreviewResponse {
    artifact_id: String,
    session_id: String,
    item_id: String,
    title: String,
    raw_source: String,
    html_preview: HtmlResultPreview,
}

fn preview_error_response(
    status: StatusCode,
    code: &str,
    message: &str,
    ctx: &Batch1Context<'_>,
) -> Response<Full<Bytes>> {
    with_sandboxed_artifact_headers(with_no_store(json_error_opts(
        status,
        code,
        message,
        ctx.csp_host,
        ctx.skip_csp,
    )))
}

fn parse_strict_query_param(
    raw_query: Option<&str>,
    target: &str,
) -> Option<Result<Option<String>, ()>> {
    let q = raw_query?;
    let mut found: Option<String> = None;
    for (k, v) in url::form_urlencoded::parse(q.as_bytes()) {
        if k == target {
            if found.is_some() {
                return Some(Err(()));
            }
            found = Some(v.into_owned());
        }
    }
    found.map(|val| Ok(Some(val)))
}

fn parse_required_preview_id(raw_query: Option<&str>, key: &str) -> Option<String> {
    let val = parse_strict_query_param(raw_query, key)?.ok()??;
    if val.is_empty() || val.trim() != val || val.contains('\0') {
        return None;
    }
    Some(val)
}

fn is_lower_sha256_hex(raw: &str) -> bool {
    raw.len() == 64
        && raw
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn is_turn_result_artifact_id(id: &str) -> bool {
    id.strip_prefix("tres-").is_some_and(is_lower_sha256_hex)
}

fn validate_artifact_rel_path(
    rel_or_abs: &str,
    data_dir: &Path,
) -> Result<String, (StatusCode, &'static str, String)> {
    if Path::new(rel_or_abs).is_absolute() {
        return Err((
            StatusCode::BAD_REQUEST,
            "invalid_path",
            "Artifact path must stay within data directory".to_string(),
        ));
    }
    let normalized_artifact_rel = rel_or_abs
        .trim_start_matches(['/', '\\'])
        .replace('\\', "/");
    if is_forbidden_config_relative_path(Path::new(&normalized_artifact_rel))
        || crate::file_viewer::has_denied_segment_in_rel_path(&normalized_artifact_rel)
    {
        return Err((
            StatusCode::FORBIDDEN,
            "forbidden_file",
            "Reading daemon state or credential files is not allowed".to_string(),
        ));
    }
    let resolved = resolve_contained_path(data_dir, rel_or_abs).map_err(|(code, msg)| {
        let status = if code == "invalid_path" {
            StatusCode::BAD_REQUEST
        } else {
            StatusCode::NOT_FOUND
        };
        (status, code, msg)
    })?;
    if is_forbidden_artifact_target(&resolved, data_dir) {
        return Err((
            StatusCode::FORBIDDEN,
            "forbidden_file",
            "Reading daemon state or credential files is not allowed".to_string(),
        ));
    }
    clean_rel_segments(&normalized_artifact_rel).ok_or_else(|| {
        (
            StatusCode::BAD_REQUEST,
            "invalid_path",
            "Artifact path must not be empty".to_string(),
        )
    })
}

async fn serve_artifact_html_preview(aid: &str, ctx: &Batch1Context<'_>) -> Response<Full<Bytes>> {
    let Some(req_session_id) = parse_required_preview_id(ctx.raw_query, "sessionId") else {
        return preview_error_response(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Missing or invalid sessionId query parameter",
            ctx,
        );
    };
    let Some(req_item_id) = parse_required_preview_id(ctx.raw_query, "itemId") else {
        return preview_error_response(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Missing or invalid itemId query parameter",
            ctx,
        );
    };
    let scope = crate::mobile_project_guard::read_scope(&ctx.recall_scope);
    let aid_owned = aid.to_string();
    let req_sid_db = req_session_id.clone();
    let req_iid_db = req_item_id.clone();
    let res = run_db(ctx.db, move |db| {
        let art = db.get_artifact(&aid_owned)?;
        if !artifact_in_scope(db, &Registry::aliases(db)?, &scope, &art)? {
            return Err(DbError::NotFound {
                code: "artifact_not_found",
                message: format!("No artifact {aid_owned}"),
            });
        }
        let thread_id = art
            .thread_id
            .as_deref()
            .filter(|t| !t.trim().is_empty())
            .ok_or_else(|| DbError::NotFound {
                code: "artifact_not_found",
                message: format!("No artifact {aid_owned}"),
            })?;
        if !is_turn_result_artifact_id(&art.id)
            || art.session_id.as_deref() != Some(req_sid_db.as_str())
            || art.item_id.as_deref() != Some(req_iid_db.as_str())
            || art.kind != "file"
            || normalize_mime_type(&art.media_type) != "text/html"
        {
            return Err(DbError::NotFound {
                code: "artifact_not_found",
                message: format!("No artifact {aid_owned}"),
            });
        }
        let item = db
            .get_item(&req_sid_db, &req_iid_db)
            .map_err(|_| DbError::NotFound {
                code: "artifact_not_found",
                message: format!("No artifact {aid_owned}"),
            })?;
        if item.thread_id != thread_id
            || item.item.get("kind").and_then(Value::as_str) != Some("assistant_message")
        {
            return Err(DbError::NotFound {
                code: "artifact_not_found",
                message: format!("No artifact {aid_owned}"),
            });
        }
        let Some(expected_sha) = art.sha256.clone().filter(|sha| is_lower_sha256_hex(sha)) else {
            return Err(DbError::Conflict {
                code: "artifact_integrity_mismatch",
                message: "Registered artifact hash is missing or invalid".to_string(),
            });
        };
        if art.size_bytes < 0 {
            return Err(DbError::Conflict {
                code: "artifact_integrity_mismatch",
                message: "Registered artifact size is invalid".to_string(),
            });
        }
        Ok((art, expected_sha))
    })
    .await;
    let (artifact, expected_sha) = match res {
        Ok(pair) => pair,
        Err(err) => {
            return with_sandboxed_artifact_headers(with_no_store(db_error_response(err, ctx)));
        }
    };
    if (artifact.size_bytes as u64) > (MAX_HTML_PREVIEW_BYTES as u64) {
        return preview_error_response(
            StatusCode::PAYLOAD_TOO_LARGE,
            "preview_too_large",
            "HTML result exceeds allowed preview limit",
            ctx,
        );
    }
    let clean_artifact_rel = match validate_artifact_rel_path(&artifact.path, ctx.data_dir) {
        Ok(rel) => rel,
        Err((status, code, msg)) => return preview_error_response(status, code, &msg, ctx),
    };
    let (bytes, snap) = match crate::file_viewer::read_pinned_file_bytes(
        ctx.data_dir,
        &clean_artifact_rel,
        MAX_HTML_PREVIEW_BYTES as u64,
    ) {
        Ok(opened) => opened,
        Err(err) if err.status == StatusCode::NOT_FOUND => {
            return preview_error_response(
                StatusCode::NOT_FOUND,
                "artifact_not_found",
                "Artifact file not found",
                ctx,
            );
        }
        Err(err) => {
            return preview_error_response(err.status, err.code, &err.message, ctx);
        }
    };
    let is_exec = af_protocol::is_executable_name_and_mode(&artifact.name, snap.unix_mode, true)
        || af_protocol::is_executable_name_and_mode(&clean_artifact_rel, snap.unix_mode, true);
    if is_exec {
        return preview_error_response(
            StatusCode::FORBIDDEN,
            "forbidden_file",
            "Executable files cannot be previewed",
            ctx,
        );
    }
    if i64::try_from(bytes.len()).ok() != Some(artifact.size_bytes) {
        return preview_error_response(
            StatusCode::CONFLICT,
            "artifact_integrity_mismatch",
            "Artifact size does not match registered metadata",
            ctx,
        );
    }
    let actual_sha = format!("{:x}", Sha256::digest(&bytes));
    if actual_sha != expected_sha {
        return preview_error_response(
            StatusCode::CONFLICT,
            "artifact_integrity_mismatch",
            "Artifact content does not match registered hash",
            ctx,
        );
    }
    let Ok(raw_source) = std::str::from_utf8(&bytes) else {
        return preview_error_response(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_utf8",
            "HTML result must be valid UTF-8",
            ctx,
        );
    };
    if raw_source.contains('\0') {
        return preview_error_response(
            StatusCode::UNPROCESSABLE_ENTITY,
            "invalid_utf8",
            "HTML result must not contain null bytes",
            ctx,
        );
    }
    let html_preview = build_html_result_preview(raw_source);
    let payload = ArtifactHtmlPreviewResponse {
        artifact_id: artifact.id,
        session_id: req_session_id,
        item_id: req_item_id,
        title: artifact.name,
        raw_source: raw_source.to_string(),
        html_preview,
    };
    with_sandboxed_artifact_headers(with_no_store(json_response_opts(
        StatusCode::OK,
        &payload,
        ctx.csp_host,
        ctx.skip_csp,
    )))
}

fn serve_artifact_file(
    rel_or_abs: &str,
    media_type: &str,
    name: &str,
    ctx: &Batch1Context<'_>,
) -> Response<Full<Bytes>> {
    let clean_artifact_rel = match validate_artifact_rel_path(rel_or_abs, ctx.data_dir) {
        Ok(rel) => rel,
        Err((status, code, msg)) => {
            return json_error_opts(status, code, &msg, ctx.csp_host, ctx.skip_csp);
        }
    };
    let (bytes, snap) = match crate::file_viewer::read_pinned_file_bytes(
        ctx.data_dir,
        &clean_artifact_rel,
        crate::file_viewer::MAX_RAW_SERVE_BYTES,
    ) {
        Ok(opened) => opened,
        Err(err) if err.status == StatusCode::NOT_FOUND => {
            return json_error_opts(
                StatusCode::NOT_FOUND,
                "artifact_not_found",
                "Artifact file not found",
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
        Err(err) => {
            return json_error_opts(
                err.status,
                err.code,
                &err.message,
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
    };
    let is_exec = af_protocol::is_executable_name_and_mode(name, snap.unix_mode, true)
        || af_protocol::is_executable_name_and_mode(&clean_artifact_rel, snap.unix_mode, true);
    let (ct, inline) = if is_exec {
        ("application/octet-stream", false)
    } else {
        safe_inline_content_type(media_type, &bytes)
    };
    let disp = content_disposition_header(inline, name);
    let resp = Response::builder()
        .status(StatusCode::OK)
        .header(CONTENT_TYPE, ct)
        .header(CONTENT_LENGTH, bytes.len().to_string())
        .header(CONTENT_DISPOSITION, disp)
        .header(CACHE_CONTROL, "private, max-age=31536000, immutable")
        .body(Full::new(Bytes::from(bytes)))
        .unwrap_or_else(|_| {
            json_error_opts(
                StatusCode::INTERNAL_SERVER_ERROR,
                "response_build_failed",
                "Failed to build artifact response",
                ctx.csp_host,
                ctx.skip_csp,
            )
        });
    with_sandboxed_artifact_headers(resp)
}

#[cfg(target_os = "macos")]
const MACOS_TCC_PROTECTED_HOME_DIRS: &[&str] = &[
    "Desktop",
    "Downloads",
    "Documents",
    "Pictures",
    "Movies",
    "Music",
    "Library",
];

#[cfg(target_os = "macos")]
fn skip_git_probe_for_macos_tcc(resolved_entry: &Path, resolved_home: Option<&Path>) -> bool {
    let Some(home) = resolved_home else {
        return false;
    };
    let Ok(rel) = resolved_entry.strip_prefix(home) else {
        return false;
    };
    let Some(std::path::Component::Normal(first)) = rel.components().next() else {
        return false;
    };
    let first_str = first.to_string_lossy();
    MACOS_TCC_PROTECTED_HOME_DIRS
        .iter()
        .any(|dir| first_str.eq_ignore_ascii_case(dir))
}

#[cfg(not(target_os = "macos"))]
fn skip_git_probe_for_macos_tcc(_resolved_entry: &Path, _resolved_home: Option<&Path>) -> bool {
    false
}

fn list_fs_directories_payload(
    requested: Option<&str>,
    show_hidden: bool,
    home: &str,
    data_dir: &Path,
) -> Result<Value, (StatusCode, &'static str, String)> {
    let target = match requested.map(str::trim).filter(|s| !s.is_empty()) {
        Some(p) => PathBuf::from(p),
        None => PathBuf::from(home),
    };
    let Some(resolved_target) = resolve_path_for_guard(&target) else {
        return Err((
            StatusCode::NOT_FOUND,
            "folder_not_found",
            format!("Folder not found: {}", target.display()),
        ));
    };
    let resolved_home = resolve_path_for_guard(Path::new(home));
    if is_daemon_state_path(&resolved_target, data_dir, home) {
        return Err((
            StatusCode::FORBIDDEN,
            "forbidden_path",
            "Access to daemon state directory is not allowed".to_string(),
        ));
    }
    let Ok(meta) = fs::metadata(&resolved_target) else {
        return Err((
            StatusCode::NOT_FOUND,
            "folder_not_found",
            format!("Folder not found: {}", target.display()),
        ));
    };
    if !meta.is_dir() {
        return Err((
            StatusCode::BAD_REQUEST,
            "not_a_folder",
            format!("Not a folder: {}", target.display()),
        ));
    }
    let Ok(read_dir) = fs::read_dir(&resolved_target) else {
        return Err((
            StatusCode::FORBIDDEN,
            "folder_unreadable",
            format!("Cannot read {}", resolved_target.display()),
        ));
    };

    let mut entries = Vec::new();
    let mut truncated = false;
    for entry in read_dir.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        let full = entry.path();
        let is_dir = fs::metadata(&full).map(|m| m.is_dir()).unwrap_or(false);
        if !is_dir {
            continue;
        }
        let Some(resolved_entry) = resolve_path_for_guard(&full) else {
            continue;
        };
        if name.eq_ignore_ascii_case(".agent-flow")
            || is_daemon_state_path(&resolved_entry, data_dir, home)
        {
            continue;
        }
        let hidden =
            name.starts_with('.') || name == "$RECYCLE.BIN" || name == "System Volume Information";
        if hidden && !show_hidden {
            continue;
        }
        let is_git_repo = if skip_git_probe_for_macos_tcc(&resolved_entry, resolved_home.as_deref())
        {
            false
        } else {
            resolved_entry.join(".git").exists()
        };
        entries.push(json!({
            "name": name,
            "path": full.display().to_string(),
            "hidden": hidden,
            "isGitRepo": is_git_repo,
        }));
        if entries.len() >= MAX_DIR_ENTRIES {
            truncated = true;
            break;
        }
    }
    entries.sort_by(|a, b| {
        let an = a.get("name").and_then(Value::as_str).unwrap_or("");
        let bn = b.get("name").and_then(Value::as_str).unwrap_or("");
        an.to_lowercase().cmp(&bn.to_lowercase())
    });

    let parent = resolved_target.parent().map(|p| p.display().to_string());
    Ok(json!({
        "path": resolved_target.display().to_string(),
        "parent": parent,
        "home": home,
        "roots": [{ "name": "/", "path": "/" }],
        "entries": entries,
        "truncated": truncated,
    }))
}

fn list_fs_directories(
    requested: Option<&str>,
    show_hidden: bool,
    ctx: &Batch1Context<'_>,
) -> Response<Full<Bytes>> {
    let home = std::env::var("HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/".to_string());
    match list_fs_directories_payload(requested, show_hidden, &home, ctx.data_dir) {
        Ok(payload) => json_response_opts(StatusCode::OK, &payload, ctx.csp_host, ctx.skip_csp),
        Err((status, code, message)) => {
            json_error_opts(status, code, &message, ctx.csp_host, ctx.skip_csp)
        }
    }
}

async fn read_config_file(
    q: &std::collections::BTreeMap<String, String>,
    ctx: &Batch1Context<'_>,
) -> Response<Full<Bytes>> {
    let Some(root_kind) = q.get("root").map(String::as_str) else {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Missing root parameter",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    let Some(rel_path) = q.get("path").map(String::as_str).filter(|s| !s.is_empty()) else {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Missing path parameter",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };

    let home = std::env::var("HOME")
        .ok()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| "/".to_string());

    let base_dir: PathBuf = if root_kind == "project" {
        let Some(pid) = q.get("projectId").filter(|s| !s.is_empty()).cloned() else {
            return json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "Missing projectId parameter",
                ctx.csp_host,
                ctx.skip_csp,
            );
        };
        let proj = match run_db(ctx.db, move |db| Registry::project(db, &pid)).await {
            Ok(p) => p,
            Err(err) => return db_error_response(err, ctx),
        };
        PathBuf::from(proj.path)
    } else if let Some((provider, cr)) = SupportedProvider::by_config_root(root_kind) {
        let normalized_rel = rel_path.trim_start_matches(['/', '\\']).replace('\\', "/");
        if !provider
            .descriptor()
            .allows_config_root_rel_path(&normalized_rel)
        {
            return json_error_opts(
                StatusCode::FORBIDDEN,
                "forbidden_file",
                "Reading credential or daemon state files is not allowed",
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
        if let Err(msg) = ensure_no_symlink_components_under(Path::new(&home), cr.dir) {
            return json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_path",
                &msg,
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
        PathBuf::from(&home).join(cr.dir)
    } else {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Invalid root parameter",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };

    let normalized_rel = rel_path.trim_start_matches(['/', '\\']).replace('\\', "/");
    if is_forbidden_read_config_target(&base_dir, &normalized_rel, ctx.data_dir, &home)
        || is_forbidden_provider_history_target(
            &base_dir,
            &normalized_rel,
            ctx.data_dir,
            &home,
            false,
        )
    {
        return json_error_opts(
            StatusCode::FORBIDDEN,
            "forbidden_file",
            "Reading credential or daemon state files is not allowed",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    let resolved = match resolve_contained_path(&base_dir, &normalized_rel) {
        Ok(p) => p,
        Err((code, msg)) => {
            let status = if code == "invalid_path" {
                StatusCode::BAD_REQUEST
            } else {
                StatusCode::NOT_FOUND
            };
            return json_error_opts(status, code, &msg, ctx.csp_host, ctx.skip_csp);
        }
    };
    let Some(canon_base) = resolve_path_for_guard(&base_dir) else {
        return json_error_opts(
            StatusCode::FORBIDDEN,
            "forbidden_file",
            "Reading credential or daemon state files is not allowed",
            ctx.csp_host,
            ctx.skip_csp,
        );
    };
    let canon_data_dir = resolve_path_for_guard(ctx.data_dir);
    if is_forbidden_config_relative_path(&resolved)
        || (is_daemon_state_path(&resolved, ctx.data_dir, &home)
            && !canon_data_dir
                .as_ref()
                .is_some_and(|cd| canon_base.starts_with(cd))
            && resolved
                .strip_prefix(&canon_base)
                .ok()
                .is_none_or(is_forbidden_config_relative_path))
    {
        return json_error_opts(
            StatusCode::FORBIDDEN,
            "forbidden_file",
            "Reading credential or daemon state files is not allowed",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    let (bytes, snap) = match crate::agent_instructions::read_pinned_config_file(
        &base_dir,
        &normalized_rel,
        crate::agent_instructions::MAX_CONFIG_FILE_BYTES,
    ) {
        Ok(crate::agent_instructions::ConfigFileReadOutcome::Missing) => {
            return json_response_opts(
                StatusCode::OK,
                &json!({
                    "root": root_kind,
                    "path": normalized_rel,
                    "absolutePath": resolved.display().to_string(),
                    "exists": false,
                    "content": "",
                    "sha256": Value::Null,
                    "sizeBytes": 0,
                    "isExecutable": is_executable_file(&normalized_rel, None),
                }),
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
        Ok(crate::agent_instructions::ConfigFileReadOutcome::File(loaded)) => {
            (loaded.bytes, loaded.snap)
        }
        Err(err) => {
            return json_error_opts(
                err.status,
                err.code,
                &err.message,
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
    };
    let mut hasher = Sha256::new();
    hasher.update(&bytes);
    let sha = format!("{:x}", hasher.finalize());
    let content = String::from_utf8_lossy(&bytes).into_owned();
    let is_executable =
        af_protocol::is_executable_name_and_mode(&normalized_rel, snap.unix_mode, true);
    json_response_opts(
        StatusCode::OK,
        &json!({
            "root": root_kind,
            "path": normalized_rel,
            "absolutePath": resolved.display().to_string(),
            "exists": true,
            "content": content,
            "sha256": sha,
            "sizeBytes": bytes.len(),
            "isExecutable": is_executable,
        }),
        ctx.csp_host,
        ctx.skip_csp,
    )
}

async fn remove_foreign_tracking(
    ctx: &Batch1Context<'_>,
    scope: RecallProjectScope,
    tracking: &mut Value,
) -> Result<(), IncidentHttpError> {
    let store = load_incidents_store_strict(ctx.data_dir)?;
    let mut hidden = foreign_incident_ids(ctx.db, scope.clone(), store).await?;
    let tracked = json!({ "tracking": &*tracking });
    hidden.append(&mut foreign_incident_ids(ctx.db, scope, tracked).await?);
    if let Some(records) = tracking.as_object_mut() {
        records.retain(|id, _| !hidden.contains(id));
    }
    Ok(())
}

fn read_incident_tracking(data_dir: &Path) -> Value {
    for candidate in ["af-incidents-tracking.json", "incident-tracking.json"] {
        let p = data_dir.join(candidate);
        if let Ok(raw) = fs::read_to_string(p)
            && let Ok(val) = serde_json::from_str::<Value>(&raw)
            && val.is_object()
        {
            return val;
        }
    }
    json!({})
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn list_fs_directories_skips_git_probe_on_macos_tcc_protected_home_subdirs() {
        let root =
            std::env::temp_dir().join(format!("af-tcc-fs-test-{}", af_desk_db::write::new_uuid()));
        let fake_home = root.join("home");
        let data_dir = root.join("data");
        fs::create_dir_all(&data_dir).expect("data dir");

        for protected in MACOS_TCC_PROTECTED_HOME_DIRS {
            fs::create_dir_all(fake_home.join(protected).join(".git")).expect("protected git dir");
        }
        fs::create_dir_all(fake_home.join("Projects").join(".git")).expect("projects git dir");
        fs::create_dir_all(fake_home.join("Projects").join("Desktop").join(".git"))
            .expect("nested desktop git dir");

        let home_str = fake_home.display().to_string();
        let home_payload =
            list_fs_directories_payload(None, false, &home_str, &data_dir).expect("list home");
        let entries = home_payload["entries"].as_array().expect("entries array");

        for protected in MACOS_TCC_PROTECTED_HOME_DIRS {
            let entry = entries
                .iter()
                .find(|e| e["name"].as_str() == Some(*protected))
                .unwrap_or_else(|| panic!("missing entry for {protected}"));
            assert_eq!(
                entry["isGitRepo"].as_bool(),
                Some(false),
                "expected .git probe to be skipped for $HOME/{protected}"
            );
        }
        let projects = entries
            .iter()
            .find(|e| e["name"].as_str() == Some("Projects"))
            .expect("Projects entry");
        assert_eq!(projects["isGitRepo"].as_bool(), Some(true));

        let projects_path = fake_home.join("Projects").display().to_string();
        #[cfg(unix)]
        {
            let symlink_to_desktop = fake_home.join("Projects").join("link-desktop");
            std::os::unix::fs::symlink(fake_home.join("Desktop"), &symlink_to_desktop)
                .expect("symlink to Desktop");
            let nested_library_sub = fake_home.join("Library").join("NestedApp");
            fs::create_dir_all(nested_library_sub.join(".git")).expect("nested library git");
            let library_path = fake_home.join("Library").display().to_string();
            let lib_payload =
                list_fs_directories_payload(Some(&library_path), false, &home_str, &data_dir)
                    .expect("list library");
            let nested_lib_entry = lib_payload["entries"]
                .as_array()
                .expect("library entries")
                .iter()
                .find(|e| e["name"].as_str() == Some("NestedApp"))
                .expect("NestedApp entry");
            assert_eq!(nested_lib_entry["isGitRepo"].as_bool(), Some(false));
        }
        let nested_payload =
            list_fs_directories_payload(Some(&projects_path), false, &home_str, &data_dir)
                .expect("list nested");
        let nested_entries = nested_payload["entries"]
            .as_array()
            .expect("nested entries");
        let nested_desktop = nested_entries
            .iter()
            .find(|e| e["name"].as_str() == Some("Desktop"))
            .expect("nested Desktop");
        assert_eq!(nested_desktop["isGitRepo"].as_bool(), Some(true));
        #[cfg(unix)]
        {
            let link_entry = nested_entries
                .iter()
                .find(|e| e["name"].as_str() == Some("link-desktop"))
                .expect("symlink entry");
            assert_eq!(link_entry["isGitRepo"].as_bool(), Some(false));
        }

        let missing_path = fake_home.join("does-not-exist").display().to_string();
        assert_eq!(
            list_fs_directories_payload(Some(&missing_path), false, &home_str, &data_dir)
                .unwrap_err()
                .1,
            "folder_not_found"
        );
        let file_path = fake_home.join("plain.txt");
        fs::write(&file_path, b"hello").expect("write plain file");
        let file_str = file_path.display().to_string();
        assert_eq!(
            list_fs_directories_payload(Some(&file_str), false, &home_str, &data_dir)
                .unwrap_err()
                .1,
            "not_a_folder"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let locked_dir = fake_home.join("locked");
            fs::create_dir_all(&locked_dir).expect("locked dir");
            fs::set_permissions(&locked_dir, fs::Permissions::from_mode(0o000)).expect("chmod 000");
            let locked_str = locked_dir.display().to_string();
            let err = list_fs_directories_payload(Some(&locked_str), false, &home_str, &data_dir);
            fs::set_permissions(&locked_dir, fs::Permissions::from_mode(0o755))
                .expect("restore perms");
            assert_eq!(err.unwrap_err().1, "folder_unreadable");
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn codex_image_engine_evaluates_disabled_accounts_and_probes() {
        let root = std::env::temp_dir().join(format!(
            "af-img-eng-unit-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let data_dir = root.join("data");
        fs::create_dir_all(&data_dir).expect("mkdir data");

        let probe_env = SetupProbeEnv::for_isolated_path(
            root.join("bin"),
            root.join("home"),
            crate::setup_status::DEFAULT_COMMAND_TIMEOUT,
        );
        let (avail_disabled, reason_disabled) =
            super::evaluate_codex_image_engine(&data_dir, &probe_env, &["codex".to_string()], &[]);
        assert!(!avail_disabled);
        assert!(reason_disabled.unwrap_or_default().contains("비활성화"));

        let api_acc = json!({
            "id": "acc-codex-api",
            "providerKind": "codex",
            "authMode": "api_key",
            "vaultSecretRef": "vault:openai.apiKey",
            "enabled": true,
            "archivedAt": Value::Null,
        });
        fs::write(
            data_dir.join("secrets.json"),
            r#"{"openai.apiKey":"sk-test-123"}"#,
        )
        .expect("write secrets");
        let (avail_api, _) =
            super::evaluate_codex_image_engine(&data_dir, &probe_env, &[], &[api_acc]);
        assert!(avail_api);

        let sub_acc = json!({
            "id": "acc-codex-sub",
            "providerKind": "codex",
            "authMode": "subscription_cli",
            "enabled": true,
            "archivedAt": Value::Null,
        });
        fs::write(
            data_dir.join("provider-account-probes.json"),
            r#"{"acc-codex-sub":{"authState":"ready","lastCheckedAt":"2026-12-07T00:00:00Z"}}"#,
        )
        .expect("write probes");
        let (avail_sub, _) =
            super::evaluate_codex_image_engine(&data_dir, &probe_env, &[], &[sub_acc]);
        assert!(avail_sub);

        assert_eq!(
            super::artifact_local_date("2026-12-07T00:00:00Z")
                .as_deref()
                .map(str::len),
            Some(10)
        );

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn artifact_links_to_credential_files_are_refused_in_every_spelling_of_the_data_dir() {
        let root = std::env::temp_dir().join(format!(
            "af-spelled-artifact-{}",
            af_desk_db::write::new_uuid()
        ));
        fs::create_dir_all(&root).expect("mkdir");
        let root = fs::canonicalize(&root).expect("canonicalize root");
        fs::write(root.join("auth.json"), "canary").expect("credential file");
        fs::write(root.join("report.md"), "report").expect("artifact file");
        for (link, target) in [("a.md", "auth.json"), ("b.md", "report.md")] {
            std::os::unix::fs::symlink(target, root.join(link)).expect("symlink");
        }
        let mut data_dirs = vec![root.clone()];
        if cfg!(target_os = "macos") {
            data_dirs.push(format!("/System/Volumes/Data{}", root.display()).into());
        }
        for data_dir in data_dirs {
            for (link, forbidden) in [("a.md", true), ("b.md", false)] {
                let resolved =
                    super::resolve_contained_path(&data_dir, link).expect("resolve artifact");
                assert_eq!(
                    super::is_forbidden_artifact_target(&resolved, &data_dir),
                    forbidden,
                    "{}",
                    resolved.display()
                );
            }
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn every_spelling_of_the_data_dir_is_refused_by_the_folder_list() {
        let root = std::env::temp_dir().join(format!(
            "af-spelled-fs-list-{}",
            af_desk_db::write::new_uuid()
        ));
        for dir in ["home/repo", "data/vault"] {
            fs::create_dir_all(root.join(dir)).expect("mkdir");
        }
        let root = fs::canonicalize(&root).expect("canonicalize root");
        let home = root.join("home").display().to_string();
        let list = |path: String| {
            super::list_fs_directories_payload(Some(&path), true, &home, &root.join("data"))
        };
        for prefix in ["", "/System/Volumes/Data", "/.nofollow", "/.resolve/1"] {
            for refused in ["data", "data/vault"] {
                let path = format!("{prefix}{}/{refused}", root.display());
                assert!(
                    list(path.clone()).is_err_and(|(status, _, _)| status == StatusCode::FORBIDDEN),
                    "{path}"
                );
            }
            let path = format!("{prefix}{home}");
            let listed = list(path.clone()).expect("list home");
            assert_eq!(listed["path"], json!(home), "{path}");
            assert_eq!(listed["entries"][0]["name"], json!("repo"), "{path}");
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn read_guards_preserve_main_behavior_and_reject_symlink_loops() {
        use std::os::unix::fs::symlink;

        assert!(!super::is_forbidden_config_relative_path(Path::new(
            "../secret.txt"
        )));
        assert!(super::is_forbidden_config_relative_path(Path::new(
            ".git/config"
        )));
        assert!(super::is_forbidden_config_relative_path(Path::new(
            ".GIT/config"
        )));
        assert!(!super::is_forbidden_config_relative_path(Path::new(
            ".gitignore"
        )));
        assert!(!super::is_forbidden_config_relative_path(Path::new(
            ".github/workflows/ci.yml"
        )));
        assert!(super::is_forbidden_config_relative_path(Path::new(
            ".agent-flow/state.json"
        )));
        assert!(super::is_forbidden_config_relative_path(Path::new(
            ".ssh/id_rsa"
        )));

        let root = std::env::temp_dir().join(format!(
            "af-sysfs-h2-loop-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0)
        ));
        let data_dir = root.join("data");
        let home_dir = root.join("home");
        fs::create_dir_all(&data_dir).expect("data");
        fs::create_dir_all(&home_dir).expect("home");
        let loop_a = root.join("loop_a");
        let loop_b = root.join("loop_b");
        symlink(&loop_b, &loop_a).expect("symlink loop_a");
        symlink(&loop_a, &loop_b).expect("symlink loop_b");

        let err = super::list_fs_directories_payload(
            loop_a.to_str(),
            true,
            &home_dir.to_string_lossy(),
            &data_dir,
        )
        .expect_err("symlink loop must return 404 folder_not_found");
        assert_eq!(err.0, StatusCode::NOT_FOUND);
        assert_eq!(err.1, "folder_not_found");

        let _ = fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod is_executable_tests {
    use std::sync::Arc;

    use http_body_util::BodyExt;

    use super::*;

    async fn call_route(
        db: &Arc<DeskDb>,
        data_dir: &Path,
        path: &str,
        raw_query: Option<&str>,
    ) -> (StatusCode, Value) {
        call_route_with_discovery(db, data_dir, path, raw_query, None).await
    }

    async fn call_route_with_discovery(
        db: &Arc<DeskDb>,
        data_dir: &Path,
        path: &str,
        raw_query: Option<&str>,
        model_discovery: Option<&Arc<crate::model_discovery::ModelDiscoveryCache>>,
    ) -> (StatusCode, Value) {
        let host_state =
            crate::routes_wave0::HostRuntimeState::new(crate::config::HostMode::Normal);
        let ctx = Batch1Context {
            grant: af_policy::ElevationGrant::Absent,
            actor: "desktop_owner:local-human",
            db,
            af_attach: None,
            data_dir,
            version: "test",
            started_at: std::time::Instant::now(),
            host_state: &host_state,
            model_discovery,
            usage_cache: None,
            csp_host: None,
            skip_csp: true,
            host_mode: crate::config::HostMode::Normal,
            raw_query,
            capability_probe: crate::capability::ProbeCtx::default(),
            recall_scope: Ok(crate::approved_recall::RecallProjectScope::Unrestricted),
            subagent_control: None,
            work_tasks: None,
            session: None,
        };
        let resp = handle(path, &ctx).await.expect("route response");
        let status = resp.status();
        let bytes = resp.into_body().collect().await.expect("body").to_bytes();
        let json: Value = serde_json::from_slice(&bytes).expect("json body");
        (status, json)
    }

    #[tokio::test]
    async fn artifacts_and_files_endpoints_expose_is_executable_and_preserve_guards() {
        let root = std::env::temp_dir().join(format!(
            "af-exec-meta-test-{}-{}",
            std::process::id(),
            af_desk_db::write::new_uuid()
        ));
        let data_dir = root.join("data");
        let art_dir = data_dir.join("artifacts");
        let proj_dir = root.join("project");
        let outside_file = root.join("outside.txt");
        fs::create_dir_all(&art_dir).expect("mkdir artifacts");
        fs::create_dir_all(&proj_dir).expect("mkdir project");
        fs::write(&outside_file, b"outside").expect("write outside");

        let art_sh = art_dir.join("run.sh");
        let art_cmd = art_dir.join("open.command");
        let art_bin = art_dir.join("helper");
        let art_md = art_dir.join("notes.md");
        let art_plain = art_dir.join("data.txt");
        let art_app_dir = art_dir.join("Sample.app");
        fs::write(&art_sh, b"echo hi\n").expect("write art_sh");
        fs::write(&art_cmd, b"echo hi\n").expect("write art_cmd");
        fs::write(&art_bin, b"#!/bin/sh\necho ok\n").expect("write art_bin");
        fs::write(&art_md, b"# notes\n").expect("write art_md");
        fs::write(&art_plain, b"plain\n").expect("write art_plain");
        fs::create_dir_all(&art_app_dir).expect("mkdir app");

        let proj_sh = proj_dir.join("build.sh");
        let proj_bin = proj_dir.join("runner");
        let proj_txt = proj_dir.join("readme.txt");
        fs::write(&proj_sh, b"echo build\n").expect("write proj_sh");
        fs::write(&proj_bin, b"#!/bin/sh\nexit 0\n").expect("write proj_bin");
        fs::write(&proj_txt, b"hello\n").expect("write proj_txt");

        #[cfg(unix)]
        {
            use std::os::unix::fs::{PermissionsExt, symlink};
            fs::set_permissions(&outside_file, fs::Permissions::from_mode(0o755))
                .expect("chmod outside");
            symlink(&outside_file, art_dir.join("outside-link")).expect("symlink outside");
            fs::set_permissions(&art_sh, fs::Permissions::from_mode(0o644)).expect("chmod art_sh");
            fs::set_permissions(&art_cmd, fs::Permissions::from_mode(0o644))
                .expect("chmod art_cmd");
            fs::set_permissions(&art_bin, fs::Permissions::from_mode(0o755))
                .expect("chmod art_bin");
            fs::set_permissions(&art_md, fs::Permissions::from_mode(0o644)).expect("chmod art_md");
            fs::set_permissions(&art_plain, fs::Permissions::from_mode(0o644))
                .expect("chmod art_plain");
            fs::set_permissions(&art_app_dir, fs::Permissions::from_mode(0o755))
                .expect("chmod app");
            fs::set_permissions(&proj_sh, fs::Permissions::from_mode(0o644))
                .expect("chmod proj_sh");
            fs::set_permissions(&proj_bin, fs::Permissions::from_mode(0o755))
                .expect("chmod proj_bin");
            fs::set_permissions(&proj_txt, fs::Permissions::from_mode(0o644))
                .expect("chmod proj_txt");
        }

        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("db"),
        );
        let proj_str = proj_dir.display().to_string();
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO projects (id, kind, name, slug, path, created_at, updated_at)
                 VALUES ('p1', 'local', 'Demo', 'demo', ?1, '2026-12-26T00:00:00Z', '2026-12-26T00:00:00Z')",
                [&proj_str],
            )?;
            for (id, name, path) in [
                ("a-sh", "run.sh", "artifacts/run.sh"),
                ("a-cmd", "open.command", "artifacts/open.command"),
                ("a-app", "Sample.app", "artifacts/Sample.app"),
                ("a-bin", "helper", "artifacts/helper"),
                ("a-md", "notes.md", "artifacts/notes.md"),
                ("a-txt", "data.txt", "artifacts/data.txt"),
                ("a-path-sh", "report.txt", "artifacts/run.sh"),
                ("a-esc", "escape.txt", "../outside.txt"),
                ("a-sym-esc", "outside-link", "artifacts/outside-link"),
                ("a-dot", "dot", "."),
                ("a-empty", "empty", ""),
            ] {
                conn.execute(
                    "INSERT INTO artifacts (id, kind, name, media_type, path, size_bytes, project_id, created_at)
                     VALUES (?1, 'file', ?2, 'application/octet-stream', ?3, 8, 'p1', '2026-12-26T00:00:00Z')",
                    [id, name, path],
                )?;
            }
            Ok(())
        })
        .expect("seed");

        let (st, list_json) = call_route(&db, &data_dir, "/artifacts", None).await;
        assert_eq!(st, StatusCode::OK);
        let items = list_json.as_array().expect("artifacts array");

        let mut expected = vec![
            ("a-sh", true),
            ("a-cmd", true),
            ("a-app", true),
            ("a-md", false),
            ("a-txt", false),
            ("a-path-sh", true),
            ("a-esc", false),
            ("a-dot", false),
            ("a-empty", false),
        ];
        if cfg!(unix) {
            expected.push(("a-bin", true));
            expected.push(("a-sym-esc", false));
        }

        for (id, want_exec) in expected {
            let entry = items
                .iter()
                .find(|item| item["id"].as_str() == Some(id))
                .unwrap_or_else(|| panic!("missing artifact {id}"));
            assert_eq!(
                entry["isExecutable"].as_bool(),
                Some(want_exec),
                "list mismatch for {id}: {entry}"
            );
            let (meta_st, meta_json) =
                call_route(&db, &data_dir, &format!("/artifacts/{id}/meta"), None).await;
            assert_eq!(meta_st, StatusCode::OK);
            assert_eq!(
                meta_json["isExecutable"].as_bool(),
                Some(want_exec),
                "meta mismatch for {id}: {meta_json}"
            );
            assert_eq!(meta_json["id"].as_str(), Some(id));
        }

        let (st_sh, f_sh) = call_route(
            &db,
            &data_dir,
            "/files",
            Some("root=project&projectId=p1&path=build.sh"),
        )
        .await;
        assert_eq!(st_sh, StatusCode::OK);
        assert_eq!(f_sh["isExecutable"].as_bool(), Some(true));
        assert_eq!(f_sh["exists"].as_bool(), Some(true));

        #[cfg(unix)]
        {
            let (st_bin, f_bin) = call_route(
                &db,
                &data_dir,
                "/files",
                Some("root=project&projectId=p1&path=runner"),
            )
            .await;
            assert_eq!(st_bin, StatusCode::OK);
            assert_eq!(f_bin["isExecutable"].as_bool(), Some(true));
        }

        let (st_txt, f_txt) = call_route(
            &db,
            &data_dir,
            "/files",
            Some("root=project&projectId=p1&path=readme.txt"),
        )
        .await;
        assert_eq!(st_txt, StatusCode::OK);
        assert_eq!(f_txt["isExecutable"].as_bool(), Some(false));

        let (st_missing_sh, f_missing_sh) = call_route(
            &db,
            &data_dir,
            "/files",
            Some("root=project&projectId=p1&path=missing.sh"),
        )
        .await;
        assert_eq!(st_missing_sh, StatusCode::OK);
        assert_eq!(f_missing_sh["exists"].as_bool(), Some(false));
        assert_eq!(f_missing_sh["isExecutable"].as_bool(), Some(true));

        let (st_missing_txt, f_missing_txt) = call_route(
            &db,
            &data_dir,
            "/files",
            Some("root=project&projectId=p1&path=missing.txt"),
        )
        .await;
        assert_eq!(st_missing_txt, StatusCode::OK);
        assert_eq!(f_missing_txt["exists"].as_bool(), Some(false));
        assert_eq!(f_missing_txt["isExecutable"].as_bool(), Some(false));

        let (st_forbid, err_forbid) = call_route(
            &db,
            &data_dir,
            "/files",
            Some("root=project&projectId=p1&path=.git/config"),
        )
        .await;
        assert_eq!(st_forbid, StatusCode::FORBIDDEN);
        assert_eq!(err_forbid["error"]["code"].as_str(), Some("forbidden_file"));

        let (st_bad, err_bad) = call_route(
            &db,
            &data_dir,
            "/files",
            Some("root=project&projectId=p1&path=../outside.txt"),
        )
        .await;
        assert_eq!(st_bad, StatusCode::BAD_REQUEST);
        assert_eq!(err_bad["error"]["code"].as_str(), Some("invalid_path"));

        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn execution_backends_reports_web_contract_and_legacy_fields() {
        let root = std::env::temp_dir().join(format!(
            "af-exec-backends-test-{}-{}",
            std::process::id(),
            af_desk_db::write::new_uuid()
        ));
        let fake_home = root.join("home");
        let empty_bin = root.join("empty-bin");
        fs::create_dir_all(&fake_home).expect("mkdir fake home");
        fs::create_dir_all(&empty_bin).expect("mkdir empty bin");
        let discovery = Arc::new(
            crate::model_discovery::ModelDiscoveryCache::new_with_isolation(
                Some(&root),
                Some(fake_home),
                Some(empty_bin.display().to_string()),
                true,
            ),
        );
        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("db"),
        );
        let (st, json) =
            call_route_with_discovery(&db, &root, "/execution/backends", None, Some(&discovery))
                .await;
        assert_eq!(st, StatusCode::OK);
        let backends = json["backends"].as_array().expect("backends array");
        assert_eq!(backends.len(), 2);

        let local = &backends[0];
        assert_eq!(local["id"], "local");
        assert_eq!(local["backend"], "local");
        assert_eq!(local["available"], true);
        assert_eq!(local["code"], "ok");
        assert_eq!(local["version"], "test");
        assert_eq!(local["label"], "Local");
        assert!(local["reason"].is_null());
        assert!(local["fix"].is_null());

        let docker = &backends[1];
        assert_eq!(docker["id"], "docker");
        assert_eq!(docker["backend"], "docker");
        assert_eq!(docker["label"], "Docker");
        assert_eq!(docker["available"], false);
        assert_eq!(docker["code"], "not_found");
        assert!(docker["version"].is_null());
        assert!(docker["reason"].as_str().is_some_and(|s| !s.is_empty()));
        assert!(docker["fix"].as_str().is_some_and(|s| !s.is_empty()));

        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    fn write_executable_script(dir: &Path, script: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        fs::create_dir_all(dir).expect("mkdir script dir");
        let path = dir.join("docker");
        fs::write(&path, script).expect("write script");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod script");
        path
    }

    #[tokio::test]
    async fn docker_backend_detection_distinguishes_missing_daemon_down_timeout_and_ready() {
        let root = std::env::temp_dir().join(format!(
            "af-docker-detect-test-{}-{}",
            std::process::id(),
            af_desk_db::write::new_uuid()
        ));
        let empty_bin = root.join("empty-bin");
        let ready_bin = root.join("ready-bin");
        let down_bin = root.join("down-bin");
        let fail_bin = root.join("fail-bin");
        let slow_bin = root.join("slow-bin");
        let env_bin = root.join("env-bin");
        let fake_home = root.join("home");
        fs::create_dir_all(&empty_bin).expect("empty bin");
        fs::create_dir_all(&fake_home).expect("fake home");

        let missing_env =
            SetupProbeEnv::for_isolated_path(empty_bin, fake_home.clone(), Duration::from_secs(2));
        let missing = detect_docker_backend_with(&missing_env, |_| async {
            panic!("probe must not run when binary is missing")
        })
        .await;
        assert!(!missing.available);
        assert_eq!(missing.code, "not_found");
        assert!(missing.version.is_none());
        assert!(missing.reason.as_deref().is_some_and(|s| !s.is_empty()));
        assert!(missing.fix.as_deref().is_some_and(|s| !s.is_empty()));

        #[cfg(unix)]
        let fake_docker = write_executable_script(&ready_bin, "#!/bin/sh\necho 29.6.1\n");
        #[cfg(not(unix))]
        let fake_docker = {
            fs::create_dir_all(&ready_bin).expect("ready bin");
            let p = ready_bin.join("docker");
            fs::write(&p, "stub").expect("write fake docker");
            p
        };

        let present_env = SetupProbeEnv::for_isolated_path(
            ready_bin.clone(),
            fake_home.clone(),
            Duration::from_secs(10),
        );
        let mut observed_launch = None;
        let ready = detect_docker_backend_with(&present_env, |launch| {
            observed_launch = Some(launch);
            async {
                DockerProbeOutcome::Exited {
                    code: Some(0),
                    stdout: "29.6.1\n".to_string(),
                    stderr: String::new(),
                }
            }
        })
        .await;
        let launch = observed_launch.expect("launch captured");
        assert_eq!(launch.program, fake_docker);
        assert_eq!(launch.timeout, DOCKER_DETECT_TIMEOUT);
        assert_eq!(launch.path, ready_bin.display().to_string());
        assert!(launch.isolated);
        assert!(!ready.available);
        assert_eq!(ready.code, "detect_failed");
        assert_eq!(ready.version.as_deref(), Some("29.6.1"));
        assert_eq!(
            ready.reason.as_deref(),
            Some(DOCKER_UNSUPPORTED_RUNTIME_REASON)
        );
        assert!(ready.fix.is_none());

        let mut enriched_env =
            SetupProbeEnv::for_isolated_path(ready_bin, fake_home.clone(), Duration::from_secs(2));
        enriched_env.use_enriched_home_dirs = true;
        enriched_env.system_dirs = vec![root.join("extra-sys-bin")];
        let enriched_path = effective_probe_search_path(&enriched_env);
        assert!(
            enriched_path.contains(&root.join("extra-sys-bin").display().to_string()),
            "expected enriched system dir in {enriched_path}"
        );

        let daemon_down = classify_docker_probe_outcome(DockerProbeOutcome::Exited {
            code: Some(1),
            stdout: String::new(),
            stderr: "Cannot connect to the Docker daemon at unix:///var/run/docker.sock. Is the docker daemon running?".to_string(),
        });
        assert!(!daemon_down.available);
        assert_eq!(daemon_down.code, "daemon_down");
        assert!(daemon_down.version.is_none());
        assert!(daemon_down.fix.is_some());

        let broken_shim = classify_docker_probe_outcome(DockerProbeOutcome::Exited {
            code: Some(127),
            stdout: String::new(),
            stderr: "sh: /missing/docker-shim: No such file or directory".to_string(),
        });
        assert!(!broken_shim.available);
        assert_eq!(broken_shim.code, "detect_failed");

        let tls_error = classify_docker_probe_outcome(DockerProbeOutcome::Exited {
            code: Some(1),
            stdout: String::new(),
            stderr: "error during connect: Get https://127.0.0.1:2376/v1.45/version: x509: certificate signed by unknown authority".to_string(),
        });
        assert!(!tls_error.available);
        assert_eq!(tls_error.code, "detect_failed");

        let generic_fail = classify_docker_probe_outcome(DockerProbeOutcome::Exited {
            code: Some(2),
            stdout: String::new(),
            stderr: "Authorization: Bearer CANARY_TAIL_SECRET".to_string(),
        });
        assert!(!generic_fail.available);
        assert_eq!(generic_fail.code, "detect_failed");
        let generic_reason = generic_fail.reason.as_deref().unwrap_or("");
        assert!(
            !generic_reason.contains("CANARY_TAIL_SECRET"),
            "{generic_reason}"
        );

        let long_detail = sanitize_docker_detail(&"x".repeat(MAX_DOCKER_DETAIL_CHARS + 50));
        assert_eq!(long_detail.chars().count(), MAX_DOCKER_DETAIL_CHARS + 1);
        assert!(long_detail.ends_with('…'));

        let timed_out = classify_docker_probe_outcome(DockerProbeOutcome::TimedOut);
        assert!(!timed_out.available);
        assert_eq!(timed_out.code, "daemon_down");
        assert!(timed_out.fix.is_some());

        for invalid in [
            "  \n",
            "Loading docker wrapper...\n29.6.1\n",
            "2026\n",
            "Bearer CANARY_TAIL_SECRET\n",
            &format!("{}\n", "1.2".repeat(30)),
        ] {
            let parsed = classify_docker_probe_outcome(DockerProbeOutcome::Exited {
                code: Some(0),
                stdout: invalid.to_string(),
                stderr: String::new(),
            });
            assert!(!parsed.available);
            assert_eq!(parsed.code, "detect_failed");
            assert!(
                parsed.version.is_none(),
                "unexpected version for {invalid:?}"
            );
        }

        let spawn_err = classify_docker_probe_outcome(DockerProbeOutcome::SpawnError(
            "permission denied".to_string(),
        ));
        assert!(!spawn_err.available);
        assert_eq!(spawn_err.code, "detect_failed");

        #[cfg(unix)]
        {
            let real_ready =
                detect_docker_backend_with(&present_env, run_docker_version_probe).await;
            assert!(!real_ready.available);
            assert_eq!(real_ready.code, "detect_failed");
            assert_eq!(real_ready.version.as_deref(), Some("29.6.1"));
            assert_eq!(
                real_ready.reason.as_deref(),
                Some(DOCKER_UNSUPPORTED_RUNTIME_REASON)
            );

            write_executable_script(
                &down_bin,
                "#!/bin/sh\necho 'Cannot connect to the Docker daemon' >&2\nexit 1\n",
            );
            let down_env = SetupProbeEnv::for_isolated_path(
                down_bin,
                fake_home.clone(),
                Duration::from_secs(2),
            );
            let real_down = detect_docker_backend_with(&down_env, run_docker_version_probe).await;
            assert!(!real_down.available);
            assert_eq!(real_down.code, "daemon_down");

            write_executable_script(&fail_bin, "#!/bin/sh\necho 'unexpected flag' >&2\nexit 2\n");
            let fail_env = SetupProbeEnv::for_isolated_path(
                fail_bin,
                fake_home.clone(),
                Duration::from_secs(2),
            );
            let real_fail = detect_docker_backend_with(&fail_env, run_docker_version_probe).await;
            assert!(!real_fail.available);
            assert_eq!(real_fail.code, "detect_failed");
            assert!(
                real_fail
                    .reason
                    .as_deref()
                    .is_some_and(|r| r.contains("unexpected flag"))
            );

            let env_script = write_executable_script(
                &env_bin,
                "#!/bin/sh\nprintf '%s|%s|%s|%s\n' \"${DOCKER_HOST-}\" \"${DOCKER_CONTEXT-}\" \"${AFDESK_TOKEN-}\" \"${GH_TOKEN-}\"\n",
            );
            let mut env_cmd = tokio::process::Command::new(&env_script);
            env_cmd
                .env("DOCKER_HOST", "unix:///tmp/leaked.sock")
                .env("DOCKER_CONTEXT", "leaked-ctx")
                .env(crate::config::TOKEN_ENV_VAR, "leaked-token")
                .env("GH_TOKEN", "leaked-gh");
            let env_launch = DockerProbeLaunch {
                program: env_script,
                timeout: Duration::from_secs(2),
                path: env_bin.display().to_string(),
                home: fake_home.clone(),
                isolated: true,
            };
            apply_docker_probe_env(&mut env_cmd, &env_launch);
            let env_out = env_cmd.output().await.expect("env script output");
            assert!(env_out.status.success());
            assert_eq!(String::from_utf8_lossy(&env_out.stdout).trim(), "|||");

            write_executable_script(
                &slow_bin,
                "#!/bin/sh\nif [ -x /bin/sleep ]; then exec /bin/sleep 2; else exec /usr/bin/sleep 2; fi\n",
            );
            let short_env =
                SetupProbeEnv::for_isolated_path(slow_bin, fake_home, Duration::from_millis(120));
            let real_timeout =
                detect_docker_backend_with(&short_env, run_docker_version_probe).await;
            assert!(!real_timeout.available);
            assert_eq!(real_timeout.code, "daemon_down", "{real_timeout:?}");
            assert!(
                real_timeout
                    .reason
                    .as_deref()
                    .is_some_and(|r| r.contains("시간 초과"))
            );
        }

        let _ = fs::remove_dir_all(&root);
    }
}
