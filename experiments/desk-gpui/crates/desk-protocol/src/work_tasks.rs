use reqwest::Method;
use serde_json::Value;

use crate::client::DeskClient;
use crate::error::DeskError;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkTaskControl {
    Pause,
    Resume,
}

impl WorkTaskControl {
    const fn path_segment(self) -> &'static str {
        match self {
            Self::Pause => "pause",
            Self::Resume => "resume",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnfinishedWork {
    Keep,
    Stop,
}

impl UnfinishedWork {
    const fn wire(self) -> &'static str {
        match self {
            Self::Keep => "keep",
            Self::Stop => "stop",
        }
    }
}

pub fn unfinished_work_titles(err: &DeskError) -> Option<Vec<String>> {
    let DeskError::HttpStatus {
        status: 409,
        message,
    } = err
    else {
        return None;
    };
    let body: Value = serde_json::from_str(message).ok()?;
    if body["error"]["code"] != "work_tasks_active" {
        return None;
    }
    let titles = body["tasks"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|task| task["title"].as_str())
        .map(str::to_string)
        .collect();
    Some(titles)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkTasksUpdated {
    pub session_id: String,
    pub revision: String,
}

impl DeskClient {
    fn work_tasks_url(&self, session_id: &str, rest: &[&str]) -> Result<url::Url, DeskError> {
        for segment in [session_id].iter().chain(rest) {
            if matches!(segment.trim(), "" | "." | "..") {
                return Err(DeskError::InvalidConfig(
                    "work task identifiers must not be empty".to_string(),
                ));
            }
        }
        let mut url = self.config().http_url("api/sessions")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(session_id)
            .push("work-tasks")
            .extend(rest);
        Ok(url)
    }

    pub async fn session_work_tasks(&self, session_id: &str) -> Result<Value, DeskError> {
        self.get_url_json(self.work_tasks_url(session_id, &[])?)
            .await
    }

    pub async fn session_work_task(
        &self,
        session_id: &str,
        task_id: &str,
    ) -> Result<Value, DeskError> {
        self.get_url_json(self.work_tasks_url(session_id, &[task_id])?)
            .await
    }

    pub async fn control_work_task(
        &self,
        session_id: &str,
        task_id: &str,
        control: WorkTaskControl,
    ) -> Result<(), DeskError> {
        let url = self.work_tasks_url(session_id, &[task_id, control.path_segment()])?;
        self.bots_send_json::<Value, Value>(Method::POST, url, Some(&serde_json::json!({})))
            .await
            .map(|_| ())
    }

    pub async fn archive_session_with_work(
        &self,
        session_id: &str,
        unfinished: UnfinishedWork,
    ) -> Result<(), DeskError> {
        let mut url = self.work_tasks_url(session_id, &[])?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .pop()
            .push("archive");
        let body = serde_json::json!({"force": false, "workTasks": unfinished.wire()});
        self.bots_send_json::<Value, Value>(Method::POST, url, Some(&body))
            .await
            .map(|_| ())
    }

    pub async fn github_pr_line_counts(
        &self,
        pr_id: &str,
        project_id: &str,
    ) -> Result<Option<(u64, u64)>, DeskError> {
        let mut url = self.config().http_url("api/prs")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(pr_id);
        url.query_pairs_mut().append_pair("projectId", project_id);
        let detail: Value = self.get_url_json(url).await?;
        let count = |key: &str| detail.get(key).and_then(Value::as_u64).unwrap_or(0);
        Ok((count("changedFiles") > 0).then(|| (count("additions"), count("deletions"))))
    }
}
