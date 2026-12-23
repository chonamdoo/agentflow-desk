use reqwest::Method;
use serde::Deserialize;

use crate::bots::{BotApprovalCard, null_as_default};
use crate::client::DeskClient;
use crate::error::DeskError;

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BotApprovalState {
    #[serde(default, deserialize_with = "null_as_default")]
    pub approval_id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub status: String,
}

#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
pub struct BotApprovalsRead {
    #[serde(default, deserialize_with = "null_as_default")]
    pub cards: Vec<BotApprovalCard>,
    #[serde(default, rename = "approvals", deserialize_with = "null_as_default")]
    pub states: Vec<BotApprovalState>,
}

impl DeskClient {
    pub async fn read_bot_approvals(&self) -> Result<BotApprovalsRead, DeskError> {
        let mut url = self.config().http_url("api/bots/approvals")?;
        url.query_pairs_mut().append_pair("status", "all");
        self.bots_send_json(Method::GET, url, Option::<&()>::None)
            .await
    }
}
