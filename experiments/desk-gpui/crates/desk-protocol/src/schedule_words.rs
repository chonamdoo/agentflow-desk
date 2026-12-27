use reqwest::Method;
use serde::Deserialize;
use serde_json::json;

use crate::client::DeskClient;
use crate::error::DeskError;

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScheduleWords {
    pub title: String,
    pub prompt_md: String,
    pub schedule_mode: String,
    pub schedule_summary: String,
    #[serde(default)]
    pub cron: Option<String>,
    #[serde(default)]
    pub time_of_day: Option<String>,
    #[serde(default)]
    pub day_of_month: Option<u8>,
    #[serde(default)]
    pub relative_minutes: Option<i64>,
    #[serde(default)]
    pub deep_drill: bool,
}

impl DeskClient {
    pub async fn read_schedule_words(&self, text: &str) -> Result<ScheduleWords, DeskError> {
        let url = self.config().http_url("api/schedules/parse")?;
        self.bots_send_json(Method::POST, url, Some(&json!({ "text": text })))
            .await
    }
}
