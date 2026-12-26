use std::collections::{BTreeMap, BTreeSet};

use af_desk_db_base::BaseDb;
pub use af_desk_db_base::project_brief_read::{
    ProjectBriefQaHooks, ProjectQaReadAccess, ScopedOpenInboxItem, ScopedProjectQaBrief,
    ScopedProjectQaOutcome, SealedAfRunReceiptInfo,
};
use rusqlite::Connection;

use crate::migrate::{DbError, DeskDb};
use crate::models::ProjectRecord;

const QA_HOOKS: ProjectBriefQaHooks = ProjectBriefQaHooks {
    load_qa_attempts_for_request: crate::qa_summary_read::load_qa_attempts_for_request,
    parse_required_platforms: crate::qa_summary_read::parse_required_platforms,
    resolve_bot_capability_readable_project_ids:
        crate::qa_summary_read::resolve_bot_capability_readable_project_ids,
    resolve_bot_qa_readable_project_ids:
        crate::qa_summary_read::resolve_bot_qa_readable_project_ids,
};

pub fn resolve_bot_project_readable_ids(
    conn: &Connection,
    bot_id: &str,
) -> Result<BTreeSet<String>, DbError> {
    af_desk_db_base::project_brief_read::resolve_bot_project_readable_ids_with(
        conn,
        bot_id,
        QA_HOOKS.resolve_bot_capability_readable_project_ids,
    )
}

impl DeskDb {
    pub fn check_bot_project_readable(
        &self,
        bot_id: &str,
        project_id: &str,
    ) -> Result<Option<ProjectRecord>, DbError> {
        BaseDb(&self.handle).check_bot_project_readable_with(bot_id, project_id, &QA_HOOKS)
    }

    pub fn check_role_project_readable(
        &self,
        allowed: &BTreeSet<String>,
        project_id: &str,
    ) -> Result<Option<ProjectRecord>, DbError> {
        BaseDb(&self.handle).check_role_project_readable(allowed, project_id)
    }

    pub fn get_scoped_latest_project_qa_brief(
        &self,
        bot_id: &str,
        project_id: &str,
    ) -> Result<ScopedProjectQaOutcome, DbError> {
        BaseDb(&self.handle).get_scoped_latest_project_qa_brief_with(bot_id, project_id, &QA_HOOKS)
    }

    pub fn get_latest_project_qa_brief(
        &self,
        project_id: &str,
    ) -> Result<ScopedProjectQaOutcome, DbError> {
        BaseDb(&self.handle).get_latest_project_qa_brief_with(project_id, &QA_HOOKS)
    }

    pub fn list_scoped_open_inbox_items(
        &self,
        bot_id: &str,
        project_id: &str,
        limit: usize,
    ) -> Result<Option<Vec<ScopedOpenInboxItem>>, DbError> {
        BaseDb(&self.handle).list_scoped_open_inbox_items_with(bot_id, project_id, limit, &QA_HOOKS)
    }

    pub fn list_project_open_inbox_items(
        &self,
        project_id: &str,
        limit: usize,
    ) -> Result<Vec<ScopedOpenInboxItem>, DbError> {
        BaseDb(&self.handle).list_project_open_inbox_items(project_id, limit)
    }

    pub fn list_sealed_af_run_receipts(
        &self,
        project_id: &str,
        af_run_ids: &[String],
    ) -> Result<BTreeMap<String, SealedAfRunReceiptInfo>, DbError> {
        BaseDb(&self.handle).list_sealed_af_run_receipts(project_id, af_run_ids)
    }
}
