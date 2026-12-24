use std::collections::BTreeMap;

use reqwest::Method;
use serde::Deserialize;

use crate::client::DeskClient;
use crate::error::DeskError;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct IncidentApproval {
    pub approval_id: String,
    pub target_repo: String,
    pub action: String,
    #[serde(default)]
    pub existing_issue_number: Option<u64>,
    #[serde(default)]
    pub used: bool,
}

#[derive(Deserialize)]
struct IncidentApprovals {
    #[serde(default)]
    approvals: BTreeMap<String, IncidentApproval>,
}

impl DeskClient {
    pub async fn get_incident_approval(
        &self,
        draft_id: &str,
    ) -> Result<Option<IncidentApproval>, DeskError> {
        let url = self.config().http_url("api/af/incidents")?;
        let mut read: IncidentApprovals = self
            .bots_send_json(Method::GET, url, Option::<&()>::None)
            .await?;
        Ok(read.approvals.remove(draft_id))
    }
}
