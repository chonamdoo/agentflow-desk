use std::collections::{HashMap, HashSet};
use std::time::Duration;

use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::client::{DeskClient, decode_json_response};
use crate::error::DeskError;

const AF_PROJECT_ADD_TIMEOUT: Duration = Duration::from_secs(60);
const PROJECT_CLONE_TIMEOUT: Duration = Duration::from_secs(120);

const V1_KIT_MARKER: &str = "a v1 installation (.agent-flow/kit.json) is present";
const V1_REGISTRATIONS_BANNER: &str = "v1 registrations are present";
const V1_INEXACT_MARKER: &str = "not an exact v1 registration of this checkout";
const V1_INEXACT_SUFFIX: &str =
    " (not an exact v1 registration of this checkout — remove it yourself)";
const V1_ENTRY_PREFIX: &str = "af install: v1 registration: ";
const V1_NOT_REMOVED_PREFIX: &str = "af install: v1 registration not removed (";
const MAX_DISPLAYED_V1_FILES: usize = 4;

/// Structured legacy v1 hook/kit registration refusal parsed from `af` stderr.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct V1RegistrationDiagnostic {
    pub files: Vec<String>,
    pub entry_count: usize,
    pub has_v1_kit: bool,
    pub has_inexact_entries: bool,
    pub can_auto_cleanup: bool,
}

/// Structured user-facing project-add failure separating plain Korean copy from raw diagnostics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectAddFailure {
    pub summary_ko: String,
    pub guidance_ko: Option<String>,
    pub raw_detail: Option<String>,
    pub v1_registration: Option<V1RegistrationDiagnostic>,
    pub retry_path: Option<String>,
}

impl ProjectAddFailure {
    /// Creates a plain Korean project-add failure without raw diagnostic details.
    pub fn plain(summary_ko: impl Into<String>) -> Self {
        Self {
            summary_ko: summary_ko.into(),
            guidance_ko: None,
            raw_detail: None,
            v1_registration: None,
            retry_path: None,
        }
    }

    /// Wraps a transport, HTTP, or protocol `DeskError` without exposing raw internal tokens in the primary summary.
    pub fn from_desk_error(err: DeskError, retry_path: Option<String>) -> Self {
        match err {
            DeskError::InvalidConfig(detail) => Self {
                summary_ko: "입력한 경로 또는 저장소 주소를 확인해 주세요.".to_string(),
                guidance_ko: None,
                raw_detail: non_empty_trimmed(&detail),
                v1_registration: None,
                retry_path,
            },
            DeskError::Transport(detail) => Self {
                summary_ko: "서버와 통신하지 못했습니다. 연결 상태를 확인한 뒤 다시 시도해 주세요."
                    .to_string(),
                guidance_ko: None,
                raw_detail: non_empty_trimmed(&detail),
                v1_registration: None,
                retry_path,
            },
            DeskError::HttpStatus { status, message, .. } => Self {
                summary_ko: format!("프로젝트 요청을 처리하지 못했습니다 (HTTP {status})."),
                guidance_ko: Some(
                    "아래 문제 해결 정보에서 자세한 원인을 확인할 수 있습니다.".to_string(),
                ),
                raw_detail: non_empty_trimmed(&message),
                v1_registration: None,
                retry_path,
            },
            DeskError::SessionRevoked => Self::plain("세션이 만료되었습니다. 다시 연결해 주세요."),
            DeskError::Protocol(message) => {
                let trimmed = message.trim();
                let is_korean = trimmed.chars().any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c));
                if is_korean && !trimmed.contains('\n') && trimmed.len() <= 180 {
                    Self {
                        summary_ko: trimmed.to_string(),
                        guidance_ko: None,
                        raw_detail: None,
                        v1_registration: None,
                        retry_path,
                    }
                } else {
                    Self {
                        summary_ko: "프로젝트 요청을 처리하지 못했습니다.".to_string(),
                        guidance_ko: Some(
                            "아래 문제 해결 정보에서 자세한 원인을 확인할 수 있습니다."
                                .to_string(),
                        ),
                        raw_detail: non_empty_trimmed(trimmed),
                        v1_registration: None,
                        retry_path,
                    }
                }
            }
            other => Self {
                summary_ko: "프로젝트 요청을 처리하지 못했습니다.".to_string(),
                guidance_ko: Some(
                    "아래 문제 해결 정보에서 자세한 원인을 확인할 수 있습니다.".to_string(),
                ),
                raw_detail: non_empty_trimmed(&other.to_string()),
                v1_registration: None,
                retry_path,
            },
        }
    }
}

fn non_empty_trimmed(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn count_ascii_lowercase(value: &str) -> usize {
    value.bytes().filter(u8::is_ascii_lowercase).count()
}

fn parse_v1_entry_body(body: &str) -> Option<(&str, &str, &str)> {
    let (file, rest) = body.split_once(' ')?;
    let file = file.trim();
    let (event, command) = rest.split_once(':')?;
    let event = event.trim();
    let command = command.trim();
    if file.is_empty() || event.is_empty() {
        return None;
    }
    Some((file, event, command))
}

/// Parses legacy v1 hook/kit refusal diagnostics from `af` stderr and deduplicates case-insensitive paths.
pub fn parse_v1_registration_refusal(stderr: &str) -> Option<V1RegistrationDiagnostic> {
    let mut has_v1_kit = false;
    let mut has_inexact_entries = false;
    let mut saw_banner = false;
    let mut file_order: Vec<String> = Vec::new();
    let mut preferred_by_lower: HashMap<String, String> = HashMap::new();
    let mut unique_entries: HashSet<(String, String, String)> = HashSet::new();

    let mut record_file = |file: &str| -> String {
        let lower = file.to_ascii_lowercase();
        match preferred_by_lower.get(&lower) {
            None => {
                file_order.push(lower.clone());
                preferred_by_lower.insert(lower.clone(), file.to_string());
            }
            Some(existing) if count_ascii_lowercase(file) > count_ascii_lowercase(existing) => {
                preferred_by_lower.insert(lower.clone(), file.to_string());
            }
            Some(_) => {}
        }
        lower
    };

    for raw_line in stderr.lines() {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        if line.contains(V1_KIT_MARKER) {
            has_v1_kit = true;
            continue;
        }
        if line.contains(V1_REGISTRATIONS_BANNER) {
            saw_banner = true;
            continue;
        }
        if let Some(rest) = line.strip_prefix(V1_NOT_REMOVED_PREFIX) {
            has_inexact_entries = true;
            if let Some((_, body)) = rest.split_once("): ")
                && let Some((file, event, command)) = parse_v1_entry_body(body)
            {
                let file_lower = record_file(file);
                unique_entries.insert((file_lower, event.to_string(), command.to_string()));
            }
            continue;
        }
        if let Some(mut body) = line.strip_prefix(V1_ENTRY_PREFIX) {
            if body.contains(V1_INEXACT_MARKER) {
                has_inexact_entries = true;
                if let Some(stripped) = body.strip_suffix(V1_INEXACT_SUFFIX) {
                    body = stripped;
                }
            }
            if let Some((file, event, command)) = parse_v1_entry_body(body) {
                let file_lower = record_file(file);
                unique_entries.insert((file_lower, event.to_string(), command.to_string()));
            }
        }
    }

    if !has_v1_kit && !saw_banner && unique_entries.is_empty() && !has_inexact_entries {
        return None;
    }

    let files = file_order
        .into_iter()
        .filter_map(|lower| preferred_by_lower.remove(&lower))
        .collect();
    let entry_count = unique_entries.len();
    let can_auto_cleanup = !has_v1_kit && !has_inexact_entries && (entry_count > 0 || saw_banner);

    Some(V1RegistrationDiagnostic {
        files,
        entry_count,
        has_v1_kit,
        has_inexact_entries,
        can_auto_cleanup,
    })
}

fn format_v1_file_list(files: &[String]) -> String {
    if files.len() <= MAX_DISPLAYED_V1_FILES {
        return files.join(", ");
    }
    let shown = files[..MAX_DISPLAYED_V1_FILES].join(", ");
    format!("{shown} 외 {}개", files.len() - MAX_DISPLAYED_V1_FILES)
}

fn build_v1_failure(
    v1: V1RegistrationDiagnostic,
    raw_detail: Option<String>,
    retry_path: String,
    after_cleanup_attempt: bool,
) -> Box<ProjectAddFailure> {
    let mut v1 = v1;
    if after_cleanup_attempt {
        v1.can_auto_cleanup = false;
    }
    let files_text = format_v1_file_list(&v1.files);
    let (summary_ko, guidance_ko) = if v1.has_v1_kit {
        (
            "이 저장소에 이전 버전 설치 디렉터리가 남아 있어 등록할 수 없습니다.".to_string(),
            Some(
                "저장소의 이전 버전 설정 디렉터리를 정리한 뒤 다시 추가해 주세요.".to_string(),
            ),
        )
    } else if v1.has_inexact_entries {
        let guidance = if files_text.is_empty() {
            "저장소 설정 파일에서 이전 버전 훅 항목을 직접 제거한 뒤 다시 추가해 주세요."
                .to_string()
        } else {
            format!(
                "다음 파일에서 이전 버전 훅 항목을 직접 제거한 뒤 다시 추가해 주세요: {files_text}"
            )
        };
        (
            "이 저장소에 직접 수정된 이전 버전 훅 설정이 남아 있어 자동으로 정리할 수 없습니다."
                .to_string(),
            Some(guidance),
        )
    } else if v1.can_auto_cleanup {
        let file_prefix = match (files_text.is_empty(), v1.entry_count) {
            (false, count) if count > 0 => format!("영향 파일: {files_text} (항목 {count}건). "),
            (false, _) => format!("영향 파일: {files_text}. "),
            (true, count) if count > 0 => format!("감지된 항목: {count}건. "),
            (true, _) => String::new(),
        };
        (
            "이 저장소에 이전 버전 훅 설정이 남아 있어 등록할 수 없습니다.".to_string(),
            Some(format!(
                "{file_prefix}기존 설정 파일을 백업한 뒤 이전 버전 항목만 정리하고 다시 추가할 수 있습니다."
            )),
        )
    } else {
        (
            "이전 버전 훅 설정을 정리하지 못했습니다.".to_string(),
            Some("아래 문제 해결 정보에서 자세한 원인을 확인해 주세요.".to_string()),
        )
    };

    Box::new(ProjectAddFailure {
        summary_ko,
        guidance_ko,
        raw_detail,
        v1_registration: Some(v1),
        retry_path: Some(retry_path),
    })
}

/// Pinned abort target for Model 12 R8.
///
/// Intentionally omits any `Card`/`Origin` variant so UI retry can never accidentally
/// cancel a newer run started on the same card.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AbortTarget {
    Run { project: String, run: String },
    Request { project: String, request_id: String },
}

impl AbortTarget {
    /// Returns a compact human-facing identifier for target badges (`run` or `request_id`).
    pub fn display_target_id(&self) -> &str {
        match self {
            Self::Run { run, .. } => run,
            Self::Request { request_id, .. } => request_id,
        }
    }

    /// Returns the project identifier associated with this target.
    pub fn project(&self) -> &str {
        match self {
            Self::Run { project, .. } | Self::Request { project, .. } => project,
        }
    }
}

/// Project identity returned by `POST /api/af/project-add`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AfProjectRef {
    pub id: String,
    pub path: String,
}

/// Kit status returned by `POST /api/af/project-add`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AfKitSummary {
    pub action: String,
    pub version: String,
    #[serde(default)]
    pub capabilities: Vec<String>,
}

/// Registration receipt attached to `POST /api/af/project-add` responses.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AfProjectRegistration {
    pub project: AfProjectRef,
    pub added: bool,
    pub kit: AfKitSummary,
}

/// Wire payload returned by `POST /api/projects/clone`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CloneProjectResponse {
    pub path: String,
}

/// Wire payload returned by Desk's `POST /api/af/:op` routes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfOperationResult {
    pub code: i32,
    #[serde(default)]
    pub stdout: String,
    #[serde(default)]
    pub stderr: String,
    #[serde(default, alias = "timed_out")]
    pub timed_out: bool,
    #[serde(default)]
    pub requested: Option<String>,
    #[serde(default)]
    pub origin: Option<String>,
    #[serde(default)]
    pub run: Option<String>,
    #[serde(default)]
    pub registration: Option<AfProjectRegistration>,
}

/// Classified Model 12 outcome of an `af abort` request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfAbortOutcome {
    Exit0AlreadyDone,
    Exit0Converged,
    Exit4Durable,
    Exit4PendingDurability,
    Rejected(i32),
    UnknownOutcome,
}

/// Classifies an `af abort` response according to Model 12 (§6.2).
pub fn parse_af_abort_outcome(res: Result<AfOperationResult, DeskError>) -> AfAbortOutcome {
    let Ok(op) = res else {
        return AfAbortOutcome::UnknownOutcome;
    };
    if op.timed_out {
        return AfAbortOutcome::UnknownOutcome;
    }
    match op.code {
        0 => {
            if stdout_json_indicates_already_done(&op.stdout) {
                AfAbortOutcome::Exit0AlreadyDone
            } else {
                AfAbortOutcome::Exit0Converged
            }
        }
        4 => {
            if stdout_json_confirms_durable_exit4(&op.stdout) {
                AfAbortOutcome::Exit4Durable
            } else {
                AfAbortOutcome::Exit4PendingDurability
            }
        }
        1 | 2 | 3 | 78 => AfAbortOutcome::Rejected(op.code),
        _ => AfAbortOutcome::UnknownOutcome,
    }
}

fn parse_stdout_json(stdout: &str) -> Option<Value> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
        return Some(val);
    }
    for line in trimmed.lines().rev() {
        let candidate = line.trim();
        if candidate.is_empty() {
            continue;
        }
        if let Ok(val) = serde_json::from_str::<Value>(candidate) {
            return Some(val);
        }
    }
    None
}

fn stdout_json_indicates_already_done(stdout: &str) -> bool {
    let Some(val) = parse_stdout_json(stdout) else {
        return false;
    };
    val.get("already")
        .and_then(Value::as_str)
        .is_some_and(|s| s.eq_ignore_ascii_case("done"))
}

fn stdout_json_confirms_durable_exit4(stdout: &str) -> bool {
    let Some(val) = parse_stdout_json(stdout) else {
        return false;
    };
    let Some(pending) = val.get("pending").and_then(Value::as_array) else {
        return false;
    };
    !pending
        .iter()
        .any(|entry| entry.as_str() == Some("intent_durability"))
}

#[derive(Serialize)]
struct AbortRunBody<'a> {
    project: &'a str,
    run: &'a str,
}

#[derive(Serialize)]
struct AbortRequestBody<'a> {
    project: &'a str,
    request_id: &'a str,
}

#[derive(Serialize)]
struct CloneProjectBody<'a> {
    url: &'a str,
}

#[derive(Serialize)]
struct ProjectAddBody<'a> {
    path: &'a str,
}

#[derive(Serialize)]
struct ProjectRemoveBody<'a> {
    id: &'a str,
}

/// Classified outcome of a `POST /api/af/project-remove` operation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AfProjectRemoveOutcome {
    Removed,
    NotRegistered,
    Busy(String),
    Failed(String),
}

/// Validates and trims a project identifier against the server's `SafeIdSchema`.
pub fn validate_project_id(raw: &str) -> Result<String, DeskError> {
    if raw.contains('\0') {
        return Err(DeskError::InvalidConfig(
            "project id must not contain NUL bytes".to_string(),
        ));
    }
    let trimmed = raw.trim();
    let bytes = trimmed.as_bytes();
    if bytes.is_empty() || bytes.len() > 128 || !bytes[0].is_ascii_alphanumeric() {
        return Err(DeskError::InvalidConfig(
            "project id must start with an ASCII alphanumeric character and be 1..=128 bytes"
                .to_string(),
        ));
    }
    if !bytes[1..]
        .iter()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
    {
        return Err(DeskError::InvalidConfig(
            "project id contains disallowed characters".to_string(),
        ));
    }
    Ok(trimmed.to_string())
}

/// Classifies a `POST /api/af/project-remove` response into a structured outcome with plain Korean errors.
pub fn classify_project_remove_op(op: &AfOperationResult) -> AfProjectRemoveOutcome {
    if op.timed_out {
        return AfProjectRemoveOutcome::Failed(
            "프로젝트 삭제 요청 시간이 초과되었습니다.".to_string(),
        );
    }
    if op.code == 0 {
        return AfProjectRemoveOutcome::Removed;
    }
    let lower_combined = format!("{}\n{}", op.stderr, op.stdout).to_ascii_lowercase();
    if lower_combined.contains("project_busy")
        || lower_combined.contains("active run")
        || lower_combined.contains("unfinished run")
    {
        return AfProjectRemoveOutcome::Busy(
            "진행 중인 작업이 있어 프로젝트를 삭제할 수 없습니다. 진행 중인 작업을 먼저 중단하거나 완료해 주세요."
                .to_string(),
        );
    }
    if lower_combined.contains("not found")
        || lower_combined.contains("unknown project")
        || lower_combined.contains("not registered")
        || lower_combined.contains("no such project")
        || lower_combined.contains("project_not_found")
    {
        return AfProjectRemoveOutcome::NotRegistered;
    }
    AfProjectRemoveOutcome::Failed(format!(
        "프로젝트를 삭제하지 못했습니다 (종료 코드 {}).",
        op.code
    ))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct InstallRemoveV1Body<'a> {
    path: &'a str,
    remove_v1_registrations: bool,
}

/// Validates and trims a local project path before invoking `project-add`.
pub fn validate_project_path(raw: &str) -> Result<String, DeskError> {
    if raw.contains('\0') {
        return Err(DeskError::InvalidConfig(
            "project path must not contain NUL bytes".to_string(),
        ));
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.starts_with('-') {
        return Err(DeskError::InvalidConfig(
            "project path must be non-empty and must not start with '-'".to_string(),
        ));
    }
    Ok(trimmed.to_string())
}

/// Validates and trims a Git clone URL or `owner/repo` shorthand before invoking `/api/projects/clone`.
pub fn validate_clone_url(raw: &str) -> Result<String, DeskError> {
    if raw.contains('\0') {
        return Err(DeskError::InvalidConfig(
            "clone url must not contain NUL bytes".to_string(),
        ));
    }
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed.starts_with('-')
        || trimmed.chars().any(char::is_whitespace)
    {
        return Err(DeskError::InvalidConfig(
            "clone url must be non-empty, have no whitespace, and not start with '-'".to_string(),
        ));
    }
    if !is_valid_clone_url(trimmed) {
        return Err(DeskError::InvalidConfig(
            "clone url must be https://, http://, ssh://, file://, git@host:path, or owner/repo"
                .to_string(),
        ));
    }
    Ok(trimmed.to_string())
}

fn is_valid_clone_url(value: &str) -> bool {
    if let Some((owner, repo)) = value.split_once('/')
        && !repo.contains('/')
        && is_slug_segment(owner)
        && is_slug_segment(repo)
    {
        return true;
    }
    let lower = value.to_ascii_lowercase();
    if let Some(rest) = lower
        .strip_prefix("https://")
        .or_else(|| lower.strip_prefix("http://"))
        .or_else(|| lower.strip_prefix("ssh://"))
        .or_else(|| lower.strip_prefix("file://"))
    {
        return has_non_empty_repo_tail(rest);
    }
    if let Some(after_at) = value.strip_prefix("git@")
        && let Some((host, path)) = after_at.split_once(':')
    {
        return !host.is_empty() && !host.contains('/') && has_non_empty_repo_tail(path);
    }
    false
}

fn is_slug_segment(seg: &str) -> bool {
    !seg.is_empty()
        && seg != "."
        && seg != ".."
        && seg
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | '-'))
}

fn has_non_empty_repo_tail(rest: &str) -> bool {
    let trimmed = rest.trim_end_matches('/');
    if trimmed.is_empty() {
        return false;
    }
    let last = trimmed.rsplit(['/', ':']).next().unwrap_or("");
    let repo_name = last.strip_suffix(".git").unwrap_or(last);
    !repo_name.is_empty() && repo_name != "." && repo_name != ".."
}

/// Classifies a `POST /api/af/project-add` response into a project ID or a structured Korean failure.
pub fn classify_project_add_op(
    op: AfOperationResult,
    path: &str,
) -> Result<Option<String>, Box<ProjectAddFailure>> {
    if op.timed_out {
        return Err(Box::new(ProjectAddFailure::plain(
            "프로젝트 추가 요청 시간이 초과되었습니다.",
        )));
    }
    if op.code != 0 {
        let raw_detail = non_empty_trimmed(&op.stderr).or_else(|| non_empty_trimmed(&op.stdout));
        if let Some(v1) = parse_v1_registration_refusal(&op.stderr) {
            return Err(build_v1_failure(v1, raw_detail, path.to_string(), false));
        }
        let lower_combined = format!("{}\n{}", op.stderr, op.stdout).to_ascii_lowercase();
        if op.code == 78 || lower_combined.contains("kit_upgrade_blocked") {
            return Err(Box::new(ProjectAddFailure {
                summary_ko: "진행 중인 작업이 있어 프로젝트 구성을 업데이트할 수 없습니다."
                    .to_string(),
                guidance_ko: Some(
                    "진행 중인 작업을 마치거나 중단한 뒤 다시 시도해 주세요.".to_string(),
                ),
                raw_detail,
                v1_registration: None,
                retry_path: Some(path.to_string()),
            }));
        }
        if lower_combined.contains("state_root_mismatch") {
            return Err(Box::new(ProjectAddFailure {
                summary_ko: "이 저장소는 다른 상태 경로에 등록되어 있습니다.".to_string(),
                guidance_ko: Some(
                    "환경 설정을 맞추거나 저장소 연결을 다시 지정한 뒤 시도해 주세요.".to_string(),
                ),
                raw_detail,
                v1_registration: None,
                retry_path: Some(path.to_string()),
            }));
        }
        if lower_combined.contains("project_moved") {
            return Err(Box::new(ProjectAddFailure {
                summary_ko: "이 저장소는 이전에 다른 경로로 등록되어 있습니다.".to_string(),
                guidance_ko: Some(
                    "기존 경로를 확인하거나 저장소 경로를 다시 연결한 뒤 시도해 주세요."
                        .to_string(),
                ),
                raw_detail,
                v1_registration: None,
                retry_path: Some(path.to_string()),
            }));
        }
        if lower_combined.contains("not a git")
            || lower_combined.contains("not inside a git")
            || lower_combined.contains("no git repository")
        {
            return Err(Box::new(ProjectAddFailure {
                summary_ko: "선택한 폴더가 Git 저장소가 아닙니다.".to_string(),
                guidance_ko: Some(
                    "Git 저장소 루트 폴더를 선택하거나 저장소를 클론해 추가해 주세요.".to_string(),
                ),
                raw_detail,
                v1_registration: None,
                retry_path: Some(path.to_string()),
            }));
        }
        let guidance_ko = raw_detail
            .as_ref()
            .map(|_| "아래 문제 해결 정보에서 자세한 원인을 확인할 수 있습니다.".to_string());
        return Err(Box::new(ProjectAddFailure {
            summary_ko: format!("프로젝트를 추가하지 못했습니다 (종료 코드 {}).", op.code),
            guidance_ko,
            raw_detail,
            v1_registration: None,
            retry_path: Some(path.to_string()),
        }));
    }
    if let Some(reg) = op.registration {
        if reg.kit.action == "blocked" {
            return Err(Box::new(ProjectAddFailure {
                summary_ko: "진행 중인 작업이 있어 프로젝트 구성을 업데이트할 수 없습니다."
                    .to_string(),
                guidance_ko: Some(
                    "진행 중인 작업을 마치거나 중단한 뒤 다시 시도해 주세요.".to_string(),
                ),
                raw_detail: None,
                v1_registration: None,
                retry_path: Some(path.to_string()),
            }));
        }
        if reg.project.id.trim().is_empty() {
            return Err(Box::new(ProjectAddFailure::plain(
                "서버가 비어 있는 프로젝트 ID를 반환했습니다.",
            )));
        }
        return Ok(Some(reg.project.id));
    }
    if let Some(val) = parse_stdout_json(&op.stdout) {
        if val
            .get("kit")
            .and_then(|k| k.get("action"))
            .and_then(Value::as_str)
            == Some("blocked")
        {
            return Err(Box::new(ProjectAddFailure {
                summary_ko: "진행 중인 작업이 있어 프로젝트 구성을 업데이트할 수 없습니다."
                    .to_string(),
                guidance_ko: Some(
                    "진행 중인 작업을 마치거나 중단한 뒤 다시 시도해 주세요.".to_string(),
                ),
                raw_detail: None,
                v1_registration: None,
                retry_path: Some(path.to_string()),
            }));
        }
        let project_id = val
            .get("project")
            .and_then(|p| p.get("id"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string);
        return Ok(project_id);
    }
    Ok(None)
}

fn classify_install_v1_cleanup_op(
    op: AfOperationResult,
    path: &str,
) -> Result<(), Box<ProjectAddFailure>> {
    if op.timed_out {
        return Err(Box::new(ProjectAddFailure::plain(
            "이전 버전 훅 정리 요청 시간이 초과되었습니다.",
        )));
    }
    if op.code == 0 {
        return Ok(());
    }
    let raw_detail = non_empty_trimmed(&op.stderr).or_else(|| non_empty_trimmed(&op.stdout));
    if let Some(v1) = parse_v1_registration_refusal(&op.stderr) {
        return Err(build_v1_failure(v1, raw_detail, path.to_string(), true));
    }
    let guidance_ko = raw_detail
        .as_ref()
        .map(|_| "아래 문제 해결 정보에서 자세한 원인을 확인할 수 있습니다.".to_string());
    Err(Box::new(ProjectAddFailure {
        summary_ko: format!(
            "이전 버전 훅 설정을 정리하지 못했습니다 (종료 코드 {}).",
            op.code
        ),
        guidance_ko,
        raw_detail,
        v1_registration: None,
        retry_path: Some(path.to_string()),
    }))
}

fn interpret_project_add_result(op: AfOperationResult) -> Result<Option<String>, DeskError> {
    if op.timed_out {
        return Err(DeskError::Protocol(
            "프로젝트 추가 요청 시간이 초과되었습니다.".to_string(),
        ));
    }
    if op.code != 0 {
        let raw_detail = if !op.stderr.trim().is_empty() {
            op.stderr.trim()
        } else {
            op.stdout.trim()
        };
        let detail = raw_detail
            .strip_prefix("af:")
            .map(str::trim_start)
            .unwrap_or(raw_detail);
        if op.code == 78 || detail.contains("kit_upgrade_blocked") {
            return Err(DeskError::Protocol(if detail.is_empty() {
                "미완료 작업이 있어 프로젝트 구성을 업데이트할 수 없습니다 (종료 코드 78)."
                    .to_string()
            } else {
                format!(
                    "미완료 작업이 있어 프로젝트 구성을 업데이트할 수 없습니다 (종료 코드 {}): {detail}",
                    op.code
                )
            }));
        }
        return Err(DeskError::Protocol(if detail.is_empty() {
            format!("프로젝트 추가에 실패했습니다 (종료 코드 {}).", op.code)
        } else {
            format!(
                "프로젝트 추가에 실패했습니다 (종료 코드 {}): {detail}",
                op.code
            )
        }));
    }
    if let Some(reg) = op.registration {
        if reg.kit.action == "blocked" {
            return Err(DeskError::Protocol(
                "미완료 작업이 있어 프로젝트 구성을 업데이트할 수 없습니다.".to_string(),
            ));
        }
        if reg.project.id.trim().is_empty() {
            return Err(DeskError::Protocol(
                "서버가 비어 있는 프로젝트 ID를 반환했습니다.".to_string(),
            ));
        }
        return Ok(Some(reg.project.id));
    }
    if let Some(val) = parse_stdout_json(&op.stdout) {
        if val
            .get("kit")
            .and_then(|k| k.get("action"))
            .and_then(Value::as_str)
            == Some("blocked")
        {
            return Err(DeskError::Protocol(
                "미완료 작업이 있어 프로젝트 구성을 업데이트할 수 없습니다.".to_string(),
            ));
        }
        let project_id = val
            .get("project")
            .and_then(|p| p.get("id"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string);
        return Ok(project_id);
    }
    Ok(None)
}

impl DeskClient {
    /// Clones a Git repository via `POST /api/projects/clone` and returns the local folder path.
    pub async fn clone_project(&self, url: &str) -> Result<String, DeskError> {
        let clean_url = validate_clone_url(url)?;
        let endpoint = self.config().http_url("api/projects/clone")?;
        let response = self
            .authorized_request(Method::POST, endpoint)?
            .timeout(PROJECT_CLONE_TIMEOUT)
            .json(&CloneProjectBody { url: &clean_url })
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let parsed: CloneProjectResponse = decode_json_response(response).await?;
        let path = parsed.path.trim().to_string();
        if path.is_empty() {
            return Err(DeskError::Protocol(
                "저장소 클론 경로를 받아오지 못했습니다.".to_string(),
            ));
        }
        Ok(path)
    }

    /// Registers a project path via `POST /api/af/project-add` and returns its project id if provided.
    pub async fn add_project_by_path(&self, path: &str) -> Result<Option<String>, DeskError> {
        let clean_path = validate_project_path(path)?;
        let endpoint = self.config().http_url("api/af/project-add")?;
        let response = self
            .authorized_request(Method::POST, endpoint)?
            .timeout(AF_PROJECT_ADD_TIMEOUT)
            .json(&ProjectAddBody { path: &clean_path })
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let op: AfOperationResult = decode_json_response(response).await?;
        interpret_project_add_result(op)
    }

    /// Registers a project path via `POST /api/af/project-add`, returning structured Korean diagnostics on refusal.
    pub async fn add_project_by_path_detailed(
        &self,
        path: &str,
    ) -> Result<Option<String>, Box<ProjectAddFailure>> {
        let clean_path = validate_project_path(path)
            .map_err(|err| Box::new(ProjectAddFailure::from_desk_error(err, None)))?;
        let endpoint = self
            .config()
            .http_url("api/af/project-add")
            .map_err(|err| {
                Box::new(ProjectAddFailure::from_desk_error(
                    err,
                    Some(clean_path.clone()),
                ))
            })?;
        let response = self
            .authorized_request(Method::POST, endpoint)
            .map_err(|err| {
                Box::new(ProjectAddFailure::from_desk_error(
                    err,
                    Some(clean_path.clone()),
                ))
            })?
            .timeout(AF_PROJECT_ADD_TIMEOUT)
            .json(&ProjectAddBody { path: &clean_path })
            .send()
            .await
            .map_err(|err| {
                Box::new(ProjectAddFailure::from_desk_error(
                    DeskError::Transport(err.to_string()),
                    Some(clean_path.clone()),
                ))
            })?;
        let op: AfOperationResult = decode_json_response(response).await.map_err(|err| {
            Box::new(ProjectAddFailure::from_desk_error(
                err,
                Some(clean_path.clone()),
            ))
        })?;
        classify_project_add_op(op, &clean_path)
    }

    /// Backs up and removes exact legacy v1 hook registrations via `POST /api/af/install`.
    pub async fn install_remove_v1_registrations(
        &self,
        path: &str,
    ) -> Result<(), Box<ProjectAddFailure>> {
        let clean_path = validate_project_path(path)
            .map_err(|err| Box::new(ProjectAddFailure::from_desk_error(err, None)))?;
        let endpoint = self.config().http_url("api/af/install").map_err(|err| {
            Box::new(ProjectAddFailure::from_desk_error(
                err,
                Some(clean_path.clone()),
            ))
        })?;
        let response = self
            .authorized_request(Method::POST, endpoint)
            .map_err(|err| {
                Box::new(ProjectAddFailure::from_desk_error(
                    err,
                    Some(clean_path.clone()),
                ))
            })?
            .timeout(AF_PROJECT_ADD_TIMEOUT)
            .json(&InstallRemoveV1Body {
                path: &clean_path,
                remove_v1_registrations: true,
            })
            .send()
            .await
            .map_err(|err| {
                Box::new(ProjectAddFailure::from_desk_error(
                    DeskError::Transport(err.to_string()),
                    Some(clean_path.clone()),
                ))
            })?;
        let op: AfOperationResult = decode_json_response(response).await.map_err(|err| {
            Box::new(ProjectAddFailure::from_desk_error(
                err,
                Some(clean_path.clone()),
            ))
        })?;
        classify_install_v1_cleanup_op(op, &clean_path)
    }

    /// Removes an `af`-managed project via `POST /api/af/project-remove`.
    pub async fn remove_af_project(
        &self,
        project_id: &str,
    ) -> Result<AfOperationResult, DeskError> {
        let clean_id = validate_project_id(project_id)?;
        let endpoint = self.config().http_url("api/af/project-remove")?;
        let response = self
            .authorized_request(Method::POST, endpoint)?
            .timeout(AF_PROJECT_ADD_TIMEOUT)
            .json(&ProjectRemoveBody { id: &clean_id })
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    /// Sends a pinned abort request (`POST /api/af/abort-run` or `POST /api/af/abort`).
    pub async fn post_af_abort(
        &self,
        target: &AbortTarget,
    ) -> Result<AfOperationResult, DeskError> {
        let (url, request_builder) = match target {
            AbortTarget::Run { project, run } => {
                if project.trim().is_empty() || run.trim().is_empty() {
                    return Err(DeskError::InvalidConfig(
                        "abort run target requires non-empty project and run".to_string(),
                    ));
                }
                let url = self.config().http_url("api/af/abort-run")?;
                let req = self
                    .authorized_request(Method::POST, url.clone())?
                    .json(&AbortRunBody { project, run });
                (url, req)
            }
            AbortTarget::Request {
                project,
                request_id,
            } => {
                if project.trim().is_empty() || request_id.trim().is_empty() {
                    return Err(DeskError::InvalidConfig(
                        "abort request target requires non-empty project and request_id"
                            .to_string(),
                    ));
                }
                let url = self.config().http_url("api/af/abort")?;
                let req = self
                    .authorized_request(Method::POST, url.clone())?
                    .json(&AbortRequestBody {
                        project,
                        request_id,
                    });
                (url, req)
            }
        };
        let _ = url;
        let response = request_builder
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::DeskConfig;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    fn op(code: i32, stdout: &str, timed_out: bool) -> AfOperationResult {
        AfOperationResult {
            code,
            stdout: stdout.to_string(),
            stderr: String::new(),
            timed_out,
            requested: None,
            origin: None,
            run: None,
            registration: None,
        }
    }

    #[test]
    fn af_ops_classifies_exit0_already_done_vs_converged() {
        assert_eq!(
            parse_af_abort_outcome(Ok(op(0, r#"{"already":"done"}"#, false))),
            AfAbortOutcome::Exit0AlreadyDone
        );
        assert_eq!(
            parse_af_abort_outcome(Ok(op(0, r#"{"aborted":true}"#, false))),
            AfAbortOutcome::Exit0Converged
        );
    }

    #[test]
    fn af_ops_classifies_exit4_pending_durability_conservatively() {
        assert_eq!(
            parse_af_abort_outcome(Ok(op(
                4,
                r#"{"pending":["intent_durability","scope_empty"]}"#,
                false
            ))),
            AfAbortOutcome::Exit4PendingDurability
        );
        assert_eq!(
            parse_af_abort_outcome(Ok(op(4, r#"{"pending":["scope_empty"]}"#, false))),
            AfAbortOutcome::Exit4Durable
        );
        assert_eq!(
            parse_af_abort_outcome(Ok(op(4, "not-json", false))),
            AfAbortOutcome::Exit4PendingDurability
        );
    }

    #[test]
    fn af_ops_classifies_rejections_and_unknown_outcomes() {
        for code in [1, 2, 3, 78] {
            assert_eq!(
                parse_af_abort_outcome(Ok(op(code, "", false))),
                AfAbortOutcome::Rejected(code)
            );
        }
        assert_eq!(
            parse_af_abort_outcome(Ok(op(75, "", false))),
            AfAbortOutcome::UnknownOutcome
        );
        assert_eq!(
            parse_af_abort_outcome(Ok(op(0, "", true))),
            AfAbortOutcome::UnknownOutcome
        );
        assert_eq!(
            parse_af_abort_outcome(Err(DeskError::Transport("eof".to_string()))),
            AfAbortOutcome::UnknownOutcome
        );
        assert_eq!(
            parse_af_abort_outcome(Err(DeskError::SessionRevoked)),
            AfAbortOutcome::UnknownOutcome
        );
    }

    #[test]
    fn validates_project_paths_and_clone_urls() {
        assert!(validate_project_path("").is_err());
        assert!(validate_project_path("   ").is_err());
        assert!(validate_project_path("--rebind").is_err());
        assert!(validate_project_path("/tmp/foo\0bar").is_err());
        assert_eq!(
            validate_project_path("  /tmp/af-repos/proj-1  ").unwrap(),
            "/tmp/af-repos/proj-1"
        );

        assert!(validate_clone_url("").is_err());
        assert!(validate_clone_url("-u/evil").is_err());
        assert!(validate_clone_url("https://github.com/a/b c").is_err());
        assert!(validate_clone_url("not-a-repo").is_err());
        assert_eq!(
            validate_clone_url("  https://github.com/owner/repo  ").unwrap(),
            "https://github.com/owner/repo"
        );
        assert_eq!(
            validate_clone_url("git@github.com:owner/repo.git").unwrap(),
            "git@github.com:owner/repo.git"
        );
        assert_eq!(validate_clone_url("owner/repo").unwrap(), "owner/repo");
    }

    #[test]
    fn interprets_project_add_registration_and_failures() {
        let ok_json = serde_json::json!({
            "code": 0,
            "stdout": "",
            "stderr": "",
            "timedOut": false,
            "registration": {
                "project": { "id": "proj-42", "path": "/tmp/proj-42" },
                "added": true,
                "kit": { "action": "installed", "version": "0.2.0", "capabilities": ["afdesk/1"] }
            }
        });
        let parsed: AfOperationResult = serde_json::from_value(ok_json).unwrap();
        assert_eq!(
            interpret_project_add_result(parsed).unwrap().as_deref(),
            Some("proj-42")
        );

        let blocked_json = serde_json::json!({
            "code": 0,
            "stdout": "",
            "stderr": "",
            "timedOut": false,
            "registration": {
                "project": { "id": "proj-42", "path": "/tmp/proj-42" },
                "added": false,
                "kit": { "action": "blocked", "version": "0.1.0", "capabilities": [] }
            }
        });
        let blocked: AfOperationResult = serde_json::from_value(blocked_json).unwrap();
        assert!(interpret_project_add_result(blocked).is_err());

        let mut exit78 = op(78, "", false);
        exit78.stderr = "af: kit_upgrade_blocked: unfinished run exists".to_string();
        let exit78_err = interpret_project_add_result(exit78).unwrap_err().to_string();
        assert!(exit78_err.contains("종료 코드 78"));
        assert!(!exit78_err.contains("af:"));

        let exit2_err = interpret_project_add_result(op(2, "", false))
            .unwrap_err()
            .to_string();
        assert!(exit2_err.contains("프로젝트 추가에 실패했습니다 (종료 코드 2)"));
        assert!(!exit2_err.contains("af "));

        assert!(interpret_project_add_result(op(0, "", true)).is_err());

        let fallback = op(
            0,
            r#"{"project":{"id":"proj-fallback","path":"/tmp/p"},"added":false,"kit":{"action":"current","version":"0.2.0","capabilities":[]}}"#,
            false,
        );
        assert_eq!(
            interpret_project_add_result(fallback).unwrap().as_deref(),
            Some("proj-fallback")
        );
    }

    #[tokio::test]
    async fn clone_project_and_add_project_by_path_round_trip() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            for expected_path in ["/api/projects/clone", "/api/af/project-add"] {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req_text = String::from_utf8_lossy(&buf[..n]).into_owned();
                assert!(
                    req_text.starts_with(&format!("POST {expected_path} HTTP/1.1")),
                    "unexpected request: {req_text}"
                );
                let body_str = req_text.split("\r\n\r\n").nth(1).unwrap_or("");
                let body_json: Value = serde_json::from_str(body_str).unwrap();

                let resp_body = if expected_path == "/api/projects/clone" {
                    assert_eq!(body_json["url"], "https://github.com/agentflow/desk");
                    serde_json::json!({ "path": "/Users/dev/codeden-projects/desk" }).to_string()
                } else {
                    assert_eq!(body_json["path"], "/Users/dev/codeden-projects/desk");
                    serde_json::json!({
                        "code": 0,
                        "stdout": "",
                        "stderr": "",
                        "timedOut": false,
                        "registration": {
                            "project": {
                                "id": "desk-1",
                                "path": "/Users/dev/codeden-projects/desk"
                            },
                            "added": true,
                            "kit": {
                                "action": "installed",
                                "version": "0.2.0",
                                "capabilities": []
                            }
                        }
                    })
                    .to_string()
                };

                let http_resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp_body.len(),
                    resp_body
                );
                stream.write_all(http_resp.as_bytes()).await.unwrap();
            }
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();

        let cloned_path = client
            .clone_project("https://github.com/agentflow/desk")
            .await
            .unwrap();
        assert_eq!(cloned_path, "/Users/dev/codeden-projects/desk");

        let project_id = client.add_project_by_path(&cloned_path).await.unwrap();
        assert_eq!(project_id.as_deref(), Some("desk-1"));

        server.await.unwrap();
    }

    #[test]
    fn parses_and_deduplicates_v1_registration_refusals_without_raw_jargon() {
        let stderr = [
            "af install: v1 registration: .claude/settings.json PostToolUse: '/repo/.agent-flow/bin/agent-flow-hook' '/repo/.agent-flow/scripts/hooks/comment-checker.py'",
            "af install: v1 registration: .claude/settings.json Stop: '/repo/.agent-flow/bin/agent-flow-hook' '/repo/.agent-flow/scripts/hooks/show-phase-status.sh'",
            "af install: v1 registration: .Codex/hooks.json PostToolUse: '/repo/.agent-flow/bin/agent-flow-hook' '/repo/.agent-flow/scripts/hooks/comment-checker.py'",
            "af install: v1 registration: .codex/hooks.json PostToolUse: '/repo/.agent-flow/bin/agent-flow-hook' '/repo/.agent-flow/scripts/hooks/comment-checker.py'",
            "af: v1 registrations are present — nothing was written; remove the v1 kit (.agent-flow/) first, then `af install --remove-v1-registrations` removes exactly these entries (a byte-exact copy is kept under .agent-flow/backups/)",
        ]
        .join("\n");

        let mut refused = op(2, "", false);
        refused.stderr = stderr.clone();
        let failure = classify_project_add_op(refused, "/repo").unwrap_err();
        let v1 = failure.v1_registration.expect("v1 diagnostic");
        assert_eq!(v1.files, vec![".claude/settings.json", ".codex/hooks.json"]);
        assert_eq!(v1.entry_count, 3);
        assert!(!v1.has_v1_kit);
        assert!(!v1.has_inexact_entries);
        assert!(v1.can_auto_cleanup);
        assert_eq!(failure.retry_path.as_deref(), Some("/repo"));
        assert!(!failure.summary_ko.contains("af "));
        assert!(!failure.summary_ko.contains("af:"));
        let guidance = failure.guidance_ko.as_deref().unwrap_or("");
        assert!(guidance.contains(".claude/settings.json"));
        assert!(guidance.contains(".codex/hooks.json"));
        assert!(!guidance.contains(".Codex/hooks.json"));
        assert!(!guidance.contains("af install"));
        assert_eq!(failure.raw_detail.as_deref(), Some(stderr.as_str()));

        let mut inexact = op(2, "", false);
        inexact.stderr = [
            "af install: v1 registration: .claude/settings.json Stop: '/other/.agent-flow/bin/agent-flow-hook' '/other/.agent-flow/scripts/hooks/show-phase-status.sh' (not an exact v1 registration of this checkout — remove it yourself)",
            "af: v1 registrations are present — nothing was written",
        ]
        .join("\n");
        let inexact_failure = classify_project_add_op(inexact, "/repo").unwrap_err();
        let inexact_v1 = inexact_failure.v1_registration.expect("inexact v1");
        assert!(inexact_v1.has_inexact_entries);
        assert!(!inexact_v1.can_auto_cleanup);

        let mut kit_present = op(2, "", false);
        kit_present.stderr =
            "af: a v1 installation (.agent-flow/kit.json) is present; nothing was written"
                .to_string();
        let kit_failure = classify_project_add_op(kit_present, "/repo").unwrap_err();
        let kit_v1 = kit_failure.v1_registration.expect("kit v1");
        assert!(kit_v1.has_v1_kit);
        assert!(!kit_v1.can_auto_cleanup);
    }

    #[tokio::test]
    async fn install_remove_v1_and_project_add_detailed_round_trip() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            for expected_path in ["/api/af/install", "/api/af/project-add"] {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req_text = String::from_utf8_lossy(&buf[..n]).into_owned();
                assert!(
                    req_text.starts_with(&format!("POST {expected_path} HTTP/1.1")),
                    "unexpected request: {req_text}"
                );
                let body_str = req_text.split("\r\n\r\n").nth(1).unwrap_or("");
                let body_json: Value = serde_json::from_str(body_str).unwrap();

                let resp_body = if expected_path == "/api/af/install" {
                    assert_eq!(body_json["path"], "/Users/dev/legacy-repo");
                    assert_eq!(body_json["removeV1Registrations"], true);
                    serde_json::json!({
                        "code": 0,
                        "stdout": "installed\n",
                        "stderr": "",
                        "timedOut": false
                    })
                    .to_string()
                } else {
                    assert_eq!(body_json["path"], "/Users/dev/legacy-repo");
                    serde_json::json!({
                        "code": 0,
                        "stdout": "",
                        "stderr": "",
                        "timedOut": false,
                        "registration": {
                            "project": {
                                "id": "legacy-1",
                                "path": "/Users/dev/legacy-repo"
                            },
                            "added": true,
                            "kit": {
                                "action": "current",
                                "version": "2.0.0-alpha.2",
                                "capabilities": ["afdesk/1", "afdesk/2"]
                            }
                        }
                    })
                    .to_string()
                };

                let http_resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp_body.len(),
                    resp_body
                );
                stream.write_all(http_resp.as_bytes()).await.unwrap();
            }
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();

        client
            .install_remove_v1_registrations("/Users/dev/legacy-repo")
            .await
            .unwrap();
        let project_id = client
            .add_project_by_path_detailed("/Users/dev/legacy-repo")
            .await
            .unwrap();
        assert_eq!(project_id.as_deref(), Some("legacy-1"));

        server.await.unwrap();
    }

    #[test]
    fn validates_project_ids_and_classifies_project_remove_outcomes() {
        assert!(validate_project_id("").is_err());
        assert!(validate_project_id("   ").is_err());
        assert!(validate_project_id("--all").is_err());
        assert!(validate_project_id("proj/bad").is_err());
        assert!(validate_project_id("proj\0bad").is_err());
        assert_eq!(validate_project_id("  proj-1_a.2  ").unwrap(), "proj-1_a.2");

        assert_eq!(
            classify_project_remove_op(&op(0, "", false)),
            AfProjectRemoveOutcome::Removed
        );

        let mut busy = op(2, "", false);
        busy.stderr = "af: project_busy: active run exists".to_string();
        match classify_project_remove_op(&busy) {
            AfProjectRemoveOutcome::Busy(msg) => {
                assert!(msg.contains("진행 중인 작업"));
                assert!(!msg.contains("af:"));
            }
            other => panic!("expected Busy, got {other:?}"),
        }

        let mut missing = op(2, "", false);
        missing.stderr = "af: unknown project: proj-missing".to_string();
        assert_eq!(
            classify_project_remove_op(&missing),
            AfProjectRemoveOutcome::NotRegistered
        );

        match classify_project_remove_op(&op(0, "", true)) {
            AfProjectRemoveOutcome::Failed(msg) => assert!(msg.contains("시간이 초과")),
            other => panic!("expected Failed on timeout, got {other:?}"),
        }

        match classify_project_remove_op(&op(3, "", false)) {
            AfProjectRemoveOutcome::Failed(msg) => {
                assert!(msg.contains("종료 코드 3"));
                assert!(!msg.contains("af "));
            }
            other => panic!("expected Failed on exit 3, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn remove_af_project_posts_exact_id_schema() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let n = stream.read(&mut buf).await.unwrap();
            let req_text = String::from_utf8_lossy(&buf[..n]).into_owned();
            assert!(
                req_text.starts_with("POST /api/af/project-remove HTTP/1.1"),
                "unexpected request: {req_text}"
            );
            let body_str = req_text.split("\r\n\r\n").nth(1).unwrap_or("");
            let body_json: Value = serde_json::from_str(body_str).unwrap();
            assert_eq!(body_json, serde_json::json!({ "id": "proj-42" }));

            let resp_body = serde_json::json!({
                "code": 0,
                "stdout": "",
                "stderr": "",
                "timedOut": false
            })
            .to_string();
            let http_resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                resp_body.len(),
                resp_body
            );
            stream.write_all(http_resp.as_bytes()).await.unwrap();
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();

        assert!(client.remove_af_project("--all").await.is_err());

        let result = client.remove_af_project("proj-42").await.unwrap();
        assert_eq!(classify_project_remove_op(&result), AfProjectRemoveOutcome::Removed);

        server.await.unwrap();
    }
}
