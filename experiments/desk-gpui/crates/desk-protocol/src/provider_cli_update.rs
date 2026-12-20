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
            _ => None,
        };
    }
    match code {
        Some("host_boot_hold") => Some("호스트가 보류 상태여서 업데이트를 시작할 수 없습니다."),
        Some("estop_active") => Some("전체 정지가 켜져 있어 업데이트를 시작할 수 없습니다."),
        Some("provider_disabled") => Some("이 프로바이더가 꺼져 있어 업데이트할 수 없습니다."),
        Some("provider_not_installed") => Some("프로바이더 CLI가 설치되어 있지 않습니다."),
        Some("provider_update_in_progress") => {
            Some("이미 이 프로바이더의 CLI 업데이트가 진행 중입니다.")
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
    fn deserializes_provider_cli_update_status_with_reinstall_roots() {
        let raw = json!({
            "provider": "claude",
            "installed": true,
            "currentVersion": "2.0.0",
            "latestVersion": null,
            "newVersionAvailable": null,
            "state": "idle",
            "lastUpdate": {
                "startedAt": "2026-12-12T00:00:00Z",
                "finishedAt": "2026-12-12T00:00:05Z",
                "outcome": "updated",
                "beforeVersion": "1.0.0",
                "afterVersion": "2.0.0",
                "exitCode": 0,
                "detail": ""
            },
            "afReinstallNeeded": true,
            "afReinstallRoots": ["/tmp/repo-a", "/tmp/repo-b"]
        });
        let status: ProviderCliUpdateStatus =
            serde_json::from_value(raw).expect("valid ProviderCliUpdateStatus");
        assert_eq!(status.provider, "claude");
        assert!(status.installed);
        assert_eq!(status.current_version.as_deref(), Some("2.0.0"));
        assert_eq!(status.latest_version, None);
        assert_eq!(status.state, ProviderCliUpdateState::Idle);
        let record = status.last_update.expect("lastUpdate present");
        assert_eq!(record.outcome, ProviderCliUpdateOutcome::Updated);
        assert_eq!(record.before_version.as_deref(), Some("1.0.0"));
        assert_eq!(record.after_version.as_deref(), Some("2.0.0"));
        assert!(status.af_reinstall_needed);
        assert_eq!(
            status.af_reinstall_roots,
            Some(vec!["/tmp/repo-a".to_string(), "/tmp/repo-b".to_string()])
        );
    }

    #[test]
    fn formats_structured_korean_errors() {
        let deferred = json!({
            "error": {
                "code": "provider_update_deferred",
                "message": "deferred",
                "deferReason": "af_run_active"
            }
        })
        .to_string();
        assert_eq!(
            format_provider_cli_update_error_body(&deferred),
            "진행 중인 af 작업이 있어 업데이트를 미뤘습니다 (af_run_active)"
        );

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

        let protocol_err = DeskError::Protocol(
            "진행 중인 af 작업이 있어 재설치가 차단되었습니다 (kit_upgrade_blocked).".to_string(),
        );
        let formatted = format_provider_cli_update_error(&protocol_err);
        assert!(!formatted.contains("protocol error:"));
        assert!(formatted.contains("kit_upgrade_blocked"));
    }
}
