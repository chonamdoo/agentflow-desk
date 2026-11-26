use desk_protocol::{QaArtifact, QaAttempt, QaJobState, QaPlatform, QaRequest, QaRequestState, QaVerdict};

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
        let res = attempt.result.as_ref()?;
        let hashes_match = !res.artifact_sha256.is_empty()
            && !res.installed_sha256.is_empty()
            && res.artifact_sha256 == res.installed_sha256
            && res.built_commit_sha == request.commit_sha;
        Some(Self {
            card_key: request
                .card_key
                .clone()
                .unwrap_or_else(|| format!("run:{}", request.af_run)),
            af_run: request.af_run.clone(),
            commit_sha: request.commit_sha.clone(),
            artifact_sha256: res.artifact_sha256.clone(),
            installed_sha256: res.installed_sha256.clone(),
            hashes_match,
            device_name: res.device_name.clone(),
            os_version: res.os_version.clone(),
            attempt: attempt.attempt,
        })
    }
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

/// Formats the honest in-flight cancel label (§8.6: never optimistic `"취소 완료"`).
pub fn cancel_status_label(attempt: &QaAttempt, node_online: bool) -> Option<&'static str> {
    if attempt.state == QaJobState::Cancelled {
        return Some("취소 완료");
    }
    if attempt.cancel_requested_at.is_some()
        && matches!(attempt.state, QaJobState::Running | QaJobState::Unknown)
    {
        return if node_online {
            Some("취소 요청됨")
        } else {
            Some("취소 요청됨 · 노드 오프라인")
        };
    }
    None
}

/// Humanizes a `BLOCKED` reason code matching `ds-qa.html`.
pub fn blocked_code_label(code: &str) -> &'static str {
    match code.trim() {
        "device_unavailable" => "기기 없음 · 미준비",
        "build_failed" => "빌드 실패",
        "install_failed" => "설치 실패",
        "binding_mismatch" => "결속 불일치",
        "required_missing" => "필수 테스트 미실행 · 0개",
        "no_report" => "리포트 없음",
        "interrupted" => "실행 도중 중단",
        "suite_mismatch" => "suite 불일치",
        _ => "판정 못 함",
    }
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
    use desk_protocol::QaJobResult;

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
            make_attempt(QaPlatform::Android, 1, QaJobState::Reported, Some(QaVerdict::Pass)),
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
            make_attempt(QaPlatform::Android, 1, QaJobState::Reported, Some(QaVerdict::Pass)),
            make_attempt(QaPlatform::Ios, 1, QaJobState::Reported, Some(QaVerdict::Blocked)),
        ];
        assert_eq!(
            compute_qa_overall_verdict(&required, &attempts_android_pass_ios_blocked),
            OverallQaVerdict::Blocked
        );

        let attempts_both_pass = vec![
            make_attempt(QaPlatform::Android, 1, QaJobState::Reported, Some(QaVerdict::Pass)),
            make_attempt(QaPlatform::Ios, 1, QaJobState::Reported, Some(QaVerdict::Pass)),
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
            make_attempt(QaPlatform::Android, 1, QaJobState::Reported, Some(QaVerdict::Fail)),
            make_attempt(QaPlatform::Ios, 1, QaJobState::Reported, Some(QaVerdict::Blocked)),
        ];
        assert_eq!(
            compute_qa_overall_verdict(&required, &fail_and_blocked),
            OverallQaVerdict::Fail
        );

        let blocked_and_unknown = vec![
            make_attempt(QaPlatform::Android, 1, QaJobState::Reported, Some(QaVerdict::Blocked)),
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

        assert_eq!(compute_qa_overall_verdict(&[], &[]), OverallQaVerdict::Blocked);
    }

    #[test]
    fn qa_state_attempt_isolation_and_latest_attempt_selection() {
        let mut att1 =
            make_attempt(QaPlatform::Android, 1, QaJobState::Reported, Some(QaVerdict::Fail));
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
        let att2 =
            make_attempt(QaPlatform::Android, 2, QaJobState::Reported, Some(QaVerdict::Pass));
        let ios1 =
            make_attempt(QaPlatform::Ios, 1, QaJobState::Reported, Some(QaVerdict::Pass));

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
        assert_eq!(cancel_status_label(&running, true), Some("취소 요청됨"));
        assert_eq!(
            cancel_status_label(&running, false),
            Some("취소 요청됨 · 노드 오프라인")
        );
    }
}
