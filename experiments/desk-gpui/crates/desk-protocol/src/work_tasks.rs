use reqwest::Method;
use serde_json::Value;

use crate::client::DeskClient;
use crate::error::DeskError;
use crate::sessions::ArchiveSessionResponse;

pub(crate) const STOP_WORK: &str = "stop";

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

pub fn work_not_stopped(err: &DeskError) -> Option<usize> {
    let DeskError::HttpStatus {
        status: 409,
        message,
    } = err
    else {
        return None;
    };
    let body: Value = serde_json::from_str(message).ok()?;
    let count = body["openCount"].as_u64().unwrap_or(1).max(1);
    (body["error"]["code"] == "work_tasks_not_stopped")
        .then(|| usize::try_from(count).unwrap_or(usize::MAX))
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

    pub async fn archive_session_and_stop_work(
        &self,
        session_id: &str,
    ) -> Result<ArchiveSessionResponse, DeskError> {
        let url = self.session_url(session_id, "archive")?;
        let body = serde_json::json!({ "force": false, "workTasks": STOP_WORK });
        self.bots_send_json(Method::POST, url, Some(&body)).await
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

#[cfg(test)]
mod tests {
    use super::*;

    fn refused(status: u16, body: Value) -> DeskError {
        DeskError::HttpStatus {
            status,
            message: body.to_string(),
        }
    }

    #[test]
    fn only_the_refusal_to_stop_tells_how_much_work_is_left() {
        let left = serde_json::json!({
            "error": {"code": "work_tasks_not_stopped", "message": "Some work tasks could not be stopped"},
            "openCount": 2,
        });
        assert_eq!(work_not_stopped(&refused(409, left.clone())), Some(2));
        assert_eq!(work_not_stopped(&refused(500, left)), None);
        let uncounted = serde_json::json!({"error": {"code": "work_tasks_not_stopped"}});
        assert_eq!(work_not_stopped(&refused(409, uncounted)), Some(1));
        for other in [
            serde_json::json!({"error": {"code": "af_run_not_ended"}, "openCount": 2}),
            serde_json::json!("not an object"),
        ] {
            assert_eq!(work_not_stopped(&refused(409, other)), None);
        }
    }
}
