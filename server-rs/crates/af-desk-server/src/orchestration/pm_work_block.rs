use std::collections::{BTreeSet, HashMap};
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, OnceLock, PoisonError};
use std::time::{Duration, Instant};

use af_desk_db::DeskDb;
use af_protocol::policy::{PolicyDenyReason, StopInput};
use af_redact::redact_sensitive_text_untruncated;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::{OnceCell, watch};

use super::pm_mcp::PmPlanSlice;
use super::pm_work::{TaskProviderError, check_provider};
use super::pm_work_view::PROVIDER_MCP_UNSUPPORTED;
use crate::features::af_cli::attach_plan::{
    AttachSkipReason, ProviderBlock, exec_args_has_non_interactive_permission,
};
use crate::features::af_cli::cli::{
    AfCallKind, AfInvokeOptions, WorkerAutonomyPreset, invoke_af_with_options,
    resolve_af_project_cwd, resolve_project_autonomy_for_af_start,
};
use crate::features::af_cli::unrecorded_run::blocked_run_reason;
use crate::features::af_cli::worker_autonomy::{
    preset_to_autonomy_level, worker_preset_for_autonomy,
};
use crate::http_primitives::run_db;
use crate::policy_shadow::{AfStartAutonomy, enforce_af_start_policy_with_autonomy};
use crate::providers::SupportedProvider;
use crate::session_extensions::BlockedRun;

pub const WORKER_PERMISSION: &str = "worker_permission";
pub const WORKER_NOT_ATTACHED: &str = "worker_not_attached";
pub const REVIEWERS_MISSING: &str = "reviewers_missing";
pub const REVIEWER_AUTH_MISSING: &str = "reviewer_auth_missing";
pub const RUN_BLOCKED: &str = "run_blocked";

const PROJECT_PERMISSION: &str = "project_permission";
const PERMISSION_LIMITS: &str = "permission_limits";
const INBOX: &str = "inbox";
const REVIEWER_CHECK: &str = "host.reviewers";
const REVIEWER_AUTH_CHECK: &str = "host.reviewer_auth";
const REVIEWER_CHECK_MAX_AGE: Duration = Duration::from_secs(60);
const REVIEWER_CHECK_WAIT: Duration = Duration::from_secs(3);
const REVIEWER_CHECK_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_UNAVAILABLE_BYTES: usize = 4096;

#[derive(Debug, Clone, Deserialize, PartialEq, Eq)]
pub struct ReviewUnavailableDiagnosis {
    pub reviewer: String,
    pub cause: String,
    #[serde(default)]
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub signal: Option<i32>,
    #[serde(default)]
    pub evidence: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkBlock {
    pub reason: &'static str,
    pub text: String,
    pub unblock: Option<&'static str>,
}

impl WorkBlock {
    fn warning(&self) -> Value {
        warning_json(self.reason, &self.text, self.unblock)
    }
}

fn warning_json(code: &str, message: &str, unblock: Option<&str>) -> Value {
    json!({ "code": code, "message": message, "unblock": unblock })
}

fn permission_block(cause: &str) -> WorkBlock {
    let (text, unblock) = match cause {
        "owner_cap" => (
            "설정의 ‘혼자서 할 수 있는 일’ 권한이 낮아 작업자가 혼자 일할 수 없어요. 이 권한을 ‘자동’ 이상으로 올리면 이어서 시작해요.",
            Some(PERMISSION_LIMITS),
        ),
        "unattended_cap" => (
            "설정의 ‘무인 실행 권한 상한’이 낮아 작업자가 혼자 일할 수 없어요. 이 상한을 ‘자동’ 이상으로 올리면 이어서 시작해요.",
            Some(PERMISSION_LIMITS),
        ),
        "settings_unreadable" => (
            "설정 파일(settings.json)을 읽지 못해 작업자를 시작하지 않았어요. 파일을 고치면 이어서 시작해요.",
            None,
        ),
        _ => (
            "이 프로젝트에 ‘자동’ 이상 권한이 정해지지 않아 작업자가 혼자 일할 수 없어요. 전체 기본값은 작업자에게 적용되지 않아요. 프로젝트 권한을 ‘자동’ 이상으로 고르면 이어서 시작해요.",
            Some(PROJECT_PERMISSION),
        ),
    };
    WorkBlock {
        reason: WORKER_PERMISSION,
        text: text.to_string(),
        unblock,
    }
}

pub async fn start_block(
    db: &Arc<DeskDb>,
    data_dir: &Path,
    project_id: &str,
    provider_id: &str,
) -> Option<WorkBlock> {
    let provider = SupportedProvider::from_id(provider_id).ok()?;
    let cwd = project_cwd(db, data_dir, project_id).await?;
    let autonomy = resolve_project_autonomy_for_af_start(db, project_id, &cwd).await;
    let requested = preset_to_autonomy_level(WorkerAutonomyPreset::from_project_autonomy(
        autonomy.as_deref(),
    ));
    let data_dir = data_dir.to_path_buf();
    let provider_id = provider.id();
    let decided = tokio::task::spawn_blocking(move || {
        enforce_af_start_policy_with_autonomy(
            StopInput::default(),
            &data_dir,
            Some(provider_id),
            None,
            None,
            AfStartAutonomy {
                requested,
                attended: false,
            },
        )
    })
    .await
    .ok()?;
    match decided {
        Ok(outcome) => {
            let args: Vec<String> = worker_preset_for_autonomy(outcome.effective_autonomy)
                .exec_args(provider)
                .iter()
                .map(ToString::to_string)
                .collect();
            (!exec_args_has_non_interactive_permission(provider, &args))
                .then(|| permission_block(outcome.interactive_cause))
        }
        Err(PolicyDenyReason::OwnerAutonomyCapReadOnly) => Some(permission_block("owner_cap")),
        Err(_) => None,
    }
}

pub fn attach_block(blocked: &BlockedRun, provider_id: &str) -> WorkBlock {
    let count = blocked.count.unwrap_or(1).max(1);
    let (text, unblock) = if blocked.code == AttachSkipReason::NeedsInteractiveSession.as_str() {
        (
            "이 실행은 자동 권한 없이 시작돼 작업자를 붙이지 못했어요. 확인함에서 이어 갈 방법을 골라 주세요.".to_string(),
            Some(INBOX),
        )
    } else if blocked.code == AttachSkipReason::Stalled.as_str() {
        (
            format!("작업자가 {count}번 동안 나아가지 못해 멈췄어요. 확인함에서 다시 붙여 주세요."),
            Some(INBOX),
        )
    } else if blocked.code == AttachSkipReason::BackedOff.as_str() {
        (
            format!(
                "작업자가 시작하자마자 {count}번 끝나 잠시 쉬고 있어요. 확인함에서 이유를 확인해 주세요."
            ),
            Some(INBOX),
        )
    } else {
        let name = SupportedProvider::from_id(provider_id)
            .map_or(provider_id, |provider| provider.descriptor().display_name);
        (blocked_run_reason(name, &blocked.code), None)
    };
    WorkBlock {
        reason: WORKER_NOT_ATTACHED,
        text,
        unblock,
    }
}

pub struct PlanWarnings<'a> {
    db: &'a Arc<DeskDb>,
    data_dir: &'a Path,
    project_id: &'a str,
    settings: OnceLock<Value>,
    reviewers: OnceCell<Vec<Value>>,
}

impl<'a> PlanWarnings<'a> {
    pub fn new(db: &'a Arc<DeskDb>, data_dir: &'a Path, project_id: &'a str) -> Self {
        Self {
            db,
            data_dir,
            project_id,
            settings: OnceLock::new(),
            reviewers: OnceCell::new(),
        }
    }

    pub async fn read_stored(&self, slices: &Value) -> Vec<Value> {
        let slices = Vec::<PmPlanSlice>::deserialize(slices).unwrap_or_default();
        self.read(&slices).await
    }

    pub async fn read(&self, slices: &[PmPlanSlice]) -> Vec<Value> {
        let mut warnings = Vec::new();
        let mut checks = BTreeSet::new();
        let mut sessions = BTreeSet::new();
        for slice in slices {
            if slice.work.uses_checks() {
                checks.insert(slice.provider.as_str());
            } else {
                sessions.insert(slice.provider.as_str());
            }
        }
        if !sessions.is_empty() {
            let settings = self
                .settings
                .get_or_init(|| af_desk_db::read_settings_json(self.data_dir));
            for id in sessions {
                if let Err(TaskProviderError::McpUnsupported) =
                    check_provider(self.data_dir, id, false, settings)
                    && let Ok(provider) = SupportedProvider::from_id(id)
                {
                    let name = provider.descriptor().display_name;
                    let warning = warning_json(
                        PROVIDER_MCP_UNSUPPORTED,
                        &format!(
                            "{name} 작업자는 결과를 제출할 수 없어요. 다른 작업자를 골라 주세요."
                        ),
                        None,
                    );
                    if !warnings.contains(&warning) {
                        warnings.push(warning);
                    }
                }
            }
        }
        if checks.is_empty() {
            return warnings;
        }
        for provider in checks {
            if let Some(block) =
                start_block(self.db, self.data_dir, self.project_id, provider).await
            {
                let warning = block.warning();
                if !warnings.contains(&warning) {
                    warnings.push(warning);
                }
            }
        }
        for warning in self.reviewers().await {
            if !warnings.contains(warning) {
                warnings.push(warning.clone());
            }
        }
        warnings
    }

    async fn reviewers(&self) -> &[Value] {
        self.reviewers
            .get_or_init(|| async {
                let Some(cwd) = project_cwd(self.db, self.data_dir, self.project_id).await else {
                    return Vec::new();
                };
                reviewer_warnings(self.data_dir, &cwd).await
            })
            .await
    }
}

async fn project_cwd(db: &Arc<DeskDb>, data_dir: &Path, project_id: &str) -> Option<PathBuf> {
    if let Some(cwd) = resolve_af_project_cwd(data_dir, project_id) {
        return Some(cwd);
    }
    let id = project_id.to_string();
    run_db(db, move |db| Ok(PathBuf::from(db.get_project(&id)?.path)))
        .await
        .ok()
}

type ReviewerCheck = watch::Receiver<Option<Vec<Value>>>;
type ReviewerChecks = HashMap<(PathBuf, PathBuf), (Instant, ReviewerCheck)>;
static REVIEWER_CHECKS: LazyLock<Mutex<ReviewerChecks>> = LazyLock::new(Mutex::default);

async fn reviewer_warnings(data_dir: &Path, cwd: &Path) -> Vec<Value> {
    let mut check = reviewer_check(data_dir, cwd);
    let read = check.wait_for(Option::is_some);
    let read = tokio::time::timeout(REVIEWER_CHECK_WAIT, read).await;
    read.ok()
        .and_then(Result::ok)
        .and_then(|value| value.clone())
        .unwrap_or_default()
}

fn reviewer_check(data_dir: &Path, cwd: &Path) -> ReviewerCheck {
    let mut checks = REVIEWER_CHECKS
        .lock()
        .unwrap_or_else(PoisonError::into_inner);
    checks.retain(|_, (started, _)| started.elapsed() < REVIEWER_CHECK_MAX_AGE);
    let key = (data_dir.to_path_buf(), cwd.to_path_buf());
    if let Some((_, check)) = checks.get(&key) {
        return check.clone();
    }
    let (done, check) = watch::channel(None);
    checks.insert(key, (Instant::now(), check.clone()));
    let (data_dir, cwd) = (data_dir.to_path_buf(), cwd.to_path_buf());
    tokio::spawn(async move {
        let _ = done.send(Some(read_reviewer_warnings(&data_dir, &cwd).await));
    });
    check
}

async fn read_reviewer_warnings(data_dir: &Path, cwd: &Path) -> Vec<Value> {
    let Ok(out) = invoke_af_with_options(AfInvokeOptions {
        home_dir: data_dir,
        cwd,
        argv: &["doctor".to_string()],
        kind: AfCallKind::Read,
        human: false,
        timeout_override: Some(REVIEWER_CHECK_TIMEOUT),
        kill_grace_override: None,
        state_root_override: None,
        publish_credential: None,
    })
    .await
    else {
        return Vec::new();
    };
    let Ok(report) = serde_json::from_str::<Value>(out.stdout.trim()) else {
        return Vec::new();
    };
    reviewer_warnings_from_report(&report)
}

pub fn redact_diagnostic_text(raw: &str) -> String {
    let redacted = redact_sensitive_text_untruncated(raw);
    mask_user_home_paths(&redacted)
}

fn mask_user_home_paths(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while !rest.is_empty() {
        let next = ["/Users/", "/home/"]
            .into_iter()
            .filter_map(|prefix| rest.find(prefix).map(|idx| (idx, prefix)))
            .min_by_key(|(idx, _)| *idx);
        let Some((idx, prefix)) = next else {
            out.push_str(rest);
            break;
        };
        out.push_str(&rest[..idx]);
        let after_prefix = &rest[idx + prefix.len()..];
        let seg_len = after_prefix
            .find(|ch: char| {
                ch == '/' || ch.is_whitespace() || matches!(ch, '"' | '\'' | ')' | ',' | ';')
            })
            .unwrap_or(after_prefix.len());
        if seg_len > 0 {
            out.push_str("<home>");
            rest = &after_prefix[seg_len..];
        } else {
            out.push_str(prefix);
            rest = after_prefix;
        }
    }
    out
}

pub fn reviewer_warnings_from_report(report: &Value) -> Vec<Value> {
    let Some(checks) = report.pointer("/doctor/checks").and_then(Value::as_array) else {
        return Vec::new();
    };
    let mut warnings = Vec::new();
    if let Some(found) = checks.iter().find(|check| check["id"] == REVIEWER_CHECK) {
        let fix = found["fix"]
            .as_str()
            .map(str::trim)
            .filter(|fix| !fix.is_empty())
            .map(redact_diagnostic_text)
            .map(|fix| format!(" 고치는 명령: {fix}"))
            .unwrap_or_default();
        warnings.push(warning_json(
            REVIEWERS_MISSING,
            &format!(
                "결과를 검토할 제공자가 모자라 이대로는 완료까지 갈 수 없어요. 제공자 2곳을 준비해 주세요.{fix}"
            ),
            None,
        ));
    }
    for found in checks
        .iter()
        .filter(|check| check["id"] == REVIEWER_AUTH_CHECK)
    {
        let subject = found["subject"]
            .as_str()
            .map(str::trim)
            .filter(|subject| !subject.is_empty())
            .map(redact_diagnostic_text)
            .unwrap_or_else(|| "리뷰어".to_string());
        let fix = found["fix"]
            .as_str()
            .map(str::trim)
            .filter(|fix| !fix.is_empty())
            .map(redact_diagnostic_text)
            .map(|fix| format!(" 준비 방법: {fix}"))
            .unwrap_or_default();
        let warning = warning_json(
            REVIEWER_AUTH_MISSING,
            &format!(
                "{subject} 리뷰어의 인증 정보가 이 환경에 없어요. 리뷰어는 로그인 파일이 없는 격리된 HOME에서 실행되므로, 별도 환경 변수나 인증 준비가 없으면 검토 단계에서 막힐 수 있어요.{fix}"
            ),
            None,
        );
        if !warnings.contains(&warning) {
            warnings.push(warning);
        }
    }
    warnings
}

const PROVIDER_RETRY_CMD: &str = "`af policy override provider_retry.max <n> --worktree <경로> --run <id>`·`af continue --worktree <경로>`";
const PROVIDER_RETRY_RECOVERY_GUIDE: &str = "`af policy override provider_retry.max <n> --worktree <경로> --run <id>`·`af continue --worktree <경로>`(<n>: 현재 제외·오류 수 이상·override_max 이하).";
const MAX_REVIEW_EVIDENCE_CHARS: usize = 44;

fn clip_chars(text: &str, max: usize) -> String {
    let mut iter = text.chars();
    let clipped: String = iter.by_ref().take(max).collect();
    if iter.next().is_some() {
        let head: String = clipped.chars().take(max.saturating_sub(1)).collect();
        format!("{head}…")
    } else {
        clipped
    }
}

pub fn review_unavailable_block(diagnosis: &ReviewUnavailableDiagnosis) -> WorkBlock {
    let reviewer = redact_diagnostic_text(diagnosis.reviewer.trim());
    let reviewer = if reviewer.is_empty() {
        "리뷰어".to_string()
    } else {
        reviewer
    };
    let evidence = diagnosis
        .evidence
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(|text| clip_chars(&redact_diagnostic_text(text), MAX_REVIEW_EVIDENCE_CHARS));
    let text = if diagnosis.cause == "not_authenticated" {
        let detail = evidence
            .as_deref()
            .map(|text| format!(" ({text})"))
            .unwrap_or_default();
        format!(
            "{reviewer} 리뷰어 인증이 필요해요(호스트 로그인 파일 미사용). 인증 해결 후 {PROVIDER_RETRY_RECOVERY_GUIDE}{detail}"
        )
    } else {
        let cause = redact_diagnostic_text(diagnosis.cause.trim());
        match evidence {
            Some(detail) => format!(
                "{reviewer} 리뷰어 막힘({cause}: {detail}). 원인 해결 후 {PROVIDER_RETRY_CMD}."
            ),
            None => format!(
                "{reviewer} 리뷰어가 결과를 내지 못해 막혔어요({cause}). 원인 해결 후 {PROVIDER_RETRY_RECOVERY_GUIDE}"
            ),
        }
    };
    WorkBlock {
        reason: RUN_BLOCKED,
        text,
        unblock: None,
    }
}

pub fn provider_block_to_work_block(
    block: &ProviderBlock,
    diagnosis: Option<&ReviewUnavailableDiagnosis>,
) -> WorkBlock {
    if let Some(diag) = diagnosis {
        return review_unavailable_block(diag);
    }
    let text = match block.category.as_str() {
        "auth" => format!(
            "제공자·리뷰어 인증이 필요해요(호스트 로그인 파일 미사용). 인증 해결 후 {PROVIDER_RETRY_RECOVERY_GUIDE}"
        ),
        "model_not_found" => format!(
            "지정한 모델을 찾을 수 없어 막혔어요. 원인 해결 후 모델 확인 뒤 {PROVIDER_RETRY_RECOVERY_GUIDE}"
        ),
        other => format!(
            "제공자를 사용할 수 없어 막혔어요({}). 원인 해결 후 {PROVIDER_RETRY_RECOVERY_GUIDE}",
            redact_diagnostic_text(other)
        ),
    };
    WorkBlock {
        reason: RUN_BLOCKED,
        text,
        unblock: None,
    }
}

pub fn read_review_unavailable_by_seq(
    common: &Path,
    run_id: &str,
    error_seq: u64,
) -> Option<ReviewUnavailableDiagnosis> {
    if !is_safe_run_id(run_id) {
        return None;
    }
    let review_dir = checked_real_dir_chain(common, &["agent-flow", "runs", run_id, "review"])?;
    let name = format!("{error_seq}.unavailable.json");
    let bytes = read_regular_file_bounded(&review_dir.join(name), MAX_UNAVAILABLE_BYTES as u64)?;
    serde_json::from_slice::<ReviewUnavailableDiagnosis>(&bytes).ok()
}

fn is_safe_run_id(run_id: &str) -> bool {
    !run_id.is_empty() && run_id != "." && run_id != ".." && !run_id.contains(['/', '\\', '\0'])
}

fn checked_real_dir_chain(base: &Path, parts: &[&str]) -> Option<PathBuf> {
    use std::os::unix::fs::OpenOptionsExt as _;
    let mut current = base.to_path_buf();
    let base_meta = std::fs::symlink_metadata(&current).ok()?;
    if base_meta.file_type().is_symlink() || !base_meta.is_dir() {
        return None;
    }
    for part in parts {
        current.push(part);
        let mut opts = std::fs::OpenOptions::new();
        opts.read(true);
        opts.custom_flags(libc::O_DIRECTORY | libc::O_NOFOLLOW | libc::O_CLOEXEC);
        let _dir = opts.open(&current).ok()?;
    }
    Some(current)
}

fn read_regular_file_bounded(path: &Path, max_bytes: u64) -> Option<Vec<u8>> {
    use std::os::unix::fs::OpenOptionsExt as _;
    let mut options = std::fs::OpenOptions::new();
    options.read(true);
    options.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK | libc::O_CLOEXEC);
    let file = options.open(path).ok()?;
    let meta = file.metadata().ok()?;
    if !meta.file_type().is_file() || meta.len() > max_bytes {
        return None;
    }
    let mut bytes = Vec::with_capacity(usize::try_from(meta.len()).unwrap_or(0));
    file.take(max_bytes + 1).read_to_end(&mut bytes).ok()?;
    if bytes.len() as u64 > max_bytes {
        return None;
    }
    Some(bytes)
}
