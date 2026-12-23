use reqwest::Method;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::client::{DeskClient, parse_work_items_response};
use crate::error::DeskError;
use crate::transcript::SessionWorkItemsResponse;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewTodo {
    pub title: String,
    pub rule: Option<String>,
    pub idempotency_key: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TodoChange {
    pub work_item_id: String,
    pub action: String,
    #[serde(default)]
    pub to_status: Option<String>,
    pub title: String,
}

impl DeskClient {
    fn todo_url(&self, session_id: &str, rest: &[&str]) -> Result<url::Url, DeskError> {
        if matches!(session_id.trim(), "" | "." | "..") {
            return Err(DeskError::InvalidConfig(
                "session_id must not be empty".to_string(),
            ));
        }
        let mut url = self.config().http_url("api/sessions")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(session_id)
            .push("work-items")
            .extend(rest);
        Ok(url)
    }

    pub async fn add_session_work_item(
        &self,
        session_id: &str,
        todo: &NewTodo,
    ) -> Result<SessionWorkItemsResponse, DeskError> {
        let mut body = json!({
            "title": todo.title,
            "idempotencyKey": todo.idempotency_key,
        });
        if let Some(rule) = &todo.rule {
            body["verbatimConstraint"] = Value::from(rule.as_str());
        }
        let url = self.todo_url(session_id, &[])?;
        let answer: Value = self.bots_send_json(Method::POST, url, Some(&body)).await?;
        parse_work_items_response(answer)
    }

    pub async fn session_work_item_changes(
        &self,
        session_id: &str,
    ) -> Result<Vec<TodoChange>, DeskError> {
        let mut answer: Value = self
            .get_url_json(self.todo_url(session_id, &["history"])?)
            .await?;
        match answer.get_mut("history").map(Value::take) {
            Some(changes) => serde_json::from_value(changes).map_err(DeskError::Decode),
            None => Err(DeskError::Protocol(
                "work-items history response is missing 'history'".to_string(),
            )),
        }
    }
}
