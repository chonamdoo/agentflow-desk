#![forbid(unsafe_code)]

use std::ops::Deref;

use af_desk_db_core::DbHandle;

pub struct DeliveryDb<'a>(pub &'a DbHandle);

impl Deref for DeliveryDb<'_> {
    type Target = DbHandle;

    fn deref(&self) -> &DbHandle {
        self.0
    }
}

pub mod factory;
pub mod factory_duration;
pub mod post_merge_watch;
pub mod qa_nodes_leases;
pub mod qa_oncall_repro;
pub mod qa_summary_read;
pub mod self_improvement;
pub mod starter_issues;

pub use factory::{
    FACTORY_AUTONOMY_MODES, is_factory_autonomy_mode, normalize_factory_autonomy_mode,
};
pub use starter_issues::{
    DEFAULT_STARTER_ISSUES_LIMIT, DEFAULT_STARTER_ISSUES_STALE_AFTER_SEC,
    MAX_STARTER_ISSUE_TITLE_CHARS, MAX_STARTER_ISSUES_LIMIT, StarterAfFailureSignal,
    StarterIssueItem, StarterIssueLinkSource, StarterIssueReasonKind,
    StarterIssueRevalidationResponse, StarterIssueRevalidationStatus, StarterIssuesListResponse,
    StarterIssuesStatus, sanitize_plain_text_title,
};
