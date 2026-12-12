use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::json;

use crate::client::{DeskClient, decode_json_response};
use crate::error::DeskError;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderCliUpdateOutcome {
    Updated,
    Unchanged,
    Failed,
    Unknown,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProviderCliUpdateState {
    Idle,
    Updating,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderCliUpdateRecord {
    pub started_at: String,
    pub finished_at: String,
    pub outcome: ProviderCliUpdateOutcome,
    #[serde(default)]
    pub before_version: Option<String>,
    #[serde(default)]
    pub after_version: Option<String>,
    #[serde(default)]
    pub exit_code: Option<i32>,
    #[serde(default)]
    pub detail: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ProviderCliUpdateStatus {
    pub provider: String,
    pub installed: bool,
    #[serde(default)]
    pub current_version: Option<String>,
    #[serde(default)]
    pub latest_version: Option<String>,
    #[serde(default)]
    pub new_version_available: Option<bool>,
    pub state: ProviderCliUpdateState,
    #[serde(default)]
    pub last_update: Option<ProviderCliUpdateRecord>,
    #[serde(default)]
    pub af_reinstall_needed: bool,
    #[serde(default)]
    pub af_reinstall_roots: Option<Vec<String>>,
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
        let _: serde_json::Value = decode_json_response(response).await?;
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
}
