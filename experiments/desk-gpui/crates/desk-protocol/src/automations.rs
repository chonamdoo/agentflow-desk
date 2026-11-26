use reqwest::Method;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::bots::{null_as_default, percent_encode_path_segment};
use crate::client::DeskClient;
use crate::error::DeskError;

/// Project automation item returned by `GET /api/automations`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutomationItemRecord {
    pub automation: Value,
    #[serde(default, deserialize_with = "null_as_default")]
    pub states: Vec<Value>,
    #[serde(default)]
    pub last_run: Option<Value>,
    #[serde(default)]
    pub path: Option<String>,
    #[serde(default)]
    pub read_only: bool,
}

#[derive(Deserialize)]
struct AutomationsListEnvelope {
    #[serde(default, deserialize_with = "null_as_default")]
    automations: Vec<AutomationItemRecord>,
}

impl DeskClient {
    /// Calls `GET /api/automations` (optionally scoped to `project_id`).
    pub async fn list_automations(
        &self,
        project_id: Option<&str>,
    ) -> Result<Vec<AutomationItemRecord>, DeskError> {
        let path = match project_id.map(str::trim).filter(|s| !s.is_empty()) {
            Some(pid) => format!("api/automations?projectId={}", percent_encode_path_segment(pid)),
            None => "api/automations".to_string(),
        };
        let url = self.config().http_url(&path)?;
        let envelope: AutomationsListEnvelope = self
            .bots_send_json(Method::GET, url, Option::<&()>::None)
            .await?;
        Ok(envelope.automations)
    }

    /// Calls `PATCH /api/automations/:id/enabled` to enable or disable a project automation.
    pub async fn set_automation_enabled(
        &self,
        automation_id: &str,
        enabled: bool,
    ) -> Result<Value, DeskError> {
        let trimmed = automation_id.trim();
        if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
            return Err(DeskError::InvalidConfig(
                "automation_id must not be empty or relative".to_string(),
            ));
        }
        let encoded = percent_encode_path_segment(trimmed);
        let url = self
            .config()
            .http_url(&format!("api/automations/{encoded}/enabled"))?;
        let body = json!({ "enabled": enabled });
        self.bots_send_json(Method::PATCH, url, Some(&body)).await
    }

    /// Calls `POST /api/automations/:id/run` to run a project automation manually.
    pub async fn run_automation(&self, automation_id: &str) -> Result<Value, DeskError> {
        let trimmed = automation_id.trim();
        if trimmed.is_empty() || trimmed == "." || trimmed == ".." {
            return Err(DeskError::InvalidConfig(
                "automation_id must not be empty or relative".to_string(),
            ));
        }
        let encoded = percent_encode_path_segment(trimmed);
        let url = self
            .config()
            .http_url(&format!("api/automations/{encoded}/run"))?;
        let body = json!({});
        self.bots_send_json(Method::POST, url, Some(&body)).await
    }

    /// Calls `GET /api/automations/upcoming` to inspect next scheduled runs.
    pub async fn list_upcoming_automations(&self) -> Result<Value, DeskError> {
        let url = self.config().http_url("api/automations/upcoming")?;
        self.bots_send_json(Method::GET, url, Option::<&()>::None)
            .await
    }
}
