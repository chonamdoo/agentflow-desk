use desk_protocol::{
    QaArtifact, QaAttempt, QaJobState, QaPlatform, QaRequest, QaRequestState, QaVerdict,
};

/// Fixed non-automated manual check row that Simulator/AVD PASS can never satisfy (§8.9).
pub const REAL_DEVICE_MANUAL_NOTICE: &str =
    "실기기 확인 필요 (자동 판정 없음): 생체 인증 · PIN · 실제 푸시";

/// Computed overall verdict across all required platforms (§8.8).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OverallQaVerdict {
    Pass,
    Fail,
    Blocked,
    Unknown,
    Queued,
}

impl OverallQaVerdict {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pass => "통과",
            Self::Fail => "실패",
            Self::Blocked => "판정 못 함",
            Self::Unknown => "실행 미확인",
            Self::Queued => "대기",
        }
    }

    #[cfg(test)]
    pub fn is_af_run_done(self) -> bool {
        false
    }
}

/// Session capability governing QA approval visibility (§8.5).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QaSessionCapability {
    Owner,
    #[cfg_attr(not(test), allow(dead_code))]
    ReadOnly,
}

/// Real-device check status; intentionally has no `AutoPass` variant (§8.9).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RealDeviceCheckStatus {
    ManualRequired,
}

/// Non-automatable real-device row displayed alongside automated platform cards.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RealDeviceManualRow {
    pub title: &'static str,
    pub reason: &'static str,
    pub status: RealDeviceCheckStatus,
}

pub const REAL_DEVICE_MANUAL_ROWS: [RealDeviceManualRow; 3] = [
    RealDeviceManualRow {
        title: "생체 인증",
        reason: "Simulator에 지문·얼굴이 없습니다",
        status: RealDeviceCheckStatus::ManualRequired,
    },
    RealDeviceManualRow {
        title: "화면 잠금 PIN",
        reason: "가상 기기의 잠금은 실제 잠금과 다릅니다",
        status: RealDeviceCheckStatus::ManualRequired,
    },
    RealDeviceManualRow {
        title: "실제 푸시 전달",
        reason: "APNs·FCM의 실제 경로를 타지 않습니다",
        status: RealDeviceCheckStatus::ManualRequired,
    },
];

/// Summary of the 6-link build/binary/device binding chain (§8.4).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QaBindingSummary {
    pub card_key: String,
    pub af_run: String,
    pub commit_sha: String,
    pub artifact_sha256: String,
    pub installed_sha256: String,
    pub hashes_match: bool,
    pub device_name: String,
    pub os_version: String,
    pub attempt: u32,
}

impl QaBindingSummary {
    pub fn from_attempt(request: &QaRequest, attempt: &QaAttempt) -> Option<Self> {
        let res = attempt.result.as_ref();
        let chain = attempt.binding_chain.as_ref();
        if res.is_none() && chain.is_none() {
            return None;
        }
        let artifact_sha256 = res.map(|r| r.artifact_sha256.clone()).unwrap_or_default();
        let installed_sha256 = chain
            .map(|c| c.installed_sha.clone())
            .filter(|s| !s.is_empty())
            .or_else(|| res.map(|r| r.installed_sha256.clone()))
            .unwrap_or_default();
        let built_sha = chain
            .map(|c| c.built_sha.as_str())
            .filter(|s| !s.is_empty())
            .or_else(|| res.map(|r| r.built_commit_sha.as_str()))
            .unwrap_or("");
        let hashes_match = if let Some(c) = chain {
            c.matched
        } else {
            !artifact_sha256.is_empty()
                && !installed_sha256.is_empty()
                && artifact_sha256 == installed_sha256
                && built_sha == request.commit_sha
        };
        Some(Self {
            card_key: request
                .card_key
                .clone()
                .unwrap_or_else(|| format!("run:{}", request.af_run)),
            af_run: request.af_run.clone(),
            commit_sha: request.commit_sha.clone(),
            artifact_sha256,
            installed_sha256,
            hashes_match,
            device_name: res.map(|r| r.device_name.clone()).unwrap_or_default(),
            os_version: res.map(|r| r.os_version.clone()).unwrap_or_default(),
            attempt: attempt.attempt,
        })
    }
}

/// Visual status for a single link in the 6-link binding chain.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BindingLinkStatus {
    Matched,
    Mismatch,
    Pending,
}

/// Single step in the 6-link QA binding chain (`1 승인 → 2 체크아웃 → 3 빌드 → 4 설치 → 5 실행 → 6 대조`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindingChainLink {
    pub step_num: u8,
    pub label: &'static str,
    pub detail: String,
    pub status: BindingLinkStatus,
}

fn short_chain_val(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        "—".to_string()
    } else {
        crate::ui_components::truncate_utf8_chars(trimmed, 8).to_string()
    }
}

/// Builds the 6-link binding chain for display from [`QaRequest`] and [`QaAttempt`].
pub fn build_binding_chain_links(
    request: &QaRequest,
    attempt: &QaAttempt,
) -> Vec<BindingChainLink> {
    let chain = attempt.binding_chain.as_ref();
    let res = attempt.result.as_ref();
    let reason = attempt_reason_code(attempt);
    let is_binding_mismatch = reason == Some("binding_mismatch");

    let approved_sha = chain
        .map(|c| c.approved_sha.as_str())
        .filter(|s| !s.is_empty())
        .unwrap_or(request.commit_sha.as_str());
    let checkout_sha = chain.map(|c| c.checkout_sha.as_str()).unwrap_or("");
    let built_sha = chain
        .map(|c| c.built_sha.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| res.map(|r| r.built_commit_sha.as_str()))
        .unwrap_or("");
    let installed_sha = chain
        .map(|c| c.installed_sha.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| res.map(|r| r.installed_sha256.as_str()))
        .unwrap_or("");
    let artifact_sha = res.map(|r| r.artifact_sha256.as_str()).unwrap_or("");
    let run_id = chain
        .map(|c| c.run_id.as_str())
        .filter(|s| !s.is_empty())
        .or_else(|| res.map(|r| r.app_qa_run_id.as_str()))
        .unwrap_or("");

    let approved_status = if approved_sha.trim().is_empty() {
        BindingLinkStatus::Pending
    } else {
        BindingLinkStatus::Matched
    };
    let checkout_status = if checkout_sha.trim().is_empty() {
        BindingLinkStatus::Pending
    } else if !approved_sha.is_empty() && checkout_sha != approved_sha {
        BindingLinkStatus::Mismatch
    } else {
        BindingLinkStatus::Matched
    };
    let built_status = if built_sha.trim().is_empty() {
        BindingLinkStatus::Pending
    } else if !approved_sha.is_empty() && built_sha != approved_sha {
        BindingLinkStatus::Mismatch
    } else {
        BindingLinkStatus::Matched
    };
    let installed_status = if installed_sha.trim().is_empty() {
        if is_binding_mismatch {
            BindingLinkStatus::Mismatch
        } else {
            BindingLinkStatus::Pending
        }
    } else if (!artifact_sha.is_empty() && installed_sha != artifact_sha) || is_binding_mismatch {
        BindingLinkStatus::Mismatch
    } else {
        BindingLinkStatus::Matched
    };
    let run_status = if run_id.trim().is_empty() {
        BindingLinkStatus::Pending
    } else {
        BindingLinkStatus::Matched
    };

    let any_mismatch = [
        approved_status,
        checkout_status,
        built_status,
        installed_status,
        run_status,
    ]
    .contains(&BindingLinkStatus::Mismatch)
        || is_binding_mismatch;

    let compare_matched = chain.map(|c| c.matched).unwrap_or_else(|| {
        !any_mismatch
            && !approved_sha.is_empty()
            && !built_sha.is_empty()
            && !installed_sha.is_empty()
            && built_sha == approved_sha
            && (artifact_sha.is_empty() || installed_sha == artifact_sha)
    });
    let compare_status = if any_mismatch || chain.is_some_and(|c| !c.matched) {
        BindingLinkStatus::Mismatch
    } else if compare_matched {
        BindingLinkStatus::Matched
    } else {
        BindingLinkStatus::Pending
    };
    let compare_detail = match compare_status {
        BindingLinkStatus::Matched => "일치".to_string(),
        BindingLinkStatus::Mismatch => "불일치".to_string(),
        BindingLinkStatus::Pending => "대기".to_string(),
    };

    vec![
        BindingChainLink {
            step_num: 1,
            label: "승인",
            detail: short_chain_val(approved_sha),
            status: approved_status,
        },
        BindingChainLink {
            step_num: 2,
            label: "체크아웃",
            detail: short_chain_val(checkout_sha),
            status: checkout_status,
        },
        BindingChainLink {
            step_num: 3,
            label: "빌드",
            detail: short_chain_val(built_sha),
            status: built_status,
        },
        BindingChainLink {
            step_num: 4,
            label: "설치",
            detail: short_chain_val(installed_sha),
            status: installed_status,
        },
        BindingChainLink {
            step_num: 5,
            label: "실행",
            detail: short_chain_val(run_id),
            status: run_status,
        },
        BindingChainLink {
            step_num: 6,
            label: "대조",
            detail: compare_detail,
            status: compare_status,
        },
    ]
}

/// Computes the overall QA verdict strictly over all `required_platforms` latest attempts (§8.8).
///
/// - Empty `required_platforms` -> `Blocked`.
/// - `Pass` ONLY when ALL required platforms have a latest attempt in `Reported(Pass)`.
/// - Precedence: `Fail` > `Blocked` > `Unknown` > `Queued` > `Pass`.
pub fn compute_qa_overall_verdict(
    required_platforms: &[QaPlatform],
    attempts: &[QaAttempt],
) -> OverallQaVerdict {
    aggregate_qa_verdict_impl(required_platforms, attempts, false)
}

#[cfg(test)]
pub fn compute_qa_overall_verdict_reported_only_mutant(
    required_platforms: &[QaPlatform],
    attempts: &[QaAttempt],
) -> OverallQaVerdict {
    aggregate_qa_verdict_impl(required_platforms, attempts, true)
}

fn aggregate_qa_verdict_impl(
    required_platforms: &[QaPlatform],
    attempts: &[QaAttempt],
    reported_only_mutant: bool,
) -> OverallQaVerdict {
    if required_platforms.is_empty() {
        return OverallQaVerdict::Blocked;
    }

    let mut has_fail = false;
    let mut has_blocked = false;
    let mut has_unknown = false;
    let mut has_queued = false;
    let mut pass_count = 0usize;
    let mut considered = 0usize;

    for &platform in required_platforms {
        let latest = latest_attempt_for_platform(attempts, platform);
        if reported_only_mutant {
            let Some(att) = latest.filter(|a| a.state == QaJobState::Reported) else {
                continue;
            };
            considered += 1;
            match att.result.as_ref().map(|r| r.status) {
                Some(QaVerdict::Pass) => pass_count += 1,
                Some(QaVerdict::Fail) => has_fail = true,
                Some(QaVerdict::Blocked) | None => has_blocked = true,
                Some(QaVerdict::Unknown) => has_unknown = true,
            }
            continue;
        }

        considered += 1;
        let Some(att) = latest else {
            has_queued = true;
            continue;
        };
        match att.state {
            QaJobState::Reported => match att.result.as_ref().map(|r| r.status) {
                Some(QaVerdict::Pass) => pass_count += 1,
                Some(QaVerdict::Fail) => has_fail = true,
                Some(QaVerdict::Blocked) | None => has_blocked = true,
                Some(QaVerdict::Unknown) => has_unknown = true,
            },
            QaJobState::Unknown => has_unknown = true,
            QaJobState::Cancelled => has_blocked = true,
            QaJobState::Queued | QaJobState::Leased | QaJobState::Running => has_queued = true,
        }
    }

    if has_fail {
        OverallQaVerdict::Fail
    } else if has_blocked {
        OverallQaVerdict::Blocked
    } else if has_unknown {
        OverallQaVerdict::Unknown
    } else if has_queued || considered == 0 {
        OverallQaVerdict::Queued
    } else if pass_count == considered {
        OverallQaVerdict::Pass
    } else {
        OverallQaVerdict::Blocked
    }
}

/// Returns strictly the highest-numbered attempt for a given platform.
pub fn latest_attempt_for_platform(
    attempts: &[QaAttempt],
    platform: QaPlatform,
) -> Option<&QaAttempt> {
    attempts
        .iter()
        .filter(|a| a.platform == platform)
        .max_by_key(|a| a.attempt)
}

/// Returns artifacts strictly scoped to `(request.request_id, platform, attempt)` (attempt isolation).
pub fn artifacts_for_attempt(
    request: &QaRequest,
    platform: QaPlatform,
    attempt: u32,
) -> Vec<&QaArtifact> {
    let Some(target) = request
        .attempts
        .iter()
        .find(|a| a.platform == platform && a.attempt == attempt)
    else {
        return Vec::new();
    };
    target
        .artifacts
        .iter()
        .filter(|art| {
            art.request_id
                .as_deref()
                .is_none_or(|rid| rid == request.request_id)
                && art.platform.is_none_or(|p| p == platform)
                && art.attempt.is_none_or(|n| n == attempt)
        })
        .collect()
}

/// Returns `true` only when an owner session may approve a draft QA request while connected.
pub fn can_approve_qa(
    capability: QaSessionCapability,
    state: QaRequestState,
    connected: bool,
) -> bool {
    connected && capability == QaSessionCapability::Owner && state == QaRequestState::Draft
}

/// Returns `true` when an owner session may approve a non-discarded draft [`QaRequest`].
pub fn can_approve_qa_request(
    capability: QaSessionCapability,
    request: &QaRequest,
    connected: bool,
) -> bool {
    can_approve_qa(capability, request.state, connected) && request.discarded_at.is_none()
}

/// Returns `true` when an owner session may discard a non-discarded draft [`QaRequest`].
pub fn can_discard_qa(
    capability: QaSessionCapability,
    request: &QaRequest,
    connected: bool,
) -> bool {
    connected
        && capability == QaSessionCapability::Owner
        && request.state == QaRequestState::Draft
        && request.discarded_at.is_none()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QaNodeStatus {
    Unknown,
    Online,
    Offline,
}

pub fn effective_qa_node_status(
    pane_status: QaNodeStatus,
    active_request: Option<&QaRequest>,
) -> QaNodeStatus {
    match pane_status {
        QaNodeStatus::Unknown => QaNodeStatus::Unknown,
        QaNodeStatus::Offline => QaNodeStatus::Offline,
        QaNodeStatus::Online => {
            if active_request.is_some_and(|r| !r.node_online) {
                QaNodeStatus::Offline
            } else {
                QaNodeStatus::Online
            }
        }
    }
}

/// Canonical 8 `판정 못 함` reason codes reported by `rust-qa-core`.
#[cfg(test)]
pub const CANONICAL_BLOCKED_CODES: [&str; 8] = [
    "device_unavailable",
    "build_failed",
    "install_failed",
    "binding_mismatch",
    "required_missing",
    "no_report",
    "interrupted",
    "infra_error",
];

/// Localized Korean label and explanation for a `BLOCKED` QA reason code.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlockedReasonInfo {
    pub code: &'static str,
    pub label: &'static str,
    pub description: &'static str,
}

/// Resolves the Korean label and description for a `BLOCKED` reason code matching `ds-qa.html`.
pub fn blocked_reason_info(code: &str) -> BlockedReasonInfo {
    match code.trim() {
        "device_unavailable" => BlockedReasonInfo {
            code: "device_unavailable",
            label: "기기 없음 · 미준비",
            description: "AVD나 Simulator가 안 떴습니다",
        },
        "build_failed" => BlockedReasonInfo {
            code: "build_failed",
            label: "빌드 실패",
            description: "후보 커밋이 빌드되지 않았습니다",
        },
        "install_failed" => BlockedReasonInfo {
            code: "install_failed",
            label: "설치 실패",
            description: "기기에 올라가지 않았습니다",
        },
        "binding_mismatch" => BlockedReasonInfo {
            code: "binding_mismatch",
            label: "결속 불일치",
            description: "설치된 바이너리가 승인한 커밋의 것이 아닙니다",
        },
        "required_missing" => BlockedReasonInfo {
            code: "required_missing",
            label: "필수 테스트 미실행 · 0개",
            description: "돌지 않은 필수 테스트가 있거나 목록이 비었습니다",
        },
        "no_report" => BlockedReasonInfo {
            code: "no_report",
            label: "리포트 없음",
            description: "실행은 끝났는데 결과 파일이 없습니다",
        },
        "interrupted" => BlockedReasonInfo {
            code: "interrupted",
            label: "실행 도중 중단",
            description: "노드가 자식을 끝내고 기기를 반납한 뒤 보고했습니다",
        },
        "infra_error" => BlockedReasonInfo {
            code: "infra_error",
            label: "인프라 오류",
            description: "QA 노드나 실행 환경 오류로 결과를 내지 못했습니다",
        },
        "suite_mismatch" => BlockedReasonInfo {
            code: "suite_mismatch",
            label: "suite 불일치",
            description: "카탈로그 항목이 승인 당시와 달라졌습니다",
        },
        _ => BlockedReasonInfo {
            code: "unknown",
            label: "판정 못 함",
            description: "실행 결과를 판정할 수 없었습니다",
        },
    }
}

/// Returns the canonical reason code attached to an attempt or its result.
pub fn attempt_reason_code(attempt: &QaAttempt) -> Option<&str> {
    attempt
        .reason_code
        .as_deref()
        .or_else(|| attempt.result.as_ref().and_then(|r| r.code.as_deref()))
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// Formats the honest in-flight cancel label (§8.6: never optimistic `"취소 완료"`).
pub fn cancel_status_label_for_status(
    attempt: &QaAttempt,
    node_status: QaNodeStatus,
) -> Option<&'static str> {
    if attempt.state == QaJobState::Cancelled {
        return Some("취소 완료");
    }
    if attempt.cancel_requested_at.is_some()
        && matches!(attempt.state, QaJobState::Running | QaJobState::Unknown)
    {
        return match node_status {
            QaNodeStatus::Online => Some("취소 요청됨"),
            QaNodeStatus::Offline => Some("취소 요청됨 · 노드 오프라인"),
            QaNodeStatus::Unknown => Some("취소 요청됨 · 노드 상태 알 수 없음"),
        };
    }
    None
}

/// Humanizes a single QA job state matching `ds-qa.html`.
pub fn job_state_label(state: QaJobState) -> &'static str {
    match state {
        QaJobState::Queued => "대기",
        QaJobState::Leased => "배정됨",
        QaJobState::Running => "실행 중",
        QaJobState::Reported => "보고됨",
        QaJobState::Unknown => "실행 미확인",
        QaJobState::Cancelled => "취소됨",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use desk_protocol::{QaBindingChain, QaJobResult};

    fn make_attempt(
        platform: QaPlatform,
        attempt: u32,
        state: QaJobState,
        verdict: Option<QaVerdict>,
    ) -> QaAttempt {
        QaAttempt {
            platform,
            attempt,
            state,
            cause: "initial".to_string(),
            cancel_requested_at: None,
            node_id: Some("namdoo-mbp".to_string()),
            reason_code: None,
            binding_chain: None,
            result: verdict.map(|status| QaJobResult {
                status,
                code: None,
                built_commit_sha: "7c1e4d9".to_string(),
                artifact_sha256: "aaa".to_string(),
                installed_sha256: "aaa".to_string(),
                app_qa_run_id: format!("dq-req1-{}-{attempt}", platform.as_str()),
                device_id: "dev-1".to_string(),
                device_name: "Pixel 7".to_string(),
                os_version: "Android 14".to_string(),
                required_test_ids: vec!["smoke.launch".to_string()],
                tests: vec![],
                failed_step: None,
                result_sha256: "res-1".to_string(),
                is_af_run_done: false,
            }),
            artifacts: vec![QaArtifact {
                artifact_id: format!("art-{}-{attempt}", platform.as_str()),
                kind: "summary_json".to_string(),
                rel_path: format!("requests/req1/{}/{attempt}/summary.json", platform.as_str()),
                sha256: "sha".to_string(),
                bytes: 512,
                request_id: Some("req1".to_string()),
                platform: Some(platform),
                attempt: Some(attempt),
            }],
        }
    }

    #[test]
    fn qa_state_overall_verdict_requires_all_platforms_pass_and_disable_to_fail() {
        let required = [QaPlatform::Android, QaPlatform::Ios];
        let attempts_android_pass_ios_unknown = vec![
            make_attempt(
                QaPlatform::Android,
                1,
                QaJobState::Reported,
                Some(QaVerdict::Pass),
            ),
            make_attempt(QaPlatform::Ios, 1, QaJobState::Unknown, None),
        ];
        assert_eq!(
            compute_qa_overall_verdict(&required, &attempts_android_pass_ios_unknown),
            OverallQaVerdict::Unknown
        );
        assert_eq!(
            compute_qa_overall_verdict_reported_only_mutant(
                &required,
                &attempts_android_pass_ios_unknown
            ),
            OverallQaVerdict::Pass
        );

        let attempts_android_pass_ios_blocked = vec![
            make_attempt(
                QaPlatform::Android,
                1,
                QaJobState::Reported,
                Some(QaVerdict::Pass),
            ),
            make_attempt(
                QaPlatform::Ios,
                1,
                QaJobState::Reported,
                Some(QaVerdict::Blocked),
            ),
        ];
        assert_eq!(
            compute_qa_overall_verdict(&required, &attempts_android_pass_ios_blocked),
            OverallQaVerdict::Blocked
        );

        let attempts_both_pass = vec![
            make_attempt(
                QaPlatform::Android,
                1,
                QaJobState::Reported,
                Some(QaVerdict::Pass),
            ),
            make_attempt(
                QaPlatform::Ios,
                1,
                QaJobState::Reported,
                Some(QaVerdict::Pass),
            ),
        ];
        let overall = compute_qa_overall_verdict(&required, &attempts_both_pass);
        assert_eq!(overall, OverallQaVerdict::Pass);
        assert!(!overall.is_af_run_done());

        for row in REAL_DEVICE_MANUAL_ROWS {
            assert_eq!(row.status, RealDeviceCheckStatus::ManualRequired);
        }
    }

    #[test]
    fn qa_state_precedence_fail_over_blocked_over_unknown_over_queued() {
        let required = [QaPlatform::Android, QaPlatform::Ios];
        let fail_and_blocked = vec![
            make_attempt(
                QaPlatform::Android,
                1,
                QaJobState::Reported,
                Some(QaVerdict::Fail),
            ),
            make_attempt(
                QaPlatform::Ios,
                1,
                QaJobState::Reported,
                Some(QaVerdict::Blocked),
            ),
        ];
        assert_eq!(
            compute_qa_overall_verdict(&required, &fail_and_blocked),
            OverallQaVerdict::Fail
        );

        let blocked_and_unknown = vec![
            make_attempt(
                QaPlatform::Android,
                1,
                QaJobState::Reported,
                Some(QaVerdict::Blocked),
            ),
            make_attempt(QaPlatform::Ios, 1, QaJobState::Unknown, None),
        ];
        assert_eq!(
            compute_qa_overall_verdict(&required, &blocked_and_unknown),
            OverallQaVerdict::Blocked
        );

        let unknown_and_queued = vec![
            make_attempt(QaPlatform::Android, 1, QaJobState::Unknown, None),
            make_attempt(QaPlatform::Ios, 1, QaJobState::Queued, None),
        ];
        assert_eq!(
            compute_qa_overall_verdict(&required, &unknown_and_queued),
            OverallQaVerdict::Unknown
        );

        assert_eq!(
            compute_qa_overall_verdict(&[], &[]),
            OverallQaVerdict::Blocked
        );
    }

    #[test]
    fn qa_state_attempt_isolation_and_latest_attempt_selection() {
        let mut att1 = make_attempt(
            QaPlatform::Android,
            1,
            QaJobState::Reported,
            Some(QaVerdict::Fail),
        );
        att1.artifacts.push(QaArtifact {
            artifact_id: "leaked-from-2".to_string(),
            kind: "screenshot".to_string(),
            rel_path: "requests/req1/android/2/shot.png".to_string(),
            sha256: "sha2".to_string(),
            bytes: 100,
            request_id: Some("req1".to_string()),
            platform: Some(QaPlatform::Android),
            attempt: Some(2),
        });
        let att2 = make_attempt(
            QaPlatform::Android,
            2,
            QaJobState::Reported,
            Some(QaVerdict::Pass),
        );
        let ios1 = make_attempt(
            QaPlatform::Ios,
            1,
            QaJobState::Reported,
            Some(QaVerdict::Pass),
        );

        let req = QaRequest {
            request_id: "req1".to_string(),
            project_id: "proj-1".to_string(),
            af_run: "run-91c4".to_string(),
            card_key: Some("card:142".to_string()),
            af_request_id: None,
            commit_sha: "7c1e4d9".to_string(),
            suite_id: "af-mobile-smoke".to_string(),
            suite_version: "v4".to_string(),
            required_platforms: vec![QaPlatform::Android, QaPlatform::Ios],
            payload_sha256: "c81b7f20ae44".to_string(),
            state: QaRequestState::Approved,
            approved_by: Some("desktop_owner".to_string()),
            approved_at: None,
            participants: vec![],
            requested_by_bot_id: None,
            bot_note: None,
            discarded_at: None,
            node_online: true,
            attempts: vec![att1, att2, ios1],
            is_af_run_done: false,
        };

        assert_eq!(
            compute_qa_overall_verdict(&req.required_platforms, &req.attempts),
            OverallQaVerdict::Pass
        );

        let a1_arts = artifacts_for_attempt(&req, QaPlatform::Android, 1);
        assert_eq!(a1_arts.len(), 1);
        assert_eq!(a1_arts[0].artifact_id, "art-android-1");

        let a2_arts = artifacts_for_attempt(&req, QaPlatform::Android, 2);
        assert_eq!(a2_arts.len(), 1);
        assert_eq!(a2_arts[0].artifact_id, "art-android-2");
    }

    #[test]
    fn qa_state_readonly_hides_approve_and_inflight_cancel_stays_honest() {
        assert!(can_approve_qa(
            QaSessionCapability::Owner,
            QaRequestState::Draft,
            true
        ));
        assert!(!can_approve_qa(
            QaSessionCapability::ReadOnly,
            QaRequestState::Draft,
            true
        ));
        assert!(!can_approve_qa(
            QaSessionCapability::Owner,
            QaRequestState::Approved,
            true
        ));
        assert!(!can_approve_qa(
            QaSessionCapability::Owner,
            QaRequestState::Draft,
            false
        ));

        let mut running = make_attempt(QaPlatform::Android, 1, QaJobState::Running, None);
        running.cancel_requested_at = Some("2026-11-27T01:00:00Z".to_string());
        assert_eq!(
            cancel_status_label_for_status(&running, QaNodeStatus::Online),
            Some("취소 요청됨")
        );
        assert_eq!(
            cancel_status_label_for_status(&running, QaNodeStatus::Offline),
            Some("취소 요청됨 · 노드 오프라인")
        );
        assert_eq!(
            cancel_status_label_for_status(&running, QaNodeStatus::Unknown),
            Some("취소 요청됨 · 노드 상태 알 수 없음")
        );
    }

    #[test]
    fn qa_state_covers_all_eight_reason_codes_and_six_link_binding_chain() {
        for code in CANONICAL_BLOCKED_CODES {
            let info = blocked_reason_info(code);
            assert_eq!(info.code, code);
            assert_ne!(info.label, "판정 못 함");
            assert!(!info.description.is_empty());
        }

        let mut att = make_attempt(
            QaPlatform::Android,
            1,
            QaJobState::Reported,
            Some(QaVerdict::Blocked),
        );
        att.reason_code = Some("binding_mismatch".to_string());
        att.binding_chain = Some(QaBindingChain {
            approved_sha: "7c1e4d9".to_string(),
            checkout_sha: "7c1e4d9".to_string(),
            built_sha: "7c1e4d9".to_string(),
            installed_sha: "4b17ce0920aa".to_string(),
            run_id: "dq-7f31-android-1".to_string(),
            matched: false,
        });
        let req = QaRequest {
            request_id: "req1".to_string(),
            project_id: "proj-1".to_string(),
            af_run: "run-91c4".to_string(),
            card_key: Some("card:142".to_string()),
            af_request_id: None,
            commit_sha: "7c1e4d9".to_string(),
            suite_id: "af-mobile-smoke".to_string(),
            suite_version: "v4".to_string(),
            required_platforms: vec![QaPlatform::Android],
            payload_sha256: "c81b7f20ae44".to_string(),
            state: QaRequestState::Draft,
            approved_by: None,
            approved_at: None,
            participants: vec!["bot-1".to_string()],
            requested_by_bot_id: Some("bot-1".to_string()),
            bot_note: Some("확인 부탁".to_string()),
            discarded_at: None,
            node_online: false,
            attempts: vec![att.clone()],
            is_af_run_done: false,
        };

        let links = build_binding_chain_links(&req, &att);
        assert_eq!(links.len(), 6);
        assert_eq!(links[0].label, "승인");
        assert_eq!(links[0].status, BindingLinkStatus::Matched);
        assert_eq!(links[3].label, "설치");
        assert_eq!(links[3].status, BindingLinkStatus::Mismatch);
        assert_eq!(links[5].label, "대조");
        assert_eq!(links[5].status, BindingLinkStatus::Mismatch);

        assert!(can_discard_qa(QaSessionCapability::Owner, &req, true));
        assert!(!can_discard_qa(QaSessionCapability::ReadOnly, &req, true));
        assert!(!can_discard_qa(QaSessionCapability::Owner, &req, false));
        assert_eq!(
            effective_qa_node_status(QaNodeStatus::Unknown, None),
            QaNodeStatus::Unknown
        );
        assert_eq!(
            effective_qa_node_status(QaNodeStatus::Unknown, Some(&req)),
            QaNodeStatus::Unknown
        );
        assert_eq!(
            effective_qa_node_status(QaNodeStatus::Online, Some(&req)),
            QaNodeStatus::Offline
        );

        let mut discarded_req = req.clone();
        discarded_req.discarded_at = Some("2026-11-29T01:00:00Z".to_string());
        discarded_req.state = QaRequestState::Closed;
        assert!(!can_discard_qa(
            QaSessionCapability::Owner,
            &discarded_req,
            true
        ));
        assert!(!can_approve_qa_request(
            QaSessionCapability::Owner,
            &discarded_req,
            true
        ));
    }
}
