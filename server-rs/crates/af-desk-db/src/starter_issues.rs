pub use af_desk_db_delivery::starter_issues::*;

use crate::migrate::DeskDb;
use af_desk_db_delivery::DeliveryDb;

impl DeskDb {
    pub fn list_starter_issues(
        &self,
        project_id: &str,
        limit: usize,
        af_signals: &[StarterAfFailureSignal],
    ) -> Result<StarterIssuesListResponse, crate::DbError> {
        DeliveryDb(&self.handle).list_starter_issues(project_id, limit, af_signals)
    }

    pub fn revalidate_starter_issue(
        &self,
        project_id: &str,
        number: i64,
        expected_repo: Option<&str>,
        af_signals: &[StarterAfFailureSignal],
    ) -> Result<StarterIssueRevalidationResponse, crate::DbError> {
        DeliveryDb(&self.handle).revalidate_starter_issue(
            project_id,
            number,
            expected_repo,
            af_signals,
        )
    }

    #[cfg(test)]
    pub(crate) fn list_starter_issues_at(
        &self,
        project_id: &str,
        limit: usize,
        now: chrono::DateTime<chrono::Utc>,
        stale_after_sec: i64,
        af_signals: &[StarterAfFailureSignal],
    ) -> Result<StarterIssuesListResponse, crate::DbError> {
        DeliveryDb(&self.handle).list_starter_issues_at(
            project_id,
            limit,
            now,
            stale_after_sec,
            af_signals,
        )
    }

    #[cfg(test)]
    pub(crate) fn revalidate_starter_issue_at(
        &self,
        project_id: &str,
        number: i64,
        expected_repo: Option<&str>,
        now: chrono::DateTime<chrono::Utc>,
        stale_after_sec: i64,
        af_signals: &[StarterAfFailureSignal],
    ) -> Result<StarterIssueRevalidationResponse, crate::DbError> {
        DeliveryDb(&self.handle).revalidate_starter_issue_at(
            project_id,
            number,
            expected_repo,
            now,
            stale_after_sec,
            af_signals,
        )
    }
}
