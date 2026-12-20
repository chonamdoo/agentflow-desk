pub use af_protocol::provider_cli_update::{
    ProviderCliAutoUpdateStatus, ProviderCliPostUpdateCheck, ProviderCliPostUpdateCheckStatus,
    ProviderCliUpdateCheckStatus, ProviderCliUpdateDeferReason, ProviderCliUpdateFailureClass,
    ProviderCliUpdateOutcome, ProviderCliUpdateOutcomeDetail, ProviderCliUpdateRecord,
    ProviderCliUpdateState, ProviderCliUpdateStatus, ProviderCliUpdateSummaryDisplayState,
    ProviderCliUpdateSummaryItem, ProviderCliUpdateTrigger,
};
use reqwest::Method;
use serde_json::json;

use crate::af_ops::AfOperationResult;
use crate::client::{DeskClient, decode_json_response};
use crate::error::DeskError;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProviderCliAutoUpdateSaveOutcome {
    pub enabled: bool,
    pub status: Option<ProviderCliUpdateStatus>,
    pub refresh_error: Option<String>,
}

pub fn format_provider_cli_update_error(err: &DeskError) -> String {
    match err {
        DeskError::HttpStatus { message, .. } => format_provider_cli_update_error_body(message),
        DeskError::Protocol(msg) => msg.clone(),
        other => other.to_string(),
    }
}

pub fn format_provider_cli_update_error_body(raw: &str) -> String {
    if let Ok(val) = serde_json::from_str::<serde_json::Value>(raw) {
        let err_obj = val.get("error").and_then(serde_json::Value::as_object);
        let code = err_obj
            .and_then(|o| o.get("code"))
            .and_then(serde_json::Value::as_str);
        let defer_reason = err_obj
            .and_then(|o| o.get("deferReason"))
            .and_then(serde_json::Value::as_str);
        if let Some(mapped) = map_known_error_code(code, defer_reason) {
            return mapped.to_string();
        }
        if let Some(reason) = defer_reason
            && !reason.trim().is_empty()
        {
            return format!("업데이트를 미뤘습니다 ({})", reason.trim());
        }
        if let Some(msg) = err_obj
            .and_then(|o| o.get("message"))
            .and_then(serde_json::Value::as_str)
            && !msg.trim().is_empty()
        {
            return msg.to_string();
        }
    }
    if let Some(mapped) = map_known_error_code(Some(raw.trim()), None) {
        return mapped.to_string();
    }
    raw.to_string()
}

fn map_known_error_code(code: Option<&str>, defer_reason: Option<&str>) -> Option<&'static str> {
    if let Some(reason) = defer_reason {
        return match reason {
            "af_run_active" => {
                Some("진행 중인 af 작업이 있어 업데이트를 미뤘습니다 (af_run_active)")
            }
            "provider_turn_running" => Some(
                "이 프로바이더의 실행 중인 턴이 있어 업데이트를 미뤘습니다 (provider_turn_running)",
            ),
            "approval_pending" => {
                Some("승인 대기 중인 작업이 있어 업데이트를 미뤘습니다 (approval_pending)")
            }
            "auth_in_progress" => {
                Some("공식 CLI 인증이 진행 중이어서 업데이트를 미뤘습니다 (auth_in_progress)")
            }
            "state_unknown" => {
                Some("작업 상태를 확인할 수 없어 업데이트를 미뤘습니다 (state_unknown)")
            }
            "release_soak_pending" => {
                Some("공식 배포 후 24시간 출시 대기 중입니다 (release_soak_pending)")
            }
            "retry_backoff" => {
                Some("일시 오류로 24시간 뒤 재시도를 기다리고 있습니다 (retry_backoff)")
            }
            _ => None,
        };
    }
    match code {
        Some("host_boot_hold") => Some("호스트가 보류 상태여서 업데이트를 시작할 수 없습니다."),
        Some("estop_active") => Some("전체 정지가 켜져 있어 업데이트를 시작할 수 없습니다."),
        Some("provider_disabled") => Some("이 프로바이더가 꺼져 있어 업데이트할 수 없습니다."),
        Some("provider_not_installed") => Some("프로바이더 CLI가 설치되어 있지 않습니다."),
        Some("provider_update_unsupported") => {
            Some("지원하지 않는 설치 방식이어서 업데이트를 시작할 수 없습니다.")
        }
        Some("provider_update_in_progress") => {
            Some("이미 이 프로바이더의 CLI 업데이트가 진행 중입니다.")
        }
        Some("owner_required") | Some("forbidden") => {
            Some("소유자 권한이 있는 데스크톱 세션에서만 변경할 수 있습니다.")
        }
        Some("kit_upgrade_blocked") => {
            Some("진행 중인 af 작업이 있어 재설치가 차단되었습니다 (kit_upgrade_blocked).")
        }
        _ => None,
    }
}

impl DeskClient {
    fn provider_cli_update_url(&self, provider_id: &str) -> Result<reqwest::Url, DeskError> {
        let mut url = self.config().http_url("api/providers")?;
        let url_str = url.to_string();
        {
            let mut segs = url
                .path_segments_mut()
                .map_err(|()| DeskError::InvalidConfig(url_str))?;
            segs.push(provider_id);
            segs.push("update");
        }
        Ok(url)
    }

    pub async fn get_provider_cli_update(
        &self,
        provider_id: &str,
    ) -> Result<ProviderCliUpdateStatus, DeskError> {
        let url = self.provider_cli_update_url(provider_id)?;
        let response = self
            .authorized_request(Method::GET, url)?
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn trigger_provider_cli_update(
        &self,
        provider_id: &str,
    ) -> Result<ProviderCliUpdateStatus, DeskError> {
        let url = self.provider_cli_update_url(provider_id)?;
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&json!({}))
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        decode_json_response(response).await
    }

    pub async fn set_provider_cli_auto_update(
        &self,
        provider_id: &str,
        enabled: bool,
    ) -> Result<ProviderCliAutoUpdateSaveOutcome, DeskError> {
        let settings_url = self.config().http_url("api/settings")?;
        let patch = json!({
            "providers": {
                "cliAutoUpdate": {
                    provider_id: {
                        "enabled": enabled
                    }
                }
            }
        });
        let response = self
            .authorized_request(Method::PATCH, settings_url)?
            .json(&patch)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let _saved: serde_json::Value = decode_json_response(response).await?;
        match self.get_provider_cli_update(provider_id).await {
            Ok(status) => Ok(ProviderCliAutoUpdateSaveOutcome {
                enabled,
                status: Some(status),
                refresh_error: None,
            }),
            Err(err) => Ok(ProviderCliAutoUpdateSaveOutcome {
                enabled,
                status: None,
                refresh_error: Some(format_provider_cli_update_error(&err)),
            }),
        }
    }

    pub async fn reinstall_af_root(&self, root_path: &str) -> Result<(), DeskError> {
        let url = self.config().http_url("api/af/install")?;
        let response = self
            .authorized_request(Method::POST, url)?
            .json(&json!({ "path": root_path }))
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let res: AfOperationResult = decode_json_response(response).await?;
        if res.timed_out {
            return Err(DeskError::Protocol(
                "af 재설치 시간이 초과되었습니다.".to_string(),
            ));
        }
        if res.code == 78 || res.error_code.as_deref() == Some("kit_upgrade_blocked") {
            return Err(DeskError::Protocol(
                "진행 중인 af 작업이 있어 재설치가 차단되었습니다 (kit_upgrade_blocked)."
                    .to_string(),
            ));
        }
        if res.code != 0 {
            let detail = res
                .message
                .as_deref()
                .filter(|s| !s.trim().is_empty())
                .or_else(|| {
                    let err = res.stderr.trim();
                    if err.is_empty() { None } else { Some(err) }
                })
                .unwrap_or("af 재설치에 실패했습니다.");
            return Err(DeskError::Protocol(format!("{detail} (exit {})", res.code)));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deserializes_provider_cli_update_status_with_reinstall_roots_and_v2_fields() {
        let raw = json!({
            "provider": "claude",
            "installed": true,
            "currentVersion": "2.0.0",
            "latestVersion": "2.1.0",
            "newVersionAvailable": true,
            "checkStatus": "update_available",
            "latestPublishedAt": "2026-12-19T00:00:00Z",
            "checkedAt": "2026-12-20T01:00:00Z",
            "installMethod": "native",
            "executablePath": "/usr/local/bin/claude",
            "state": "idle",
            "lastUpdate": {
                "startedAt": "2026-12-12T00:00:00Z",
                "finishedAt": "2026-12-12T00:00:05Z",
                "outcome": "updated",
                "outcomeDetail": "upgraded",
                "failureClass": null,
                "trigger": "auto",
                "targetVersion": "2.0.0",
                "beforeVersion": "1.0.0",
                "afterVersion": "2.0.0",
                "exitCode": 0,
                "detail": null
            },
            "afReinstallNeeded": true,
            "afReinstallRoots": ["/tmp/repo-a", "/tmp/repo-b"],
            "autoUpdate": {
                "enabled": true,
                "effectiveEnabled": true,
                "eligible": false,
                "deferReason": "release_soak_pending",
                "nextEligibleAt": "2026-12-20T00:00:00Z",
                "retryCount": 0,
                "maxRetries": 1,
                "autoPausedReason": null
            },
            "postUpdateCheck": {
                "status": "degraded",
                "issues": ["mcp: reconnect required"]
            }
        });
        let status: ProviderCliUpdateStatus =
            serde_json::from_value(raw).expect("valid ProviderCliUpdateStatus");
        assert_eq!(status.provider, "claude");
        assert!(status.installed);
        assert_eq!(status.current_version.as_deref(), Some("2.0.0"));
        assert_eq!(status.latest_version.as_deref(), Some("2.1.0"));
        assert_eq!(
            status.check_status,
            Some(ProviderCliUpdateCheckStatus::UpdateAvailable)
        );
        assert_eq!(status.install_method.as_deref(), Some("native"));
        assert_eq!(status.state, ProviderCliUpdateState::Idle);
        let record = status.last_update.expect("lastUpdate present");
        assert_eq!(record.outcome, ProviderCliUpdateOutcome::Updated);
        assert_eq!(
            record.outcome_detail,
            Some(ProviderCliUpdateOutcomeDetail::Upgraded)
        );
        assert_eq!(record.trigger, Some(ProviderCliUpdateTrigger::Auto));
        assert_eq!(record.detail, "");
        assert!(status.af_reinstall_needed);
        assert_eq!(
            status.af_reinstall_roots,
            Some(vec!["/tmp/repo-a".to_string(), "/tmp/repo-b".to_string()])
        );
        let auto = status.auto_update.expect("autoUpdate present");
        assert!(auto.enabled);
        assert_eq!(auto.defer_reason.as_deref(), Some("release_soak_pending"));
        let post = status.post_update_check.expect("postUpdateCheck present");
        assert_eq!(post.status, ProviderCliPostUpdateCheckStatus::Degraded);
        assert_eq!(post.issues.len(), 1);
    }

    #[test]
    fn deserializes_unknown_defer_reason_forward_compatibly() {
        let parsed: ProviderCliUpdateDeferReason =
            serde_json::from_value(json!("some_future_defer_reason")).expect("parse defer reason");
        assert_eq!(parsed, ProviderCliUpdateDeferReason::Unknown);
    }

    #[test]
    fn formats_structured_korean_errors() {
        for (reason, expected_fragment) in [
            ("af_run_active", "af_run_active"),
            ("provider_turn_running", "provider_turn_running"),
            ("approval_pending", "approval_pending"),
            ("auth_in_progress", "auth_in_progress"),
            ("state_unknown", "state_unknown"),
            ("future_unknown_defer", "future_unknown_defer"),
        ] {
            let deferred = json!({
                "error": {
                    "code": "provider_update_deferred",
                    "message": "deferred",
                    "deferReason": reason
                }
            })
            .to_string();
            assert!(
                format_provider_cli_update_error_body(&deferred).contains(expected_fragment),
                "expected {expected_fragment} in formatted error"
            );
        }

        let estop = json!({
            "error": {
                "code": "estop_active",
                "message": "estop"
            }
        })
        .to_string();
        assert_eq!(
            format_provider_cli_update_error_body(&estop),
            "전체 정지가 켜져 있어 업데이트를 시작할 수 없습니다."
        );

        let owner_req = json!({
            "error": {
                "code": "owner_required",
                "message": "owner required"
            }
        })
        .to_string();
        assert!(format_provider_cli_update_error_body(&owner_req).contains("소유자 권한"));

        let protocol_err = DeskError::Protocol(
            "진행 중인 af 작업이 있어 재설치가 차단되었습니다 (kit_upgrade_blocked).".to_string(),
        );
        let formatted = format_provider_cli_update_error(&protocol_err);
        assert!(!formatted.contains("protocol error:"));
        assert!(formatted.contains("kit_upgrade_blocked"));
    }
}
