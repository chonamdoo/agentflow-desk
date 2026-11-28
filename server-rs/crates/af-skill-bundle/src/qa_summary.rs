use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

pub const QA_SUMMARY_NOT_RUN_DONE_FOOTER: &str = "이 결과는 `af` `run.done`이 아니에요";
const MAX_FAILED_REQUIRED_IDS: usize = 10;

/// Target mobile QA platform.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QaPlatform {
    Android,
    Ios,
}

impl QaPlatform {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "android" => Some(Self::Android),
            "ios" => Some(Self::Ios),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Android => "android",
            Self::Ios => "ios",
        }
    }
}

/// Lifecycle state of a QA request row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QaRequestState {
    Draft,
    Approved,
    Closed,
}

impl QaRequestState {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "draft" => Some(Self::Draft),
            "approved" => Some(Self::Approved),
            "closed" => Some(Self::Closed),
            _ => None,
        }
    }
}

/// Lifecycle state of a platform QA attempt row, or `none` when no attempt exists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum QaAttemptState {
    None,
    Queued,
    Leased,
    Running,
    Reported,
    Unknown,
    Cancelled,
}

impl QaAttemptState {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "queued" => Self::Queued,
            "leased" => Self::Leased,
            "running" => Self::Running,
            "reported" => Self::Reported,
            "cancelled" => Self::Cancelled,
            "none" => Self::None,
            _ => Self::Unknown,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Queued => "queued",
            Self::Leased => "leased",
            Self::Running => "running",
            Self::Reported => "reported",
            Self::Unknown => "unknown",
            Self::Cancelled => "cancelled",
        }
    }
}

/// Platform verdict reported on a QA attempt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum QaVerdict {
    #[serde(rename = "PASS")]
    Pass,
    #[serde(rename = "FAIL")]
    Fail,
    #[serde(rename = "BLOCKED")]
    Blocked,
    #[serde(rename = "unknown")]
    Unknown,
}

impl QaVerdict {
    pub fn parse(raw: &str) -> Self {
        match raw.trim() {
            "PASS" => Self::Pass,
            "FAIL" => Self::Fail,
            "BLOCKED" => Self::Blocked,
            _ => Self::Unknown,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Pass => "PASS",
            Self::Fail => "FAIL",
            Self::Blocked => "BLOCKED",
            Self::Unknown => "unknown",
        }
    }
}

/// Attempt state/result consistency verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum QaIntegrity {
    Ok,
    StateResultConflict,
}

/// Overall aggregated QA summary verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum QaOverallVerdict {
    #[serde(rename = "PASS")]
    Pass,
    #[serde(rename = "FAIL")]
    Fail,
    #[serde(rename = "BLOCKED")]
    Blocked,
    #[serde(rename = "unknown")]
    Unknown,
    #[serde(rename = "queued")]
    Queued,
    #[serde(rename = "integrity_error")]
    IntegrityError,
}

/// Raw test result status entry inside `qa_attempts.tests_json`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QaTestResultInput {
    pub id: String,
    pub status: String,
}

/// Raw attempt input loaded from persistence without artifacts or internal fields.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QaAttemptInput {
    pub platform: QaPlatform,
    pub attempt: i64,
    pub state: QaAttemptState,
    pub verdict: Option<QaVerdict>,
    pub code: Option<String>,
    pub built_commit_sha: Option<String>,
    pub required_test_ids: Vec<String>,
    pub tests: Vec<QaTestResultInput>,
    pub result_sha256: Option<String>,
    pub has_failed_step: bool,
    pub has_summary_payload: bool,
}

impl QaAttemptInput {
    fn has_result_payload(&self) -> bool {
        self.verdict.is_some()
            || self.code.is_some()
            || !self.tests.is_empty()
            || self.result_sha256.is_some()
            || self.has_failed_step
            || self.has_summary_payload
    }
}

/// Raw request input loaded from scoped query before sanitization into `QaRequestSummary`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QaRequestInput {
    pub request_id: String,
    pub commit_sha: String,
    pub suite_id: String,
    pub suite_version: String,
    pub required_platforms: Vec<QaPlatform>,
    pub request_state: QaRequestState,
    pub execution_approved: bool,
    pub attempts: Vec<QaAttemptInput>,
}

/// Aggregate test counts and bounded required failure IDs for one platform.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct QaTestsSummary {
    pub total: usize,
    pub pass: usize,
    pub fail: usize,
    pub blocked: usize,
    pub unknown: usize,
    pub failed_required_ids: Vec<String>,
    pub omitted_failed_count: usize,
}

/// Evidence hashes recorded directly on the attempt row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct QaEvidenceSummary {
    pub result_sha256: Option<String>,
    pub built_commit_sha: Option<String>,
}

/// Sanitized platform QA summary row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct QaPlatformSummary {
    pub platform: QaPlatform,
    pub attempt: Option<i64>,
    pub state: QaAttemptState,
    pub verdict: Option<QaVerdict>,
    pub integrity: QaIntegrity,
    pub code: Option<String>,
    pub has_failed_step: bool,
    pub tests: QaTestsSummary,
    pub evidence: QaEvidenceSummary,
}

/// Aggregated overall verdict across required platforms.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct QaOverallSummary {
    pub verdict: QaOverallVerdict,
    pub undetermined_platforms: Vec<QaPlatform>,
}

/// Strictly scoped read-only QA summary DTO returned by `get_qa_request`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct QaRequestSummary {
    pub request_id: String,
    pub request_state: QaRequestState,
    pub execution_approved: bool,
    pub commit_sha: String,
    pub suite_id: String,
    pub suite_version: String,
    pub required_platforms: Vec<QaPlatform>,
    pub platforms: Vec<QaPlatformSummary>,
    pub overall: QaOverallSummary,
    pub is_af_run_done: bool,
}

/// Validates a QA request identifier against safe path/id syntax.
pub fn assert_safe_qa_request_id(request_id: &str) -> Result<(), &'static str> {
    if request_id.is_empty()
        || request_id.len() > 128
        || request_id.starts_with('.')
        || request_id.contains("..")
        || !request_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    {
        return Err("invalid_request_id");
    }
    Ok(())
}

fn sanitize_code(raw: Option<&str>) -> Option<String> {
    let val = raw?.trim();
    if val.is_empty() || val.len() > 64 {
        return None;
    }
    val.bytes()
        .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
        .then(|| val.to_string())
}

fn is_safe_test_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 120
        && id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'/' | b'-'))
}

fn evaluate_integrity(state: QaAttemptState, has_result: bool) -> QaIntegrity {
    match state {
        QaAttemptState::Reported => {
            if has_result {
                QaIntegrity::Ok
            } else {
                QaIntegrity::StateResultConflict
            }
        }
        QaAttemptState::Queued
        | QaAttemptState::Leased
        | QaAttemptState::Running
        | QaAttemptState::Cancelled => {
            if has_result {
                QaIntegrity::StateResultConflict
            } else {
                QaIntegrity::Ok
            }
        }
        QaAttemptState::Unknown | QaAttemptState::None => QaIntegrity::Ok,
    }
}

/// Selects the highest attempt row per platform.
pub fn select_latest_attempts_by_platform(
    attempts: &[QaAttemptInput],
) -> BTreeMap<QaPlatform, &QaAttemptInput> {
    let mut latest: BTreeMap<QaPlatform, &QaAttemptInput> = BTreeMap::new();
    for att in attempts {
        match latest.get(&att.platform) {
            Some(existing) if existing.attempt >= att.attempt => {}
            _ => {
                latest.insert(att.platform, att);
            }
        }
    }
    latest
}

/// Shared overall QA verdict calculator across required platforms.
pub fn compute_qa_overall_verdict(
    required_platforms: &[QaPlatform],
    platform_summaries: &[QaPlatformSummary],
) -> QaOverallSummary {
    if required_platforms.is_empty() {
        return QaOverallSummary {
            verdict: QaOverallVerdict::IntegrityError,
            undetermined_platforms: Vec::new(),
        };
    }

    let mut has_integrity_error = false;
    let mut has_fail = false;
    let mut has_blocked = false;
    let mut has_unknown = false;
    let mut has_queued = false;
    let mut undetermined = Vec::new();

    for req_plat in required_platforms {
        let Some(row) = platform_summaries.iter().find(|p| p.platform == *req_plat) else {
            has_queued = true;
            undetermined.push(*req_plat);
            continue;
        };
        if row.integrity != QaIntegrity::Ok {
            has_integrity_error = true;
            undetermined.push(*req_plat);
            continue;
        }
        match row.state {
            QaAttemptState::Reported => match row.verdict {
                Some(QaVerdict::Pass) => {}
                Some(QaVerdict::Fail) => has_fail = true,
                Some(QaVerdict::Blocked) => has_blocked = true,
                Some(QaVerdict::Unknown) | None => {
                    has_unknown = true;
                    undetermined.push(*req_plat);
                }
            },
            QaAttemptState::Unknown => {
                has_unknown = true;
                undetermined.push(*req_plat);
            }
            QaAttemptState::None
            | QaAttemptState::Queued
            | QaAttemptState::Leased
            | QaAttemptState::Running
            | QaAttemptState::Cancelled => {
                has_queued = true;
                undetermined.push(*req_plat);
            }
        }
    }

    let verdict = if has_integrity_error {
        QaOverallVerdict::IntegrityError
    } else if has_fail {
        QaOverallVerdict::Fail
    } else if has_blocked {
        QaOverallVerdict::Blocked
    } else if has_unknown {
        QaOverallVerdict::Unknown
    } else if has_queued {
        QaOverallVerdict::Queued
    } else {
        QaOverallVerdict::Pass
    };

    QaOverallSummary {
        verdict,
        undetermined_platforms: undetermined,
    }
}

/// Builds a sanitized read-only `QaRequestSummary` from raw persistence rows.
pub fn build_qa_request_summary(input: &QaRequestInput) -> QaRequestSummary {
    let mut dedup_platforms = Vec::new();
    let mut seen_platforms = BTreeSet::new();
    for &p in &input.required_platforms {
        if seen_platforms.insert(p) {
            dedup_platforms.push(p);
        }
    }

    let latest = select_latest_attempts_by_platform(&input.attempts);
    let mut platforms = Vec::with_capacity(dedup_platforms.len());

    for plat in &dedup_platforms {
        let Some(att) = latest.get(plat) else {
            platforms.push(QaPlatformSummary {
                platform: *plat,
                attempt: None,
                state: QaAttemptState::None,
                verdict: None,
                integrity: QaIntegrity::Ok,
                code: None,
                has_failed_step: false,
                tests: QaTestsSummary {
                    total: 0,
                    pass: 0,
                    fail: 0,
                    blocked: 0,
                    unknown: 0,
                    failed_required_ids: Vec::new(),
                    omitted_failed_count: 0,
                },
                evidence: QaEvidenceSummary {
                    result_sha256: None,
                    built_commit_sha: None,
                },
            });
            continue;
        };

        let has_result = att.has_result_payload();
        let integrity = evaluate_integrity(att.state, has_result);
        let verdict = if att.state == QaAttemptState::Reported {
            att.verdict
        } else {
            None
        };

        let required_set: BTreeSet<&str> =
            att.required_test_ids.iter().map(String::as_str).collect();
        let mut pass = 0usize;
        let mut fail = 0usize;
        let mut blocked = 0usize;
        let mut unknown = 0usize;
        let mut failed_required = Vec::new();
        let mut omitted_failed = 0usize;

        for t in &att.tests {
            let status_norm = t.status.trim().to_ascii_uppercase();
            match status_norm.as_str() {
                "PASS" => pass += 1,
                "FAIL" => {
                    fail += 1;
                    if required_set.contains(t.id.as_str()) && is_safe_test_id(&t.id) {
                        if failed_required.len() < MAX_FAILED_REQUIRED_IDS {
                            failed_required.push(t.id.clone());
                        } else {
                            omitted_failed += 1;
                        }
                    }
                }
                "BLOCKED" => {
                    blocked += 1;
                    if required_set.contains(t.id.as_str()) && is_safe_test_id(&t.id) {
                        if failed_required.len() < MAX_FAILED_REQUIRED_IDS {
                            failed_required.push(t.id.clone());
                        } else {
                            omitted_failed += 1;
                        }
                    }
                }
                _ => unknown += 1,
            }
        }

        platforms.push(QaPlatformSummary {
            platform: *plat,
            attempt: Some(att.attempt),
            state: att.state,
            verdict,
            integrity,
            code: sanitize_code(att.code.as_deref()),
            has_failed_step: att.has_failed_step,
            tests: QaTestsSummary {
                total: att.tests.len(),
                pass,
                fail,
                blocked,
                unknown,
                failed_required_ids: failed_required,
                omitted_failed_count: omitted_failed,
            },
            evidence: QaEvidenceSummary {
                result_sha256: att.result_sha256.clone(),
                built_commit_sha: att.built_commit_sha.clone(),
            },
        });
    }

    let overall = compute_qa_overall_verdict(&dedup_platforms, &platforms);
    QaRequestSummary {
        request_id: input.request_id.clone(),
        request_state: input.request_state,
        execution_approved: input.execution_approved,
        commit_sha: input.commit_sha.clone(),
        suite_id: input.suite_id.clone(),
        suite_version: input.suite_version.clone(),
        required_platforms: dedup_platforms,
        platforms,
        overall,
        is_af_run_done: false,
    }
}

/// Host rendering outcome for a QA summary turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum QaSummaryRenderOutcome {
    Summary(QaRequestSummary),
    Unavailable,
    NotInvoked,
    Blocked { reason_code: String },
}

fn format_platform_line(p: &QaPlatformSummary) -> String {
    let plat_name = p.platform.as_str();
    let verdict_label = match p.verdict {
        Some(v) => v.as_str(),
        None => "판정 없음",
    };
    match p.attempt {
        Some(att) => {
            if p.integrity == QaIntegrity::StateResultConflict {
                format!(
                    "{plat_name}: {verdict_label} ({}, 시도 {att}, 상태/결과 불일치)",
                    p.state.as_str()
                )
            } else {
                format!(
                    "{plat_name}: {verdict_label} ({}, 시도 {att})",
                    p.state.as_str()
                )
            }
        }
        None => format!("{plat_name}: 판정 없음 ({})", p.state.as_str()),
    }
}

/// Deterministically formats a host-controlled QA summary response with the mandatory non-`run.done` footer.
pub fn render_qa_summary(outcome: &QaSummaryRenderOutcome) -> String {
    let body = match outcome {
        QaSummaryRenderOutcome::Summary(summary) => {
            if summary.request_state == QaRequestState::Draft {
                let platform_lines: Vec<String> =
                    summary.platforms.iter().map(format_platform_line).collect();
                let joined = if platform_lines.is_empty() {
                    String::new()
                } else {
                    format!("{}\n", platform_lines.join(" · "))
                };
                format!("{joined}승인 전 초안이에요. 실행된 QA가 없어요.\n전체: 미확정")
            } else {
                let platform_line = summary
                    .platforms
                    .iter()
                    .map(format_platform_line)
                    .collect::<Vec<_>>()
                    .join(" · ");
                let overall_line = match summary.overall.verdict {
                    QaOverallVerdict::Pass => "전체: PASS".to_string(),
                    QaOverallVerdict::Fail => "전체: FAIL".to_string(),
                    QaOverallVerdict::Blocked => "전체: BLOCKED".to_string(),
                    QaOverallVerdict::IntegrityError => {
                        "전체: 판정 불가 — 상태와 결과가 맞지 않아요".to_string()
                    }
                    QaOverallVerdict::Queued | QaOverallVerdict::Unknown => {
                        if summary.overall.undetermined_platforms.is_empty() {
                            "전체: 미확정".to_string()
                        } else {
                            let names: Vec<&str> = summary
                                .overall
                                .undetermined_platforms
                                .iter()
                                .map(|p| p.as_str())
                                .collect();
                            format!("전체: 미확정 ({})", names.join(", "))
                        }
                    }
                };
                let closed_prefix = if summary.request_state == QaRequestState::Closed {
                    "닫힌 요청\n"
                } else {
                    ""
                };
                if platform_line.is_empty() {
                    format!("{closed_prefix}{overall_line}")
                } else {
                    format!("{closed_prefix}{platform_line}\n{overall_line}")
                }
            }
        }
        QaSummaryRenderOutcome::Unavailable => "미확정 — QA 요청을 조회할 수 없어요".to_string(),
        QaSummaryRenderOutcome::NotInvoked => "미확정 — QA 조회가 수행되지 않았어요".to_string(),
        QaSummaryRenderOutcome::Blocked { reason_code } => {
            format!("미확정 — QA 조회를 수행할 수 없어요 ({reason_code})")
        }
    };

    format!("{body}\n{QA_SUMMARY_NOT_RUN_DONE_FOOTER}")
}
