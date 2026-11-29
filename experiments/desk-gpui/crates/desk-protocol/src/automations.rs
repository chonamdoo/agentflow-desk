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
        self.list_automations_filtered(project_id, None).await
    }

    /// Calls `GET /api/automations` with optional `projectId` and `botId` query filters.
    pub async fn list_automations_filtered(
        &self,
        project_id: Option<&str>,
        bot_id: Option<&str>,
    ) -> Result<Vec<AutomationItemRecord>, DeskError> {
        let mut url = self.config().http_url("api/automations")?;
        {
            let mut pairs = url.query_pairs_mut();
            if let Some(pid) = project_id.map(str::trim).filter(|s| !s.is_empty()) {
                pairs.append_pair("projectId", pid);
            }
            if let Some(bid) = bot_id.map(str::trim).filter(|s| !s.is_empty()) {
                pairs.append_pair("botId", bid);
            }
        }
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

#[cfg(test)]
mod tests {
    use serde_json::json;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    use crate::config::DeskConfig;

    use super::*;

    #[tokio::test]
    async fn list_automations_filtered_passes_bot_id_query_param() {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut buf = vec![0u8; 4096];
            let n = stream.read(&mut buf).await.unwrap();
            let req = String::from_utf8_lossy(&buf[..n]);
            assert!(req.starts_with("GET /api/automations?projectId=proj-1&botId=bot-9 HTTP/1.1"));
            let body = json!({ "automations": [] }).to_string();
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                body.len(),
                body
            );
            stream.write_all(resp.as_bytes()).await.unwrap();
        });

        let cfg = DeskConfig::new(format!("http://{addr}"), "test-token").unwrap();
        let client = DeskClient::new(cfg).unwrap();
        let items = client
            .list_automations_filtered(Some("proj-1"), Some("bot-9"))
            .await
            .unwrap();
        assert!(items.is_empty());
        server.await.unwrap();
    }
}
