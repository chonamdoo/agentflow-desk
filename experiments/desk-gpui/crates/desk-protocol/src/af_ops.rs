use std::collections::{HashMap, HashSet};
use std::time::Duration;

use af_protocol::review_policy::{
    MAX_REVIEW_ROUNDS, MIN_REVIEW_ROUNDS, ReviewPolicy, StackReviewPolicySnapshot,
};
use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::client::{DeskClient, decode_json_response};
use crate::error::DeskError;
use crate::types::{AfAttachBlocked, AfAttachState};

const AF_PROJECT_ADD_TIMEOUT: Duration = Duration::from_secs(60);
pub(crate) const AF_START_RUN_TIMEOUT: Duration = Duration::from_secs(120);
const PROJECT_CLONE_TIMEOUT: Duration = Duration::from_secs(120);

const V1_KIT_MARKER: &str = "a v1 installation (.agent-flow/kit.json) is present";
const V1_REGISTRATIONS_BANNER: &str = "v1 registrations are present";
const V1_INEXACT_MARKER: &str = "not an exact v1 registration of this checkout";
const V1_INEXACT_SUFFIX: &str =
    " (not an exact v1 registration of this checkout — remove it yourself)";
const V1_ENTRY_PREFIX: &str = "af install: v1 registration: ";
const V1_NOT_REMOVED_PREFIX: &str = "af install: v1 registration not removed (";
const MAX_DISPLAYED_V1_FILES: usize = 4;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AfAttachRetryRequest {
    pub project: String,
    pub card: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AfAttachRetryCleared {
    Backoff,
    Stalled,
    #[serde(other)]
    Unknown,
}

fn deserialize_null_default<'de, D, T>(deserializer: D) -> Result<T, D::Error>
where
    T: Default + Deserialize<'de>,
    D: serde::Deserializer<'de>,
{
    Ok(Option::deserialize(deserializer)?.unwrap_or_default())
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AfAttachRetryResponse {
    pub ok: bool,
    #[serde(default, deserialize_with = "deserialize_null_default")]
    pub cleared: Vec<AfAttachRetryCleared>,
}

pub fn find_card_attach_blocked<'a>(
    attach: Option<&'a AfAttachState>,
    project_id: &str,
    card_key: &str,
    card_origin: Option<&str>,
) -> Option<&'a AfAttachBlocked> {
    let attach = attach?;
    let stripped_key = card_key.strip_prefix("card:");
    let origin_card = card_origin.and_then(|raw| raw.strip_prefix("card:"));
    attach.blocked.iter().find(|entry| {
        entry.project == project_id
            && (entry.card == card_key
                || stripped_key.is_some_and(|stripped| entry.card == stripped)
                || card_origin.is_some_and(|raw| entry.card == raw)
                || origin_card.is_some_and(|stripped| entry.card == stripped))
    })
}

pub fn find_run_attach_blocked<'a>(
    attach: Option<&'a AfAttachState>,
    project_id: &str,
    run_id: &str,
) -> Option<&'a AfAttachBlocked> {
    let attach = attach?;
    attach
        .blocked
        .iter()
        .find(|entry| entry.project == project_id && entry.run.as_deref() == Some(run_id))
}

pub fn format_attach_blocked_reason(blocked: &AfAttachBlocked) -> String {
    match blocked.code.as_str() {
        "no_scope" => {
            "실행 범위가 없어 워커를 붙일 수 없습니다. 실행 범위를 초기화한 뒤 새로 시작해 주세요."
                .to_string()
        }
        "unsupported" => "자동 연결을 지원하지 않는 프로바이더입니다.".to_string(),
        "needs_interactive_session" => {
            "비대화형 권한 방식이 없어 대화형 세션이 필요합니다.".to_string()
        }
        "provider_not_locked" => "프로바이더 잠금 목록에 없어 워커를 붙일 수 없습니다.".to_string(),
        "backed_off" => {
            let mut parts = vec!["빠른 종료가 반복되어 잠시 쉬는 중입니다".to_string()];
            if let Some(count) = blocked.count {
                parts.push(format!("{count}회"));
            }
            if let Some(until) = blocked
                .until
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
            {
                parts.push(format!("재시도 예정: {until}"));
            }
            parts.join(" · ")
        }
        "stalled" => match blocked.count {
            Some(count) => format!("진전 없는 턴이 이어져 연결이 멈췄습니다 · {count}턴"),
            None => "진전 없는 턴이 이어져 연결이 멈췄습니다".to_string(),
        },
        _ => "붙이지 못함".to_string(),
    }
}

pub fn format_attach_retry_cleared(cleared: &[AfAttachRetryCleared]) -> String {
    if cleared.is_empty() {
        return "다시 붙이기를 요청했습니다. 해제할 제한이 없었습니다.".to_string();
    }
    let labels: Vec<&'static str> = cleared
        .iter()
        .map(|entry| match entry {
            AfAttachRetryCleared::Stalled => "정체 멈춤",
            AfAttachRetryCleared::Backoff => "재시도 대기",
            AfAttachRetryCleared::Unknown => "제한",
        })
        .collect();
    format!("다시 붙이기를 요청했습니다. 해제됨: {}", labels.join(", "))
}

pub fn format_attach_retry_error(err: &DeskError) -> String {
    if err.is_af_inbox_read_only() {
        return "읽기 전용 작업 항목입니다. 검증된 작업 항목은 직접 닫거나 해결할 수 없습니다."
            .to_string();
    }
    if err.is_host_boot_hold() {
        return "호스트 보류 중입니다. 보류를 해제한 뒤 다시 붙여 주세요.".to_string();
    }
    if err.is_attach_loop_not_running() {
        return "붙이기 루프가 실행 중이 아닙니다. 서버 붙이기 루프 상태를 확인해 주세요."
            .to_string();
    }
    format!("다시 붙이기 실패: {err}")
}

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
    pub fn api_error_code(&self) -> Option<String> {
        let raw = self.raw_detail.as_deref()?;
        let val: Value = serde_json::from_str(raw.trim()).ok()?;
        extract_project_add_error_code(&val).map(str::to_string)
    }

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
            DeskError::HttpStatus {
                status, message, ..
            } => {
                if let Some(failure) =
                    parse_project_add_http_error(status, &message, retry_path.clone())
                {
                    return failure;
                }
                Self {
                    summary_ko: format!("프로젝트 요청을 처리하지 못했습니다 (HTTP {status})."),
                    guidance_ko: Some(
                        "아래 문제 해결 정보에서 자세한 원인을 확인할 수 있습니다.".to_string(),
                    ),
                    raw_detail: non_empty_trimmed(&message),
                    v1_registration: None,
                    retry_path,
                }
            }
            DeskError::SessionRevoked => Self::plain("세션이 만료되었습니다. 다시 연결해 주세요."),
            DeskError::Protocol(message) => {
                let trimmed = message.trim();
                let is_korean = trimmed
                    .chars()
                    .any(|c| ('\u{AC00}'..='\u{D7A3}').contains(&c));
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
                            "아래 문제 해결 정보에서 자세한 원인을 확인할 수 있습니다.".to_string(),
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

fn extract_project_add_error_code(val: &Value) -> Option<&str> {
    val.get("diagnostic")
        .and_then(|d| d.get("code"))
        .and_then(Value::as_str)
        .or_else(|| {
            val.get("error")
                .and_then(|e| e.get("code").or(Some(e)))
                .and_then(Value::as_str)
        })
}

fn parse_project_add_http_error(
    _status: u16,
    message: &str,
    retry_path: Option<String>,
) -> Option<ProjectAddFailure> {
    let val: Value = serde_json::from_str(message.trim()).ok()?;
    let diag = val.get("diagnostic");
    let code = extract_project_add_error_code(&val)?;
    let server_message = val
        .get("error")
        .and_then(|e| e.get("message"))
        .and_then(Value::as_str)
        .and_then(non_empty_trimmed);
    let expected_lock_path = diag
        .and_then(|d| d.get("expectedLockPath"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let remediation_cmd = diag
        .and_then(|d| d.get("remediationCommand"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("af tools resolve");
    let env_var_hint = diag
        .and_then(|d| d.get("envVarHint"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("AF_BIN");
    let raw_detail = non_empty_trimmed(message);

    match code {
        "tools_lock_missing" => Some(ProjectAddFailure {
            summary_ko: "Nara 실행 설정(tools.lock.json)을 찾지 못해 프로젝트를 추가할 수 없습니다."
                .to_string(),
            guidance_ko: Some(match expected_lock_path {
                Some(lock_path) => format!(
                    "터미널에서 `{remediation_cmd}`를 실행해 `{lock_path}`를 생성하거나 `{env_var_hint}` 환경 변수를 설정한 뒤 다시 시도해 주세요."
                ),
                None => format!(
                    "터미널에서 `{remediation_cmd}`를 실행해 `tools.lock.json`을 생성하거나 `{env_var_hint}` 환경 변수를 설정한 뒤 다시 시도해 주세요."
                ),
            }),
            raw_detail,
            v1_registration: None,
            retry_path,
        }),
        "tools_lock_invalid" => Some(ProjectAddFailure {
            summary_ko: "Nara 실행 설정(tools.lock.json)이 올바르지 않아 프로젝트를 추가할 수 없습니다."
                .to_string(),
            guidance_ko: Some(match expected_lock_path {
                Some(lock_path) => format!(
                    "`{lock_path}` 설정과 `{env_var_hint}` 경로를 확인한 뒤 `{remediation_cmd}`를 실행해 다시 시도해 주세요."
                ),
                None => format!(
                    "`tools.lock.json` 설정과 `{env_var_hint}` 경로를 확인한 뒤 `{remediation_cmd}`를 실행해 다시 시도해 주세요."
                ),
            }),
            raw_detail,
            v1_registration: None,
            retry_path,
        }),
        "af_not_executable" => Some(ProjectAddFailure {
            summary_ko: "등록된 Nara(af) 실행 파일을 실행할 수 없습니다.".to_string(),
            guidance_ko: Some(match expected_lock_path {
                Some(lock_path) => format!(
                    "`{lock_path}`의 실행 파일 권한을 확인하거나 `{remediation_cmd}` 또는 `{env_var_hint}` 설정 후 다시 시도해 주세요."
                ),
                None => format!(
                    "`tools.lock.json`의 실행 파일 권한을 확인하거나 `{remediation_cmd}` 또는 `{env_var_hint}` 설정 후 다시 시도해 주세요."
                ),
            }),
            raw_detail,
            v1_registration: None,
            retry_path,
        }),
        "state_root_resolution_failed" => Some(ProjectAddFailure {
            summary_ko: "Nara 상태 경로(AGENT_FLOW_STATE_ROOT)를 확인하지 못했습니다."
                .to_string(),
            guidance_ko: Some(
                "`AGENT_FLOW_STATE_ROOT` 환경 변수가 올바른 절대 경로인지 확인한 뒤 다시 시도해 주세요."
                    .to_string(),
            ),
            raw_detail,
            v1_registration: None,
            retry_path,
        }),
        "kit_upgrade_blocked" => Some(ProjectAddFailure {
            summary_ko: "진행 중인 작업이 있어 프로젝트 구성을 업데이트할 수 없습니다."
                .to_string(),
            guidance_ko: Some("진행 중인 작업을 마치거나 중단한 뒤 다시 시도해 주세요.".to_string()),
            raw_detail,
            v1_registration: None,
            retry_path,
        }),
        "state_root_mismatch" => Some(ProjectAddFailure {
            summary_ko: "이 저장소는 다른 상태 경로에 등록되어 있습니다.".to_string(),
            guidance_ko: Some(
                "환경 설정을 맞추거나 `af project add --rebind`로 저장소 연결을 다시 지정한 뒤 시도해 주세요."
                    .to_string(),
            ),
            raw_detail,
            v1_registration: None,
            retry_path,
        }),
        "invalid_project_name" => Some(ProjectAddFailure {
            summary_ko: "프로젝트 이름을 다시 정해 주세요.".to_string(),
            guidance_ko: server_message.or_else(|| {
                Some(
                    "비워 두거나 점(.)으로 시작할 수 없고, /, \\, .., 줄바꿈 없이 255바이트까지 쓸 수 있어요."
                        .to_string(),
                )
            }),
            raw_detail,
            v1_registration: None,
            retry_path,
        }),
        "project_folder_unavailable" => Some(ProjectAddFailure {
            summary_ko: "이 자리에 프로젝트 폴더를 만들 수 없어요.".to_string(),
            guidance_ko: server_message
                .or_else(|| Some("홈 폴더 설정이나 프로젝트를 둘 폴더를 확인해 주세요.".to_string())),
            raw_detail,
            v1_registration: None,
            retry_path,
        }),
        "project_folder_exists" => Some(ProjectAddFailure {
            summary_ko: "같은 이름의 폴더가 이미 있어요.".to_string(),
            guidance_ko: server_message.or_else(|| {
                Some(
                    "다른 이름을 쓰거나, 이미 등록된 프로젝트인지 목록에서 확인해 주세요."
                        .to_string(),
                )
            }),
            raw_detail,
            v1_registration: None,
            retry_path,
        }),
        "git_not_found" => Some(ProjectAddFailure {
            summary_ko: "이 컴퓨터에 Git이 없어 빈 프로젝트를 만들 수 없어요.".to_string(),
            guidance_ko: server_message
                .or_else(|| Some("Git을 설치한 뒤 다시 시도해 주세요.".to_string())),
            raw_detail,
            v1_registration: None,
            retry_path,
        }),
        "git_init_failed" => Some(ProjectAddFailure {
            summary_ko: "Git으로 새 프로젝트를 준비하지 못했어요.".to_string(),
            guidance_ko: server_message.or_else(|| {
                Some("잠시 뒤 다시 시도하거나 아래 문제 해결 정보를 확인해 주세요.".to_string())
            }),
            raw_detail,
            v1_registration: None,
            retry_path,
        }),
        "project_add_restricted" => Some(ProjectAddFailure {
            summary_ko: "이 기기에서는 새 프로젝트를 추가할 수 없어요.".to_string(),
            guidance_ko: server_message.or_else(|| {
                Some("정해진 프로젝트만 쓸 수 있어요. Mac에서 추가해 주세요.".to_string())
            }),
            raw_detail,
            v1_registration: None,
            retry_path,
        }),
        "forbidden" => Some(ProjectAddFailure {
            summary_ko: "이 권한으로는 프로젝트를 추가하거나 만들 수 없어요.".to_string(),
            guidance_ko: server_message
                .or_else(|| Some("권한이 있는 계정이나 기기에서 다시 시도해 주세요.".to_string())),
            raw_detail,
            v1_registration: None,
            retry_path,
        }),
        "invalid_request" => Some(ProjectAddFailure {
            summary_ko: "프로젝트 요청 형식을 확인해 주세요.".to_string(),
            guidance_ko: server_message.or_else(|| {
                Some("입력한 이름이나 경로를 확인한 뒤 다시 시도해 주세요.".to_string())
            }),
            raw_detail,
            v1_registration: None,
            retry_path,
        }),
        "internal" => Some(ProjectAddFailure {
            summary_ko: "서버에서 프로젝트 요청을 처리하지 못했어요.".to_string(),
            guidance_ko: server_message.or_else(|| {
                Some("잠시 뒤 다시 시도하거나 아래 문제 해결 정보를 확인해 주세요.".to_string())
            }),
            raw_detail,
            v1_registration: None,
            retry_path,
        }),
        _ => None,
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
            Some("저장소의 이전 버전 설정 디렉터리를 정리한 뒤 다시 추가해 주세요.".to_string()),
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

/// Static validation finding emitted by `af` when checking or rejecting a v2 YAML composition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfCompositionFinding {
    pub code: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cycle: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub related: Option<Vec<String>>,
}

/// Structured pre-genesis refusal diagnostic returned by `POST /api/af/start` (`CONTRACTS.md` §7.2).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "code", rename_all = "snake_case")]
pub enum AfStartRefusalDiagnostic {
    #[serde(rename_all = "camelCase")]
    CompositionInvalid {
        exit_code: i32,
        message: String,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        errors: Option<Vec<AfCompositionFinding>>,
    },
    #[serde(rename_all = "camelCase")]
    KitTooOld { exit_code: i32, message: String },
    #[serde(rename_all = "camelCase")]
    KitUpgradeBlocked { exit_code: i32, message: String },
}

impl AfStartRefusalDiagnostic {
    /// Returns the wire refusal code identifier.
    pub fn code(&self) -> &'static str {
        match self {
            Self::CompositionInvalid { .. } => "composition_invalid",
            Self::KitTooOld { .. } => "kit_too_old",
            Self::KitUpgradeBlocked { .. } => "kit_upgrade_blocked",
        }
    }

    /// Returns the process exit code paired with this refusal.
    pub fn exit_code(&self) -> i32 {
        match self {
            Self::CompositionInvalid { exit_code, .. }
            | Self::KitTooOld { exit_code, .. }
            | Self::KitUpgradeBlocked { exit_code, .. } => *exit_code,
        }
    }

    /// Returns the raw diagnostic message from the server.
    pub fn message(&self) -> &str {
        match self {
            Self::CompositionInvalid { message, .. }
            | Self::KitTooOld { message, .. }
            | Self::KitUpgradeBlocked { message, .. } => message,
        }
    }

    /// Returns composition validation findings when `code == "composition_invalid"`.
    pub fn findings(&self) -> &[AfCompositionFinding] {
        match self {
            Self::CompositionInvalid {
                errors: Some(errors),
                ..
            } => errors.as_slice(),
            _ => &[],
        }
    }
}

/// Request payload for `POST /api/af/start` (`routes-schemas.ts` `StartSchema`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfStartRunRequest {
    pub project: String,
    pub title: String,
    pub provider: String,
    pub task: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub composition: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub managed: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub allow_dirty: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reuse_existing_worktree: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub no_approval: Option<bool>,
}

/// Origin of a workflow composition entry (`builtin` vs repository `custom`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AfCompositionSource {
    Builtin,
    Custom,
}

/// Terminal completion disposition of a v2 composition graph.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AfCompositionDisposition {
    Pr,
    Report,
}

/// Compact stage metadata suitable for flow selectors and list rows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfCompositionNodeSummary {
    pub name: String,
    pub kind: String,
    #[serde(default)]
    pub collector: bool,
}

/// Normalized node emitted by `af decl check composition` (`expanded.nodes[]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfCompositionExpandedNode {
    pub name: String,
    pub kind: String,
    #[serde(default)]
    pub phase: Option<String>,
    #[serde(default)]
    pub scope: Option<String>,
    #[serde(default)]
    pub collector: bool,
    #[serde(default)]
    pub rounds_max: Option<Value>,
    #[serde(default)]
    pub params: Value,
}

/// Normalized directed transition emitted by `af decl check composition` (`expanded.edges[]`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfCompositionExpandedEdge {
    pub from: String,
    pub key: String,
    pub to: String,
    pub edge_class: String,
    #[serde(default)]
    pub collector: Option<String>,
    #[serde(default)]
    pub generated: bool,
}

/// Project kit capability summary for custom workflow readiness checks.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfCompositionKitStatus {
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub capabilities: Vec<String>,
    #[serde(default)]
    pub supports_custom_workflows: bool,
    #[serde(default)]
    pub supports_custom_report_workflows: bool,
    #[serde(default)]
    pub differs_from_machine: Option<bool>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum AfTeamCompositionPin {
    #[serde(rename_all = "camelCase")]
    Id {
        id: String,
        version: u64,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        selector: Option<String>,
        label: String,
        #[serde(default)]
        routable: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
        source: String,
    },
    #[serde(rename_all = "camelCase")]
    Path {
        path: String,
        blob_digest: String,
        label: String,
        #[serde(default)]
        routable: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
        source: String,
    },
    #[serde(rename_all = "camelCase")]
    Invalid {
        label: String,
        #[serde(default)]
        routable: bool,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        reason: Option<String>,
        source: String,
    },
    #[serde(other)]
    Unknown,
}

impl AfTeamCompositionPin {
    pub fn label(&self) -> Option<&str> {
        match self {
            Self::Id { label, .. } | Self::Path { label, .. } | Self::Invalid { label, .. } => {
                Some(label.as_str())
            }
            Self::Unknown => None,
        }
    }

    pub fn selector(&self) -> Option<&str> {
        match self {
            Self::Id { selector, .. } => selector.as_deref(),
            Self::Path { .. } | Self::Invalid { .. } | Self::Unknown => None,
        }
    }

    pub fn reason(&self) -> Option<&str> {
        match self {
            Self::Id { reason, .. } | Self::Path { reason, .. } | Self::Invalid { reason, .. } => {
                reason.as_deref()
            }
            Self::Unknown => None,
        }
    }

    pub fn source(&self) -> &str {
        match self {
            Self::Id { source, .. } | Self::Path { source, .. } | Self::Invalid { source, .. } => {
                source.as_str()
            }
            Self::Unknown => ".agent-flow/team.yaml",
        }
    }

    pub fn is_routable(&self) -> bool {
        match self {
            Self::Id { routable, .. }
            | Self::Path { routable, .. }
            | Self::Invalid { routable, .. } => *routable,
            Self::Unknown => false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfTeamPinConflict {
    pub code: String,
    pub message: String,
    pub pinned_label: String,
    #[serde(default)]
    pub routable: bool,
}

/// Single built-in or repository custom v2 composition entry returned by the server API.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfCompositionItem {
    pub id: String,
    pub selector: String,
    pub source: AfCompositionSource,
    #[serde(default)]
    pub read_only: bool,
    #[serde(default)]
    pub cloneable: bool,
    pub label: String,
    pub summary: String,
    #[serde(default)]
    pub disposition: Option<AfCompositionDisposition>,
    #[serde(default)]
    pub rel_path: Option<String>,
    #[serde(default)]
    pub yaml: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub clone_yaml: Option<String>,
    #[serde(default)]
    pub sha256: Option<String>,
    #[serde(default)]
    pub valid: bool,
    #[serde(default)]
    pub digest_expanded: Option<String>,
    #[serde(default)]
    pub fuel_bound: Option<u32>,
    #[serde(default)]
    pub errors: Vec<AfCompositionFinding>,
    #[serde(default)]
    pub nodes: Option<Vec<AfCompositionExpandedNode>>,
    #[serde(default)]
    pub edges: Option<Vec<AfCompositionExpandedEdge>>,
    #[serde(default)]
    pub nodes_summary: Option<Vec<AfCompositionNodeSummary>>,
    #[serde(default)]
    pub has_active_run: Option<bool>,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selectable: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub blocked_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub team_pin_conflict: Option<AfTeamPinConflict>,
}

impl AfCompositionItem {
    pub fn is_selectable(&self) -> bool {
        self.selectable.unwrap_or(self.valid)
    }

    pub fn is_blocked_by_team_pin(&self) -> bool {
        self.team_pin_conflict
            .as_ref()
            .is_some_and(|c| c.code == "composition_conflicts_team_pin")
    }
}

/// Response returned by `GET /api/af/compositions?project=<id>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfCompositionListResponse {
    pub project: String,
    pub kit: AfCompositionKitStatus,
    #[serde(default)]
    pub has_live_runs: bool,
    #[serde(default)]
    pub active_run_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_composition: Option<AfTeamCompositionPin>,
    #[serde(default)]
    pub builtins: Vec<AfCompositionItem>,
    #[serde(default)]
    pub customs: Vec<AfCompositionItem>,
}

/// Response returned by `GET /api/af/compositions/:id?project=<id>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfCompositionDetailResponse {
    pub project: String,
    pub kit: AfCompositionKitStatus,
    #[serde(default)]
    pub has_live_runs: bool,
    #[serde(default)]
    pub active_run_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pinned_composition: Option<AfTeamCompositionPin>,
    pub item: AfCompositionItem,
}

/// Request payload for `POST /api/af/compositions/check`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfCheckCompositionRequest {
    pub project: String,
    pub yaml: String,
}

/// Response payload for `POST /api/af/compositions/check`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfCheckCompositionResponse {
    pub ok: bool,
    #[serde(default)]
    pub digest: Option<String>,
    #[serde(default)]
    pub digest_expanded: Option<String>,
    #[serde(default)]
    pub fuel_bound: Option<u32>,
    #[serde(default)]
    pub entry: Option<String>,
    #[serde(default)]
    pub graph_id: Option<String>,
    #[serde(default)]
    pub version: Option<u32>,
    #[serde(default)]
    pub disposition: Option<AfCompositionDisposition>,
    #[serde(default)]
    pub errors: Vec<AfCompositionFinding>,
    #[serde(default)]
    pub nodes: Option<Vec<AfCompositionExpandedNode>>,
    #[serde(default)]
    pub edges: Option<Vec<AfCompositionExpandedEdge>>,
}

/// Request payload for `PUT /api/af/compositions/:id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfSaveCompositionRequest {
    pub project: String,
    pub yaml: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub expected_sha256: Option<Option<String>>,
}

/// Response payload for `PUT /api/af/compositions/:id`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfSaveCompositionResponse {
    pub id: String,
    pub selector: String,
    pub rel_path: String,
    pub sha256: String,
    pub check: AfCheckCompositionResponse,
}

/// Structured outcome for `PUT /api/af/compositions/:id`, distinguishing external-edit drift (409).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AfSaveCompositionOutcome {
    Saved(Box<AfSaveCompositionResponse>),
    Conflict {
        current_sha256: Option<String>,
        message: String,
    },
}

/// Response payload for `DELETE /api/af/compositions/:id?project=<id>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfDeleteCompositionResponse {
    pub deleted: bool,
    pub id: String,
    pub rel_path: String,
}

/// Configured reviewer slot stored via `af review set`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfReviewDeclaredSlot {
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effort: Option<String>,
}

/// Declared review configuration block from `af review show`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfReviewDeclaredConfig {
    #[serde(default)]
    pub slots: Vec<AfReviewDeclaredSlot>,
    #[serde(default)]
    pub max_parallel: u64,
}

/// Discoverable model entry attached to review status for a reviewer provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfReviewModelOption {
    pub id: String,
    #[serde(default)]
    pub label: Option<String>,
    #[serde(default)]
    pub efforts: Vec<String>,
    #[serde(default)]
    pub default_effort: Option<String>,
}

/// Combined af + Desk usability snapshot for a candidate reviewer provider.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfReviewUnit {
    pub provider: String,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub version: Option<String>,
    #[serde(default)]
    pub launcher: Option<String>,
    #[serde(default)]
    pub credential: String,
    #[serde(default)]
    pub logged_in: Option<bool>,
    #[serde(default)]
    pub login_expires_at: Option<String>,
    #[serde(default)]
    pub disabled: bool,
    #[serde(default)]
    pub usable: bool,
    #[serde(default)]
    pub reason: Option<String>,
    #[serde(default)]
    pub supports_effort: bool,
    #[serde(default)]
    pub account_count: usize,
    #[serde(default)]
    pub account_labels: Vec<String>,
    #[serde(default)]
    pub account_ids: Option<Vec<String>>,
}

/// Response returned by `GET /api/af/review/status?projectId=<id>`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfReviewStatusResponse {
    pub project_id: String,
    #[serde(default)]
    pub supports_review_config: bool,
    #[serde(default)]
    pub supports_policy_config: bool,
    #[serde(default)]
    pub degraded_reason: Option<String>,
    #[serde(default)]
    pub kit_capabilities: Vec<String>,
    #[serde(default)]
    pub profile: Option<String>,
    #[serde(default)]
    pub backend: Option<String>,
    #[serde(default)]
    pub floor: String,
    #[serde(default)]
    pub required: u64,
    #[serde(default)]
    pub usable_count: usize,
    #[serde(default)]
    pub legacy_max_slot_cap: Option<usize>,
    #[serde(default)]
    pub runner_max_parallel_cap: Option<usize>,
    #[serde(default)]
    pub max_parallel_cap: usize,
    #[serde(default)]
    pub recommended_max_parallel: u64,
    #[serde(default)]
    pub effective_max_parallel: Option<usize>,
    #[serde(default)]
    pub independent_provider_count: Option<usize>,
    #[serde(default)]
    pub min_rounds_cap: Option<u8>,
    #[serde(default)]
    pub max_rounds_cap: Option<u8>,
    #[serde(default)]
    pub drift: String,
    #[serde(default)]
    pub revision: Option<String>,
    #[serde(default)]
    pub policy: Option<ReviewPolicy>,
    #[serde(default)]
    pub has_extended_policy: bool,
    #[serde(default)]
    pub policy_parse_error: Option<String>,
    #[serde(default)]
    pub stack_policies: Vec<StackReviewPolicySnapshot>,
    #[serde(default)]
    pub stack_conflict: bool,
    #[serde(default)]
    pub declared: AfReviewDeclaredConfig,
    #[serde(default)]
    pub units: Vec<AfReviewUnit>,
    #[serde(default)]
    pub available_models: HashMap<String, Vec<AfReviewModelOption>>,
    #[serde(default)]
    pub supports_effort: HashMap<String, bool>,
    #[serde(default)]
    pub checked_at: String,
}

impl AfReviewStatusResponse {
    pub fn resolved_effective_max_parallel(&self) -> usize {
        self.effective_max_parallel
            .unwrap_or_else(|| (self.declared.max_parallel as usize).max(1))
            .max(1)
    }

    pub fn resolved_runner_max_parallel_cap(&self) -> usize {
        self.runner_max_parallel_cap
            .unwrap_or(self.max_parallel_cap)
            .max(1)
    }

    pub fn resolved_independent_provider_count(&self) -> usize {
        self.independent_provider_count.unwrap_or(0)
    }

    pub fn resolved_min_rounds(&self) -> u8 {
        self.min_rounds_cap.unwrap_or(MIN_REVIEW_ROUNDS)
    }

    pub fn resolved_max_rounds(&self) -> u8 {
        self.max_rounds_cap
            .unwrap_or(MAX_REVIEW_ROUNDS)
            .max(self.resolved_min_rounds())
    }

    pub fn usable_account_total(&self) -> usize {
        self.units
            .iter()
            .filter(|unit| unit.usable)
            .map(|unit| match &unit.account_ids {
                Some(ids) => ids.len(),
                None => unit.account_count.max(1),
            })
            .sum()
    }
}

/// Preflight summary attached to `POST /api/af/start` responses when `afdesk/6` is present.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfReviewPreflightSummary {
    #[serde(default)]
    pub supports_review_config: bool,
    #[serde(default)]
    pub supports_policy_config: bool,
    #[serde(default)]
    pub floor: String,
    #[serde(default)]
    pub required: u64,
    #[serde(default)]
    pub usable_count: usize,
    #[serde(default)]
    pub recommended_max_parallel: u64,
    #[serde(default)]
    pub effective_max_parallel: Option<usize>,
    #[serde(default)]
    pub independent_provider_count: Option<usize>,
    #[serde(default)]
    pub drift: String,
    #[serde(default)]
    pub revision: Option<String>,
    #[serde(default)]
    pub policy: Option<ReviewPolicy>,
    #[serde(default)]
    pub stack_conflict: bool,
    #[serde(default)]
    pub declared: AfReviewDeclaredConfig,
    #[serde(default)]
    pub units: Vec<AfReviewUnit>,
    #[serde(default)]
    pub checked_at: String,
}

/// Request payload for `PUT /api/af/review/config`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateAfReviewConfigRequest {
    pub project_id: String,
    pub slots: Vec<AfReviewDeclaredSlot>,
    pub max_parallel: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateAfReviewPolicyRequest {
    pub project_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<String>,
    pub policy: ReviewPolicy,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AfReviewApiError {
    pub code: Option<String>,
    pub status: Option<u16>,
    pub message: String,
}

impl AfReviewApiError {
    pub fn from_desk_error(err: &DeskError) -> Self {
        match err {
            DeskError::HttpStatus { status, message } => {
                let (code, parsed_msg) = parse_review_error_body(message);
                Self {
                    code,
                    status: Some(*status),
                    message: parsed_msg,
                }
            }
            other => Self {
                code: None,
                status: None,
                message: other.to_string(),
            },
        }
    }

    pub fn from_error_str(raw: &str) -> Self {
        let trimmed = raw.trim();
        if let Some(rest) = trimmed.strip_prefix("http error ")
            && let Some((status_part, body)) = rest.split_once(':')
            && let Ok(status) = status_part.trim().parse::<u16>()
        {
            let (code, parsed_msg) = parse_review_error_body(body.trim());
            return Self {
                code,
                status: Some(status),
                message: parsed_msg,
            };
        }
        let (code, parsed_msg) = parse_review_error_body(trimmed);
        Self {
            code,
            status: None,
            message: parsed_msg,
        }
    }

    pub fn code_str(&self) -> &str {
        self.code.as_deref().unwrap_or("unknown_error")
    }
}

fn parse_review_error_body(body: &str) -> (Option<String>, String) {
    let trimmed = body.trim();
    if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
        let err_obj = val.get("error").unwrap_or(&val);
        let code = err_obj
            .get("code")
            .or_else(|| val.get("code"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string);
        let message = err_obj
            .get("message")
            .or_else(|| val.get("message"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .unwrap_or_else(|| trimmed.to_string());
        return (code, message);
    }
    (None, trimmed.to_string())
}

/// Request payload for `POST /api/af/review/floor`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateAfReviewFloorRequest {
    pub project_id: String,
    pub floor: String,
    pub confirm: bool,
}

/// Mutation response returned by `PUT /api/af/review/config` and `POST /api/af/review/floor`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfReviewMutationResponse {
    pub ok: bool,
    pub status: AfReviewStatusResponse,
}

/// Structured outcome of `POST /api/af/start`, preserving `422`/`409` refusal diagnostics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AfStartRunOutcome {
    Started(Box<AfOperationResult>),
    Refused {
        status: u16,
        diagnostic: AfStartRefusalDiagnostic,
        stdout: String,
        stderr: String,
    },
}

/// Wire payload returned by Desk's `POST /api/af/:op` routes.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnostic: Option<AfStartRefusalDiagnostic>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review_preflight: Option<AfReviewPreflightSummary>,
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
struct AfGcBody<'a> {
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
#[serde(rename_all = "camelCase")]
struct CreateEmptyProjectBody<'a> {
    name: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    parent_dir: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    project_mode: Option<&'a str>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GeneralEmptyProjectEnvelope {
    project: GeneralEmptyProjectRecord,
    #[serde(default)]
    created: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct GeneralEmptyProjectRecord {
    id: String,
    path: String,
    #[serde(default)]
    project_mode: Option<String>,
}

fn parse_general_empty_project_response(
    status: reqwest::StatusCode,
    value: Value,
) -> Result<Option<AfProjectRef>, Box<ProjectAddFailure>> {
    if status != reqwest::StatusCode::CREATED {
        return Err(Box::new(ProjectAddFailure::from_desk_error(
            DeskError::Protocol(format!(
                "일반 프로젝트 생성은 HTTP 201 Created 응답이 필요합니다 (수신: {}).",
                status.as_u16()
            )),
            None,
        )));
    }
    let parsed: GeneralEmptyProjectEnvelope = serde_json::from_value(value).map_err(|err| {
        Box::new(ProjectAddFailure::from_desk_error(
            DeskError::Protocol(format!("invalid empty project response: {err}")),
            None,
        ))
    })?;
    if !parsed.created {
        return Err(Box::new(ProjectAddFailure::from_desk_error(
            DeskError::Protocol("프로젝트가 생성되지 않았습니다.".to_string()),
            None,
        )));
    }
    if parsed.project.project_mode.as_deref() != Some("general") {
        return Err(Box::new(ProjectAddFailure::from_desk_error(
            DeskError::Protocol(
                "일반 프로젝트 응답의 projectMode가 일치하지 않습니다.".to_string(),
            ),
            None,
        )));
    }
    let id = parsed.project.id.trim().to_string();
    let path = parsed.project.path.trim().to_string();
    if id.is_empty() || path.is_empty() {
        return Err(Box::new(ProjectAddFailure::from_desk_error(
            DeskError::Protocol("프로젝트 식별자 또는 경로가 비어 있습니다.".to_string()),
            None,
        )));
    }
    Ok(Some(AfProjectRef { id, path }))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ProjectRemoveBody<'a> {
    id: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    force_cleanup: Option<bool>,
}

#[derive(Serialize)]
struct ProjectScopedBody<'a> {
    project: &'a str,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AfStartRefusalEnvelope {
    #[serde(default)]
    stdout: String,
    #[serde(default)]
    stderr: String,
    #[serde(default)]
    diagnostic: Option<AfStartRefusalDiagnostic>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AfCompositionConflictEnvelope {
    #[serde(default)]
    current_sha256: Option<String>,
    #[serde(default)]
    error: Option<AfWireErrorDetail>,
}

#[derive(Deserialize)]
struct AfWireErrorDetail {
    #[serde(default)]
    code: Option<String>,
    #[serde(default)]
    message: Option<String>,
}

/// Validates and trims a composition slug against `^[a-z0-9][a-z0-9-]{0,63}$`.
pub fn validate_composition_id(raw: &str) -> Result<String, DeskError> {
    if raw.contains('\0') {
        return Err(DeskError::InvalidConfig(
            "composition id must not contain NUL bytes".to_string(),
        ));
    }
    let trimmed = raw.trim();
    let bytes = trimmed.as_bytes();
    if bytes.is_empty()
        || bytes.len() > 64
        || !(bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
    {
        return Err(DeskError::InvalidConfig(
            "composition id must start with a lowercase letter or digit and be 1..=64 bytes"
                .to_string(),
        ));
    }
    if !bytes[1..]
        .iter()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
    {
        return Err(DeskError::InvalidConfig(
            "composition id may contain only lowercase ASCII letters, digits, and hyphens"
                .to_string(),
        ));
    }
    Ok(trimmed.to_string())
}

/// Structured error code returned by `POST /api/af/project-remove`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProjectRemoveErrorCode {
    PendingCleanup,
    ActiveRuns,
    EaccesPath,
}

/// Structured delete blocker details extracted from `POST /api/af/project-remove`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectRemoveBlocker {
    pub error_code: Option<ProjectRemoveErrorCode>,
    pub message: String,
    pub path: Option<String>,
    pub can_force_cleanup: bool,
}

/// Parses a structured `errorCode` string from `POST /api/af/project-remove`.
pub fn parse_project_remove_error_code(raw: &str) -> Option<ProjectRemoveErrorCode> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "pending_cleanup" => Some(ProjectRemoveErrorCode::PendingCleanup),
        "active_runs" => Some(ProjectRemoveErrorCode::ActiveRuns),
        "eacces_path" => Some(ProjectRemoveErrorCode::EaccesPath),
        _ => None,
    }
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

/// Classifies an `af` project-busy error message into plain Korean copy.
pub fn project_busy_error_message_ko(text: &str) -> Option<&'static str> {
    let lower = text.to_ascii_lowercase();
    let has_active_run = lower.contains("active run") || lower.contains("unfinished run");
    if has_active_run {
        return Some(
            "진행 중인 작업이 있어 프로젝트를 삭제할 수 없습니다. 진행 중인 작업을 먼저 중단하거나 완료해 주세요.",
        );
    }
    if lower.contains("pending cleanup") {
        return Some(
            "정리 대기 중인 취소 항목이 남아 있어 바로 삭제하지 못했습니다. 잠시 후 다시 시도하거나 정리 후 삭제해 주세요.",
        );
    }
    if lower.contains("project_busy") {
        return Some(
            "진행 중인 작업이 있어 프로젝트를 삭제할 수 없습니다. 진행 중인 작업을 먼저 중단하거나 완료해 주세요.",
        );
    }
    None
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
    if let Some(code) = op
        .error_code
        .as_deref()
        .and_then(parse_project_remove_error_code)
    {
        return match code {
            ProjectRemoveErrorCode::PendingCleanup => AfProjectRemoveOutcome::Busy(
                "정리 대기 중인 취소 항목이 남아 있어 바로 삭제하지 못했습니다. 잠시 후 다시 시도하거나 정리 후 삭제해 주세요."
                    .to_string(),
            ),
            ProjectRemoveErrorCode::ActiveRuns => AfProjectRemoveOutcome::Busy(
                "진행 중인 작업이 있어 프로젝트를 삭제할 수 없습니다. 진행 중인 작업을 먼저 중단하거나 완료해 주세요."
                    .to_string(),
            ),
            ProjectRemoveErrorCode::EaccesPath => {
                let msg = match op.path.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                    Some(path) => format!("권한이 없어 경로를 정리하지 못했습니다: {path}"),
                    None => "권한이 없어 프로젝트 경로를 정리하지 못했습니다.".to_string(),
                };
                AfProjectRemoveOutcome::Failed(msg)
            }
        };
    }
    let combined = format!(
        "{}\n{}\n{}",
        op.stderr,
        op.stdout,
        op.message.as_deref().unwrap_or("")
    );
    if let Some(msg) = project_busy_error_message_ko(&combined) {
        return AfProjectRemoveOutcome::Busy(msg.to_string());
    }
    let lower_combined = combined.to_ascii_lowercase();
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

/// Extracts structured blocker metadata from an `AfOperationResult` when project removal is blocked.
pub fn classify_project_remove_blocker(op: &AfOperationResult) -> Option<ProjectRemoveBlocker> {
    if op.timed_out || op.code == 0 {
        return None;
    }
    let error_code = op
        .error_code
        .as_deref()
        .and_then(parse_project_remove_error_code)
        .or_else(|| infer_project_remove_error_code(&op.stderr, &op.stdout));
    let path = op
        .path
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let outcome = classify_project_remove_op(op);
    match (error_code, outcome) {
        (
            Some(code),
            AfProjectRemoveOutcome::Busy(message) | AfProjectRemoveOutcome::Failed(message),
        ) => Some(ProjectRemoveBlocker {
            error_code: Some(code),
            message,
            path,
            can_force_cleanup: matches!(
                code,
                ProjectRemoveErrorCode::PendingCleanup | ProjectRemoveErrorCode::ActiveRuns
            ),
        }),
        (None, AfProjectRemoveOutcome::Busy(message)) => Some(ProjectRemoveBlocker {
            error_code: None,
            message,
            path,
            can_force_cleanup: true,
        }),
        _ => None,
    }
}

/// Parses structured blocker metadata from a non-2xx HTTP response body for `POST /api/af/project-remove`.
pub fn parse_project_remove_http_blocker(body: &str) -> Option<ProjectRemoveBlocker> {
    let val = serde_json::from_str::<Value>(body).ok()?;
    let err_obj = val.get("error").unwrap_or(&val);
    let raw_code = val
        .get("errorCode")
        .or_else(|| err_obj.get("errorCode"))
        .or_else(|| err_obj.get("code"))
        .and_then(Value::as_str)?;
    let code = parse_project_remove_error_code(raw_code)?;
    let path = val
        .get("path")
        .or_else(|| err_obj.get("path"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string);
    let message = match code {
        ProjectRemoveErrorCode::PendingCleanup => {
            "정리 대기 중인 취소 항목이 남아 있어 바로 삭제하지 못했습니다. 잠시 후 다시 시도하거나 정리 후 삭제해 주세요."
                .to_string()
        }
        ProjectRemoveErrorCode::ActiveRuns => {
            "진행 중인 작업이 있어 프로젝트를 삭제할 수 없습니다. 진행 중인 작업을 먼저 중단하거나 완료해 주세요."
                .to_string()
        }
        ProjectRemoveErrorCode::EaccesPath => match &path {
            Some(p) => format!("권한이 없어 경로를 정리하지 못했습니다: {p}"),
            None => "권한이 없어 프로젝트 경로를 정리하지 못했습니다.".to_string(),
        },
    };
    Some(ProjectRemoveBlocker {
        error_code: Some(code),
        message,
        path,
        can_force_cleanup: matches!(
            code,
            ProjectRemoveErrorCode::PendingCleanup | ProjectRemoveErrorCode::ActiveRuns
        ),
    })
}

fn infer_project_remove_error_code(stderr: &str, stdout: &str) -> Option<ProjectRemoveErrorCode> {
    let lower = format!("{stderr}\n{stdout}").to_ascii_lowercase();
    if lower.contains("active run") || lower.contains("unfinished run") {
        return Some(ProjectRemoveErrorCode::ActiveRuns);
    }
    if lower.contains("pending cleanup") {
        return Some(ProjectRemoveErrorCode::PendingCleanup);
    }
    if lower.contains("eacces") || lower.contains("permission denied") {
        return Some(ProjectRemoveErrorCode::EaccesPath);
    }
    None
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct InstallRemoveV1Body<'a> {
    path: &'a str,
    remove_v1_registrations: bool,
}

pub fn validate_empty_project_name(raw: &str) -> Result<String, DeskError> {
    if raw.contains('\0') {
        return Err(DeskError::InvalidConfig(
            "project name must not contain NUL bytes".to_string(),
        ));
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err(DeskError::InvalidConfig(
            "project name must be non-empty".to_string(),
        ));
    }
    Ok(trimmed.to_string())
}

pub fn validate_optional_parent_dir(raw: Option<&str>) -> Result<Option<String>, DeskError> {
    let Some(raw) = raw else {
        return Ok(None);
    };
    if raw.contains('\0') {
        return Err(DeskError::InvalidConfig(
            "parent dir must not contain NUL bytes".to_string(),
        ));
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        Ok(None)
    } else {
        Ok(Some(trimmed.to_string()))
    }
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
    if trimmed.is_empty() || trimmed.starts_with('-') || trimmed.chars().any(char::is_whitespace) {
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
    classify_project_add_op_ref(op, path).map(|project| project.map(|p| p.id))
}

pub fn classify_project_add_op_ref(
    op: AfOperationResult,
    path: &str,
) -> Result<Option<AfProjectRef>, Box<ProjectAddFailure>> {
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
        return Ok(Some(reg.project));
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
        let project = val.get("project");
        let project_id = project
            .and_then(|p| p.get("id"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|id| !id.is_empty())
            .map(str::to_string);
        let project_path = project
            .and_then(|p| p.get("path"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or_default()
            .to_string();
        return Ok(project_id.map(|id| AfProjectRef {
            id,
            path: project_path,
        }));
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
    pub async fn create_empty_project(
        &self,
        name: &str,
        parent_dir: Option<&str>,
    ) -> Result<Option<AfProjectRef>, Box<ProjectAddFailure>> {
        self.create_empty_project_with_mode(name, parent_dir, None)
            .await
    }

    pub async fn create_empty_project_with_mode(
        &self,
        name: &str,
        parent_dir: Option<&str>,
        project_mode: Option<&str>,
    ) -> Result<Option<AfProjectRef>, Box<ProjectAddFailure>> {
        let clean_name = validate_empty_project_name(name)
            .map_err(|err| Box::new(ProjectAddFailure::from_desk_error(err, None)))?;
        let clean_parent = validate_optional_parent_dir(parent_dir)
            .map_err(|err| Box::new(ProjectAddFailure::from_desk_error(err, None)))?;
        let clean_mode = match project_mode.map(str::trim).filter(|s| !s.is_empty()) {
            None => None,
            Some(mode @ ("coding" | "general")) => Some(mode),
            Some(_) => {
                return Err(Box::new(ProjectAddFailure::from_desk_error(
                    DeskError::InvalidConfig(
                        "project_mode must be \"coding\" or \"general\"".to_string(),
                    ),
                    None,
                )));
            }
        };
        let endpoint = self
            .config()
            .http_url("api/projects/empty")
            .map_err(|err| Box::new(ProjectAddFailure::from_desk_error(err, None)))?;
        let response = self
            .authorized_request(Method::POST, endpoint)
            .map_err(|err| Box::new(ProjectAddFailure::from_desk_error(err, None)))?
            .timeout(PROJECT_CLONE_TIMEOUT)
            .json(&CreateEmptyProjectBody {
                name: &clean_name,
                parent_dir: clean_parent.as_deref(),
                project_mode: clean_mode,
            })
            .send()
            .await
            .map_err(|err| {
                Box::new(ProjectAddFailure::from_desk_error(
                    DeskError::Transport(err.to_string()),
                    None,
                ))
            })?;
        let status = response.status();
        if clean_mode == Some("general") && status.is_success() {
            let value: Value = decode_json_response(response)
                .await
                .map_err(|err| Box::new(ProjectAddFailure::from_desk_error(err, None)))?;
            return parse_general_empty_project_response(status, value);
        }
        if status == reqwest::StatusCode::CREATED {
            let value: Value = decode_json_response(response)
                .await
                .map_err(|err| Box::new(ProjectAddFailure::from_desk_error(err, None)))?;
            if value.get("registration").is_none() && value.get("project").is_some() {
                let parsed: GeneralEmptyProjectEnvelope =
                    serde_json::from_value(value).map_err(|err| {
                        Box::new(ProjectAddFailure::from_desk_error(
                            DeskError::Protocol(format!("invalid empty project response: {err}")),
                            None,
                        ))
                    })?;
                if !parsed.created {
                    return Err(Box::new(ProjectAddFailure::from_desk_error(
                        DeskError::Protocol("프로젝트가 생성되지 않았습니다.".to_string()),
                        None,
                    )));
                }
                let id = parsed.project.id.trim().to_string();
                let path = parsed.project.path.trim().to_string();
                if id.is_empty() || path.is_empty() {
                    return Err(Box::new(ProjectAddFailure::from_desk_error(
                        DeskError::Protocol(
                            "프로젝트 식별자 또는 경로가 비어 있습니다.".to_string(),
                        ),
                        None,
                    )));
                }
                return Ok(Some(AfProjectRef { id, path }));
            }
            let op: AfOperationResult = serde_json::from_value(value).map_err(|err| {
                Box::new(ProjectAddFailure::from_desk_error(
                    DeskError::Protocol(format!("invalid empty project response: {err}")),
                    None,
                ))
            })?;
            return classify_project_add_op_ref(op, "");
        }
        let op: AfOperationResult = decode_json_response(response)
            .await
            .map_err(|err| Box::new(ProjectAddFailure::from_desk_error(err, None)))?;
        classify_project_add_op_ref(op, "")
    }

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
        self.remove_af_project_with_options(project_id, false).await
    }

    /// Removes an `af`-managed project via `POST /api/af/project-remove`, optionally requesting `forceCleanup`.
    pub async fn remove_af_project_with_options(
        &self,
        project_id: &str,
        force_cleanup: bool,
    ) -> Result<AfOperationResult, DeskError> {
        let clean_id = validate_project_id(project_id)?;
        let endpoint = self.config().http_url("api/af/project-remove")?;
        let response = self
            .authorized_request(Method::POST, endpoint)?
            .timeout(AF_PROJECT_ADD_TIMEOUT)
            .json(&ProjectRemoveBody {
                id: &clean_id,
                force_cleanup: force_cleanup.then_some(true),
            })
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    /// Upgrades or installs the project kit via `POST /api/af/install` with `{ "project": id }`.
    pub async fn install_project_kit(
        &self,
        project_id: &str,
    ) -> Result<AfOperationResult, DeskError> {
        let clean_id = validate_project_id(project_id)?;
        let endpoint = self.config().http_url("api/af/install")?;
        let response = self
            .authorized_request(Method::POST, endpoint)?
            .timeout(AF_PROJECT_ADD_TIMEOUT)
            .json(&ProjectScopedBody { project: &clean_id })
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    /// Starts an `af` coding run via `POST /api/af/start`, distinct from chat `start_session`.
    pub async fn start_af_run(
        &self,
        request: &AfStartRunRequest,
    ) -> Result<AfStartRunOutcome, DeskError> {
        let project = validate_project_id(&request.project)?;
        let title = request.title.trim();
        let task = request.task.trim();
        let provider = request.provider.trim();
        if title.is_empty() || title.contains('\0') {
            return Err(DeskError::InvalidConfig(
                "start run title must be non-empty".to_string(),
            ));
        }
        if task.is_empty() || task.starts_with('-') || task.contains('\0') {
            return Err(DeskError::InvalidConfig(
                "start run task must be non-empty and must not start with '-'".to_string(),
            ));
        }
        if provider.is_empty() || provider.starts_with('-') || provider.contains('\0') {
            return Err(DeskError::InvalidConfig(
                "start run provider must be non-empty and must not start with '-'".to_string(),
            ));
        }
        let body = AfStartRunRequest {
            project,
            title: title.to_string(),
            provider: provider.to_string(),
            task: task.to_string(),
            composition: request
                .composition
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            model: request
                .model
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            effort: request
                .effort
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string),
            managed: request.managed,
            allow_dirty: request.allow_dirty,
            reuse_existing_worktree: request.reuse_existing_worktree,
            no_approval: request.no_approval,
        };
        let endpoint = self.config().http_url("api/af/start")?;
        let response = self
            .authorized_request(Method::POST, endpoint)?
            .timeout(AF_START_RUN_TIMEOUT)
            .json(&body)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let status = response.status();
        let bytes = response
            .bytes()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        if status.is_success() {
            let op: AfOperationResult = serde_json::from_slice(&bytes)?;
            return Ok(AfStartRunOutcome::Started(Box::new(op)));
        }
        let status_code = status.as_u16();
        if matches!(status_code, 409 | 422)
            && let Ok(env) = serde_json::from_slice::<AfStartRefusalEnvelope>(&bytes)
            && let Some(diagnostic) = env.diagnostic
        {
            return Ok(AfStartRunOutcome::Refused {
                status: status_code,
                diagnostic,
                stdout: env.stdout,
                stderr: env.stderr,
            });
        }
        let message = String::from_utf8_lossy(&bytes).into_owned();
        Err(DeskError::HttpStatus {
            status: status_code,
            message,
        })
    }

    /// Lists built-in and custom compositions for a project (`GET /api/af/compositions?project=<id>`).
    pub async fn list_af_compositions(
        &self,
        project_id: &str,
    ) -> Result<AfCompositionListResponse, DeskError> {
        let clean_project = validate_project_id(project_id)?;
        let mut endpoint = self.config().http_url("api/af/compositions")?;
        endpoint
            .query_pairs_mut()
            .append_pair("project", &clean_project);
        let response = self
            .authorized_request(Method::GET, endpoint)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    /// Reads a single built-in or custom composition (`GET /api/af/compositions/:id?project=<id>`).
    pub async fn get_af_composition(
        &self,
        project_id: &str,
        id: &str,
    ) -> Result<AfCompositionDetailResponse, DeskError> {
        let clean_project = validate_project_id(project_id)?;
        let clean_id = validate_composition_id(id)?;
        let mut endpoint = self
            .config()
            .http_url(&format!("api/af/compositions/{clean_id}"))?;
        endpoint
            .query_pairs_mut()
            .append_pair("project", &clean_project);
        let response = self
            .authorized_request(Method::GET, endpoint)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    /// Validates draft v2 YAML bytes via Desk server (`POST /api/af/compositions/check`).
    pub async fn check_af_composition(
        &self,
        project_id: &str,
        yaml: &str,
    ) -> Result<AfCheckCompositionResponse, DeskError> {
        let clean_project = validate_project_id(project_id)?;
        if yaml.trim().is_empty() || yaml.contains('\0') {
            return Err(DeskError::InvalidConfig(
                "composition yaml must be non-empty UTF-8 without NUL bytes".to_string(),
            ));
        }
        let endpoint = self.config().http_url("api/af/compositions/check")?;
        let response = self
            .authorized_request(Method::POST, endpoint)?
            .timeout(AF_PROJECT_ADD_TIMEOUT)
            .json(&AfCheckCompositionRequest {
                project: clean_project,
                yaml: yaml.to_string(),
            })
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    /// Saves a custom composition atomically via Desk server (`PUT /api/af/compositions/:id`).
    pub async fn save_af_composition(
        &self,
        id: &str,
        request: &AfSaveCompositionRequest,
    ) -> Result<AfSaveCompositionOutcome, DeskError> {
        let clean_id = validate_composition_id(id)?;
        let clean_project = validate_project_id(&request.project)?;
        if request.yaml.trim().is_empty() || request.yaml.contains('\0') {
            return Err(DeskError::InvalidConfig(
                "composition yaml must be non-empty UTF-8 without NUL bytes".to_string(),
            ));
        }
        let endpoint = self
            .config()
            .http_url(&format!("api/af/compositions/{clean_id}"))?;
        let body = AfSaveCompositionRequest {
            project: clean_project,
            yaml: request.yaml.clone(),
            expected_sha256: request.expected_sha256.clone(),
        };
        let response = self
            .authorized_request(Method::PUT, endpoint)?
            .timeout(AF_PROJECT_ADD_TIMEOUT)
            .json(&body)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let status = response.status();
        let bytes = response
            .bytes()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        if status.is_success() {
            let saved: AfSaveCompositionResponse = serde_json::from_slice(&bytes)?;
            return Ok(AfSaveCompositionOutcome::Saved(Box::new(saved)));
        }
        let status_code = status.as_u16();
        if status_code == 409
            && let Ok(env) = serde_json::from_slice::<AfCompositionConflictEnvelope>(&bytes)
            && env
                .error
                .as_ref()
                .and_then(|e| e.code.as_deref())
                .is_none_or(|c| c == "composition_conflict")
        {
            let message = env
                .error
                .and_then(|e| e.message)
                .unwrap_or_else(|| "Composition changed on disk".to_string());
            return Ok(AfSaveCompositionOutcome::Conflict {
                current_sha256: env.current_sha256,
                message,
            });
        }
        let message = String::from_utf8_lossy(&bytes).into_owned();
        Err(DeskError::HttpStatus {
            status: status_code,
            message,
        })
    }

    /// Deletes a repository custom composition (`DELETE /api/af/compositions/:id?project=<id>`).
    pub async fn delete_af_composition(
        &self,
        project_id: &str,
        id: &str,
    ) -> Result<AfDeleteCompositionResponse, DeskError> {
        let clean_project = validate_project_id(project_id)?;
        let clean_id = validate_composition_id(id)?;
        let mut endpoint = self
            .config()
            .http_url(&format!("api/af/compositions/{clean_id}"))?;
        endpoint
            .query_pairs_mut()
            .append_pair("project", &clean_project);
        let response = self
            .authorized_request(Method::DELETE, endpoint)?
            .timeout(AF_PROJECT_ADD_TIMEOUT)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn get_review_outcomes(
        &self,
        project_id: &str,
    ) -> Result<serde_json::Value, DeskError> {
        let project = validate_project_id(project_id)?;
        let endpoint = self
            .config()
            .http_url(&format!("api/projects/{project}/review-outcomes"))?;
        let response = self
            .authorized_request(Method::GET, endpoint)?
            .timeout(AF_PROJECT_ADD_TIMEOUT)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    /// Reads reviewer subscription status and declared config (`GET /api/af/review/status`).
    pub async fn get_af_review_status(
        &self,
        project_id: &str,
        refresh: bool,
    ) -> Result<AfReviewStatusResponse, DeskError> {
        let clean_project = validate_project_id(project_id)?;
        let mut endpoint = self.config().http_url("api/af/review/status")?;
        {
            let mut pairs = endpoint.query_pairs_mut();
            pairs.append_pair("projectId", &clean_project);
            if refresh {
                pairs.append_pair("refresh", "1");
            }
        }
        let response = self
            .authorized_request(Method::GET, endpoint)?
            .timeout(AF_PROJECT_ADD_TIMEOUT)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    /// Updates project review slot config via `PUT /api/af/review/config`.
    pub async fn update_af_review_config(
        &self,
        request: &UpdateAfReviewConfigRequest,
    ) -> Result<AfReviewMutationResponse, DeskError> {
        let _ = validate_project_id(&request.project_id)?;
        let endpoint = self.config().http_url("api/af/review/config")?;
        let response = self
            .authorized_request(Method::PUT, endpoint)?
            .json(request)
            .timeout(AF_PROJECT_ADD_TIMEOUT)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn update_af_review_policy(
        &self,
        request: &UpdateAfReviewPolicyRequest,
    ) -> Result<AfReviewMutationResponse, DeskError> {
        let _ = validate_project_id(&request.project_id)?;
        let endpoint = self.config().http_url("api/af/review/config")?;
        let response = self
            .authorized_request(Method::PUT, endpoint)?
            .json(request)
            .timeout(AF_PROJECT_ADD_TIMEOUT)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let res: AfReviewMutationResponse = decode_json_response(response).await?;
        if !res.ok {
            return Err(DeskError::Protocol(
                "review policy mutation returned ok=false".to_string(),
            ));
        }
        Ok(res)
    }

    /// Updates project review floor with explicit confirmation (`POST /api/af/review/floor`).
    pub async fn set_af_review_floor(
        &self,
        request: &UpdateAfReviewFloorRequest,
    ) -> Result<AfReviewMutationResponse, DeskError> {
        let _ = validate_project_id(&request.project_id)?;
        let endpoint = self.config().http_url("api/af/review/floor")?;
        let response = self
            .authorized_request(Method::POST, endpoint)?
            .json(request)
            .timeout(AF_PROJECT_ADD_TIMEOUT)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let res: AfReviewMutationResponse = decode_json_response(response).await?;
        if !res.ok {
            return Err(DeskError::Protocol(
                "review floor mutation returned ok=false".to_string(),
            ));
        }
        Ok(res)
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
                let req =
                    self.authorized_request(Method::POST, url.clone())?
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

    pub async fn post_af_gc(
        &self,
        project: &str,
        run: &str,
    ) -> Result<AfOperationResult, DeskError> {
        let project = project.trim();
        let run = run.trim();
        if project.is_empty() || run.is_empty() {
            return Err(DeskError::InvalidConfig(
                "af gc requires non-empty project and run".to_string(),
            ));
        }
        let url = self.config().http_url("api/af/gc")?;
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&AfGcBody { project, run })
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn retry_af_attach(
        &self,
        request: &AfAttachRetryRequest,
    ) -> Result<AfAttachRetryResponse, DeskError> {
        let project = request.project.trim();
        let card = request.card.trim();
        if project.is_empty() || card.is_empty() {
            return Err(DeskError::InvalidConfig(
                "attach retry target requires non-empty project and card".to_string(),
            ));
        }
        let endpoint = self.config().http_url("api/af/attach/retry")?;
        let body = AfAttachRetryRequest {
            project: project.to_string(),
            card: card.to_string(),
        };
        let response = self
            .authorized_request(Method::POST, endpoint)?
            .json(&body)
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
            timed_out,
            ..Default::default()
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
        let exit78_err = interpret_project_add_result(exit78)
            .unwrap_err()
            .to_string();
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

    #[tokio::test]
    async fn create_empty_project_round_trip_and_error_classification() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let cases: Vec<(&str, Value, Value)> = vec![
                (
                    "200 OK",
                    serde_json::json!({ "name": "우리 동네 지도" }),
                    serde_json::json!({
                        "code": 0,
                        "stdout": "",
                        "stderr": "",
                        "timedOut": false,
                        "registration": {
                            "project": {
                                "id": "empty-1",
                                "path": "/Users/dev/AgentFlow/우리 동네 지도"
                            },
                            "added": true,
                            "kit": {
                                "action": "installed",
                                "version": "0.2.0",
                                "capabilities": []
                            }
                        }
                    }),
                ),
                (
                    "200 OK",
                    serde_json::json!({ "name": "실패", "parentDir": "/tmp/custom" }),
                    serde_json::json!({
                        "code": 2,
                        "stdout": "",
                        "stderr": "af: refused",
                        "timedOut": false
                    }),
                ),
                (
                    "409 Conflict",
                    serde_json::json!({ "name": "중복" }),
                    serde_json::json!({
                        "error": {
                            "code": "project_folder_exists",
                            "message": "같은 이름의 폴더가 이미 있어요. 다른 이름을 써 주세요: /Users/dev/AgentFlow/중복"
                        }
                    }),
                ),
            ];
            for (status_text, expected_body, resp_json) in cases {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req_text = String::from_utf8_lossy(&buf[..n]).into_owned();
                assert!(
                    req_text.starts_with("POST /api/projects/empty HTTP/1.1"),
                    "unexpected request: {req_text}"
                );
                let body_str = req_text.split("\r\n\r\n").nth(1).unwrap_or("");
                let body_json: Value = serde_json::from_str(body_str).unwrap();
                assert_eq!(body_json, expected_body);

                let resp_body = resp_json.to_string();
                let http_resp = format!(
                    "HTTP/1.1 {status_text}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp_body.len(),
                    resp_body
                );
                stream.write_all(http_resp.as_bytes()).await.unwrap();
            }
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();

        let created = client
            .create_empty_project("  우리 동네 지도  ", None)
            .await
            .unwrap()
            .expect("project ref");
        assert_eq!(created.id, "empty-1");
        assert_eq!(created.path, "/Users/dev/AgentFlow/우리 동네 지도");

        let nonzero = client
            .create_empty_project("실패", Some("/tmp/custom"))
            .await
            .unwrap_err();
        assert!(nonzero.summary_ko.contains("종료 코드 2"));
        assert_eq!(nonzero.raw_detail.as_deref(), Some("af: refused"));

        let exists = client.create_empty_project("중복", None).await.unwrap_err();
        assert_eq!(
            exists.api_error_code().as_deref(),
            Some("project_folder_exists")
        );
        assert_eq!(exists.summary_ko, "같은 이름의 폴더가 이미 있어요.");
        assert_eq!(
            exists.guidance_ko.as_deref(),
            Some(
                "같은 이름의 폴더가 이미 있어요. 다른 이름을 써 주세요: /Users/dev/AgentFlow/중복"
            )
        );

        server.await.unwrap();

        let general_listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let general_addr = general_listener.local_addr().unwrap();
        let general_server = tokio::spawn(async move {
            let (mut stream, _) = general_listener.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let n = stream.read(&mut buf).await.unwrap();
            let req_text = String::from_utf8_lossy(&buf[..n]).into_owned();
            assert!(req_text.starts_with("POST /api/projects/empty HTTP/1.1"));
            let body_str = req_text.split("\r\n\r\n").nth(1).unwrap_or("");
            let body_json: Value = serde_json::from_str(body_str).unwrap();
            assert_eq!(
                body_json,
                serde_json::json!({ "name": "원고", "projectMode": "general" })
            );
            let resp_body = serde_json::json!({
                "project": {
                    "id": "p-gen-1",
                    "path": "/Users/dev/AgentFlow/원고",
                    "isGitRepo": false,
                    "projectMode": "general",
                    "codeScopeGlobs": null
                },
                "created": true
            })
            .to_string();
            let http_resp = format!(
                "HTTP/1.1 201 Created\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                resp_body.len(),
                resp_body
            );
            stream.write_all(http_resp.as_bytes()).await.unwrap();
        });
        let general_cfg = DeskConfig::new(format!("http://{general_addr}"), "test-token").unwrap();
        let general_client = DeskClient::new(general_cfg).unwrap();
        let general_created = general_client
            .create_empty_project_with_mode("원고", None, Some("general"))
            .await
            .unwrap()
            .expect("general project ref");
        assert_eq!(general_created.id, "p-gen-1");
        assert_eq!(general_created.path, "/Users/dev/AgentFlow/원고");
        general_server.await.unwrap();

        let mixed_err = general_client
            .create_empty_project_with_mode("혼합", None, Some("mixed"))
            .await
            .unwrap_err();
        assert!(mixed_err.raw_detail.is_some());

        for (status, code, expected_summary) in [
            (
                400,
                "invalid_project_name",
                "프로젝트 이름을 다시 정해 주세요.",
            ),
            (
                400,
                "project_folder_unavailable",
                "이 자리에 프로젝트 폴더를 만들 수 없어요.",
            ),
            (
                409,
                "project_folder_exists",
                "같은 이름의 폴더가 이미 있어요.",
            ),
            (
                503,
                "git_not_found",
                "이 컴퓨터에 Git이 없어 빈 프로젝트를 만들 수 없어요.",
            ),
            (
                502,
                "git_init_failed",
                "Git으로 새 프로젝트를 준비하지 못했어요.",
            ),
            (
                403,
                "project_add_restricted",
                "이 기기에서는 새 프로젝트를 추가할 수 없어요.",
            ),
            (
                403,
                "forbidden",
                "이 권한으로는 프로젝트를 추가하거나 만들 수 없어요.",
            ),
            (
                400,
                "invalid_request",
                "프로젝트 요청 형식을 확인해 주세요.",
            ),
            (
                500,
                "internal",
                "서버에서 프로젝트 요청을 처리하지 못했어요.",
            ),
            (
                500,
                "something_new",
                "프로젝트 요청을 처리하지 못했습니다 (HTTP 500).",
            ),
        ] {
            let body = serde_json::json!({
                "error": { "code": code, "message": "server detail" }
            })
            .to_string();
            let failure = ProjectAddFailure::from_desk_error(
                DeskError::HttpStatus {
                    status,
                    message: body,
                },
                None,
            );
            assert_eq!(failure.summary_ko, expected_summary, "code={code}");
            if code != "something_new" {
                assert_eq!(
                    failure.guidance_ko.as_deref(),
                    Some("server detail"),
                    "code={code}"
                );
            }
        }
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

        let mut pending_cleanup = op(2, "", false);
        pending_cleanup.stderr =
            "af: project_busy: 1 pending cleanup item(s) waiting for reconcile".to_string();
        match classify_project_remove_op(&pending_cleanup) {
            AfProjectRemoveOutcome::Busy(msg) => {
                assert_eq!(
                    msg,
                    "정리 대기 중인 취소 항목이 남아 있어 바로 삭제하지 못했습니다. 잠시 후 다시 시도하거나 정리 후 삭제해 주세요."
                );
                assert!(!msg.contains("af:"));
            }
            other => panic!("expected Busy for pending cleanup, got {other:?}"),
        }

        let mut mixed_busy = op(2, "", false);
        mixed_busy.stderr = "af: project_busy: 1 unfinished runs and 1 pending cleanup".to_string();
        match classify_project_remove_op(&mixed_busy) {
            AfProjectRemoveOutcome::Busy(msg) => {
                assert!(msg.contains("진행 중인 작업"));
                assert!(!msg.contains("af:"));
            }
            other => panic!("expected active-run Busy when unfinished runs present, got {other:?}"),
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
        assert_eq!(
            classify_project_remove_op(&result),
            AfProjectRemoveOutcome::Removed
        );

        server.await.unwrap();
    }

    #[test]
    fn start_refusal_diagnostic_round_trips_wire_contract() {
        let invalid_json = serde_json::json!({
            "code": "composition_invalid",
            "exitCode": 2,
            "message": "Fix the custom v2 YAML composition validation errors and retry `af start`.",
            "errors": [
                {
                    "code": "V07",
                    "path": "nodes.work",
                    "message": "cycle without a rework edge into a collector",
                    "cycle": ["work", "verify", "review"],
                    "related": ["#178"]
                }
            ]
        });
        let parsed: AfStartRefusalDiagnostic =
            serde_json::from_value(invalid_json.clone()).unwrap();
        assert_eq!(parsed.code(), "composition_invalid");
        assert_eq!(parsed.exit_code(), 2);
        assert_eq!(parsed.findings().len(), 1);
        assert_eq!(parsed.findings()[0].code, "V07");
        assert_eq!(
            parsed.findings()[0].cycle.as_deref(),
            Some(
                &[
                    "work".to_string(),
                    "verify".to_string(),
                    "review".to_string()
                ][..]
            )
        );
        assert_eq!(serde_json::to_value(&parsed).unwrap(), invalid_json);

        let kit_old_json = serde_json::json!({
            "code": "kit_too_old",
            "exitCode": 78,
            "message": "Run `af install` for this repository after unfinished runs settle."
        });
        let kit_old: AfStartRefusalDiagnostic =
            serde_json::from_value(kit_old_json.clone()).unwrap();
        assert_eq!(kit_old.code(), "kit_too_old");
        assert_eq!(kit_old.exit_code(), 78);
        assert!(kit_old.findings().is_empty());
        assert_eq!(serde_json::to_value(&kit_old).unwrap(), kit_old_json);

        let blocked_json = serde_json::json!({
            "code": "kit_upgrade_blocked",
            "exitCode": 78,
            "message": "Finish or abort unfinished runs in this repository."
        });
        let blocked: AfStartRefusalDiagnostic =
            serde_json::from_value(blocked_json.clone()).unwrap();
        assert_eq!(blocked.code(), "kit_upgrade_blocked");
        assert_eq!(blocked.exit_code(), 78);
        assert_eq!(serde_json::to_value(&blocked).unwrap(), blocked_json);
    }

    #[tokio::test]
    async fn start_af_run_handles_200_422_409_and_install_project_kit() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let responses = [
                (
                    "POST /api/af/start HTTP/1.1",
                    "200 OK",
                    serde_json::json!({
                        "code": 0,
                        "stdout": "requested req-1\n",
                        "stderr": "",
                        "timedOut": false,
                        "requested": "req-1",
                        "origin": "card:c1"
                    })
                    .to_string(),
                ),
                (
                    "POST /api/af/start HTTP/1.1",
                    "422 Unprocessable Entity",
                    serde_json::json!({
                        "code": 2,
                        "stdout": "",
                        "stderr": "af: composition_invalid: V14",
                        "timedOut": false,
                        "diagnostic": {
                            "code": "composition_invalid",
                            "exitCode": 2,
                            "message": "invalid composition",
                            "errors": [
                                {
                                    "code": "V14",
                                    "path": "nodes.work.rounds_max",
                                    "message": "rounds_max 11 is outside 1..10"
                                }
                            ]
                        }
                    })
                    .to_string(),
                ),
                (
                    "POST /api/af/start HTTP/1.1",
                    "409 Conflict",
                    serde_json::json!({
                        "code": 78,
                        "stdout": "",
                        "stderr": "af: kit_too_old: requires afdesk/5",
                        "timedOut": false,
                        "diagnostic": {
                            "code": "kit_too_old",
                            "exitCode": 78,
                            "message": "upgrade kit"
                        }
                    })
                    .to_string(),
                ),
                (
                    "POST /api/af/install HTTP/1.1",
                    "200 OK",
                    serde_json::json!({
                        "code": 0,
                        "stdout": "installed\n",
                        "stderr": "",
                        "timedOut": false
                    })
                    .to_string(),
                ),
            ];

            for (expected_line, status_text, resp_body) in responses {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req_text = String::from_utf8_lossy(&buf[..n]).into_owned();
                assert!(
                    req_text.starts_with(expected_line),
                    "expected {expected_line}, got: {req_text}"
                );
                let http_resp = format!(
                    "HTTP/1.1 {status_text}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp_body.len(),
                    resp_body
                );
                stream.write_all(http_resp.as_bytes()).await.unwrap();
            }
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();

        let req = AfStartRunRequest {
            project: "proj-1".to_string(),
            title: "카드 목록 개선".to_string(),
            provider: "claude".to_string(),
            task: "필터를 개선한다".to_string(),
            composition: Some(".agent-flow/compositions/two-phase.yaml".to_string()),
            model: None,
            effort: None,
            managed: None,
            allow_dirty: None,
            reuse_existing_worktree: None,
            no_approval: None,
        };

        match client.start_af_run(&req).await.unwrap() {
            AfStartRunOutcome::Started(op) => {
                assert_eq!(op.code, 0);
                assert_eq!(op.requested.as_deref(), Some("req-1"));
            }
            other => panic!("expected Started, got {other:?}"),
        }

        match client.start_af_run(&req).await.unwrap() {
            AfStartRunOutcome::Refused {
                status, diagnostic, ..
            } => {
                assert_eq!(status, 422);
                assert_eq!(diagnostic.code(), "composition_invalid");
                assert_eq!(diagnostic.findings()[0].code, "V14");
            }
            other => panic!("expected Refused 422, got {other:?}"),
        }

        match client.start_af_run(&req).await.unwrap() {
            AfStartRunOutcome::Refused {
                status, diagnostic, ..
            } => {
                assert_eq!(status, 409);
                assert_eq!(diagnostic.code(), "kit_too_old");
            }
            other => panic!("expected Refused 409, got {other:?}"),
        }

        let install_res = client.install_project_kit("proj-1").await.unwrap();
        assert_eq!(install_res.code, 0);

        server.await.unwrap();
    }

    #[tokio::test]
    async fn compositions_crud_and_check_round_trip_matches_server_contract() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let sha_a = "a".repeat(64);
        let sha_b = "b".repeat(64);
        let sha_a_srv = sha_a.clone();
        let sha_b_srv = sha_b.clone();

        let server = tokio::spawn(async move {
            let calls = [
                (
                    "GET /api/af/compositions?project=proj-1 HTTP/1.1",
                    "200 OK",
                    serde_json::json!({
                        "project": "proj-1",
                        "kit": {
                            "version": "2.0.0-alpha.2",
                            "capabilities": ["afdesk/1", "afdesk/5"],
                            "supportsCustomWorkflows": true,
                            "differsFromMachine": false
                        },
                        "hasLiveRuns": false,
                        "activeRunCount": 0,
                        "builtins": [
                            {
                                "id": "core-stage1",
                                "selector": "core-stage1",
                                "source": "builtin",
                                "readOnly": true,
                                "cloneable": true,
                                "label": "기본 개발 흐름",
                                "summary": "요구사항부터 PR 완료까지 표준 흐름",
                                "disposition": "pr",
                                "relPath": null,
                                "yaml": "id: core-stage1\n",
                                "sha256": sha_a_srv,
                                "valid": true,
                                "errors": []
                            }
                        ],
                        "customs": []
                    })
                    .to_string(),
                ),
                (
                    "POST /api/af/compositions/check HTTP/1.1",
                    "200 OK",
                    serde_json::json!({
                        "ok": true,
                        "digest": sha_a_srv,
                        "digestExpanded": sha_b_srv,
                        "fuelBound": 110,
                        "entry": "spec",
                        "graphId": "two-phase",
                        "version": 1,
                        "disposition": "pr",
                        "errors": []
                    })
                    .to_string(),
                ),
                (
                    "PUT /api/af/compositions/two-phase HTTP/1.1",
                    "200 OK",
                    serde_json::json!({
                        "id": "two-phase",
                        "selector": ".agent-flow/compositions/two-phase.yaml",
                        "relPath": ".agent-flow/compositions/two-phase.yaml",
                        "sha256": sha_b_srv,
                        "check": {
                            "ok": true,
                            "digestExpanded": sha_b_srv,
                            "fuelBound": 120,
                            "errors": []
                        }
                    })
                    .to_string(),
                ),
                (
                    "PUT /api/af/compositions/two-phase HTTP/1.1",
                    "409 Conflict",
                    serde_json::json!({
                        "error": {
                            "code": "composition_conflict",
                            "message": "file modified externally"
                        },
                        "currentSha256": sha_b_srv
                    })
                    .to_string(),
                ),
                (
                    "DELETE /api/af/compositions/two-phase?project=proj-1 HTTP/1.1",
                    "200 OK",
                    serde_json::json!({
                        "deleted": true,
                        "id": "two-phase",
                        "relPath": ".agent-flow/compositions/two-phase.yaml"
                    })
                    .to_string(),
                ),
            ];

            for (expected_line, status_text, resp_body) in calls {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req_text = String::from_utf8_lossy(&buf[..n]).into_owned();
                assert!(
                    req_text.starts_with(expected_line),
                    "expected {expected_line}, got: {req_text}"
                );
                let http_resp = format!(
                    "HTTP/1.1 {status_text}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp_body.len(),
                    resp_body
                );
                stream.write_all(http_resp.as_bytes()).await.unwrap();
            }
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();

        assert!(validate_composition_id("../evil").is_err());
        assert!(validate_composition_id("-flag").is_err());
        assert!(validate_composition_id("Upper").is_err());
        assert_eq!(validate_composition_id("two-phase").unwrap(), "two-phase");

        let list = client.list_af_compositions("proj-1").await.unwrap();
        assert!(list.kit.supports_custom_workflows);
        assert!(!list.kit.supports_custom_report_workflows);
        assert_eq!(list.builtins.len(), 1);
        assert_eq!(list.builtins[0].id, "core-stage1");
        assert_eq!(list.builtins[0].clone_yaml, None);

        let report_kit: AfCompositionKitStatus = serde_json::from_value(serde_json::json!({
            "version": "2.0.0",
            "capabilities": ["afdesk/5", "afdesk/12"],
            "supportsCustomWorkflows": true,
            "supportsCustomReportWorkflows": true
        }))
        .unwrap();
        assert!(report_kit.supports_custom_report_workflows);

        let doc_item: AfCompositionItem = serde_json::from_value(serde_json::json!({
            "id": "doc-stage1",
            "selector": "doc-stage1",
            "source": "builtin",
            "readOnly": true,
            "cloneable": true,
            "label": "문서 작성",
            "summary": "요약",
            "disposition": "report",
            "yaml": "id: doc-stage1\n",
            "cloneYaml": "id: doc-stage1\nnodes:\n  findings: {kind: findings, phase: verifying, doc_gates: true}\n",
            "valid": true
        }))
        .unwrap();
        assert!(
            doc_item
                .clone_yaml
                .as_deref()
                .unwrap()
                .contains("doc_gates: true")
        );

        let checked = client
            .check_af_composition("proj-1", "id: two-phase\n")
            .await
            .unwrap();
        assert!(checked.ok);
        assert_eq!(checked.fuel_bound, Some(110));

        let saved = client
            .save_af_composition(
                "two-phase",
                &AfSaveCompositionRequest {
                    project: "proj-1".to_string(),
                    yaml: "id: two-phase\n".to_string(),
                    expected_sha256: Some(None),
                },
            )
            .await
            .unwrap();
        match saved {
            AfSaveCompositionOutcome::Saved(res) => {
                assert_eq!(res.id, "two-phase");
                assert_eq!(res.sha256, sha_b);
            }
            other => panic!("expected Saved, got {other:?}"),
        }

        let conflict = client
            .save_af_composition(
                "two-phase",
                &AfSaveCompositionRequest {
                    project: "proj-1".to_string(),
                    yaml: "id: two-phase\n".to_string(),
                    expected_sha256: Some(Some(sha_a)),
                },
            )
            .await
            .unwrap();
        match conflict {
            AfSaveCompositionOutcome::Conflict { current_sha256, .. } => {
                assert_eq!(current_sha256.as_deref(), Some(sha_b.as_str()));
            }
            other => panic!("expected Conflict, got {other:?}"),
        }

        let deleted = client
            .delete_af_composition("proj-1", "two-phase")
            .await
            .unwrap();
        assert!(deleted.deleted);
        assert_eq!(deleted.id, "two-phase");

        server.await.unwrap();
    }

    #[tokio::test]
    async fn project_remove_parses_structured_blocker_codes_and_sends_force_cleanup() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            for idx in 0..2 {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 4096];
                let n = stream.read(&mut buf).await.unwrap();
                let req_text = String::from_utf8_lossy(&buf[..n]);
                let body_part = req_text.split("\r\n\r\n").nth(1).unwrap_or("");
                let parsed: Value = serde_json::from_str(body_part).unwrap();
                let resp_body = if idx == 0 {
                    assert_eq!(parsed, serde_json::json!({ "id": "proj-1" }));
                    serde_json::json!({
                        "code": 1,
                        "errorCode": "eacces_path",
                        "message": "Permission denied",
                        "path": "/tmp/locked-dir"
                    })
                    .to_string()
                } else {
                    assert_eq!(
                        parsed,
                        serde_json::json!({ "id": "proj-1", "forceCleanup": true })
                    );
                    serde_json::json!({ "code": 0 }).to_string()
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

        let first = client.remove_af_project("proj-1").await.unwrap();
        let blocker = classify_project_remove_blocker(&first).expect("eacces blocker");
        assert_eq!(blocker.error_code, Some(ProjectRemoveErrorCode::EaccesPath));
        assert_eq!(blocker.path.as_deref(), Some("/tmp/locked-dir"));
        assert!(!blocker.can_force_cleanup);

        let pending_op = AfOperationResult {
            code: 1,
            error_code: Some("pending_cleanup".to_string()),
            ..Default::default()
        };
        let pending_blocker =
            classify_project_remove_blocker(&pending_op).expect("pending blocker");
        assert_eq!(
            pending_blocker.error_code,
            Some(ProjectRemoveErrorCode::PendingCleanup)
        );
        assert!(pending_blocker.can_force_cleanup);

        let http_blocker = parse_project_remove_http_blocker(
            r#"{"errorCode":"active_runs","message":"still running"}"#,
        )
        .expect("http blocker");
        assert_eq!(
            http_blocker.error_code,
            Some(ProjectRemoveErrorCode::ActiveRuns)
        );

        let forced = client
            .remove_af_project_with_options("proj-1", true)
            .await
            .unwrap();
        assert_eq!(
            classify_project_remove_op(&forced),
            AfProjectRemoveOutcome::Removed
        );

        server.await.unwrap();
    }

    #[tokio::test]
    async fn add_project_by_path_detailed_surfaces_korean_remediation_from_http_diagnostics() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();

        let server = tokio::spawn(async move {
            let responses = [
                (
                    "502 Bad Gateway",
                    serde_json::json!({
                        "error": {
                            "code": "tools_lock_missing",
                            "message": "Missing tools.lock.json at /tmp/desk/tools.lock.json and AF_BIN is not set"
                        },
                        "diagnostic": {
                            "code": "tools_lock_missing",
                            "reason": "Missing tools.lock.json at /tmp/desk/tools.lock.json and AF_BIN is not set",
                            "expectedLockPath": "/tmp/desk/tools.lock.json",
                            "remediationCommand": "af tools resolve",
                            "envVarHint": "AF_BIN"
                        }
                    })
                    .to_string(),
                ),
                (
                    "502 Bad Gateway",
                    serde_json::json!({
                        "error": {
                            "code": "tools_lock_invalid",
                            "message": "Invalid JSON in /tmp/desk/tools.lock.json"
                        },
                        "diagnostic": {
                            "code": "tools_lock_invalid",
                            "reason": "Invalid JSON in /tmp/desk/tools.lock.json",
                            "expectedLockPath": "/tmp/desk/tools.lock.json",
                            "remediationCommand": "af tools resolve",
                            "envVarHint": "AF_BIN"
                        }
                    })
                    .to_string(),
                ),
                (
                    "502 Bad Gateway",
                    serde_json::json!({
                        "error": {
                            "code": "af_not_executable",
                            "message": "Locked af path is not executable: /tmp/bin/af"
                        },
                        "diagnostic": {
                            "code": "af_not_executable",
                            "reason": "Locked af path is not executable: /tmp/bin/af",
                            "expectedLockPath": "/tmp/desk/tools.lock.json",
                            "remediationCommand": "af tools resolve",
                            "envVarHint": "AF_BIN"
                        }
                    })
                    .to_string(),
                ),
                (
                    "409 Conflict",
                    serde_json::json!({
                        "error": {
                            "code": "kit_upgrade_blocked",
                            "message": "active run exists"
                        },
                        "diagnostic": {
                            "code": "kit_upgrade_blocked",
                            "exitCode": 78,
                            "reason": "active run exists",
                            "remediationCommand": "af status --all"
                        }
                    })
                    .to_string(),
                ),
                (
                    "409 Conflict",
                    serde_json::json!({
                        "error": {
                            "code": "state_root_mismatch",
                            "message": "state root differs"
                        },
                        "diagnostic": {
                            "code": "state_root_mismatch",
                            "exitCode": 2,
                            "reason": "state root differs",
                            "remediationCommand": "af project add --rebind",
                            "envVarHint": "AGENT_FLOW_STATE_ROOT"
                        }
                    })
                    .to_string(),
                ),
            ];

            for (status_text, resp_body) in responses {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut buf = vec![0u8; 4096];
                let _ = stream.read(&mut buf).await.unwrap();
                let http_resp = format!(
                    "HTTP/1.1 {status_text}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    resp_body.len(),
                    resp_body
                );
                stream.write_all(http_resp.as_bytes()).await.unwrap();
            }
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();

        let missing = client
            .add_project_by_path_detailed("/Users/dev/repo")
            .await
            .unwrap_err();
        assert!(missing.summary_ko.contains("tools.lock.json"));
        let missing_guidance = missing.guidance_ko.as_deref().unwrap_or("");
        assert!(missing_guidance.contains("af tools resolve"));
        assert!(missing_guidance.contains("/tmp/desk/tools.lock.json"));
        assert!(missing_guidance.contains("AF_BIN"));
        assert!(
            missing
                .raw_detail
                .as_deref()
                .unwrap_or("")
                .contains("tools_lock_missing")
        );

        let invalid = client
            .add_project_by_path_detailed("/Users/dev/repo")
            .await
            .unwrap_err();
        assert!(invalid.summary_ko.contains("tools.lock.json"));
        assert!(
            invalid
                .guidance_ko
                .as_deref()
                .unwrap_or("")
                .contains("af tools resolve")
        );

        let non_exec = client
            .add_project_by_path_detailed("/Users/dev/repo")
            .await
            .unwrap_err();
        assert!(non_exec.summary_ko.contains("실행"));
        assert!(
            non_exec
                .guidance_ko
                .as_deref()
                .unwrap_or("")
                .contains("af tools resolve")
        );

        let blocked = client
            .add_project_by_path_detailed("/Users/dev/repo")
            .await
            .unwrap_err();
        assert!(blocked.summary_ko.contains("진행 중인 작업"));

        let mismatch = client
            .add_project_by_path_detailed("/Users/dev/repo")
            .await
            .unwrap_err();
        assert!(mismatch.summary_ko.contains("다른 상태 경로"));

        let state_root_err = ProjectAddFailure::from_desk_error(
            DeskError::HttpStatus {
                status: 502,
                message: serde_json::json!({
                    "error": {
                        "code": "state_root_resolution_failed",
                        "message": "AGENT_FLOW_STATE_ROOT must be an absolute path: rel"
                    },
                    "diagnostic": {
                        "code": "state_root_resolution_failed",
                        "reason": "AGENT_FLOW_STATE_ROOT must be an absolute path: rel",
                        "envVarHint": "AGENT_FLOW_STATE_ROOT"
                    }
                })
                .to_string(),
            },
            None,
        );
        assert!(state_root_err.summary_ko.contains("AGENT_FLOW_STATE_ROOT"));
        assert!(
            state_root_err
                .guidance_ko
                .as_deref()
                .unwrap_or("")
                .contains("AGENT_FLOW_STATE_ROOT")
        );

        let generic = ProjectAddFailure::from_desk_error(
            DeskError::HttpStatus {
                status: 500,
                message: "internal failure".to_string(),
            },
            None,
        );
        assert!(generic.summary_ko.contains("HTTP 500"));
        assert_eq!(generic.raw_detail.as_deref(), Some("internal failure"));

        server.await.unwrap();
    }

    #[test]
    fn af_run_review_and_status_roundtrip_preserve_board_fields() {
        let run_json = serde_json::json!({
            "run": "r-100",
            "project": "proj-1",
            "card_state": "WAITING",
            "review": {
                "floor": "single",
                "required": 1,
                "max_parallel": 2,
                "independence": "single",
                "slots": [
                    {
                        "reviewer": "claude",
                        "model_requested": "claude-sonnet-4-6",
                        "model_observed": "claude-sonnet-4-6",
                        "effort": "high",
                        "verdict": "approve",
                        "seq": 1
                    },
                    {
                        "reviewer": "codex",
                        "model_requested": null,
                        "model_observed": null,
                        "effort": null,
                        "verdict": "unavailable",
                        "seq": 2
                    }
                ]
            }
        });
        let parsed: crate::types::AfRun = serde_json::from_value(run_json).expect("decode AfRun");
        let rev = parsed.review.expect("review field present");
        assert_eq!(rev.floor.as_deref(), Some("single"));
        assert_eq!(rev.required, Some(1));
        assert_eq!(rev.max_parallel, Some(2));
        assert_eq!(rev.independence.as_deref(), Some("single"));
        assert_eq!(rev.slots.len(), 2);
        assert_eq!(rev.slots[0].reviewer, "claude");
        assert_eq!(rev.slots[0].verdict.as_deref(), Some("approve"));
        assert_eq!(rev.slots[1].verdict.as_deref(), Some("unavailable"));
    }

    #[test]
    fn af_review_status_v9_policy_and_api_error_roundtrip() {
        let policy_json = serde_json::json!({
            "revision": "rev-42",
            "parallel": true,
            "max_rounds": 2,
            "slots": [
                {
                    "id": "slot-1",
                    "primary": {
                        "provider": "claude",
                        "account_id": "acc-c1",
                        "model": "claude-opus-5-5",
                        "effort": "high"
                    },
                    "backups": [
                        {
                            "provider": "codex",
                            "account_id": "acc-x1",
                            "model": "gpt-6-3-astra",
                            "effort": "medium"
                        }
                    ]
                }
            ]
        });
        let stack_policies_json = serde_json::json!([
            {
                "stack": "rust",
                "profile": "default",
                "policy": {
                    "revision": "rev-42",
                    "parallel": true,
                    "max_rounds": 2,
                    "slots": [
                        {
                            "id": "slot-1",
                            "primary": { "provider": "claude", "account_id": "acc-c1" },
                            "backups": []
                        }
                    ]
                }
            }
        ]);
        let units_json = serde_json::json!([
            {
                "provider": "claude",
                "pinned": true,
                "credential": "oauth",
                "loggedIn": true,
                "disabled": false,
                "usable": true,
                "reason": null,
                "supportsEffort": true,
                "accountCount": 2,
                "accountLabels": ["Work", "Personal"],
                "accountIds": ["acc-c1", "acc-c2"]
            },
            {
                "provider": "codex",
                "pinned": true,
                "credential": "oauth",
                "loggedIn": false,
                "disabled": false,
                "usable": false,
                "reason": "logged_out",
                "supportsEffort": true,
                "accountCount": 0,
                "accountLabels": [],
                "accountIds": []
            }
        ]);
        let status_json = serde_json::json!({
            "projectId": "proj-961",
            "supportsReviewConfig": true,
            "supportsPolicyConfig": true,
            "degradedReason": null,
            "kitCapabilities": ["afdesk/6", "afdesk/9"],
            "profile": "default",
            "backend": "sandbox",
            "floor": "cross_provider",
            "required": 2,
            "usableCount": 2,
            "legacyMaxSlotCap": 2,
            "runnerMaxParallelCap": 3,
            "maxParallelCap": 3,
            "recommendedMaxParallel": 2,
            "effectiveMaxParallel": 2,
            "independentProviderCount": 2,
            "minRoundsCap": 1,
            "maxRoundsCap": 3,
            "drift": "none",
            "revision": "rev-42",
            "policy": policy_json,
            "hasExtendedPolicy": true,
            "policyParseError": null,
            "stackPolicies": stack_policies_json,
            "stackConflict": false,
            "declared": { "slots": [], "maxParallel": 1 },
            "units": units_json,
            "availableModels": {},
            "supportsEffort": { "claude": true, "codex": true },
            "checkedAt": "2026-12-16T00:00:00Z"
        });
        let status: AfReviewStatusResponse =
            serde_json::from_value(status_json).expect("decode afdesk/9 status");
        assert!(status.supports_policy_config);
        assert_eq!(status.revision.as_deref(), Some("rev-42"));
        assert_eq!(status.resolved_effective_max_parallel(), 2);
        assert_eq!(status.resolved_runner_max_parallel_cap(), 3);
        assert_eq!(status.resolved_independent_provider_count(), 2);
        assert_eq!(status.resolved_min_rounds(), 1);
        assert_eq!(status.resolved_max_rounds(), 3);
        assert_eq!(status.usable_account_total(), 2);
        assert_eq!(
            status.units[0].account_ids.as_deref(),
            Some(&["acc-c1".to_string(), "acc-c2".to_string()][..])
        );
        assert_eq!(status.units[1].account_ids.as_deref(), Some(&[][..]));
        assert_eq!(status.units[1].reason.as_deref(), Some("logged_out"));
        assert_eq!(status.stack_policies.len(), 1);

        let policy = status.policy.clone().expect("policy present");
        let req = UpdateAfReviewPolicyRequest {
            project_id: "proj-961".to_string(),
            revision: status.revision.clone(),
            policy,
        };
        let encoded = serde_json::to_value(&req).expect("encode policy request");
        assert_eq!(encoded["projectId"], "proj-961");
        assert_eq!(encoded["revision"], "rev-42");
        assert_eq!(encoded["policy"]["max_rounds"], 2);
        assert_eq!(
            encoded["policy"]["slots"][0]["primary"]["account_id"],
            "acc-c1"
        );

        let http_err = DeskError::HttpStatus {
            status: 409,
            message: serde_json::json!({
                "error": {
                    "code": "review_revision_conflict",
                    "message": "expected rev-42, found rev-43"
                }
            })
            .to_string(),
        };
        let parsed_err = AfReviewApiError::from_desk_error(&http_err);
        assert_eq!(parsed_err.code_str(), "review_revision_conflict");
        assert_eq!(parsed_err.status, Some(409));
        assert_eq!(parsed_err.message, "expected rev-42, found rev-43");

        let from_str = AfReviewApiError::from_error_str(&http_err.to_string());
        assert_eq!(from_str, parsed_err);
    }

    #[tokio::test]
    async fn review_policy_and_floor_reject_ok_false_responses() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let body = serde_json::json!({
            "ok": false,
            "status": {
                "projectId": "proj-961",
                "supportsReviewConfig": true,
                "supportsPolicyConfig": false
            }
        })
        .to_string();
        let server = tokio::spawn(async move {
            for _ in 0..2 {
                let (mut sock, _) = listener.accept().await.expect("accept");
                let mut buf = [0u8; 4096];
                let _ = sock.read(&mut buf).await;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                    body.len(),
                    body
                );
                let _ = sock.write_all(resp.as_bytes()).await;
            }
        });

        let client = DeskClient::new(
            crate::DeskConfig::new(format!("http://127.0.0.1:{port}"), "tok-961").expect("cfg"),
        )
        .expect("client");

        let policy_res = client
            .update_af_review_policy(&UpdateAfReviewPolicyRequest {
                project_id: "proj-961".to_string(),
                revision: Some("rev-1".to_string()),
                policy: ReviewPolicy {
                    revision: Some("rev-1".to_string()),
                    parallel: false,
                    max_rounds: 2,
                    slots: vec![af_protocol::review_policy::ReviewSlot {
                        id: "slot-1".to_string(),
                        primary: af_protocol::review_policy::ReviewCandidate {
                            provider: "claude".to_string(),
                            account_id: "acc-1".to_string(),
                            model: None,
                            effort: None,
                        },
                        backups: vec![],
                    }],
                },
            })
            .await;
        assert!(matches!(policy_res, Err(DeskError::Protocol(_))));

        let floor_res = client
            .set_af_review_floor(&UpdateAfReviewFloorRequest {
                project_id: "proj-961".to_string(),
                floor: "single".to_string(),
                confirm: true,
            })
            .await;
        assert!(matches!(floor_res, Err(DeskError::Protocol(_))));

        server.await.expect("server");
    }

    #[test]
    fn parse_general_empty_project_mode_requires_created_201_and_general_mode() {
        let valid_body = serde_json::json!({
            "created": true,
            "project": {
                "id": "p-gen",
                "path": "/tmp/gen",
                "projectMode": "general"
            }
        });
        let ok =
            parse_general_empty_project_response(reqwest::StatusCode::CREATED, valid_body.clone())
                .expect("valid 201 general")
                .expect("project ref");
        assert_eq!(ok.id, "p-gen");
        assert_eq!(ok.path, "/tmp/gen");

        assert!(parse_general_empty_project_response(reqwest::StatusCode::OK, valid_body).is_err());
        assert!(
            parse_general_empty_project_response(
                reqwest::StatusCode::CREATED,
                serde_json::json!({
                    "created": false,
                    "project": {
                        "id": "p-gen",
                        "path": "/tmp/gen",
                        "projectMode": "general"
                    }
                })
            )
            .is_err()
        );
        assert!(
            parse_general_empty_project_response(
                reqwest::StatusCode::CREATED,
                serde_json::json!({
                    "created": true,
                    "project": {
                        "id": "p-gen",
                        "path": "/tmp/gen"
                    }
                })
            )
            .is_err()
        );
        assert!(
            parse_general_empty_project_response(
                reqwest::StatusCode::CREATED,
                serde_json::json!({
                    "created": true,
                    "project": {
                        "id": "p-gen",
                        "path": "/tmp/gen",
                        "projectMode": "coding"
                    }
                })
            )
            .is_err()
        );
    }
}
