use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};

use af_desk_db::write::{new_uuid, now_iso, write_json_atomic};
use af_desk_db::{DbError, DeskDb};
use af_redact::{
    SecretVerdict, inspect_text_for_persistence, is_sensitive_json_key,
    redact_sensitive_text_untruncated, redact_text_secrets_untruncated_json, sha256_hex,
};
use bytes::Bytes;
use http::StatusCode;
use http_body_util::Full;
use hyper::Response;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

use super::cli::{is_canonical_uuid_str, is_diagnostic_user_input_key, sanitize_diagnostic_str};
use crate::approved_recall::RecallProjectScope;
use crate::boot_hold::boot_hold_response;
use crate::config::HostMode;
use crate::features::read_api::registry::Registry;
use crate::mobile_project_scope::ForeignOwners;
use crate::oncall_repro::{is_oncall_repro_disabled, is_owner_approval_actor};
use crate::routes_batch1::run_db;
use crate::routes_batch2::Batch2Context;
use crate::routes_wave0::{json_error_opts, json_response_opts};

static AF_INCIDENTS_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

const DEFAULT_APPROVAL_POLICY_REF: &str = "chonamdoo/agentflow-core#153";
const MAX_HISTORY_ENTRIES: usize = 64;
const MAX_RECURRENCE_HISTORY: usize = 64;
const MAX_CROSS_SCREEN_REPLAYS: usize = 64;
const MAX_STALE_REVIEWS: usize = 32;
const MAX_DISPATCH_RECORDS: usize = 256;
const MAX_DELIVERY_KEYS: usize = 512;
const MAX_APPROVALS: usize = 256;
const MAX_SIGNALS_LEDGER: usize = 512;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncidentHttpError {
    pub status: StatusCode,
    pub code: &'static str,
    pub message: String,
    pub extra: Option<Value>,
}

impl IncidentHttpError {
    fn new(status: StatusCode, code: &'static str, message: impl Into<String>) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            extra: None,
        }
    }

    fn with_extra(
        status: StatusCode,
        code: &'static str,
        message: impl Into<String>,
        extra: Value,
    ) -> Self {
        Self {
            status,
            code,
            message: message.into(),
            extra: Some(extra),
        }
    }

    fn into_response(self, ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
        if let Some(extra) = self.extra {
            let mut body = json!({
                "ok": false,
                "error": {
                    "code": self.code,
                    "message": self.message,
                }
            });
            if let (Some(dst), Some(src)) = (body.as_object_mut(), extra.as_object()) {
                for (k, v) in src {
                    dst.insert(k.clone(), v.clone());
                }
            }
            return json_response_opts(self.status, &body, ctx.csp_host, ctx.skip_csp);
        }
        json_error_opts(
            self.status,
            self.code,
            &self.message,
            ctx.csp_host,
            ctx.skip_csp,
        )
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CrossScreenReplayRecord {
    pub screen: String,
    pub platform: String,
    #[serde(default)]
    pub provider: Option<String>,
    pub repro_key: String,
    #[serde(default)]
    pub minimal_input: Option<Value>,
    pub reproduced: bool,
    #[serde(default)]
    pub side_effect_count: u64,
    pub observed_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IncidentReproductionRecord {
    #[serde(default = "default_unreproduced")]
    pub status: String,
    #[serde(default)]
    pub condition: String,
    #[serde(default)]
    pub repro_key: Option<String>,
    #[serde(default)]
    pub minimal_input: Option<Value>,
    #[serde(default)]
    pub failed_sha: Option<String>,
    #[serde(default)]
    pub base_sha: Option<String>,
    #[serde(default)]
    pub expected_effect: Option<String>,
    #[serde(default)]
    pub base_failed_test: Option<String>,
    #[serde(default)]
    pub platform: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub repro_plan_id: Option<String>,
    #[serde(default = "default_true")]
    pub plan_authored_only: bool,
    #[serde(default)]
    pub repro_execution_approved: bool,
    #[serde(default)]
    pub repro_approval_id: Option<String>,
    #[serde(default)]
    pub repro_executed: bool,
    #[serde(default)]
    pub repro_execution_count: u64,
    #[serde(default)]
    pub side_effect_count: u64,
    #[serde(default)]
    pub cross_screen_replays: Vec<CrossScreenReplayRecord>,
}

impl Default for IncidentReproductionRecord {
    fn default() -> Self {
        Self {
            status: default_unreproduced(),
            condition: String::new(),
            repro_key: None,
            minimal_input: None,
            failed_sha: None,
            base_sha: None,
            expected_effect: None,
            base_failed_test: None,
            platform: None,
            provider: None,
            repro_plan_id: None,
            plan_authored_only: true,
            repro_execution_approved: false,
            repro_approval_id: None,
            repro_executed: false,
            repro_execution_count: 0,
            side_effect_count: 0,
            cross_screen_replays: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IncidentFixVerificationRecord {
    #[serde(default)]
    pub fix_sha: Option<String>,
    #[serde(default)]
    pub repro_key: Option<String>,
    #[serde(default)]
    pub same_test_passed: bool,
    #[serde(default)]
    pub normal_control_passed: bool,
    #[serde(default)]
    pub normal_control_note: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StaleReviewEntry {
    pub reviewer: Option<String>,
    pub verdict: String,
    pub reviewed_sha: Option<String>,
    pub invalidated_by_head_sha: String,
    pub invalidated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IncidentIndependentReviewRecord {
    #[serde(default)]
    pub reviewer: Option<String>,
    #[serde(default = "default_pending")]
    pub verdict: String,
    #[serde(default)]
    pub reviewed_sha: Option<String>,
    #[serde(default)]
    pub target_head_sha: Option<String>,
    #[serde(default)]
    pub final_head_sha_matched: bool,
    #[serde(default)]
    pub stale: bool,
    #[serde(default)]
    pub stale_review_history: Vec<StaleReviewEntry>,
}

impl Default for IncidentIndependentReviewRecord {
    fn default() -> Self {
        Self {
            reviewer: None,
            verdict: default_pending(),
            reviewed_sha: None,
            target_head_sha: None,
            final_head_sha_matched: false,
            stale: false,
            stale_review_history: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IncidentPullRequestRecord {
    #[serde(default)]
    pub url: Option<String>,
    #[serde(default)]
    pub author: Option<String>,
    #[serde(default)]
    pub head_sha: Option<String>,
    #[serde(default = "default_approval_policy_ref")]
    pub approval_policy_ref: String,
    #[serde(default)]
    pub creation_approved_by_human: bool,
    #[serde(default)]
    pub merged: bool,
    #[serde(default)]
    pub merge_sha: Option<String>,
}

impl Default for IncidentPullRequestRecord {
    fn default() -> Self {
        Self {
            url: None,
            author: None,
            head_sha: None,
            approval_policy_ref: default_approval_policy_ref(),
            creation_approved_by_human: false,
            merged: false,
            merge_sha: None,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IncidentRolloutRecord {
    #[serde(default)]
    pub deployed: bool,
    #[serde(default)]
    pub build_version: Option<String>,
    #[serde(default)]
    pub build_sha256: Option<String>,
    #[serde(default)]
    pub kit_version: Option<String>,
    #[serde(default)]
    pub kit_sha256: Option<String>,
    #[serde(default)]
    pub desk_version: Option<String>,
    #[serde(default)]
    pub desk_sha256: Option<String>,
    #[serde(default)]
    pub provenance_verified: bool,
    #[serde(default)]
    pub sample_id: Option<String>,
    #[serde(default)]
    pub observed_build_ref: Option<String>,
    #[serde(default)]
    pub contract_premise_observed: bool,
    #[serde(default)]
    pub normal_result_confirmed: bool,
    #[serde(default)]
    pub verified_at: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IncidentRepoTrackRecord {
    #[serde(default)]
    pub issue_ref: Option<String>,
    #[serde(default)]
    pub pull_request: IncidentPullRequestRecord,
    #[serde(default)]
    pub rollout: IncidentRolloutRecord,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IncidentIssueReferenceRecord {
    #[serde(default)]
    pub issue_ref: Option<String>,
    #[serde(default)]
    pub referenced_only: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IncidentIssueClosureRecord {
    #[serde(default)]
    pub closed: bool,
    #[serde(default)]
    pub closed_at: Option<String>,
    #[serde(default)]
    pub closed_by: Option<String>,
    #[serde(default)]
    pub closure_evidence: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PostMergeReplayRecord {
    pub main_sha: String,
    #[serde(default)]
    pub repro_key: Option<String>,
    #[serde(default)]
    pub minimal_input: Option<Value>,
    pub reproduced: bool,
    #[serde(default)]
    pub platform: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    #[serde(default)]
    pub side_effect_count: u64,
    pub verified_at: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ReopenProposalRecord {
    pub proposed: bool,
    pub decision: String,
    pub requires_explicit_approval: bool,
    pub auto_reopened: bool,
    pub external_requests_sent: u64,
    #[serde(default)]
    pub original_issue_ref: Option<String>,
    #[serde(default)]
    pub original_pr_url: Option<String>,
    #[serde(default)]
    pub merge_sha: Option<String>,
    #[serde(default)]
    pub repro_key: Option<String>,
    #[serde(default)]
    pub minimal_input: Option<Value>,
    #[serde(default)]
    pub failed_sha: Option<String>,
    #[serde(default)]
    pub recurrence_sha: Option<String>,
    #[serde(default)]
    pub expected_effect: Option<String>,
    #[serde(default)]
    pub platform: Option<String>,
    #[serde(default)]
    pub provider: Option<String>,
    pub proposed_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IncidentLifecycleSummary {
    pub stage: String,
    pub issue_referenced: bool,
    pub issue_closed: bool,
    pub pr_linked: bool,
    pub pr_merged: bool,
    pub deployed: bool,
    pub rollout_verified: bool,
    pub final_sha_review_valid: bool,
    pub review_stale: bool,
    pub connection_only_success: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct IncidentTrackingRecord {
    pub draft_id: String,
    #[serde(default)]
    pub assigned: bool,
    #[serde(default)]
    pub assigned_by: Option<String>,
    #[serde(default)]
    pub assigned_at: Option<String>,
    #[serde(default)]
    pub reproduction: IncidentReproductionRecord,
    #[serde(default)]
    pub fix_verification: IncidentFixVerificationRecord,
    #[serde(default)]
    pub independent_review: IncidentIndependentReviewRecord,
    #[serde(default)]
    pub pull_request: IncidentPullRequestRecord,
    #[serde(default)]
    pub rollout: IncidentRolloutRecord,
    #[serde(default)]
    pub core_track: Option<IncidentRepoTrackRecord>,
    #[serde(default)]
    pub desk_track: Option<IncidentRepoTrackRecord>,
    #[serde(default)]
    pub issue_reference: IncidentIssueReferenceRecord,
    #[serde(default)]
    pub issue_closure: IncidentIssueClosureRecord,
    #[serde(default)]
    pub post_merge_replay: Option<PostMergeReplayRecord>,
    #[serde(default)]
    pub late_old_kit_reports: u64,
    #[serde(default)]
    pub last_reopen_decision: Option<String>,
    #[serde(default)]
    pub reopen_proposal: Option<ReopenProposalRecord>,
    #[serde(default)]
    pub recurrence_history: Vec<ReopenProposalRecord>,
    pub lifecycle_summary: IncidentLifecycleSummary,
    pub updated_at: String,
}

impl IncidentTrackingRecord {
    fn new(draft_id: &str, now: &str) -> Self {
        let mut record = Self {
            draft_id: draft_id.to_string(),
            assigned: false,
            assigned_by: None,
            assigned_at: None,
            reproduction: IncidentReproductionRecord::default(),
            fix_verification: IncidentFixVerificationRecord::default(),
            independent_review: IncidentIndependentReviewRecord::default(),
            pull_request: IncidentPullRequestRecord::default(),
            rollout: IncidentRolloutRecord::default(),
            core_track: None,
            desk_track: None,
            issue_reference: IncidentIssueReferenceRecord::default(),
            issue_closure: IncidentIssueClosureRecord::default(),
            post_merge_replay: None,
            late_old_kit_reports: 0,
            last_reopen_decision: None,
            reopen_proposal: None,
            recurrence_history: Vec::new(),
            lifecycle_summary: IncidentLifecycleSummary {
                stage: "reported".to_string(),
                issue_referenced: false,
                issue_closed: false,
                pr_linked: false,
                pr_merged: false,
                deployed: false,
                rollout_verified: false,
                final_sha_review_valid: false,
                review_stale: false,
                connection_only_success: false,
            },
            updated_at: now.to_string(),
        };
        record.refresh_lifecycle_summary();
        record
    }

    fn effective_head_sha(&self) -> Option<&str> {
        self.pull_request
            .head_sha
            .as_deref()
            .or(self.fix_verification.fix_sha.as_deref())
    }

    fn refresh_lifecycle_summary(&mut self) {
        let rollout_verified = has_valid_rollout_evidence(&self.rollout);
        let deployed = self.rollout.deployed || rollout_verified;
        let issue_referenced = self.issue_reference.issue_ref.is_some();
        let issue_closed = self.issue_closure.closed;
        let pr_linked = self.pull_request.url.is_some();
        let pr_merged = self.pull_request.merged && self.pull_request.merge_sha.is_some();
        let head_sha = self.effective_head_sha().map(ToString::to_string);
        let has_reviewer = self
            .independent_review
            .reviewer
            .as_deref()
            .is_some_and(|r| !r.trim().is_empty());
        let self_review = matches!(
            (
                self.pull_request.author.as_deref(),
                self.independent_review.reviewer.as_deref()
            ),
            (Some(author), Some(reviewer)) if author.eq_ignore_ascii_case(reviewer)
        );
        let final_sha_review_valid = self.independent_review.verdict == "approved"
            && has_reviewer
            && !self.independent_review.stale
            && !self_review
            && match (
                self.independent_review.reviewed_sha.as_deref(),
                head_sha.as_deref(),
            ) {
                (Some(rev), Some(head)) => rev.eq_ignore_ascii_case(head),
                _ => false,
            };
        self.independent_review.final_head_sha_matched = final_sha_review_valid;
        self.independent_review.target_head_sha = head_sha;

        let stage = if pr_merged {
            if rollout_verified {
                "rollout_verified"
            } else {
                "awaiting_rollout_verification"
            }
        } else if pr_linked {
            "fix_pr"
        } else if issue_referenced {
            "issue_linked"
        } else {
            "reported"
        };

        self.lifecycle_summary = IncidentLifecycleSummary {
            stage: stage.to_string(),
            issue_referenced,
            issue_closed,
            pr_linked,
            pr_merged,
            deployed,
            rollout_verified,
            final_sha_review_valid,
            review_stale: self.independent_review.stale,
            connection_only_success: false,
        };
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetPublishConfig {
    pub enabled: bool,
    pub writer_id: String,
    #[serde(default)]
    pub authoritative_state_root: String,
    #[serde(default)]
    pub writer_registry_dir: Option<String>,
    #[serde(default)]
    pub allowed_fields: Vec<String>,
    #[serde(default = "default_max_pending_queue")]
    pub max_pending_queue: u64,
    #[serde(default = "default_min_comment_interval")]
    pub min_comment_interval_secs: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncidentPublishConfig {
    #[serde(default = "default_schema_1")]
    pub schema: u32,
    #[serde(default)]
    pub enabled: bool,
    #[serde(default)]
    pub unattended_updates_enabled: bool,
    #[serde(default)]
    pub targets: BTreeMap<String, TargetPublishConfig>,
}

impl Default for IncidentPublishConfig {
    fn default() -> Self {
        Self {
            schema: 1,
            enabled: false,
            unattended_updates_enabled: false,
            targets: BTreeMap::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncidentApprovalRecord {
    #[serde(default = "default_schema_1")]
    pub schema: u32,
    pub approval_id: String,
    pub draft_id: String,
    pub target_repo: String,
    pub action: String,
    #[serde(default)]
    pub existing_issue_number: Option<u64>,
    pub visibility: String,
    pub body_sha256: String,
    pub approved_by: String,
    pub approved_at: String,
    #[serde(default)]
    pub used: bool,
    #[serde(default)]
    pub draft_body_snapshot: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncidentDispatchRecord {
    pub request_marker: String,
    pub delivery_key: String,
    pub target_repo: String,
    pub draft_id: String,
    #[serde(default)]
    pub fingerprint: String,
    pub approval_id: String,
    pub action: String,
    #[serde(default)]
    pub issue_number: Option<u64>,
    #[serde(default)]
    pub occurrence_ids: Vec<String>,
    pub state: Value,
    pub body_sha256: String,
    pub external_requests_sent: u64,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncidentDispatchLedger {
    #[serde(default = "default_schema_1")]
    pub schema: u32,
    #[serde(default)]
    pub records: Vec<IncidentDispatchRecord>,
    #[serde(default)]
    pub delivery_keys: BTreeMap<String, String>,
    #[serde(default)]
    pub dropped_count: u64,
    #[serde(default)]
    pub error_counts: BTreeMap<String, u64>,
    #[serde(default)]
    pub total_external_requests_sent: u64,
}

impl Default for IncidentDispatchLedger {
    fn default() -> Self {
        Self {
            schema: 1,
            records: Vec::new(),
            delivery_keys: BTreeMap::new(),
            dropped_count: 0,
            error_counts: BTreeMap::new(),
            total_external_requests_sent: 0,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignalDedupEntry {
    pub draft_id: String,
    pub recorded_at: String,
    pub seen_count: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct IncidentRecurrenceProvenance {
    pub binary_version: String,
    #[serde(default)]
    pub binary_sha256: Option<String>,
    #[serde(default)]
    pub kit_version: Option<String>,
    #[serde(default)]
    pub kit_sha256: Option<String>,
    #[serde(default)]
    pub desk_version: Option<String>,
    #[serde(default)]
    pub desk_sha256: Option<String>,
    pub provenance_verified: bool,
    #[serde(default)]
    pub binary_fix_included: Option<bool>,
    #[serde(default)]
    pub kit_fix_included: Option<bool>,
    #[serde(default)]
    pub desk_fix_included: Option<bool>,
    pub same_contract_violation: bool,
}

fn default_unreproduced() -> String {
    "unreproduced".to_string()
}

fn default_pending() -> String {
    "pending".to_string()
}

fn default_approval_policy_ref() -> String {
    DEFAULT_APPROVAL_POLICY_REF.to_string()
}

fn default_true() -> bool {
    true
}

fn default_schema_1() -> u32 {
    1
}

fn default_max_pending_queue() -> u64 {
    32
}

fn default_min_comment_interval() -> u64 {
    300
}

fn non_empty_json_str(val: Option<&Value>) -> Option<&str> {
    val.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn is_valid_incident_id(raw: &str) -> bool {
    let trimmed = raw.trim();
    !trimmed.is_empty()
        && trimmed.len() <= 128
        && !trimmed.starts_with('-')
        && !trimmed.contains("..")
        && trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b':' | b'-'))
}

fn is_valid_repo_slug(raw: &str) -> bool {
    let trimmed = raw.trim();
    let mut parts = trimmed.split('/');
    let (Some(owner), Some(repo), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    [owner, repo].into_iter().all(|part| {
        !part.is_empty()
            && part.len() <= 64
            && !part.starts_with('-')
            && part != "."
            && part != ".."
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    })
}

fn is_valid_issue_ref(raw: &str) -> bool {
    let trimmed = raw.trim();
    let Some(idx) = trimmed.find('#') else {
        return false;
    };
    if idx == 0 || trimmed.rfind('#') != Some(idx) {
        return false;
    }
    let repo = &trimmed[..idx];
    let num = &trimmed[idx + 1..];
    is_valid_repo_slug(repo)
        && !num.is_empty()
        && !num.starts_with('0')
        && num.bytes().all(|b| b.is_ascii_digit())
}

fn parse_issue_number_from_ref(raw: &str) -> Option<u64> {
    if !is_valid_issue_ref(raw) {
        return None;
    }
    let idx = raw.find('#')?;
    raw[idx + 1..].parse::<u64>().ok().filter(|&n| n > 0)
}

fn is_valid_pr_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    let Some(rest) = trimmed.strip_prefix("https://github.com/") else {
        return false;
    };
    let parts: Vec<&str> = rest.split('/').collect();
    if parts.len() != 4 || parts[2] != "pull" {
        return false;
    }
    let repo = format!("{}/{}", parts[0], parts[1]);
    let num = parts[3];
    is_valid_repo_slug(&repo)
        && !num.is_empty()
        && !num.starts_with('0')
        && num.bytes().all(|b| b.is_ascii_digit())
}

fn is_valid_hex_sha(raw: &str) -> bool {
    let trimmed = raw.trim();
    (7..=64).contains(&trimmed.len()) && trimmed.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_valid_sha256(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.len() == 64 && trimmed.bytes().all(|b| b.is_ascii_hexdigit())
}

fn is_valid_approval_id(raw: &str) -> bool {
    let trimmed = raw.trim();
    let Some(hex) = trimmed.strip_prefix("appr-") else {
        return false;
    };
    hex.len() == 16 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

fn normalize_owner_repo(raw: Option<&str>) -> &'static str {
    match raw.map(str::trim).unwrap_or("desk") {
        "core" => "core",
        "both" => "both",
        _ => "desk",
    }
}

fn normalize_draft_status(raw: Option<&str>, has_repro_or_contract: bool) -> &'static str {
    match raw.map(str::trim) {
        Some("confirmed") => "confirmed",
        Some("investigating") => "investigating",
        Some("unclassified") => "unclassified",
        _ if has_repro_or_contract => "confirmed",
        _ => "investigating",
    }
}

fn normalize_platform(raw: &str) -> Result<String, IncidentHttpError> {
    let lower = raw.trim().to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "web" | "gpui" | "ios" | "android" | "api" | "rust"
    ) {
        Ok(lower)
    } else {
        Err(IncidentHttpError::new(
            StatusCode::BAD_REQUEST,
            "invalid_platform",
            "platform must be one of web, gpui, ios, android, api, rust",
        ))
    }
}

fn normalize_provider(raw: &str) -> Result<String, IncidentHttpError> {
    crate::providers::SupportedProvider::from_id(raw)
        .map(|provider| provider.id().to_string())
        .map_err(|_| {
            IncidentHttpError::new(
                StatusCode::BAD_REQUEST,
                "invalid_provider",
                "provider must be a registered SupportedProvider id",
            )
        })
}

fn redact_string_bounded(raw: &str, max_chars: usize) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let redacted = redact_sensitive_text_untruncated(trimmed);
    redacted.chars().take(max_chars).collect()
}

fn redact_value(val: &Value) -> Value {
    match val {
        Value::String(s) => Value::String(redact_sensitive_text_untruncated(s)),
        Value::Array(items) => Value::Array(items.iter().map(redact_value).collect()),
        Value::Object(map) => {
            let mut out = Map::new();
            for (k, v) in map {
                out.insert(k.clone(), redact_value(v));
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

fn has_valid_rollout_evidence(rollout: &IncidentRolloutRecord) -> bool {
    let has_build_proof = rollout.provenance_verified
        && ((rollout.build_version.is_some() && rollout.build_sha256.is_some())
            || (rollout.desk_version.is_some() && rollout.desk_sha256.is_some()));
    let expected_build_ref = rollout
        .build_sha256
        .as_deref()
        .or(rollout.desk_sha256.as_deref())
        .or(rollout.build_version.as_deref());
    let has_observation_sample = rollout
        .sample_id
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty())
        && match (rollout.observed_build_ref.as_deref(), expected_build_ref) {
            (Some(obs), Some(exp)) if !obs.trim().is_empty() => {
                obs.trim().eq_ignore_ascii_case(exp.trim())
            }
            _ => false,
        }
        && rollout.contract_premise_observed
        && rollout.normal_result_confirmed;
    has_build_proof && has_observation_sample
}

fn is_readonly_actor(actor: &str) -> bool {
    let lower = actor.trim().to_ascii_lowercase();
    lower.contains("readonly") || lower.starts_with("mobile:readonly")
}

const INCIDENT_ID_KEYS: [&str; 6] = [
    "id",
    "draftId",
    "draft_id",
    "incidentId",
    "incident_id",
    "targetId",
];

fn parse_safe_incident_id(raw: &str, install_token: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed == "[REDACTED]" {
        return None;
    }
    if !install_token.is_empty() && (trimmed == install_token || trimmed.contains(install_token)) {
        return None;
    }
    if is_canonical_uuid_str(trimmed) {
        return Some(trimmed.to_ascii_lowercase());
    }
    if is_valid_incident_id(trimmed)
        && !trimmed.bytes().all(|b| b.is_ascii_hexdigit())
        && inspect_text_for_persistence(trimmed) == SecretVerdict::Clean
        && sanitize_diagnostic_str(trimmed, install_token) == trimmed
    {
        return Some(trimmed.to_string());
    }
    None
}

fn resolve_incident_id_from_body(body: &Value, install_token: &str) -> (Option<String>, bool) {
    let Some(obj) = body.as_object() else {
        return (None, false);
    };
    let mut saw_any = false;
    for key in INCIDENT_ID_KEYS {
        if let Some(raw) = non_empty_json_str(obj.get(key)) {
            saw_any = true;
            if let Some(valid) = parse_safe_incident_id(raw, install_token) {
                return (Some(valid), true);
            }
        }
    }
    (None, saw_any)
}

fn is_preserved_incident_structured_key(key: &str) -> bool {
    matches!(
        key,
        "reproKey"
            | "repro_key"
            | "reasonCode"
            | "reason_code"
            | "idempotencyKey"
            | "idempotency_key"
            | "deliveryKey"
            | "delivery_key"
            | "approvalKey"
            | "approval_key"
    )
}

fn sanitize_incident_value(
    value: &Value,
    install_token: &str,
    is_top_level: bool,
    canonical_id: Option<&str>,
) -> Value {
    match value {
        Value::String(s) => Value::String(sanitize_diagnostic_str(s, install_token)),
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|v| sanitize_incident_value(v, install_token, false, None))
                .collect(),
        ),
        Value::Object(map) => {
            let mut out = Map::with_capacity(map.len());
            for (k, v) in map {
                if is_top_level && INCIDENT_ID_KEYS.contains(&k.as_str()) {
                    if v.is_null() {
                        out.insert(k.clone(), Value::Null);
                    } else if let (Some(raw_val), Some(expected)) = (v.as_str(), canonical_id)
                        && parse_safe_incident_id(raw_val, install_token).as_deref()
                            == Some(expected)
                    {
                        out.insert(k.clone(), Value::String(expected.to_string()));
                    } else {
                        out.insert(k.clone(), Value::String("[REDACTED]".to_string()));
                    }
                } else if is_diagnostic_user_input_key(k) {
                    out.insert(k.clone(), Value::String("[OMITTED_USER_INPUT]".to_string()));
                } else if !is_preserved_incident_structured_key(k) && is_sensitive_json_key(k) {
                    out.insert(k.clone(), Value::String("[REDACTED]".to_string()));
                } else {
                    out.insert(
                        k.clone(),
                        sanitize_incident_value(v, install_token, false, None),
                    );
                }
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}

fn scrub_install_token_in_value(value: &mut Value, install_token: &str) {
    if install_token.is_empty() {
        return;
    }
    match value {
        Value::String(s) => {
            if s.contains(install_token) {
                *s = s.replace(install_token, "[REDACTED]");
            }
        }
        Value::Array(items) => {
            for item in items {
                scrub_install_token_in_value(item, install_token);
            }
        }
        Value::Object(map) => {
            for v in map.values_mut() {
                scrub_install_token_in_value(v, install_token);
            }
        }
        _ => {}
    }
}

fn incident_entry_id(val: &Value) -> Option<&str> {
    for key in INCIDENT_ID_KEYS {
        if let Some(id) = non_empty_json_str(val.get(key)) {
            return Some(id);
        }
    }
    None
}

fn merge_incident_data(existing_record: Option<&Value>, body: &Value) -> Value {
    let mut merged = Map::new();
    if let Some(existing_data) = existing_record
        .and_then(|r| r.get("data"))
        .and_then(Value::as_object)
    {
        for (k, v) in existing_data {
            merged.insert(k.clone(), v.clone());
        }
    }
    if let Some(rec) = existing_record.and_then(Value::as_object) {
        for key in [
            "summary",
            "title",
            "description",
            "body",
            "target",
            "projectId",
        ] {
            if non_empty_json_str(merged.get(key)).is_none()
                && let Some(val) = non_empty_json_str(rec.get(key))
            {
                merged.insert(key.to_string(), json!(val));
            }
        }
    }
    if let Some(incoming) = body.as_object() {
        for (k, v) in incoming {
            if v.is_null() && merged.contains_key(k) {
                continue;
            }
            if matches!(
                k.as_str(),
                "summary" | "title" | "description" | "body" | "target"
            ) && v.as_str().is_some_and(|s| s.trim().is_empty())
                && non_empty_json_str(merged.get(k)).is_some()
            {
                continue;
            }
            merged.insert(k.clone(), redact_value(v));
        }
    }
    Value::Object(merged)
}

fn project_af_incident_draft(
    id: &str,
    record: &Value,
    tracking: Option<&IncidentTrackingRecord>,
) -> Value {
    let data = record.get("data").unwrap_or(&Value::Null);
    let contract_id = non_empty_json_str(record.get("contract_id"))
        .or_else(|| non_empty_json_str(data.get("contractId")))
        .or_else(|| non_empty_json_str(data.get("contract_id")))
        .unwrap_or("unclassified");
    let observation_point_id = non_empty_json_str(record.get("observation_point_id"))
        .or_else(|| non_empty_json_str(data.get("observationPointId")))
        .or_else(|| non_empty_json_str(data.get("observation_point_id")))
        .unwrap_or("user_reported_unclassified");
    let reason_code = non_empty_json_str(record.get("reason_code"))
        .or_else(|| non_empty_json_str(data.get("reasonCode")))
        .or_else(|| non_empty_json_str(data.get("reason_code")))
        .unwrap_or("user_impact");
    let owner_repo = normalize_owner_repo(
        non_empty_json_str(record.get("owner_repo"))
            .or_else(|| non_empty_json_str(data.get("ownerRepo")))
            .or_else(|| non_empty_json_str(data.get("owner_repo"))),
    );
    let has_repro_or_contract = contract_id != "unclassified"
        || tracking
            .and_then(|t| t.reproduction.repro_key.as_deref())
            .is_some()
        || non_empty_json_str(data.get("reproKey")).is_some();
    let status = normalize_draft_status(
        non_empty_json_str(record.get("status")).or_else(|| non_empty_json_str(data.get("status"))),
        has_repro_or_contract,
    );
    let visibility = if non_empty_json_str(record.get("visibility")) == Some("private")
        || data.get("sensitive").and_then(Value::as_bool) == Some(true)
        || id.starts_with("priv-")
    {
        "private"
    } else {
        "shareable"
    };
    let fingerprint = non_empty_json_str(record.get("fingerprint"))
        .or_else(|| non_empty_json_str(data.get("fingerprint")))
        .map(ToString::to_string)
        .or_else(|| {
            if status == "unclassified" && !has_repro_or_contract {
                None
            } else {
                let seed = format!(
                    "{id}|{contract_id}|{observation_point_id}|{reason_code}|{}",
                    tracking
                        .and_then(|t| t.reproduction.repro_key.as_deref())
                        .or_else(|| non_empty_json_str(data.get("reproKey")))
                        .unwrap_or(id)
                );
                Some(format!("fp-{}", &sha256_hex(seed.as_bytes())[..16]))
            }
        });
    let linked_issue = tracking
        .and_then(|t| t.issue_reference.issue_ref.as_deref())
        .or_else(|| non_empty_json_str(record.get("linked_issue")))
        .or_else(|| non_empty_json_str(data.get("issueRef")))
        .or_else(|| non_empty_json_str(data.get("linkedIssue")))
        .or_else(|| non_empty_json_str(data.get("linked_issue")))
        .map(ToString::to_string);
    let aliases: Vec<String> = record
        .get("aliases")
        .or_else(|| data.get("aliases"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(ToString::to_string)
                .collect()
        })
        .unwrap_or_default();
    let unique_occurrence_count = record
        .get("unique_occurrence_count")
        .or_else(|| data.get("uniqueOccurrenceCount"))
        .and_then(Value::as_u64)
        .unwrap_or(1);
    let versions = record
        .get("versions")
        .filter(|v| v.is_object())
        .cloned()
        .unwrap_or_else(|| json!({}));
    let occurrences = record
        .get("occurrences")
        .filter(|v| v.is_array())
        .cloned()
        .unwrap_or_else(|| json!([]));
    let sources = record
        .get("sources")
        .filter(|v| v.is_array())
        .cloned()
        .unwrap_or_else(|| {
            let src = non_empty_json_str(data.get("source")).unwrap_or("user_report");
            json!([src])
        });
    let body_text = non_empty_json_str(record.get("body"))
        .or_else(|| non_empty_json_str(data.get("body")))
        .map(ToString::to_string)
        .unwrap_or_else(|| {
            let summary = non_empty_json_str(record.get("summary"))
                .or_else(|| non_empty_json_str(data.get("summary")))
                .or_else(|| non_empty_json_str(record.get("title")))
                .or_else(|| non_empty_json_str(data.get("title")))
                .unwrap_or("");
            let body_obj = json!({
                "draft_id": id,
                "contract_id": contract_id,
                "reason_code": reason_code,
                "summary": summary,
                "reproKey": tracking.and_then(|t| t.reproduction.repro_key.as_deref()),
                "failedSha": tracking.and_then(|t| t.reproduction.failed_sha.as_deref()),
                "expectedEffect": tracking.and_then(|t| t.reproduction.expected_effect.as_deref()),
            });
            redact_text_secrets_untruncated_json(
                &serde_json::to_string(&body_obj).unwrap_or_default(),
            )
        });

    let mut out = Map::new();
    out.insert("schema".to_string(), json!(1));
    out.insert("draft_id".to_string(), json!(id));
    out.insert("fingerprint".to_string(), json!(fingerprint));
    out.insert("aliases".to_string(), json!(aliases));
    out.insert("contract_id".to_string(), json!(contract_id));
    out.insert(
        "observation_point_id".to_string(),
        json!(observation_point_id),
    );
    out.insert("reason_code".to_string(), json!(reason_code));
    out.insert("owner_repo".to_string(), json!(owner_repo));
    out.insert("status".to_string(), json!(status));
    out.insert("visibility".to_string(), json!(visibility));
    out.insert(
        "unique_occurrence_count".to_string(),
        json!(unique_occurrence_count),
    );
    out.insert("versions".to_string(), versions);
    out.insert("occurrences".to_string(), occurrences);
    out.insert("sources".to_string(), sources);
    out.insert("linked_issue".to_string(), json!(linked_issue));
    out.insert("body".to_string(), json!(body_text));

    out.insert("id".to_string(), json!(id));
    if let Some(act) = non_empty_json_str(record.get("action")) {
        out.insert("action".to_string(), json!(act));
    }
    if let Some(created_at) = non_empty_json_str(record.get("createdAt")) {
        out.insert("createdAt".to_string(), json!(created_at));
    }
    if let Some(updated_at) = non_empty_json_str(record.get("updatedAt")) {
        out.insert("updatedAt".to_string(), json!(updated_at));
    }
    if let Some(summary) = non_empty_json_str(record.get("summary")) {
        out.insert("summary".to_string(), json!(summary));
    }
    if let Some(title) = non_empty_json_str(record.get("title")) {
        out.insert("title".to_string(), json!(title));
    }
    if let Some(d) = record.get("data") {
        out.insert("data".to_string(), d.clone());
    }
    if let Some(h) = record.get("history") {
        out.insert("history".to_string(), h.clone());
    }
    Value::Object(out)
}

fn build_incident_record(
    id: &str,
    action: &str,
    body: &Value,
    existing_record: Option<&Value>,
    tracking: Option<&IncidentTrackingRecord>,
    now: &str,
    install_token: &str,
) -> Value {
    let sanitized_body = sanitize_incident_value(body, install_token, true, Some(id));
    let data = merge_incident_data(existing_record, &sanitized_body);
    let created_at = existing_record
        .and_then(|r| {
            non_empty_json_str(r.get("createdAt"))
                .or_else(|| non_empty_json_str(r.get("updatedAt")))
        })
        .unwrap_or(now)
        .to_string();
    let mut history = existing_record
        .and_then(|r| r.get("history"))
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_else(|| {
            let mut seeded = Vec::new();
            if let Some(prev) = existing_record
                && let Some(prev_action) = non_empty_json_str(prev.get("action"))
            {
                seeded.push(json!({
                    "action": prev_action,
                    "updatedAt": non_empty_json_str(prev.get("updatedAt")).unwrap_or(now),
                    "data": prev.get("data").cloned().unwrap_or_else(|| json!({})),
                }));
            }
            seeded
        });
    history.push(json!({
        "action": action,
        "updatedAt": now,
        "data": sanitized_body,
    }));
    if history.len() > MAX_HISTORY_ENTRIES {
        let excess = history.len() - MAX_HISTORY_ENTRIES;
        history.drain(..excess);
    }

    let mut obj = Map::new();
    obj.insert("id".to_string(), json!(id));
    obj.insert("draft_id".to_string(), json!(id));
    obj.insert("action".to_string(), json!(action));
    obj.insert("createdAt".to_string(), json!(created_at));
    obj.insert("updatedAt".to_string(), json!(now));
    if let Some(prev_aliases) = existing_record.and_then(|r| r.get("aliases")) {
        obj.insert("aliases".to_string(), prev_aliases.clone());
    }
    if let Some(prev_count) = existing_record
        .and_then(|r| r.get("unique_occurrence_count"))
        .and_then(Value::as_u64)
    {
        obj.insert("unique_occurrence_count".to_string(), json!(prev_count));
    }
    if let Some(summary) = non_empty_json_str(data.get("summary")) {
        obj.insert("summary".to_string(), json!(summary));
    }
    if let Some(title) = non_empty_json_str(data.get("title")) {
        obj.insert("title".to_string(), json!(title));
    }
    obj.insert("data".to_string(), data);
    obj.insert("history".to_string(), Value::Array(history));
    project_af_incident_draft(id, &Value::Object(obj), tracking)
}

fn upsert_incident_list_entry(incidents: &mut Vec<Value>, id: &str, record: &Value) {
    if let Some(pos) = incidents
        .iter()
        .position(|item| incident_entry_id(item) == Some(id))
    {
        incidents[pos] = record.clone();
    } else {
        incidents.push(record.clone());
    }
}

fn incident_publish_supported() -> bool {
    matches!(
        crate::capability::misc::AF_INCIDENT_PUBLISH_STATE,
        crate::capability::State::Available
    )
}

fn normalize_incidents_store(mut val: Value) -> Value {
    let Some(obj) = val.as_object_mut() else {
        return empty_incidents_store();
    };
    if !obj.get("drafts").is_some_and(Value::is_object) {
        obj.insert("drafts".to_string(), json!({}));
    }
    if !obj.get("incidents").is_some_and(Value::is_array) {
        obj.insert("incidents".to_string(), json!([]));
    }
    if !obj.get("tracking").is_some_and(Value::is_object) {
        obj.insert("tracking".to_string(), json!({}));
    }
    if !obj.get("approvals").is_some_and(Value::is_object) {
        obj.insert("approvals".to_string(), json!({}));
    }
    if !obj.get("publishConfig").is_some_and(Value::is_object) {
        obj.insert(
            "publishConfig".to_string(),
            serde_json::to_value(IncidentPublishConfig::default()).unwrap_or_else(|_| json!({})),
        );
    }
    if !obj.get("dispatchLedger").is_some_and(Value::is_object) {
        obj.insert(
            "dispatchLedger".to_string(),
            serde_json::to_value(IncidentDispatchLedger::default()).unwrap_or_else(|_| json!({})),
        );
    }
    if !obj.get("signalsLedger").is_some_and(Value::is_object) {
        obj.insert("signalsLedger".to_string(), json!({}));
    }
    obj.insert(
        "publishSupported".to_string(),
        json!(incident_publish_supported()),
    );
    let draft_entries: Vec<(String, Value)> = obj
        .get("drafts")
        .and_then(Value::as_object)
        .map(|drafts| drafts.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default();
    if let Some(incidents) = obj.get_mut("incidents").and_then(Value::as_array_mut) {
        for (draft_id, draft_val) in draft_entries {
            if !incidents
                .iter()
                .any(|item| incident_entry_id(item) == Some(draft_id.as_str()))
            {
                incidents.push(draft_val);
            }
        }
    }
    val
}

fn empty_incidents_store() -> Value {
    json!({
        "incidents": [],
        "drafts": {},
        "tracking": {},
        "approvals": {},
        "publishConfig": IncidentPublishConfig::default(),
        "dispatchLedger": IncidentDispatchLedger::default(),
        "signalsLedger": {},
        "publishSupported": incident_publish_supported(),
    })
}

fn read_json_object_file_strict(
    path: &Path,
    error_code: &'static str,
) -> Result<Value, IncidentHttpError> {
    match fs::read_to_string(path) {
        Ok(raw) => {
            let val = serde_json::from_str::<Value>(&raw).map_err(|err| {
                IncidentHttpError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    error_code,
                    format!("Corrupt JSON in {}: {err}", path.display()),
                )
            })?;
            if !val.is_object() {
                return Err(IncidentHttpError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    error_code,
                    format!("Expected JSON object in {}", path.display()),
                ));
            }
            Ok(val)
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(json!({})),
        Err(err) => Err(IncidentHttpError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            error_code,
            format!("Failed to read {}: {err}", path.display()),
        )),
    }
}

pub(crate) fn load_incidents_store_strict(data_dir: &Path) -> Result<Value, IncidentHttpError> {
    let path = data_dir.join("af-incidents.json");
    match fs::read_to_string(&path) {
        Ok(raw) => {
            let val = serde_json::from_str::<Value>(&raw).map_err(|err| {
                IncidentHttpError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "incidents_store_corrupt",
                    format!("Corrupt incidents store JSON: {err}"),
                )
            })?;
            if !val.is_object() {
                return Err(IncidentHttpError::new(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "incidents_store_corrupt",
                    "Incidents store root must be a JSON object",
                ));
            }
            Ok(normalize_incidents_store(val))
        }
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(empty_incidents_store()),
        Err(err) => Err(IncidentHttpError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "incidents_store_read_failed",
            format!("Failed to read incidents store: {err}"),
        )),
    }
}

#[cfg(test)]
pub(crate) fn read_incidents_store(data_dir: &Path) -> Value {
    load_incidents_store_strict(data_dir).unwrap_or_else(|_| empty_incidents_store())
}

pub(crate) async fn foreign_incident_ids(
    db: &Arc<DeskDb>,
    scope: RecallProjectScope,
    store: Value,
) -> Result<BTreeSet<String>, IncidentHttpError> {
    if !scope.is_restricted() {
        return Ok(BTreeSet::new());
    }
    run_db(db, move |db| {
        let aliases = Registry::aliases(db)?;
        incidents_naming_foreign_owner(&ForeignOwners::new(db, &aliases, &scope), &store)
    })
    .await
    .map_err(|err| {
        IncidentHttpError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "incidents_scope_check_failed",
            format!("Failed to check the incident projects: {err}"),
        )
    })
}

fn incidents_naming_foreign_owner(
    owners: &ForeignOwners<'_>,
    store: &Value,
) -> Result<BTreeSet<String>, DbError> {
    let mut ids = BTreeSet::new();
    for section in ["drafts", "tracking"] {
        for (id, record) in store[section].as_object().into_iter().flatten() {
            if owners.named_in(record)? {
                ids.insert(id.clone());
            }
        }
    }
    for record in store["incidents"].as_array().into_iter().flatten() {
        if let Some(id) = incident_entry_id(record)
            && owners.named_in(record)?
        {
            ids.insert(id.to_string());
        }
    }
    Ok(ids)
}

fn remove_incidents(store: &mut Value, ids: &BTreeSet<String>) {
    if ids.is_empty() {
        return;
    }
    let is_hidden = |id: Option<&str>| id.is_some_and(|id| ids.contains(id));
    for section in ["drafts", "tracking"] {
        if let Some(records) = store.get_mut(section).and_then(Value::as_object_mut) {
            records.retain(|id, _| !ids.contains(id));
        }
    }
    if let Some(records) = store.get_mut("incidents").and_then(Value::as_array_mut) {
        records.retain(|record| !is_hidden(incident_entry_id(record)));
    }
    if let Some(approvals) = store.get_mut("approvals").and_then(Value::as_object_mut) {
        approvals.retain(|_, approval| !is_hidden(approval["draft_id"].as_str()));
    }
    let mut ledger = load_dispatch_ledger(store);
    let (hidden, visible): (Vec<_>, Vec<_>) = std::mem::take(&mut ledger.records)
        .into_iter()
        .partition(|record| ids.contains(&record.draft_id));
    for record in &hidden {
        ledger.delivery_keys.remove(&record.delivery_key);
    }
    ledger.records = visible;
    store["dispatchLedger"] = json!(ledger);
}

async fn load_visible_incidents_store(ctx: &Batch2Context<'_>) -> Result<Value, IncidentHttpError> {
    let mut store = load_incidents_store_strict(ctx.data_dir)?;
    let scope = crate::mobile_project_guard::actor_read_scope(ctx.actor);
    let hidden = foreign_incident_ids(ctx.db, scope, store.clone()).await?;
    remove_incidents(&mut store, &hidden);
    Ok(store)
}

fn build_incidents_overview_from_store(store: &Value) -> Value {
    let tracking_map = store
        .get("tracking")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut shareable_drafts = Vec::new();
    let mut private_drafts = Vec::new();
    let mut projected_incidents = Vec::new();
    let mut seen_ids = Vec::new();

    if let Some(drafts_obj) = store.get("drafts").and_then(Value::as_object) {
        for (id, raw) in drafts_obj {
            let trk = tracking_map
                .get(id)
                .and_then(|v| serde_json::from_value::<IncidentTrackingRecord>(v.clone()).ok());
            let projected = project_af_incident_draft(id, raw, trk.as_ref());
            if projected.get("visibility").and_then(Value::as_str) == Some("private") {
                private_drafts.push(projected.clone());
            } else {
                shareable_drafts.push(projected.clone());
            }
            projected_incidents.push(projected);
            seen_ids.push(id.clone());
        }
    }
    if let Some(inc_arr) = store.get("incidents").and_then(Value::as_array) {
        for raw in inc_arr {
            let Some(id) = incident_entry_id(raw) else {
                continue;
            };
            if seen_ids.iter().any(|s| s == id) {
                continue;
            }
            let trk = tracking_map
                .get(id)
                .and_then(|v| serde_json::from_value::<IncidentTrackingRecord>(v.clone()).ok());
            let projected = project_af_incident_draft(id, raw, trk.as_ref());
            if projected.get("visibility").and_then(Value::as_str) == Some("private") {
                private_drafts.push(projected.clone());
            } else {
                shareable_drafts.push(projected.clone());
            }
            projected_incidents.push(projected);
            seen_ids.push(id.to_string());
        }
    }

    let publish_config = load_publish_config(store);
    let mut dispatch_ledger = load_dispatch_ledger(store);
    if dispatch_ledger.records.len() > MAX_DISPATCH_RECORDS {
        let excess = dispatch_ledger.records.len() - MAX_DISPATCH_RECORDS;
        dispatch_ledger.records.drain(..excess);
        dispatch_ledger.dropped_count = dispatch_ledger.dropped_count.saturating_add(excess as u64);
    }
    prune_delivery_keys(&mut dispatch_ledger, "");
    let approvals_by_id = load_approvals(store);
    let mut approvals_by_draft: BTreeMap<String, IncidentApprovalRecord> = BTreeMap::new();
    for appr in approvals_by_id.values() {
        if !matches!(appr.action.as_str(), "create" | "update" | "reopen") {
            continue;
        }
        let replace = match approvals_by_draft.get(&appr.draft_id) {
            None => true,
            Some(prev) => appr.approved_at >= prev.approved_at,
        };
        if replace {
            approvals_by_draft.insert(appr.draft_id.clone(), appr.clone());
        }
    }

    let mut normalized_tracking = Map::new();
    for (id, raw_trk) in &tracking_map {
        if let Ok(rec) = serde_json::from_value::<IncidentTrackingRecord>(raw_trk.clone())
            && let Ok(val) = serde_json::to_value(rec)
        {
            normalized_tracking.insert(id.clone(), val);
        }
    }

    json!({
        "drafts": shareable_drafts,
        "privateDrafts": private_drafts,
        "unobserved": [],
        "envOnly": [],
        "publishSupported": incident_publish_supported(),
        "publishConfig": publish_config,
        "dispatchLedger": dispatch_ledger,
        "approvals": approvals_by_draft,
        "approvalsById": approvals_by_id,
        "tracking": normalized_tracking,
        "diagnosticDrafts": [],
        "incidents": projected_incidents,
    })
}

fn persist_store(data_dir: &Path, store: &Value) -> Result<(), IncidentHttpError> {
    write_json_atomic(&data_dir.join("af-incidents.json"), store).map_err(|err| {
        IncidentHttpError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "incidents_store_write_failed",
            format!("Failed to persist incidents store: {err}"),
        )
    })
}

fn persist_store_with_token(
    data_dir: &Path,
    store: &mut Value,
    install_token: &str,
) -> Result<(), IncidentHttpError> {
    scrub_install_token_in_value(store, install_token);
    persist_store(data_dir, store)
}

fn persist_tracking_mirror(
    data_dir: &Path,
    id: &str,
    tracking_record: &IncidentTrackingRecord,
    draft_record: &Value,
) -> Result<(), IncidentHttpError> {
    let path = data_dir.join("af-incidents-tracking.json");
    let mut trk = read_json_object_file_strict(&path, "incidents_tracking_corrupt")?;
    let mut entry = serde_json::to_value(tracking_record).unwrap_or_else(|_| json!({}));
    if let Some(entry_obj) = entry.as_object_mut() {
        entry_obj.insert("id".to_string(), json!(id));
        if let Some(data) = draft_record.get("data") {
            entry_obj.insert("data".to_string(), data.clone());
        }
    }
    if let Some(obj) = trk.as_object_mut() {
        obj.insert(id.to_string(), entry);
    }
    write_json_atomic(&path, &trk).map_err(|err| {
        IncidentHttpError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "incidents_tracking_write_failed",
            format!("Failed to persist incident tracking: {err}"),
        )
    })
}

fn load_tracking_record(store: &Value, id: &str, now: &str) -> IncidentTrackingRecord {
    store
        .get("tracking")
        .and_then(|t| t.get(id))
        .and_then(|v| serde_json::from_value::<IncidentTrackingRecord>(v.clone()).ok())
        .unwrap_or_else(|| IncidentTrackingRecord::new(id, now))
}

fn store_tracking_record(store: &mut Value, id: &str, tracking: &IncidentTrackingRecord) {
    if let Some(map) = store.get_mut("tracking").and_then(Value::as_object_mut)
        && let Ok(val) = serde_json::to_value(tracking)
    {
        map.insert(id.to_string(), val);
    }
}

fn load_publish_config(store: &Value) -> IncidentPublishConfig {
    store
        .get("publishConfig")
        .and_then(|v| serde_json::from_value::<IncidentPublishConfig>(v.clone()).ok())
        .unwrap_or_default()
}

fn store_publish_config(store: &mut Value, cfg: &IncidentPublishConfig) {
    if let Some(obj) = store.as_object_mut()
        && let Ok(val) = serde_json::to_value(cfg)
    {
        obj.insert("publishConfig".to_string(), val);
    }
}

fn load_approvals(store: &Value) -> HashMap<String, IncidentApprovalRecord> {
    let mut out = HashMap::new();
    if let Some(map) = store.get("approvals").and_then(Value::as_object) {
        for (k, v) in map {
            if let Ok(rec) = serde_json::from_value::<IncidentApprovalRecord>(v.clone()) {
                out.insert(k.clone(), rec);
            }
        }
    }
    out
}

fn store_approval(store: &mut Value, approval: &IncidentApprovalRecord) {
    if let Some(map) = store.get_mut("approvals").and_then(Value::as_object_mut)
        && let Ok(val) = serde_json::to_value(approval)
    {
        map.insert(approval.approval_id.clone(), val);
        while map.len() > MAX_APPROVALS {
            let evict_key = map
                .iter()
                .filter(|(k, _)| k.as_str() != approval.approval_id.as_str())
                .min_by(|(_, a), (_, b)| {
                    let a_used = a.get("used").and_then(Value::as_bool).unwrap_or(false);
                    let b_used = b.get("used").and_then(Value::as_bool).unwrap_or(false);
                    let a_ts = a.get("approved_at").and_then(Value::as_str).unwrap_or("");
                    let b_ts = b.get("approved_at").and_then(Value::as_str).unwrap_or("");
                    (!a_used).cmp(&(!b_used)).then_with(|| a_ts.cmp(b_ts))
                })
                .map(|(k, _)| k.clone());
            match evict_key {
                Some(key) => {
                    map.remove(&key);
                }
                None => break,
            }
        }
    }
}

fn load_dispatch_ledger(store: &Value) -> IncidentDispatchLedger {
    store
        .get("dispatchLedger")
        .and_then(|v| serde_json::from_value::<IncidentDispatchLedger>(v.clone()).ok())
        .unwrap_or_default()
}

fn prune_delivery_keys(ledger: &mut IncidentDispatchLedger, keep_key: &str) {
    if ledger.delivery_keys.len() <= MAX_DELIVERY_KEYS {
        return;
    }
    let active_keys: std::collections::HashSet<&str> = ledger
        .records
        .iter()
        .map(|rec| rec.delivery_key.as_str())
        .collect();
    let stale_keys: Vec<String> = ledger
        .delivery_keys
        .keys()
        .filter(|k| k.as_str() != keep_key && !active_keys.contains(k.as_str()))
        .cloned()
        .collect();
    for key in stale_keys {
        if ledger.delivery_keys.len() <= MAX_DELIVERY_KEYS {
            break;
        }
        ledger.delivery_keys.remove(&key);
    }
    while ledger.delivery_keys.len() > MAX_DELIVERY_KEYS {
        let Some(first_key) = ledger
            .delivery_keys
            .keys()
            .find(|k| k.as_str() != keep_key)
            .cloned()
        else {
            break;
        };
        ledger.delivery_keys.remove(&first_key);
    }
}

fn load_signals_ledger(store: &Value) -> HashMap<String, SignalDedupEntry> {
    let mut out = HashMap::new();
    if let Some(map) = store.get("signalsLedger").and_then(Value::as_object) {
        for (k, v) in map {
            if let Ok(entry) = serde_json::from_value::<SignalDedupEntry>(v.clone()) {
                out.insert(k.clone(), entry);
            }
        }
    }
    out
}

fn store_signal_entry(store: &mut Value, key: &str, entry: &SignalDedupEntry) {
    if let Some(map) = store
        .get_mut("signalsLedger")
        .and_then(Value::as_object_mut)
        && let Ok(val) = serde_json::to_value(entry)
    {
        map.insert(key.to_string(), val);
        while map.len() > MAX_SIGNALS_LEDGER {
            let evict_key = map
                .iter()
                .filter(|(k, _)| k.as_str() != key)
                .min_by(|(_, a), (_, b)| {
                    let a_ts = a.get("recordedAt").and_then(Value::as_str).unwrap_or("");
                    let b_ts = b.get("recordedAt").and_then(Value::as_str).unwrap_or("");
                    a_ts.cmp(b_ts)
                })
                .map(|(k, _)| k.clone());
            match evict_key {
                Some(old_key) => {
                    map.remove(&old_key);
                }
                None => break,
            }
        }
    }
}

fn oncall_plan_is_approved(data_dir: &Path, plan_id: &str) -> bool {
    let path = data_dir.join("oncall-repro").join("runs.json");
    let Ok(raw) = fs::read_to_string(path) else {
        return false;
    };
    let Ok(parsed) = serde_json::from_str::<Value>(&raw) else {
        return false;
    };
    parsed
        .get("runs")
        .and_then(Value::as_array)
        .is_some_and(|runs| {
            runs.iter().any(|run| {
                run.get("planId").and_then(Value::as_str) == Some(plan_id)
                    && run.get("approvalStatus").and_then(Value::as_str)
                        == Some("approved_for_sandbox")
            })
        })
}

fn canonical_publish_snapshot(draft: &Value, tracking: &IncidentTrackingRecord) -> String {
    let payload = json!({
        "id": incident_entry_id(draft).unwrap_or(&tracking.draft_id),
        "title": draft.get("title").or_else(|| draft.get("data").and_then(|d| d.get("title"))),
        "summary": draft.get("summary").or_else(|| draft.get("data").and_then(|d| d.get("summary"))),
        "body": draft.get("body").or_else(|| draft.get("data").and_then(|d| d.get("body"))),
        "linkedIssue": draft.get("linked_issue").or(tracking.issue_reference.issue_ref.as_deref().map(Value::from).as_ref()),
        "reproKey": tracking.reproduction.repro_key,
        "minimalInput": tracking.reproduction.minimal_input,
        "failedSha": tracking.reproduction.failed_sha,
        "expectedEffect": tracking.reproduction.expected_effect,
        "prUrl": tracking.pull_request.url,
        "mergeSha": tracking.pull_request.merge_sha,
        "lastReopenDecision": tracking.last_reopen_decision,
        "reopenProposal": tracking.reopen_proposal,
    });
    let serialized = serde_json::to_string(&payload).unwrap_or_default();
    redact_text_secrets_untruncated_json(&serialized)
}

fn compute_body_sha256(snapshot: &str) -> String {
    sha256_hex(snapshot.as_bytes())
}

fn extract_signal_dedup_key(body: &Value) -> Option<String> {
    for key in [
        "webhookDeliveryId",
        "deliveryId",
        "signalId",
        "idempotencyKey",
        "occurrenceId",
    ] {
        if let Some(raw) = non_empty_json_str(body.get(key)) {
            return Some(format!("{key}:{raw}"));
        }
    }
    None
}

fn is_inactive_signal(body: &Value) -> bool {
    if body.get("inactive").and_then(Value::as_bool) == Some(true) {
        return true;
    }
    if body.get("signalActive").and_then(Value::as_bool) == Some(false) {
        return true;
    }
    for key in ["connectorState", "sourceState", "signalState"] {
        if let Some(state) = non_empty_json_str(body.get(key))
            && matches!(
                state.to_ascii_lowercase().as_str(),
                "paused" | "inactive" | "disabled"
            )
        {
            return true;
        }
    }
    false
}

fn is_offline_request(body: &Value) -> bool {
    if body.get("offline").and_then(Value::as_bool) == Some(true) {
        return true;
    }
    for key in ["transportState", "networkState"] {
        if let Some(state) = non_empty_json_str(body.get(key))
            && state.eq_ignore_ascii_case("offline")
        {
            return true;
        }
    }
    false
}

fn resolve_target_repo(body: &Value, draft: Option<&Value>) -> Result<String, IncidentHttpError> {
    if let Some(raw) = non_empty_json_str(body.get("targetRepo"))
        .or_else(|| non_empty_json_str(body.get("target_repo")))
    {
        if !is_valid_repo_slug(raw) {
            return Err(IncidentHttpError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "targetRepo must have form <owner>/<repo>",
            ));
        }
        return Ok(raw.to_string());
    }
    let owner_repo = draft
        .and_then(|d| {
            non_empty_json_str(d.get("owner_repo")).or_else(|| {
                d.get("data")
                    .and_then(|v| non_empty_json_str(v.get("ownerRepo")))
            })
        })
        .unwrap_or("desk");
    if owner_repo == "core" {
        Ok("chonamdoo/agentflow-core".to_string())
    } else {
        Ok("chonamdoo/agentflow-desk".to_string())
    }
}

fn resolve_issue_number(
    action: &str,
    body: &Value,
    draft: Option<&Value>,
    tracking: &IncidentTrackingRecord,
) -> Option<u64> {
    if action == "create" {
        return None;
    }
    body.get("issueNumber")
        .or_else(|| body.get("issue_number"))
        .and_then(Value::as_u64)
        .filter(|&n| n > 0)
        .or_else(|| {
            tracking
                .issue_reference
                .issue_ref
                .as_deref()
                .and_then(parse_issue_number_from_ref)
        })
        .or_else(|| {
            draft
                .and_then(|d| non_empty_json_str(d.get("linked_issue")))
                .and_then(parse_issue_number_from_ref)
        })
}

fn merge_extra_fields(base: Value, extra: Value) -> Value {
    let mut out = match base {
        Value::Object(map) => map,
        _ => Map::new(),
    };
    if let Value::Object(extra_map) = extra {
        for (k, v) in extra_map {
            out.entry(k).or_insert(v);
        }
    }
    Value::Object(out)
}

struct ReproductionFieldCtx<'a> {
    data_dir: &'a Path,
    actor: &'a str,
    host_mode: HostMode,
    body: &'a Value,
    now: &'a str,
}

fn apply_reproduction_fields(
    ctx: &ReproductionFieldCtx<'_>,
    repro_val: &Value,
    tracking: &mut IncidentTrackingRecord,
    approvals: &mut HashMap<String, IncidentApprovalRecord>,
) -> Result<(), IncidentHttpError> {
    let data_dir = ctx.data_dir;
    let actor = ctx.actor;
    let host_mode = ctx.host_mode;
    let body = ctx.body;
    let now = ctx.now;
    let Some(obj) = repro_val.as_object() else {
        return Err(IncidentHttpError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "reproduction must be a JSON object",
        ));
    };

    if let Some(cond) = obj.get("condition").and_then(Value::as_str) {
        tracking.reproduction.condition = redact_string_bounded(cond, 1000);
    }

    if let Some(repro_key) =
        non_empty_json_str(obj.get("reproKey")).or_else(|| non_empty_json_str(obj.get("repro_key")))
    {
        if !is_valid_incident_id(repro_key) {
            return Err(IncidentHttpError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "reproKey must be a safe identifier (1..=128 chars)",
            ));
        }
        tracking.reproduction.repro_key = Some(repro_key.to_string());
    }

    if let Some(minimal_input) = obj.get("minimalInput").or_else(|| obj.get("minimal_input"))
        && !minimal_input.is_null()
    {
        tracking.reproduction.minimal_input = Some(redact_value(minimal_input));
    }

    let incoming_failed_sha = non_empty_json_str(obj.get("failedSha"))
        .or_else(|| non_empty_json_str(obj.get("failed_sha")))
        .or_else(|| non_empty_json_str(obj.get("baseSha")))
        .or_else(|| non_empty_json_str(obj.get("base_sha")));
    if let Some(sha) = incoming_failed_sha {
        if !is_valid_hex_sha(sha) {
            return Err(IncidentHttpError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "failedSha/baseSha must be a 7-64 character hex SHA",
            ));
        }
        tracking.reproduction.failed_sha = Some(sha.to_string());
        tracking.reproduction.base_sha = Some(sha.to_string());
    }

    if let Some(expected_effect) = non_empty_json_str(obj.get("expectedEffect"))
        .or_else(|| non_empty_json_str(obj.get("expected_effect")))
    {
        tracking.reproduction.expected_effect = Some(redact_string_bounded(expected_effect, 1000));
    }

    if let Some(test_name) = non_empty_json_str(obj.get("baseFailedTest"))
        .or_else(|| non_empty_json_str(obj.get("base_failed_test")))
    {
        tracking.reproduction.base_failed_test = Some(redact_string_bounded(test_name, 512));
    }

    if let Some(platform) = non_empty_json_str(obj.get("platform")) {
        tracking.reproduction.platform = Some(normalize_platform(platform)?);
    }

    if let Some(provider) = non_empty_json_str(obj.get("provider")) {
        tracking.reproduction.provider = Some(normalize_provider(provider)?);
    }

    if let Some(plan_id) = non_empty_json_str(obj.get("reproPlanId"))
        .or_else(|| non_empty_json_str(obj.get("repro_plan_id")))
    {
        if !is_valid_incident_id(plan_id) {
            return Err(IncidentHttpError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "reproPlanId must be a safe identifier",
            ));
        }
        tracking.reproduction.repro_plan_id = Some(plan_id.to_string());
    }

    if let Some(count) = obj
        .get("sideEffectCount")
        .or_else(|| obj.get("side_effect_count"))
        .and_then(Value::as_u64)
    {
        tracking.reproduction.side_effect_count = count;
    }

    if obj.get("reproExecuted").and_then(Value::as_bool) == Some(true) {
        if host_mode == HostMode::BootHold {
            return Err(IncidentHttpError::with_extra(
                StatusCode::CONFLICT,
                "host_boot_hold",
                "Host is in boot-hold mode; reproduction execution is blocked.",
                json!({ "realWorkCreated": false, "sideEffectCount": 0 }),
            ));
        }
        if !is_owner_approval_actor(actor) {
            return Err(IncidentHttpError::with_extra(
                StatusCode::FORBIDDEN,
                "owner_approval_required",
                "Only an owner session may execute or confirm sandbox reproduction.",
                json!({ "realWorkCreated": false, "sideEffectCount": 0 }),
            ));
        }
        if is_oncall_repro_disabled() || is_inactive_signal(body) {
            return Err(IncidentHttpError::with_extra(
                StatusCode::CONFLICT,
                "repro_execution_inactive",
                "Reproduction execution is blocked while inactive or AFDESK_B_OFF=1.",
                json!({ "realWorkCreated": false, "sideEffectCount": 0 }),
            ));
        }
        if is_offline_request(body) {
            return Err(IncidentHttpError::with_extra(
                StatusCode::SERVICE_UNAVAILABLE,
                "repro_execution_offline",
                "Reproduction execution cannot run while offline.",
                json!({ "realWorkCreated": false, "sideEffectCount": 0 }),
            ));
        }
        let approval_id = non_empty_json_str(obj.get("reproApprovalId"))
            .or_else(|| non_empty_json_str(obj.get("repro_approval_id")))
            .or_else(|| non_empty_json_str(body.get("approvalId")));
        let plan_approved = tracking
            .reproduction
            .repro_plan_id
            .as_deref()
            .is_some_and(|pid| oncall_plan_is_approved(data_dir, pid));
        let explicit_approval_ok = if let Some(aid) = approval_id {
            approvals.get(aid).is_some_and(|rec| {
                rec.draft_id == tracking.draft_id && rec.action == "repro_execute" && !rec.used
            })
        } else {
            false
        };
        if !plan_approved && !explicit_approval_ok {
            return Err(IncidentHttpError::with_extra(
                StatusCode::FORBIDDEN,
                "repro_execution_requires_approval",
                "Reproduction execution requires explicit prior approval separate from plan authoring.",
                json!({ "realWorkCreated": false, "sideEffectCount": 0 }),
            ));
        }
        if let Some(aid) = approval_id
            && explicit_approval_ok
            && let Some(rec) = approvals.get_mut(aid)
        {
            rec.used = true;
            tracking.reproduction.repro_approval_id = Some(aid.to_string());
        }
        tracking.reproduction.repro_execution_approved = true;
        tracking.reproduction.plan_authored_only = false;
        tracking.reproduction.repro_executed = true;
        tracking.reproduction.repro_execution_count = tracking
            .reproduction
            .repro_execution_count
            .saturating_add(1);
    }

    if let Some(status_raw) = non_empty_json_str(obj.get("status")) {
        if !matches!(status_raw, "unreproduced" | "reproduced") {
            return Err(IncidentHttpError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "reproduction.status must be 'unreproduced' or 'reproduced'",
            ));
        }
        if status_raw == "reproduced" && !tracking.reproduction.repro_executed {
            return Err(IncidentHttpError::with_extra(
                StatusCode::FORBIDDEN,
                "repro_execution_requires_approval",
                "Marking reproduction as reproduced requires approved reproduction execution.",
                json!({ "realWorkCreated": false, "sideEffectCount": 0 }),
            ));
        }
        tracking.reproduction.status = status_raw.to_string();
    }

    if let Some(replay_val) = obj
        .get("crossScreenReplay")
        .or_else(|| obj.get("cross_screen_replay"))
        && !replay_val.is_null()
    {
        let Some(replay_obj) = replay_val.as_object() else {
            return Err(IncidentHttpError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "crossScreenReplay must be an object",
            ));
        };
        let screen = non_empty_json_str(replay_obj.get("screen")).ok_or_else(|| {
            IncidentHttpError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "crossScreenReplay.screen is required",
            )
        })?;
        let platform_raw = non_empty_json_str(replay_obj.get("platform")).ok_or_else(|| {
            IncidentHttpError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "crossScreenReplay.platform is required",
            )
        })?;
        let platform = normalize_platform(platform_raw)?;
        let provider = match non_empty_json_str(replay_obj.get("provider")) {
            Some(p) => Some(normalize_provider(p)?),
            None => None,
        };
        let replay_key = non_empty_json_str(replay_obj.get("reproKey"))
            .or(tracking.reproduction.repro_key.as_deref())
            .ok_or_else(|| {
                IncidentHttpError::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "crossScreenReplay requires reproKey",
                )
            })?;
        if let Some(existing_key) = tracking.reproduction.repro_key.as_deref()
            && existing_key != replay_key
        {
            return Err(IncidentHttpError::new(
                StatusCode::CONFLICT,
                "repro_key_mismatch",
                "crossScreenReplay.reproKey does not match tracked reproduction.reproKey",
            ));
        }
        let reproduced = replay_obj
            .get("reproduced")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let side_effect_count = replay_obj
            .get("sideEffectCount")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let minimal_input = replay_obj
            .get("minimalInput")
            .filter(|v| !v.is_null())
            .map(redact_value)
            .or_else(|| tracking.reproduction.minimal_input.clone());
        tracking
            .reproduction
            .cross_screen_replays
            .push(CrossScreenReplayRecord {
                screen: redact_string_bounded(screen, 128),
                platform,
                provider,
                repro_key: replay_key.to_string(),
                minimal_input,
                reproduced,
                side_effect_count,
                observed_at: now.to_string(),
            });
        if tracking.reproduction.cross_screen_replays.len() > MAX_CROSS_SCREEN_REPLAYS {
            let excess =
                tracking.reproduction.cross_screen_replays.len() - MAX_CROSS_SCREEN_REPLAYS;
            tracking.reproduction.cross_screen_replays.drain(..excess);
        }
    }

    Ok(())
}

fn apply_rollout_fields(
    rollout_obj: &Map<String, Value>,
    rollout: &mut IncidentRolloutRecord,
    now: &str,
) -> Result<(), IncidentHttpError> {
    if let Some(deployed) = rollout_obj.get("deployed").and_then(Value::as_bool) {
        rollout.deployed = deployed;
    }
    if let Some(v) = non_empty_json_str(rollout_obj.get("buildVersion")) {
        rollout.build_version = Some(redact_string_bounded(v, 64));
    }
    if let Some(sha) = non_empty_json_str(rollout_obj.get("buildSha256")) {
        if !is_valid_sha256(sha) {
            return Err(IncidentHttpError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "rollout.buildSha256 must be a 64-character hex SHA-256",
            ));
        }
        rollout.build_sha256 = Some(sha.to_string());
    }
    if let Some(v) = non_empty_json_str(rollout_obj.get("kitVersion")) {
        rollout.kit_version = Some(redact_string_bounded(v, 64));
    }
    if let Some(sha) = non_empty_json_str(rollout_obj.get("kitSha256")) {
        if !is_valid_sha256(sha) {
            return Err(IncidentHttpError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "rollout.kitSha256 must be a 64-character hex SHA-256",
            ));
        }
        rollout.kit_sha256 = Some(sha.to_string());
    }
    if let Some(v) = non_empty_json_str(rollout_obj.get("deskVersion")) {
        rollout.desk_version = Some(redact_string_bounded(v, 64));
    }
    if let Some(sha) = non_empty_json_str(rollout_obj.get("deskSha256")) {
        if !is_valid_sha256(sha) {
            return Err(IncidentHttpError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "rollout.deskSha256 must be a 64-character hex SHA-256",
            ));
        }
        rollout.desk_sha256 = Some(sha.to_string());
    }
    if let Some(pv) = rollout_obj
        .get("provenanceVerified")
        .and_then(Value::as_bool)
    {
        rollout.provenance_verified = pv;
    }
    if let Some(sample_id) = non_empty_json_str(rollout_obj.get("sampleId")) {
        rollout.sample_id = Some(redact_string_bounded(sample_id, 128));
    }
    if let Some(obs) = non_empty_json_str(rollout_obj.get("observedBuildRef")) {
        rollout.observed_build_ref = Some(redact_string_bounded(obs, 128));
    }
    if let Some(premise) = rollout_obj
        .get("contractPremiseObserved")
        .and_then(Value::as_bool)
    {
        rollout.contract_premise_observed = premise;
    }
    if let Some(normal) = rollout_obj
        .get("normalResultConfirmed")
        .and_then(Value::as_bool)
    {
        rollout.normal_result_confirmed = normal;
    }
    if has_valid_rollout_evidence(rollout) && rollout.verified_at.is_none() {
        rollout.verified_at = Some(now.to_string());
        rollout.deployed = true;
    }
    Ok(())
}

fn apply_pull_request_fields(
    pr_obj: &Map<String, Value>,
    pr: &mut IncidentPullRequestRecord,
) -> Result<(), IncidentHttpError> {
    let was_merged = pr.merged;
    let prev_merge_sha = pr.merge_sha.clone();
    if let Some(policy_ref) = non_empty_json_str(pr_obj.get("approvalPolicyRef"))
        && policy_ref != DEFAULT_APPROVAL_POLICY_REF
    {
        return Err(IncidentHttpError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "pullRequest.approvalPolicyRef must equal chonamdoo/agentflow-core#153",
        ));
    }
    pr.approval_policy_ref = DEFAULT_APPROVAL_POLICY_REF.to_string();
    if let Some(url) = non_empty_json_str(pr_obj.get("url")) {
        if !is_valid_pr_url(url) {
            return Err(IncidentHttpError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "pullRequest.url must be https://github.com/<owner>/<repo>/pull/<number>",
            ));
        }
        pr.url = Some(url.to_string());
    }
    if let Some(author) = non_empty_json_str(pr_obj.get("author")) {
        pr.author = Some(redact_string_bounded(author, 80));
    }
    if let Some(head_sha) = non_empty_json_str(pr_obj.get("headSha")) {
        if !is_valid_hex_sha(head_sha) {
            return Err(IncidentHttpError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "pullRequest.headSha must be a 7-64 character hex SHA",
            ));
        }
        pr.head_sha = Some(head_sha.to_string());
    }
    if let Some(approved) = pr_obj
        .get("creationApprovedByHuman")
        .and_then(Value::as_bool)
    {
        pr.creation_approved_by_human = approved;
    }
    if let Some(merge_sha) = non_empty_json_str(pr_obj.get("mergeSha")) {
        if !is_valid_hex_sha(merge_sha) {
            return Err(IncidentHttpError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "pullRequest.mergeSha must be a 7-64 character hex SHA",
            ));
        }
        if was_merged
            && prev_merge_sha
                .as_deref()
                .is_some_and(|prev| !prev.eq_ignore_ascii_case(merge_sha))
        {
            return Err(IncidentHttpError::with_extra(
                StatusCode::CONFLICT,
                "immutable_merge_history",
                "Cannot overwrite pullRequest.mergeSha once merged.",
                json!({ "sideEffectCount": 0 }),
            ));
        }
        pr.merge_sha = Some(merge_sha.to_string());
    }
    if let Some(merged) = pr_obj.get("merged").and_then(Value::as_bool) {
        if was_merged && !merged {
            return Err(IncidentHttpError::with_extra(
                StatusCode::CONFLICT,
                "immutable_merge_history",
                "Cannot unset pullRequest.merged once merged; record recurrence via evaluate-reopen.",
                json!({ "sideEffectCount": 0 }),
            ));
        }
        if merged && pr.merge_sha.is_none() {
            return Err(IncidentHttpError::new(
                StatusCode::BAD_REQUEST,
                "merge_sha_required",
                "pullRequest.mergeSha is required when marking pullRequest.merged=true",
            ));
        }
        pr.merged = merged;
    }
    Ok(())
}

fn parse_and_validate_repo_track(
    val: &Value,
    existing: Option<&IncidentRepoTrackRecord>,
    now: &str,
) -> Result<IncidentRepoTrackRecord, IncidentHttpError> {
    let Some(obj) = val.as_object() else {
        return Err(IncidentHttpError::new(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "coreTrack/deskTrack must be a JSON object",
        ));
    };
    let mut track = existing.cloned().unwrap_or_default();
    if let Some(issue_val) = obj.get("issueRef") {
        if issue_val.is_null() {
            track.issue_ref = None;
        } else if let Some(issue_ref) = non_empty_json_str(Some(issue_val)) {
            if !is_valid_issue_ref(issue_ref) {
                return Err(IncidentHttpError::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "coreTrack/deskTrack issueRef must have form <owner>/<repo>#<number>",
                ));
            }
            track.issue_ref = Some(issue_ref.to_string());
        }
    }
    if let Some(pr_val) = obj.get("pullRequest")
        && !pr_val.is_null()
    {
        let Some(pr_obj) = pr_val.as_object() else {
            return Err(IncidentHttpError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "coreTrack/deskTrack pullRequest must be a JSON object",
            ));
        };
        apply_pull_request_fields(pr_obj, &mut track.pull_request)?;
    } else {
        track.pull_request.approval_policy_ref = DEFAULT_APPROVAL_POLICY_REF.to_string();
    }
    if let Some(rollout_val) = obj.get("rollout")
        && !rollout_val.is_null()
    {
        let Some(rollout_obj) = rollout_val.as_object() else {
            return Err(IncidentHttpError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "coreTrack/deskTrack rollout must be a JSON object",
            ));
        };
        apply_rollout_fields(rollout_obj, &mut track.rollout, now)?;
    }
    Ok(track)
}

fn has_privileged_tracking_mutation(body: &Value) -> bool {
    [
        "issueClosure",
        "pullRequest",
        "independentReview",
        "rollout",
        "coreTrack",
        "deskTrack",
        "fixVerification",
        "postMergeReplay",
    ]
    .into_iter()
    .any(|key| body.get(key).is_some())
}

fn apply_tracking_update(
    data_dir: &Path,
    actor: &str,
    host_mode: HostMode,
    body: &Value,
    existing_tracking: &IncidentTrackingRecord,
    approvals: &mut HashMap<String, IncidentApprovalRecord>,
    now: &str,
) -> Result<IncidentTrackingRecord, IncidentHttpError> {
    if !is_owner_approval_actor(actor) && has_privileged_tracking_mutation(body) {
        return Err(IncidentHttpError::with_extra(
            StatusCode::FORBIDDEN,
            "owner_approval_required",
            "Only an owner session may update privileged C36 incident lifecycle fields.",
            json!({ "realWorkCreated": false, "sideEffectCount": 0 }),
        ));
    }

    let mut updated = existing_tracking.clone();
    let prev_head_sha = existing_tracking
        .effective_head_sha()
        .map(ToString::to_string);

    if let Some(assigned) = body.get("assigned").and_then(Value::as_bool) {
        updated.assigned = assigned;
        if assigned {
            updated.assigned_by = non_empty_json_str(body.get("assignedBy"))
                .map(|s| redact_string_bounded(s, 80))
                .or_else(|| Some(actor.to_string()));
            updated.assigned_at = Some(now.to_string());
        } else {
            updated.assigned_by = None;
            updated.assigned_at = None;
        }
    }

    if let Some(core_val) = body.get("coreTrack") {
        if core_val.is_null() {
            if updated
                .core_track
                .as_ref()
                .is_some_and(|track| track.pull_request.merged)
            {
                return Err(IncidentHttpError::new(
                    StatusCode::CONFLICT,
                    "immutable_merge_history",
                    "Merged coreTrack history cannot be cleared.",
                ));
            }
            updated.core_track = None;
        } else {
            updated.core_track = Some(parse_and_validate_repo_track(
                core_val,
                updated.core_track.as_ref(),
                now,
            )?);
        }
    }
    if let Some(desk_val) = body.get("deskTrack") {
        if desk_val.is_null() {
            if updated
                .desk_track
                .as_ref()
                .is_some_and(|track| track.pull_request.merged)
            {
                return Err(IncidentHttpError::new(
                    StatusCode::CONFLICT,
                    "immutable_merge_history",
                    "Merged deskTrack history cannot be cleared.",
                ));
            }
            updated.desk_track = None;
        } else {
            updated.desk_track = Some(parse_and_validate_repo_track(
                desk_val,
                updated.desk_track.as_ref(),
                now,
            )?);
        }
    }

    let repro_ctx = ReproductionFieldCtx {
        data_dir,
        actor,
        host_mode,
        body,
        now,
    };

    if let Some(repro_val) = body.get("reproduction")
        && !repro_val.is_null()
    {
        apply_reproduction_fields(&repro_ctx, repro_val, &mut updated, approvals)?;
    }

    let mut top_level_repro_patch = Map::new();
    for key in [
        "reproKey",
        "minimalInput",
        "failedSha",
        "expectedEffect",
        "platform",
        "provider",
        "reproPlanId",
    ] {
        if let Some(v) = body.get(key)
            && !v.is_null()
            && body.get("reproduction").is_none()
        {
            top_level_repro_patch.insert(key.to_string(), v.clone());
        }
    }
    if !top_level_repro_patch.is_empty() {
        apply_reproduction_fields(
            &repro_ctx,
            &Value::Object(top_level_repro_patch),
            &mut updated,
            approvals,
        )?;
    }

    if let Some(fix_val) = body.get("fixVerification")
        && !fix_val.is_null()
    {
        let Some(fix_obj) = fix_val.as_object() else {
            return Err(IncidentHttpError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "fixVerification must be a JSON object",
            ));
        };
        if let Some(fix_sha) = non_empty_json_str(fix_obj.get("fixSha")) {
            if !is_valid_hex_sha(fix_sha) {
                return Err(IncidentHttpError::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "fixVerification.fixSha must be a 7-64 character hex SHA",
                ));
            }
            updated.fix_verification.fix_sha = Some(fix_sha.to_string());
        }
        if let Some(fix_repro_key) = non_empty_json_str(fix_obj.get("reproKey")) {
            if let Some(existing_key) = updated.reproduction.repro_key.as_deref()
                && existing_key != fix_repro_key
            {
                return Err(IncidentHttpError::new(
                    StatusCode::CONFLICT,
                    "repro_key_mismatch",
                    "fixVerification.reproKey does not match reproduction.reproKey",
                ));
            }
            updated.fix_verification.repro_key = Some(fix_repro_key.to_string());
        }
        if let Some(passed) = fix_obj.get("sameTestPassed").and_then(Value::as_bool) {
            updated.fix_verification.same_test_passed = passed;
        }
        if let Some(ctrl) = fix_obj.get("normalControlPassed").and_then(Value::as_bool) {
            updated.fix_verification.normal_control_passed = ctrl;
        }
        if let Some(note) = fix_obj.get("normalControlNote").and_then(Value::as_str) {
            updated.fix_verification.normal_control_note = redact_string_bounded(note, 512);
        }
    }

    if let Some(pr_val) = body.get("pullRequest")
        && !pr_val.is_null()
    {
        let Some(pr_obj) = pr_val.as_object() else {
            return Err(IncidentHttpError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "pullRequest must be a JSON object",
            ));
        };
        apply_pull_request_fields(pr_obj, &mut updated.pull_request)?;
    }

    if let Some(issue_ref_val) = body.get("issueReference")
        && !issue_ref_val.is_null()
    {
        let Some(ref_obj) = issue_ref_val.as_object() else {
            return Err(IncidentHttpError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "issueReference must be a JSON object",
            ));
        };
        if let Some(issue_ref) = non_empty_json_str(ref_obj.get("issueRef")) {
            if !is_valid_issue_ref(issue_ref) {
                return Err(IncidentHttpError::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "issueRef must have form <owner>/<repo>#<number>",
                ));
            }
            updated.issue_reference.issue_ref = Some(issue_ref.to_string());
            updated.issue_reference.referenced_only = true;
        }
    }

    if let Some(closure_val) = body.get("issueClosure")
        && !closure_val.is_null()
    {
        let Some(closure_obj) = closure_val.as_object() else {
            return Err(IncidentHttpError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "issueClosure must be a JSON object",
            ));
        };
        if let Some(closed) = closure_obj.get("closed").and_then(Value::as_bool) {
            if closed {
                let closed_by =
                    non_empty_json_str(closure_obj.get("closedBy")).ok_or_else(|| {
                        IncidentHttpError::new(
                            StatusCode::BAD_REQUEST,
                            "closure_evidence_required",
                            "issueClosure.closedBy is required for actual issue closure",
                        )
                    })?;
                let evidence =
                    non_empty_json_str(closure_obj.get("closureEvidence")).ok_or_else(|| {
                        IncidentHttpError::new(
                            StatusCode::BAD_REQUEST,
                            "closure_evidence_required",
                            "issueClosure.closureEvidence is required for actual issue closure",
                        )
                    })?;
                updated.issue_closure.closed = true;
                updated.issue_closure.closed_by = Some(redact_string_bounded(closed_by, 80));
                updated.issue_closure.closure_evidence = Some(redact_string_bounded(evidence, 512));
                updated.issue_closure.closed_at = Some(now.to_string());
            } else if existing_tracking.issue_closure.closed {
                return Err(IncidentHttpError::with_extra(
                    StatusCode::CONFLICT,
                    "immutable_closure_history",
                    "Cannot unset issueClosure.closed once closed; use evaluate-reopen and approved reopen publish.",
                    json!({ "sideEffectCount": 0 }),
                ));
            }
        }
    }

    if let Some(rollout_val) = body.get("rollout")
        && !rollout_val.is_null()
    {
        let Some(rollout_obj) = rollout_val.as_object() else {
            return Err(IncidentHttpError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "rollout must be a JSON object",
            ));
        };
        apply_rollout_fields(rollout_obj, &mut updated.rollout, now)?;
    }

    let current_head_sha = updated.effective_head_sha().map(ToString::to_string);
    let mut head_invalidated_prior_review = false;
    if let Some(ref new_head) = current_head_sha {
        let head_moved = prev_head_sha
            .as_deref()
            .is_some_and(|old| !old.eq_ignore_ascii_case(new_head));
        let review_mismatched = updated
            .independent_review
            .reviewed_sha
            .as_deref()
            .is_some_and(|rev| !rev.eq_ignore_ascii_case(new_head));
        if (head_moved || review_mismatched) && updated.independent_review.verdict != "pending" {
            updated
                .independent_review
                .stale_review_history
                .push(StaleReviewEntry {
                    reviewer: updated.independent_review.reviewer.clone(),
                    verdict: updated.independent_review.verdict.clone(),
                    reviewed_sha: updated.independent_review.reviewed_sha.clone(),
                    invalidated_by_head_sha: new_head.clone(),
                    invalidated_at: now.to_string(),
                });
            if updated.independent_review.stale_review_history.len() > MAX_STALE_REVIEWS {
                let excess =
                    updated.independent_review.stale_review_history.len() - MAX_STALE_REVIEWS;
                updated
                    .independent_review
                    .stale_review_history
                    .drain(..excess);
            }
            updated.independent_review.verdict = "pending".to_string();
            updated.independent_review.stale = true;
            updated.independent_review.final_head_sha_matched = false;
            head_invalidated_prior_review = true;
        }
    }

    if let Some(review_val) = body.get("independentReview")
        && !review_val.is_null()
    {
        let Some(review_obj) = review_val.as_object() else {
            return Err(IncidentHttpError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "independentReview must be a JSON object",
            ));
        };
        let reviewer = match review_obj.get("reviewer") {
            Some(Value::Null) => None,
            Some(_) => {
                non_empty_json_str(review_obj.get("reviewer")).map(|s| redact_string_bounded(s, 80))
            }
            None => updated.independent_review.reviewer.clone(),
        };
        let verdict = non_empty_json_str(review_obj.get("verdict"))
            .unwrap_or(updated.independent_review.verdict.as_str())
            .to_string();
        if !matches!(
            verdict.as_str(),
            "pending" | "approved" | "changes_requested"
        ) {
            return Err(IncidentHttpError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "independentReview.verdict must be pending, approved, or changes_requested",
            ));
        }
        let reviewed_sha = match non_empty_json_str(review_obj.get("reviewedSha")) {
            Some(sha) => {
                if !is_valid_hex_sha(sha) {
                    return Err(IncidentHttpError::new(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        "independentReview.reviewedSha must be a 7-64 character hex SHA",
                    ));
                }
                Some(sha.to_string())
            }
            None => None,
        };
        if verdict == "approved" && reviewer.as_deref().is_none_or(|r| r.trim().is_empty()) {
            return Err(IncidentHttpError::with_extra(
                StatusCode::BAD_REQUEST,
                "reviewer_required",
                "independentReview.reviewer is required when verdict is approved.",
                json!({ "sideEffectCount": 0 }),
            ));
        }
        if matches!(verdict.as_str(), "approved" | "changes_requested") {
            let Some(ref rev_sha) = reviewed_sha else {
                return Err(IncidentHttpError::with_extra(
                    StatusCode::BAD_REQUEST,
                    "review_sha_required",
                    "independentReview.reviewedSha is required for approved or changes_requested verdicts.",
                    json!({ "sideEffectCount": 0 }),
                ));
            };
            if let Some(ref head_sha) = current_head_sha
                && !rev_sha.eq_ignore_ascii_case(head_sha)
            {
                return Err(IncidentHttpError::with_extra(
                    StatusCode::CONFLICT,
                    "stale_review_head_mismatch",
                    "Cannot attach review from an older SHA to a new HEAD.",
                    json!({
                        "reviewedSha": rev_sha,
                        "currentHeadSha": head_sha,
                        "sideEffectCount": 0,
                    }),
                ));
            }
        }
        updated.independent_review.reviewer = reviewer;
        updated.independent_review.verdict = verdict.clone();
        updated.independent_review.reviewed_sha = reviewed_sha;
        updated.independent_review.stale = verdict == "pending" && head_invalidated_prior_review;
    }

    if updated.independent_review.verdict == "approved"
        && let (Some(author), Some(rev)) = (
            updated.pull_request.author.as_deref(),
            updated.independent_review.reviewer.as_deref(),
        )
        && author.eq_ignore_ascii_case(rev)
    {
        return Err(IncidentHttpError::with_extra(
            StatusCode::CONFLICT,
            "self_review_forbidden",
            "PR author cannot approve their own review.",
            json!({ "sideEffectCount": 0 }),
        ));
    }

    if let Some(replay_val) = body.get("postMergeReplay")
        && !replay_val.is_null()
    {
        let Some(replay_obj) = replay_val.as_object() else {
            return Err(IncidentHttpError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "postMergeReplay must be a JSON object",
            ));
        };
        let main_sha = non_empty_json_str(replay_obj.get("mainSha")).ok_or_else(|| {
            IncidentHttpError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "postMergeReplay.mainSha is required",
            )
        })?;
        if !is_valid_hex_sha(main_sha) {
            return Err(IncidentHttpError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "postMergeReplay.mainSha must be a 7-64 character hex SHA",
            ));
        }
        let replay_key = non_empty_json_str(replay_obj.get("reproKey"))
            .map(ToString::to_string)
            .or_else(|| updated.reproduction.repro_key.clone());
        if let (Some(tracked_key), Some(incoming_key)) = (
            updated.reproduction.repro_key.as_deref(),
            replay_key.as_deref(),
        ) && tracked_key != incoming_key
        {
            return Err(IncidentHttpError::new(
                StatusCode::CONFLICT,
                "repro_key_mismatch",
                "postMergeReplay.reproKey does not match reproduction.reproKey",
            ));
        }
        let platform = match non_empty_json_str(replay_obj.get("platform")) {
            Some(p) => Some(normalize_platform(p)?),
            None => updated.reproduction.platform.clone(),
        };
        let provider = match non_empty_json_str(replay_obj.get("provider")) {
            Some(p) => Some(normalize_provider(p)?),
            None => updated.reproduction.provider.clone(),
        };
        let reproduced = replay_obj
            .get("reproduced")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let side_effect_count = replay_obj
            .get("sideEffectCount")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        let minimal_input = replay_obj
            .get("minimalInput")
            .filter(|v| !v.is_null())
            .map(redact_value)
            .or_else(|| updated.reproduction.minimal_input.clone());

        updated.post_merge_replay = Some(PostMergeReplayRecord {
            main_sha: main_sha.to_string(),
            repro_key: replay_key.clone(),
            minimal_input: minimal_input.clone(),
            reproduced,
            platform: platform.clone(),
            provider: provider.clone(),
            side_effect_count,
            verified_at: now.to_string(),
        });

        if reproduced && updated.pull_request.merged {
            let proposal = ReopenProposalRecord {
                proposed: true,
                decision: "reopen_with_approval".to_string(),
                requires_explicit_approval: true,
                auto_reopened: false,
                external_requests_sent: 0,
                original_issue_ref: updated.issue_reference.issue_ref.clone(),
                original_pr_url: updated.pull_request.url.clone(),
                merge_sha: updated.pull_request.merge_sha.clone(),
                repro_key: replay_key,
                minimal_input,
                failed_sha: updated.reproduction.failed_sha.clone(),
                recurrence_sha: Some(main_sha.to_string()),
                expected_effect: updated.reproduction.expected_effect.clone(),
                platform,
                provider,
                proposed_at: now.to_string(),
            };
            updated.last_reopen_decision = Some("reopen_with_approval".to_string());
            updated.reopen_proposal = Some(proposal.clone());
            updated.recurrence_history.push(proposal);
            if updated.recurrence_history.len() > MAX_RECURRENCE_HISTORY {
                let excess = updated.recurrence_history.len() - MAX_RECURRENCE_HISTORY;
                updated.recurrence_history.drain(..excess);
            }
        }
    }

    updated.updated_at = now.to_string();
    updated.refresh_lifecycle_summary();
    Ok(updated)
}

fn evaluate_reopen_decision(
    body: &Value,
    draft: Option<&Value>,
    tracking: &mut IncidentTrackingRecord,
    now: &str,
) -> Result<
    (
        String,
        IncidentRecurrenceProvenance,
        Option<ReopenProposalRecord>,
    ),
    IncidentHttpError,
> {
    let binary_version = non_empty_json_str(body.get("binaryVersion"))
        .or_else(|| non_empty_json_str(body.get("binary_version")))
        .unwrap_or("0.0.0-unknown")
        .to_string();

    let binary_sha256 = match non_empty_json_str(body.get("binarySha256"))
        .or_else(|| non_empty_json_str(body.get("binary_sha256")))
    {
        Some(sha) => {
            if !is_valid_sha256(sha) {
                return Err(IncidentHttpError::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "binarySha256 must be a 64-character hex SHA-256",
                ));
            }
            Some(sha.to_string())
        }
        None => None,
    };
    let kit_sha256 = match non_empty_json_str(body.get("kitSha256"))
        .or_else(|| non_empty_json_str(body.get("kit_sha256")))
    {
        Some(sha) => {
            if !is_valid_sha256(sha) {
                return Err(IncidentHttpError::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "kitSha256 must be a 64-character hex SHA-256",
                ));
            }
            Some(sha.to_string())
        }
        None => None,
    };
    let desk_sha256 = match non_empty_json_str(body.get("deskSha256"))
        .or_else(|| non_empty_json_str(body.get("desk_sha256")))
    {
        Some(sha) => {
            if !is_valid_sha256(sha) {
                return Err(IncidentHttpError::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "deskSha256 must be a 64-character hex SHA-256",
                ));
            }
            Some(sha.to_string())
        }
        None => None,
    };

    let recurrence_sha = match non_empty_json_str(body.get("recurrenceSha"))
        .or_else(|| non_empty_json_str(body.get("mainSha")))
    {
        Some(sha) => {
            if !is_valid_hex_sha(sha) {
                return Err(IncidentHttpError::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "recurrenceSha/mainSha must be a 7-64 character hex SHA",
                ));
            }
            Some(sha.to_string())
        }
        None => tracking
            .post_merge_replay
            .as_ref()
            .map(|r| r.main_sha.clone()),
    };

    let incoming_repro_key = non_empty_json_str(body.get("reproKey"))
        .or_else(|| non_empty_json_str(body.get("repro_key")))
        .map(ToString::to_string);
    let key_mismatch = match (
        tracking.reproduction.repro_key.as_deref(),
        incoming_repro_key.as_deref(),
    ) {
        (Some(tracked), Some(incoming)) => tracked != incoming,
        _ => false,
    };

    let same_contract_violation = body
        .get("sameContractViolation")
        .or_else(|| body.get("same_contract_violation"))
        .and_then(Value::as_bool)
        .unwrap_or(true)
        && !key_mismatch;

    let provenance_verified = body
        .get("provenanceVerified")
        .or_else(|| body.get("provenance_verified"))
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let binary_fix_included = body
        .get("binaryFixIncluded")
        .or_else(|| body.get("binary_fix_included"))
        .and_then(Value::as_bool);
    let kit_fix_included = body
        .get("kitFixIncluded")
        .or_else(|| body.get("kit_fix_included"))
        .and_then(Value::as_bool);
    let desk_fix_included = body
        .get("deskFixIncluded")
        .or_else(|| body.get("desk_fix_included"))
        .and_then(Value::as_bool);

    let main_replay_recurred = body.get("reproduced").and_then(Value::as_bool) == Some(true)
        && tracking.pull_request.merged
        && recurrence_sha.is_some();

    let fix_included = binary_fix_included == Some(true)
        || kit_fix_included == Some(true)
        || desk_fix_included == Some(true)
        || main_replay_recurred;

    let decision = if !provenance_verified {
        "needs_human_triage"
    } else if !same_contract_violation {
        "link_new_issue"
    } else if fix_included {
        "reopen_with_approval"
    } else {
        "aggregate_only"
    }
    .to_string();

    if decision == "aggregate_only" {
        tracking.late_old_kit_reports = tracking.late_old_kit_reports.saturating_add(1);
    }

    let platform = match non_empty_json_str(body.get("platform")) {
        Some(p) => Some(normalize_platform(p)?),
        None => tracking.reproduction.platform.clone(),
    };
    let provider = match non_empty_json_str(body.get("provider")) {
        Some(p) => Some(normalize_provider(p)?),
        None => tracking.reproduction.provider.clone(),
    };

    let original_issue_ref = tracking.issue_reference.issue_ref.clone().or_else(|| {
        draft
            .and_then(|d| non_empty_json_str(d.get("linked_issue")))
            .map(ToString::to_string)
    });

    let proposal = if decision == "reopen_with_approval" {
        let prop = ReopenProposalRecord {
            proposed: true,
            decision: decision.clone(),
            requires_explicit_approval: true,
            auto_reopened: false,
            external_requests_sent: 0,
            original_issue_ref,
            original_pr_url: tracking.pull_request.url.clone(),
            merge_sha: tracking.pull_request.merge_sha.clone(),
            repro_key: incoming_repro_key.or_else(|| tracking.reproduction.repro_key.clone()),
            minimal_input: body
                .get("minimalInput")
                .filter(|v| !v.is_null())
                .map(redact_value)
                .or_else(|| tracking.reproduction.minimal_input.clone()),
            failed_sha: tracking.reproduction.failed_sha.clone(),
            recurrence_sha,
            expected_effect: non_empty_json_str(body.get("expectedEffect"))
                .map(|s| redact_string_bounded(s, 1000))
                .or_else(|| tracking.reproduction.expected_effect.clone()),
            platform,
            provider,
            proposed_at: now.to_string(),
        };
        tracking.reopen_proposal = Some(prop.clone());
        tracking.recurrence_history.push(prop.clone());
        if tracking.recurrence_history.len() > MAX_RECURRENCE_HISTORY {
            let excess = tracking.recurrence_history.len() - MAX_RECURRENCE_HISTORY;
            tracking.recurrence_history.drain(..excess);
        }
        Some(prop)
    } else {
        None
    };

    tracking.last_reopen_decision = Some(decision.clone());
    tracking.updated_at = now.to_string();
    tracking.refresh_lifecycle_summary();

    let provenance = IncidentRecurrenceProvenance {
        binary_version,
        binary_sha256,
        kit_version: non_empty_json_str(body.get("kitVersion"))
            .or_else(|| non_empty_json_str(body.get("kit_version")))
            .map(ToString::to_string),
        kit_sha256,
        desk_version: non_empty_json_str(body.get("deskVersion"))
            .or_else(|| non_empty_json_str(body.get("desk_version")))
            .map(ToString::to_string),
        desk_sha256,
        provenance_verified,
        binary_fix_included,
        kit_fix_included,
        desk_fix_included,
        same_contract_violation,
    };

    Ok((decision, provenance, proposal))
}

#[cfg(test)]
pub(crate) fn execute_incident_action(
    data_dir: &Path,
    actor: &str,
    host_mode: HostMode,
    action: &str,
    body: &Value,
) -> Result<(StatusCode, Value), IncidentHttpError> {
    execute_incident_action_with_token(data_dir, actor, host_mode, action, body, "")
}

pub fn execute_incident_action_with_token(
    data_dir: &Path,
    actor: &str,
    host_mode: HostMode,
    action: &str,
    body: &Value,
    install_token: &str,
) -> Result<(StatusCode, Value), IncidentHttpError> {
    let (status, mut payload) =
        execute_incident_action_inner(data_dir, actor, host_mode, action, body, install_token)?;
    scrub_install_token_in_value(&mut payload, install_token);
    Ok((status, payload))
}

fn execute_incident_action_inner(
    data_dir: &Path,
    actor: &str,
    host_mode: HostMode,
    action: &str,
    body: &Value,
    install_token: &str,
) -> Result<(StatusCode, Value), IncidentHttpError> {
    if is_readonly_actor(actor) {
        return Err(IncidentHttpError::with_extra(
            StatusCode::FORBIDDEN,
            "readonly_forbidden",
            "Read-only actors cannot mutate incident records or trigger publish actions.",
            json!({
                "realWorkCreated": false,
                "sideEffectCount": 0,
                "external_requests_sent": 0,
            }),
        ));
    }

    let _guard = AF_INCIDENTS_LOCK
        .get_or_init(|| Mutex::new(()))
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner());

    let mut store = load_incidents_store_strict(data_dir)?;
    let now = now_iso();

    if action == "report" {
        if is_inactive_signal(body) {
            return Err(IncidentHttpError::with_extra(
                StatusCode::CONFLICT,
                "inactive_signal_ignored",
                "Inactive or paused incident signals do not create work.",
                json!({
                    "realWorkCreated": false,
                    "sideEffectCount": 0,
                    "external_requests_sent": 0,
                }),
            ));
        }
        let nested_repro = body.get("reproduction");
        let nested_repro_exec = nested_repro
            .and_then(|r| r.get("reproExecuted"))
            .and_then(Value::as_bool)
            == Some(true);
        let nested_repro_status_reproduced =
            nested_repro.and_then(|r| non_empty_json_str(r.get("status"))) == Some("reproduced");
        if body.get("executeRepro").and_then(Value::as_bool) == Some(true)
            || body.get("autoExecute").and_then(Value::as_bool) == Some(true)
            || nested_repro_exec
            || nested_repro_status_reproduced
        {
            return Err(IncidentHttpError::with_extra(
                StatusCode::FORBIDDEN,
                "repro_execution_requires_separate_approval",
                "Incident plan authoring is strictly separated from reproduction execution.",
                json!({
                    "realWorkCreated": false,
                    "sideEffectCount": 0,
                    "external_requests_sent": 0,
                }),
            ));
        }
        if let Some(signal_key) = extract_signal_dedup_key(body) {
            let mut signals = load_signals_ledger(&store);
            if let Some(existing_entry) = signals.get_mut(&signal_key) {
                existing_entry.seen_count = existing_entry.seen_count.saturating_add(1);
                let existing_id = existing_entry.draft_id.clone();
                let seen_count = existing_entry.seen_count;
                let updated_entry = existing_entry.clone();
                store_signal_entry(&mut store, &signal_key, &updated_entry);
                let existing_record = store
                    .get("drafts")
                    .and_then(|d| d.get(&existing_id))
                    .cloned()
                    .unwrap_or_else(|| json!({ "id": existing_id }));
                persist_store_with_token(data_dir, &mut store, install_token)?;
                return Ok((
                    StatusCode::OK,
                    json!({
                        "ok": true,
                        "id": existing_id,
                        "duplicate": true,
                        "seenCount": seen_count,
                        "realWorkCreated": false,
                        "sideEffectCount": 0,
                        "external_requests_sent": 0,
                        "record": existing_record,
                    }),
                ));
            }
        }
    }

    if matches!(action, "publish-config" | "approve" | "publish") {
        if host_mode == HostMode::BootHold {
            return Err(IncidentHttpError::with_extra(
                StatusCode::CONFLICT,
                "host_boot_hold",
                "Host is in boot-hold mode; incident publish operations are blocked.",
                json!({
                    "realWorkCreated": false,
                    "sideEffectCount": 0,
                    "external_requests_sent": 0,
                }),
            ));
        }
        if !is_owner_approval_actor(actor) {
            return Err(IncidentHttpError::with_extra(
                StatusCode::FORBIDDEN,
                "owner_approval_required",
                "Only a desktop owner or ssh-attach session may configure, approve, or publish incidents.",
                json!({
                    "realWorkCreated": false,
                    "sideEffectCount": 0,
                    "external_requests_sent": 0,
                }),
            ));
        }
    }

    if action == "publish-config" {
        let target_repo = resolve_target_repo(body, None)?;
        let writer_id = non_empty_json_str(body.get("writerId"))
            .or_else(|| non_empty_json_str(body.get("writer_id")))
            .unwrap_or("desk-local-writer");
        if !is_valid_incident_id(writer_id) {
            return Err(IncidentHttpError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "writerId must be a valid identifier",
            ));
        }
        let enable = body
            .get("enable")
            .or_else(|| body.get("enabled"))
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mut cfg = load_publish_config(&store);
        cfg.targets.insert(
            target_repo.clone(),
            TargetPublishConfig {
                enabled: enable,
                writer_id: writer_id.to_string(),
                authoritative_state_root: data_dir.display().to_string(),
                writer_registry_dir: None,
                allowed_fields: vec![
                    "reproKey".to_string(),
                    "failedSha".to_string(),
                    "expectedEffect".to_string(),
                    "issueRef".to_string(),
                ],
                max_pending_queue: 32,
                min_comment_interval_secs: 300,
            },
        );
        cfg.enabled = cfg.targets.values().any(|t| t.enabled);
        cfg.unattended_updates_enabled = false;
        store_publish_config(&mut store, &cfg);

        let (resolved_id, saw_id_key) = resolve_incident_id_from_body(body, install_token);
        let id = match (resolved_id, saw_id_key) {
            (Some(valid), _) => valid,
            (None, true) => {
                return Err(IncidentHttpError::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "Incident draftId/id is invalid",
                ));
            }
            (None, false) => new_uuid(),
        };
        let existing = store.get("drafts").and_then(|d| d.get(&id)).cloned();
        let existing_trk = store
            .get("tracking")
            .and_then(|t| t.get(&id))
            .and_then(|v| serde_json::from_value::<IncidentTrackingRecord>(v.clone()).ok());
        let record = build_incident_record(
            &id,
            action,
            body,
            existing.as_ref(),
            existing_trk.as_ref(),
            &now,
            install_token,
        );
        if existing.is_some() || saw_id_key {
            if let Some(drafts) = store.get_mut("drafts").and_then(Value::as_object_mut) {
                drafts.insert(id.clone(), record.clone());
            }
            if let Some(incidents) = store.get_mut("incidents").and_then(Value::as_array_mut) {
                upsert_incident_list_entry(incidents, &id, &record);
            }
        }
        persist_store_with_token(data_dir, &mut store, install_token)?;
        let cfg_val = serde_json::to_value(&cfg).unwrap_or_else(|_| json!({}));
        let payload = merge_extra_fields(
            cfg_val,
            json!({
                "ok": true,
                "id": id,
                "record": record,
                "publishConfig": cfg,
                "external_requests_sent": 0,
            }),
        );
        return Ok((StatusCode::OK, payload));
    }

    let (resolved_id, saw_id_key) = resolve_incident_id_from_body(body, install_token);
    let id = match (resolved_id, saw_id_key) {
        (Some(valid), _) => valid,
        (None, _) if action == "report" => new_uuid(),
        (None, true) => {
            return Err(IncidentHttpError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "Incident draftId/id is invalid",
            ));
        }
        (None, false) if action == "forward-diagnostic" => {
            match non_empty_json_str(body.get("diagnosticDraftId")) {
                Some(raw) => match parse_safe_incident_id(raw, install_token) {
                    Some(valid) => valid,
                    None => {
                        return Err(IncidentHttpError::new(
                            StatusCode::BAD_REQUEST,
                            "invalid_request",
                            "diagnosticDraftId is invalid",
                        ));
                    }
                },
                None => new_uuid(),
            }
        }
        (None, false) => {
            return Err(IncidentHttpError::new(
                StatusCode::BAD_REQUEST,
                "invalid_request",
                "draftId or id is required",
            ));
        }
    };

    let existing_from_drafts = store.get("drafts").and_then(|d| d.get(&id)).cloned();
    let existing_from_incidents =
        store
            .get("incidents")
            .and_then(Value::as_array)
            .and_then(|items| {
                items
                    .iter()
                    .find(|item| incident_entry_id(item) == Some(id.as_str()))
                    .cloned()
            });
    let existing = existing_from_drafts.or(existing_from_incidents);

    if matches!(action, "approve" | "publish") && existing.is_none() {
        return Err(IncidentHttpError::with_extra(
            StatusCode::NOT_FOUND,
            "draft_not_found",
            "Incident draft not found",
            json!({
                "realWorkCreated": false,
                "sideEffectCount": 0,
                "external_requests_sent": 0,
            }),
        ));
    }

    let mut tracking = load_tracking_record(&store, &id, &now);

    match action {
        "report" => {
            let mut approvals = load_approvals(&store);
            if body.get("reproduction").is_some()
                || body.get("reproKey").is_some()
                || body.get("minimalInput").is_some()
                || body.get("failedSha").is_some()
                || body.get("expectedEffect").is_some()
                || body.get("platform").is_some()
                || body.get("provider").is_some()
                || body.get("reproPlanId").is_some()
            {
                tracking = apply_tracking_update(
                    data_dir,
                    actor,
                    host_mode,
                    body,
                    &tracking,
                    &mut approvals,
                    &now,
                )?;
                tracking.reproduction.plan_authored_only = true;
                tracking.reproduction.repro_executed = false;
                tracking.refresh_lifecycle_summary();
            }
            let record = build_incident_record(
                &id,
                action,
                body,
                existing.as_ref(),
                Some(&tracking),
                &now,
                install_token,
            );
            if let Some(drafts) = store.get_mut("drafts").and_then(Value::as_object_mut) {
                drafts.insert(id.clone(), record.clone());
            }
            if let Some(incidents) = store.get_mut("incidents").and_then(Value::as_array_mut) {
                upsert_incident_list_entry(incidents, &id, &record);
            }
            store_tracking_record(&mut store, &id, &tracking);
            if let Some(signal_key) = extract_signal_dedup_key(body) {
                store_signal_entry(
                    &mut store,
                    &signal_key,
                    &SignalDedupEntry {
                        draft_id: id.clone(),
                        recorded_at: now.clone(),
                        seen_count: 1,
                    },
                );
            }
            persist_store_with_token(data_dir, &mut store, install_token)?;
            persist_tracking_mirror(data_dir, &id, &tracking, &record)?;
            Ok((
                StatusCode::OK,
                json!({
                    "ok": true,
                    "id": id,
                    "duplicate": false,
                    "planAuthoredOnly": true,
                    "reproExecuted": false,
                    "realWorkCreated": false,
                    "sideEffectCount": 0,
                    "external_requests_sent": 0,
                    "record": record,
                    "draft": record,
                    "tracking": tracking,
                }),
            ))
        }
        "link" => {
            if let Some(issue_ref) = non_empty_json_str(body.get("issueRef"))
                .or_else(|| non_empty_json_str(body.get("linkedIssue")))
                .or_else(|| non_empty_json_str(body.get("linked_issue")))
            {
                if !is_valid_issue_ref(issue_ref) {
                    return Err(IncidentHttpError::new(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        "issueRef must have form <owner>/<repo>#<number>",
                    ));
                }
                tracking.issue_reference.issue_ref = Some(issue_ref.to_string());
                tracking.issue_reference.referenced_only = true;
            }
            if let Some(pr_url) = non_empty_json_str(body.get("prUrl"))
                .or_else(|| non_empty_json_str(body.get("pullRequestUrl")))
            {
                if !is_valid_pr_url(pr_url) {
                    return Err(IncidentHttpError::new(
                        StatusCode::BAD_REQUEST,
                        "invalid_request",
                        "prUrl must be https://github.com/<owner>/<repo>/pull/<number>",
                    ));
                }
                tracking.pull_request.url = Some(pr_url.to_string());
            }
            tracking.updated_at = now.clone();
            tracking.refresh_lifecycle_summary();

            let record = build_incident_record(
                &id,
                action,
                body,
                existing.as_ref(),
                Some(&tracking),
                &now,
                install_token,
            );
            if let Some(drafts) = store.get_mut("drafts").and_then(Value::as_object_mut) {
                drafts.insert(id.clone(), record.clone());
            }
            if let Some(incidents) = store.get_mut("incidents").and_then(Value::as_array_mut) {
                upsert_incident_list_entry(incidents, &id, &record);
            }
            store_tracking_record(&mut store, &id, &tracking);
            persist_store_with_token(data_dir, &mut store, install_token)?;
            persist_tracking_mirror(data_dir, &id, &tracking, &record)?;
            let payload = merge_extra_fields(
                record.clone(),
                json!({
                    "ok": true,
                    "id": id,
                    "record": record,
                    "tracking": tracking,
                    "connectionOnlySuccess": false,
                    "external_requests_sent": 0,
                }),
            );
            Ok((StatusCode::OK, payload))
        }
        "tracking" => {
            let mut approvals = load_approvals(&store);
            let updated_tracking = apply_tracking_update(
                data_dir,
                actor,
                host_mode,
                body,
                &tracking,
                &mut approvals,
                &now,
            )?;
            let record = build_incident_record(
                &id,
                action,
                body,
                existing.as_ref(),
                Some(&updated_tracking),
                &now,
                install_token,
            );
            for rec in approvals.values() {
                store_approval(&mut store, rec);
            }
            if let Some(drafts) = store.get_mut("drafts").and_then(Value::as_object_mut) {
                drafts.insert(id.clone(), record.clone());
            }
            if let Some(incidents) = store.get_mut("incidents").and_then(Value::as_array_mut) {
                upsert_incident_list_entry(incidents, &id, &record);
            }
            store_tracking_record(&mut store, &id, &updated_tracking);
            persist_store_with_token(data_dir, &mut store, install_token)?;
            persist_tracking_mirror(data_dir, &id, &updated_tracking, &record)?;
            let trk_val = serde_json::to_value(&updated_tracking).unwrap_or_else(|_| json!({}));
            let payload = merge_extra_fields(
                trk_val,
                json!({
                    "ok": true,
                    "id": id,
                    "record": record,
                    "tracking": updated_tracking,
                    "external_requests_sent": 0,
                }),
            );
            Ok((StatusCode::OK, payload))
        }
        "evaluate-reopen" => {
            let (decision, provenance, proposal) =
                evaluate_reopen_decision(body, existing.as_ref(), &mut tracking, &now)?;
            let record = build_incident_record(
                &id,
                action,
                body,
                existing.as_ref(),
                Some(&tracking),
                &now,
                install_token,
            );
            if let Some(drafts) = store.get_mut("drafts").and_then(Value::as_object_mut) {
                drafts.insert(id.clone(), record.clone());
            }
            if let Some(incidents) = store.get_mut("incidents").and_then(Value::as_array_mut) {
                upsert_incident_list_entry(incidents, &id, &record);
            }
            store_tracking_record(&mut store, &id, &tracking);
            persist_store_with_token(data_dir, &mut store, install_token)?;
            persist_tracking_mirror(data_dir, &id, &tracking, &record)?;
            Ok((
                StatusCode::OK,
                json!({
                    "ok": true,
                    "id": id,
                    "record": record,
                    "evaluation": {
                        "decision": decision,
                        "provenance": provenance,
                        "reopenProposal": proposal,
                    },
                    "tracking": tracking,
                    "external_requests_sent": 0,
                }),
            ))
        }
        "approve" => {
            let draft = existing.as_ref().expect("checked above");
            let visibility = non_empty_json_str(draft.get("visibility")).unwrap_or("shareable");
            if visibility != "shareable" || id.starts_with("priv-") {
                return Err(IncidentHttpError::with_extra(
                    StatusCode::FORBIDDEN,
                    "private_draft_publish_forbidden",
                    "Private incident drafts cannot be approved for external publish.",
                    json!({
                        "realWorkCreated": false,
                        "sideEffectCount": 0,
                        "external_requests_sent": 0,
                    }),
                ));
            }
            let target_repo = resolve_target_repo(body, Some(draft))?;
            let publish_action = non_empty_json_str(body.get("action"))
                .unwrap_or("create")
                .to_string();
            if !matches!(
                publish_action.as_str(),
                "create" | "update" | "reopen" | "repro_execute"
            ) {
                return Err(IncidentHttpError::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "action must be one of create, update, reopen, repro_execute",
                ));
            }
            let issue_number = resolve_issue_number(&publish_action, body, Some(draft), &tracking);
            if publish_action == "reopen" && issue_number.is_none() {
                return Err(IncidentHttpError::new(
                    StatusCode::BAD_REQUEST,
                    "issue_number_required_for_reopen",
                    "reopen approval requires issueNumber or a linked issueRef",
                ));
            }
            let snapshot = canonical_publish_snapshot(draft, &tracking);
            let body_sha256 = compute_body_sha256(&snapshot);
            let seed = format!(
                "{id}|{target_repo}|{publish_action}|{body_sha256}|{now}|{}",
                new_uuid()
            );
            let approval_id = format!("appr-{}", &sha256_hex(seed.as_bytes())[..16]);
            let approval = IncidentApprovalRecord {
                schema: 1,
                approval_id: approval_id.clone(),
                draft_id: id.clone(),
                target_repo,
                action: publish_action,
                existing_issue_number: issue_number,
                visibility: visibility.to_string(),
                body_sha256,
                approved_by: actor.to_string(),
                approved_at: now.clone(),
                used: false,
                draft_body_snapshot: draft
                    .get("body")
                    .and_then(Value::as_str)
                    .map(ToString::to_string)
                    .or(Some(snapshot)),
            };
            store_approval(&mut store, &approval);
            let record = build_incident_record(
                &id,
                action,
                body,
                existing.as_ref(),
                Some(&tracking),
                &now,
                install_token,
            );
            if let Some(drafts) = store.get_mut("drafts").and_then(Value::as_object_mut) {
                drafts.insert(id.clone(), record.clone());
            }
            if let Some(incidents) = store.get_mut("incidents").and_then(Value::as_array_mut) {
                upsert_incident_list_entry(incidents, &id, &record);
            }
            persist_store_with_token(data_dir, &mut store, install_token)?;
            let appr_val = serde_json::to_value(&approval).unwrap_or_else(|_| json!({}));
            let payload = merge_extra_fields(
                appr_val,
                json!({
                    "ok": true,
                    "id": id,
                    "record": record,
                    "approval": approval,
                    "approvalId": approval_id,
                    "external_requests_sent": 0,
                }),
            );
            Ok((StatusCode::OK, payload))
        }
        "publish" => {
            let draft = existing.as_ref().expect("checked above");
            let visibility = non_empty_json_str(draft.get("visibility")).unwrap_or("shareable");
            if visibility != "shareable" || id.starts_with("priv-") {
                return Err(IncidentHttpError::with_extra(
                    StatusCode::FORBIDDEN,
                    "private_draft_publish_forbidden",
                    "Private incident drafts cannot be published externally.",
                    json!({
                        "realWorkCreated": false,
                        "sideEffectCount": 0,
                        "external_requests_sent": 0,
                    }),
                ));
            }
            let target_repo = resolve_target_repo(body, Some(draft))?;
            let cfg = load_publish_config(&store);
            let target_enabled = cfg
                .targets
                .get(&target_repo)
                .is_some_and(|target| target.enabled);
            if is_inactive_signal(body) || !cfg.enabled || !target_enabled {
                return Err(IncidentHttpError::with_extra(
                    StatusCode::CONFLICT,
                    "publish_disabled",
                    "External publish is inactive or disabled for this target repository.",
                    json!({
                        "realWorkCreated": false,
                        "sideEffectCount": 0,
                        "external_requests_sent": 0,
                    }),
                ));
            }
            let Some(approval_id) = non_empty_json_str(body.get("approvalId"))
                .or_else(|| non_empty_json_str(body.get("approval_id")))
            else {
                return Err(IncidentHttpError::with_extra(
                    StatusCode::FORBIDDEN,
                    "explicit_approval_required",
                    "Publishing requires an explicit approvalId created via /af/incidents/approve.",
                    json!({
                        "realWorkCreated": false,
                        "sideEffectCount": 0,
                        "external_requests_sent": 0,
                    }),
                ));
            };
            if !is_valid_approval_id(approval_id) {
                return Err(IncidentHttpError::with_extra(
                    StatusCode::FORBIDDEN,
                    "invalid_approval_id",
                    "approvalId must match appr-<16 lowercase hex chars>.",
                    json!({
                        "realWorkCreated": false,
                        "sideEffectCount": 0,
                        "external_requests_sent": 0,
                    }),
                ));
            }
            let approvals = load_approvals(&store);
            let Some(approval) = approvals.get(approval_id) else {
                return Err(IncidentHttpError::with_extra(
                    StatusCode::FORBIDDEN,
                    "approval_not_found",
                    "Approval record not found.",
                    json!({
                        "realWorkCreated": false,
                        "sideEffectCount": 0,
                        "external_requests_sent": 0,
                    }),
                ));
            };
            let publish_action = non_empty_json_str(body.get("action"))
                .unwrap_or(approval.action.as_str())
                .to_string();
            if !matches!(publish_action.as_str(), "create" | "update" | "reopen") {
                return Err(IncidentHttpError::with_extra(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "publish action must be one of create, update, reopen",
                    json!({
                        "realWorkCreated": false,
                        "sideEffectCount": 0,
                        "external_requests_sent": 0,
                    }),
                ));
            }
            let issue_number = resolve_issue_number(&publish_action, body, Some(draft), &tracking);
            if approval.draft_id != id
                || approval.target_repo != target_repo
                || approval.action != publish_action
                || approval.existing_issue_number != issue_number
                || approval.visibility != visibility
            {
                return Err(IncidentHttpError::with_extra(
                    StatusCode::FORBIDDEN,
                    "approval_mismatch",
                    "Approval does not match the requested draft, targetRepo, action, or issueNumber.",
                    json!({
                        "realWorkCreated": false,
                        "sideEffectCount": 0,
                        "external_requests_sent": 0,
                    }),
                ));
            }
            let snapshot = canonical_publish_snapshot(draft, &tracking);
            let body_sha256 = compute_body_sha256(&snapshot);
            if approval.body_sha256 != body_sha256 {
                return Err(IncidentHttpError::with_extra(
                    StatusCode::CONFLICT,
                    "approval_stale_body_changed",
                    "Incident content changed after approval; re-approve before publishing.",
                    json!({
                        "realWorkCreated": false,
                        "sideEffectCount": 0,
                        "external_requests_sent": 0,
                    }),
                ));
            }

            let explicit_delivery_key = non_empty_json_str(body.get("webhookDeliveryId"))
                .or_else(|| non_empty_json_str(body.get("deliveryId")))
                .or_else(|| non_empty_json_str(body.get("idempotencyKey")))
                .map(|raw| format!("webhook:{raw}"));
            let request_marker = format!(
                "req-{}",
                &sha256_hex(
                    format!("{id}|{target_repo}|{publish_action}|{issue_number:?}|{body_sha256}")
                        .as_bytes()
                )[..16]
            );
            let delivery_key = explicit_delivery_key.unwrap_or_else(|| request_marker.clone());

            let ledger = load_dispatch_ledger(&store);
            if let Some(existing_marker) = ledger.delivery_keys.get(&delivery_key).cloned() {
                let matching_record = ledger.records.iter().rev().find(|rec| {
                    rec.delivery_key == delivery_key && rec.request_marker == existing_marker
                });
                if matching_record.is_none_or(|rec| {
                    rec.draft_id != id
                        || rec.target_repo != target_repo
                        || rec.action != publish_action
                        || rec.issue_number != issue_number
                        || rec.state != "confirmed"
                        || rec.external_requests_sent != 1
                }) {
                    return Err(IncidentHttpError::with_extra(
                        StatusCode::CONFLICT,
                        "delivery_key_conflict",
                        "No matching confirmed delivery for this key and issue target.",
                        json!({
                            "realWorkCreated": false,
                            "sideEffectCount": 0,
                            "external_requests_sent": 0,
                        }),
                    ));
                }
                let existing_record = store
                    .get("drafts")
                    .and_then(|d| d.get(&id))
                    .cloned()
                    .unwrap_or_else(|| draft.clone());
                return Ok((
                    StatusCode::OK,
                    json!({
                        "ok": true,
                        "id": id,
                        "outcome": "duplicate_suppressed",
                        "target_repo": target_repo,
                        "draft_id": id,
                        "request_marker": existing_marker,
                        "delivery_key": delivery_key,
                        "issue_number": issue_number,
                        "state": "confirmed",
                        "external_requests_sent": 0,
                        "duplicate": true,
                        "deliveriesForKey": 1,
                        "totalExternalRequestsSent": ledger.total_external_requests_sent,
                        "record": existing_record,
                    }),
                ));
            }

            if approval.used {
                return Err(IncidentHttpError::with_extra(
                    StatusCode::CONFLICT,
                    "approval_already_used",
                    "Approval has already been consumed by a prior publish.",
                    json!({
                        "realWorkCreated": false,
                        "sideEffectCount": 0,
                        "external_requests_sent": 0,
                    }),
                ));
            }

            if is_offline_request(body) {
                return Err(IncidentHttpError::with_extra(
                    StatusCode::SERVICE_UNAVAILABLE,
                    "publish_offline",
                    "External publish blocked while offline; retry when online.",
                    json!({
                        "realWorkCreated": false,
                        "sideEffectCount": 0,
                        "outcome": "blocked_offline",
                        "target_repo": target_repo,
                        "draft_id": id,
                        "request_marker": request_marker,
                        "delivery_key": delivery_key,
                        "issue_number": issue_number,
                        "state": { "failed": "offline" },
                        "external_requests_sent": 0,
                        "duplicate": false,
                    }),
                ));
            }

            Err(IncidentHttpError::with_extra(
                StatusCode::NOT_IMPLEMENTED,
                "publish_unsupported",
                "No external issue publisher is connected. The approval remains unused.",
                json!({
                    "realWorkCreated": false,
                    "sideEffectCount": 0,
                    "outcome": "unsupported",
                    "target_repo": target_repo,
                    "draft_id": id,
                    "issue_number": issue_number,
                    "external_requests_sent": 0,
                }),
            ))
        }
        "split" => {
            let record = build_incident_record(
                &id,
                action,
                body,
                existing.as_ref(),
                Some(&tracking),
                &now,
                install_token,
            );
            let split_id = next_valid_split_id(&id, &store);
            let split_tracking = IncidentTrackingRecord::new(&split_id, &now);
            let split_record = build_incident_record(
                &split_id,
                action,
                body,
                None,
                Some(&split_tracking),
                &now,
                install_token,
            );
            if let Some(drafts) = store.get_mut("drafts").and_then(Value::as_object_mut) {
                drafts.insert(id.clone(), record.clone());
                drafts.insert(split_id.clone(), split_record.clone());
            }
            if let Some(incidents) = store.get_mut("incidents").and_then(Value::as_array_mut) {
                upsert_incident_list_entry(incidents, &id, &record);
                upsert_incident_list_entry(incidents, &split_id, &split_record);
            }
            store_tracking_record(&mut store, &split_id, &split_tracking);
            persist_store_with_token(data_dir, &mut store, install_token)?;
            persist_tracking_mirror(data_dir, &split_id, &split_tracking, &split_record)?;
            Ok((
                StatusCode::OK,
                json!({
                    "ok": true,
                    "id": id,
                    "record": record,
                    "kept": record,
                    "split": split_record,
                    "network_requests": 0,
                    "external_requests_sent": 0,
                }),
            ))
        }
        "merge" => {
            let explicit_source = non_empty_json_str(body.get("sourceId"))
                .or_else(|| non_empty_json_str(body.get("source_id")));
            let legacy_source = non_empty_json_str(body.get("mergedWith"));
            let source_id_opt = explicit_source.or(legacy_source).map(ToString::to_string);
            if let Some(ref src_id) = source_id_opt
                && (!is_valid_incident_id(src_id) || src_id == &id)
            {
                return Err(IncidentHttpError::new(
                    StatusCode::BAD_REQUEST,
                    "invalid_request",
                    "sourceId must be a valid incident id different from targetId",
                ));
            }
            if explicit_source.is_some() && existing.is_none() {
                return Err(IncidentHttpError::new(
                    StatusCode::NOT_FOUND,
                    "draft_not_found",
                    "Target incident draft not found",
                ));
            }
            let source_draft = source_id_opt
                .as_deref()
                .and_then(|src| store.get("drafts").and_then(|d| d.get(src)).cloned());
            if explicit_source.is_some() && source_draft.is_none() {
                return Err(IncidentHttpError::new(
                    StatusCode::NOT_FOUND,
                    "draft_not_found",
                    "Source incident draft not found",
                ));
            }
            let mut merged_record = build_incident_record(
                &id,
                action,
                body,
                existing.as_ref(),
                Some(&tracking),
                &now,
                install_token,
            );
            if let Some(ref src_id) = source_id_opt {
                let mut aliases: Vec<String> = merged_record
                    .get("aliases")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .map(ToString::to_string)
                            .collect()
                    })
                    .unwrap_or_default();
                if !aliases.iter().any(|a| a == src_id) {
                    aliases.push(src_id.clone());
                }
                if let Some(ref src_val) = source_draft {
                    if let Some(src_aliases) = src_val.get("aliases").and_then(Value::as_array) {
                        for alias in src_aliases.iter().filter_map(Value::as_str) {
                            if !aliases.iter().any(|a| a == alias) {
                                aliases.push(alias.to_string());
                            }
                        }
                    }
                    let tgt_count = merged_record
                        .get("unique_occurrence_count")
                        .and_then(Value::as_u64)
                        .unwrap_or(1);
                    let src_count = src_val
                        .get("unique_occurrence_count")
                        .and_then(Value::as_u64)
                        .unwrap_or(1);
                    if let Some(obj) = merged_record.as_object_mut() {
                        obj.insert(
                            "unique_occurrence_count".to_string(),
                            json!(tgt_count.saturating_add(src_count)),
                        );
                    }
                }
                if let Some(obj) = merged_record.as_object_mut() {
                    obj.insert("aliases".to_string(), json!(aliases));
                }
                if source_draft.is_some() {
                    if let Some(drafts) = store.get_mut("drafts").and_then(Value::as_object_mut) {
                        drafts.remove(src_id);
                    }
                    if let Some(incidents) =
                        store.get_mut("incidents").and_then(Value::as_array_mut)
                    {
                        incidents.retain(|item| incident_entry_id(item) != Some(src_id.as_str()));
                    }
                }
            }
            if let Some(drafts) = store.get_mut("drafts").and_then(Value::as_object_mut) {
                drafts.insert(id.clone(), merged_record.clone());
            }
            if let Some(incidents) = store.get_mut("incidents").and_then(Value::as_array_mut) {
                upsert_incident_list_entry(incidents, &id, &merged_record);
            }
            persist_store_with_token(data_dir, &mut store, install_token)?;
            let payload = merge_extra_fields(
                merged_record.clone(),
                json!({
                    "ok": true,
                    "id": id,
                    "record": merged_record,
                    "external_requests_sent": 0,
                }),
            );
            Ok((StatusCode::OK, payload))
        }
        _ => {
            let record = build_incident_record(
                &id,
                action,
                body,
                existing.as_ref(),
                Some(&tracking),
                &now,
                install_token,
            );
            if let Some(drafts) = store.get_mut("drafts").and_then(Value::as_object_mut) {
                drafts.insert(id.clone(), record.clone());
            }
            if let Some(incidents) = store.get_mut("incidents").and_then(Value::as_array_mut) {
                upsert_incident_list_entry(incidents, &id, &record);
            }
            persist_store_with_token(data_dir, &mut store, install_token)?;
            let payload = merge_extra_fields(
                record.clone(),
                json!({
                    "ok": true,
                    "id": id,
                    "record": record,
                    "external_requests_sent": 0,
                }),
            );
            Ok((StatusCode::OK, payload))
        }
    }
}

fn next_valid_split_id(base_id: &str, store: &Value) -> String {
    let drafts = store.get("drafts").and_then(Value::as_object);
    let simple = format!("{base_id}-split");
    if simple.len() <= 128
        && is_valid_incident_id(&simple)
        && drafts.is_none_or(|m| !m.contains_key(&simple))
    {
        return simple;
    }
    let prefix: String = base_id.chars().take(112).collect();
    let suffix = &sha256_hex(format!("{base_id}|split|{}", new_uuid()).as_bytes())[..8];
    format!("{prefix}-sp-{suffix}")
}

pub async fn handle_get_incidents(ctx: &Batch2Context<'_>) -> Response<Full<Bytes>> {
    match load_visible_incidents_store(ctx).await {
        Ok(store) => {
            let mut overview = build_incidents_overview_from_store(&store);
            scrub_install_token_in_value(&mut overview, ctx.install_token);
            json_response_opts(StatusCode::OK, &overview, ctx.csp_host, ctx.skip_csp)
        }
        Err(err) => err.into_response(ctx),
    }
}

pub async fn handle_get_draft(ctx: &Batch2Context<'_>, draft_id: &str) -> Response<Full<Bytes>> {
    if !is_valid_incident_id(draft_id) {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_request",
            "Invalid incident draft identifier",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    let store = match load_visible_incidents_store(ctx).await {
        Ok(s) => s,
        Err(err) => return err.into_response(ctx),
    };
    let found = store.get("drafts").and_then(|d| d.get(draft_id)).cloned();
    match found {
        Some(raw_draft) => {
            let trk = store
                .get("tracking")
                .and_then(|t| t.get(draft_id))
                .and_then(|v| serde_json::from_value::<IncidentTrackingRecord>(v.clone()).ok());
            let mut draft = project_af_incident_draft(draft_id, &raw_draft, trk.as_ref());
            if let Some(tracking_val) = store.get("tracking").and_then(|t| t.get(draft_id)).cloned()
                && let Some(obj) = draft.as_object_mut()
            {
                obj.insert("tracking".to_string(), tracking_val);
            }
            scrub_install_token_in_value(&mut draft, ctx.install_token);
            json_response_opts(StatusCode::OK, &draft, ctx.csp_host, ctx.skip_csp)
        }
        None => json_error_opts(
            StatusCode::NOT_FOUND,
            "draft_not_found",
            "Incident draft not found",
            ctx.csp_host,
            ctx.skip_csp,
        ),
    }
}

pub fn handle_post_incident_action(
    ctx: &Batch2Context<'_>,
    action: &str,
    body: &Value,
) -> Response<Full<Bytes>> {
    let host_mode = ctx.host_state.current_mode();
    if matches!(action, "publish-config" | "approve" | "publish") && host_mode == HostMode::BootHold
    {
        return boot_hold_response(ctx.csp_host, ctx.skip_csp);
    }
    match execute_incident_action_with_token(
        ctx.data_dir,
        ctx.actor,
        host_mode,
        action,
        body,
        ctx.install_token,
    ) {
        Ok((status, payload)) => json_response_opts(status, &payload, ctx.csp_host, ctx.skip_csp),
        Err(err) => err.into_response(ctx),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    use http::StatusCode;
    use http_body_util::{BodyExt, Full};
    use hyper::Request;
    use hyper_util::rt::TokioIo;
    use serde_json::{Value, json};
    use tokio::net::TcpStream;

    use super::execute_incident_action;
    use crate::config::{Config, HostMode};
    use crate::server::{ServerState, ShutdownSignals, serve_with_signals};

    const TEST_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    const BUILD_SHA256: &str = "1111111111111111111111111111111111111111111111111111111111111111";
    static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

    fn temp_dir(label: &str) -> PathBuf {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "af-incident-reopen-{label}-{}-{seq}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        dir
    }

    async fn send_request(
        port: u16,
        method: &str,
        path: &str,
        bearer: Option<&str>,
        body: Option<&Value>,
    ) -> (StatusCode, Value) {
        let stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        let io = TokioIo::new(stream);
        let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
            .await
            .expect("handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{port}"));
        if let Some(tok) = bearer {
            builder = builder.header("authorization", format!("Bearer {tok}"));
        }
        let payload = match body {
            Some(v) => {
                builder = builder.header("content-type", "application/json");
                serde_json::to_vec(v).expect("serialize body")
            }
            None => Vec::new(),
        };
        let req = builder
            .body(Full::new(bytes::Bytes::from(payload)))
            .expect("build request");
        let resp = sender.send_request(req).await.expect("send request");
        let status = resp.status();
        let bytes = resp
            .into_body()
            .collect()
            .await
            .expect("collect body")
            .to_bytes();
        let parsed = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
        (status, parsed)
    }

    async fn spawn_server(
        label: &str,
        host_mode: HostMode,
    ) -> (PathBuf, u16, Arc<ServerState>, tokio::task::JoinHandle<()>) {
        let root = temp_dir(label);
        let data_dir = root.join("data");
        let lock_dir = root.join("lock");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        fs::create_dir_all(&lock_dir).expect("mkdir lock");

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
            .await
            .expect("bind");
        let port = listener.local_addr().expect("addr").port();
        let cfg = Config {
            host: "127.0.0.1".to_string(),
            port,
            token: TEST_TOKEN.to_string(),
            version: "0.7.10-incident-e2e".to_string(),
            host_mode,
            attach_port: None,
            headless_host: true,
            instance_id: format!("inst-incident-{label}"),
            legacy_upstream: None,
            shadow_log: None,
            allowed_origins: Vec::new(),
            resume_cmd: None,
            lock_home: lock_dir,
            data_dir: Some(data_dir),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        };
        let state = Arc::new(
            ServerState::from_config(cfg, port, None)
                .await
                .expect("from_config"),
        );
        let signals = ShutdownSignals::register().expect("signals");
        let srv_state = Arc::clone(&state);
        let task = tokio::spawn(async move {
            let _ = serve_with_signals(listener, srv_state, signals).await;
        });
        (root, port, state, task)
    }

    async fn pair_session(port: u16, scope: &str, device_name: &str) -> String {
        let (st, issued) = send_request(
            port,
            "POST",
            "/api/network/mobile-pair",
            Some(TEST_TOKEN),
            Some(&json!({ "scope": scope, "allowLoopback": true })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "pair issuance failed: {issued}");
        let code = issued["code"].as_str().expect("pair code").to_string();

        let (st, exchanged) = send_request(
            port,
            "POST",
            "/api/auth/pair/exchange",
            None,
            Some(&json!({
                "code": code,
                "deviceName": device_name,
                "scope": scope,
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "pair exchange failed: {exchanged}");
        exchanged["sessionToken"]
            .as_str()
            .expect("sessionToken")
            .to_string()
    }

    #[tokio::test]
    async fn c36_repro_to_fix_pr_merge_main_replay_and_recurrence_reopen_chain() {
        let (root, port, _state, task) = spawn_server("c36-chain", HostMode::Normal).await;

        let (st, reported) = send_request(
            port,
            "POST",
            "/api/af/incidents/report",
            Some(TEST_TOKEN),
            Some(&json!({
                "title": "Stale review carryover on updated PR HEAD",
                "summary": "Review from old SHA was reused after new commit pushed",
                "reproKey": "c36:stale-review-head-carryover",
                "minimalInput": {
                    "route": "/api/af/incidents/tracking",
                    "headSha": "bbbb222",
                    "reviewedSha": "aaaa111"
                },
                "failedSha": "e8decd1b5",
                "expectedEffect": "Stale review must never carry over to a new HEAD",
                "platform": "web",
                "provider": "codex"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "report failed: {reported}");
        let draft_id = reported["id"].as_str().expect("draft id").to_string();
        assert_eq!(reported["planAuthoredOnly"], true);
        assert_eq!(reported["reproExecuted"], false);
        assert_eq!(reported["realWorkCreated"], false);
        assert_eq!(reported["external_requests_sent"], 0);
        assert_eq!(
            reported["tracking"]["reproduction"]["reproKey"],
            "c36:stale-review-head-carryover"
        );
        assert_eq!(
            reported["tracking"]["reproduction"]["failedSha"],
            "e8decd1b5"
        );
        assert_eq!(
            reported["tracking"]["reproduction"]["expectedEffect"],
            "Stale review must never carry over to a new HEAD"
        );
        assert_eq!(reported["tracking"]["reproduction"]["platform"], "web");
        assert_eq!(reported["tracking"]["reproduction"]["provider"], "codex");

        let (st, linked) = send_request(
            port,
            "POST",
            "/api/af/incidents/link",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "issueRef": "chonamdoo/agentflow-desk#844",
                "prUrl": "https://github.com/chonamdoo/agentflow-desk/pull/999"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "link failed: {linked}");
        assert_eq!(linked["connectionOnlySuccess"], false);
        assert_eq!(
            linked["tracking"]["lifecycleSummary"]["issueReferenced"],
            true
        );
        assert_eq!(linked["tracking"]["lifecycleSummary"]["issueClosed"], false);
        assert_eq!(linked["tracking"]["lifecycleSummary"]["prLinked"], true);
        assert_eq!(linked["tracking"]["lifecycleSummary"]["prMerged"], false);
        assert_eq!(linked["tracking"]["lifecycleSummary"]["deployed"], false);
        assert_eq!(
            linked["tracking"]["lifecycleSummary"]["rolloutVerified"],
            false
        );
        assert_eq!(
            linked["tracking"]["lifecycleSummary"]["finalShaReviewValid"],
            false
        );

        let (st, cross) = send_request(
            port,
            "POST",
            "/api/af/incidents/tracking",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "reproduction": {
                    "crossScreenReplay": {
                        "screen": "factory-incidents-pane",
                        "platform": "gpui",
                        "provider": "agy",
                        "reproKey": "c36:stale-review-head-carryover",
                        "minimalInput": { "headSha": "bbbb222", "reviewedSha": "aaaa111" },
                        "reproduced": true,
                        "sideEffectCount": 0
                    }
                }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "cross-screen replay failed: {cross}");
        let replays = cross["tracking"]["reproduction"]["crossScreenReplays"]
            .as_array()
            .expect("replays");
        assert_eq!(replays.len(), 1);
        assert_eq!(replays[0]["platform"], "gpui");
        assert_eq!(replays[0]["provider"], "agy");

        let (st, mismatch_key) = send_request(
            port,
            "POST",
            "/api/af/incidents/tracking",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "reproduction": {
                    "crossScreenReplay": {
                        "screen": "mobile-incidents",
                        "platform": "ios",
                        "provider": "claude",
                        "reproKey": "c36:other-key",
                        "reproduced": true
                    }
                }
            })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::CONFLICT,
            "mismatched reproKey must conflict: {mismatch_key}"
        );
        assert_eq!(mismatch_key["error"]["code"], "repro_key_mismatch");

        let (st, self_rev) = send_request(
            port,
            "POST",
            "/api/af/incidents/tracking",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "pullRequest": {
                    "url": "https://github.com/chonamdoo/agentflow-desk/pull/999",
                    "author": "worker-a",
                    "headSha": "aaaa111",
                    "creationApprovedByHuman": true
                },
                "independentReview": {
                    "reviewer": "worker-a",
                    "verdict": "approved",
                    "reviewedSha": "aaaa111"
                }
            })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::CONFLICT,
            "self-review must be rejected: {self_rev}"
        );
        assert_eq!(self_rev["error"]["code"], "self_review_forbidden");

        let (st, head1) = send_request(
            port,
            "POST",
            "/api/af/incidents/tracking",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "fixVerification": {
                    "fixSha": "aaaa111",
                    "reproKey": "c36:stale-review-head-carryover",
                    "sameTestPassed": true,
                    "normalControlPassed": true,
                    "normalControlNote": "clean baseline"
                },
                "pullRequest": {
                    "url": "https://github.com/chonamdoo/agentflow-desk/pull/999",
                    "author": "worker-a",
                    "headSha": "aaaa111",
                    "creationApprovedByHuman": true
                },
                "independentReview": {
                    "reviewer": "neon",
                    "verdict": "approved",
                    "reviewedSha": "aaaa111"
                }
            })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::OK,
            "initial final-sha review failed: {head1}"
        );
        assert_eq!(
            head1["tracking"]["lifecycleSummary"]["finalShaReviewValid"],
            true
        );
        assert_eq!(head1["tracking"]["lifecycleSummary"]["reviewStale"], false);

        let (st, head2) = send_request(
            port,
            "POST",
            "/api/af/incidents/tracking",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "fixVerification": { "fixSha": "bbbb222" },
                "pullRequest": { "headSha": "bbbb222" }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "advancing HEAD failed: {head2}");
        assert_eq!(head2["tracking"]["independentReview"]["verdict"], "pending");
        assert_eq!(head2["tracking"]["independentReview"]["stale"], true);
        assert_eq!(
            head2["tracking"]["lifecycleSummary"]["finalShaReviewValid"],
            false
        );
        assert_eq!(head2["tracking"]["lifecycleSummary"]["reviewStale"], true);
        let stale_hist = head2["tracking"]["independentReview"]["staleReviewHistory"]
            .as_array()
            .expect("staleReviewHistory");
        assert_eq!(stale_hist.len(), 1);
        assert_eq!(stale_hist[0]["reviewedSha"], "aaaa111");
        assert_eq!(stale_hist[0]["invalidatedByHeadSha"], "bbbb222");

        let (st, stale_attach) = send_request(
            port,
            "POST",
            "/api/af/incidents/tracking",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "independentReview": {
                    "reviewer": "neon",
                    "verdict": "approved",
                    "reviewedSha": "aaaa111"
                }
            })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::CONFLICT,
            "attaching old SHA review to new HEAD must be rejected: {stale_attach}"
        );
        assert_eq!(stale_attach["error"]["code"], "stale_review_head_mismatch");
        assert_eq!(stale_attach["sideEffectCount"], 0);

        let (st, head2_reviewed) = send_request(
            port,
            "POST",
            "/api/af/incidents/tracking",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "independentReview": {
                    "reviewer": "astra",
                    "verdict": "approved",
                    "reviewedSha": "bbbb222"
                }
            })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::OK,
            "new HEAD review failed: {head2_reviewed}"
        );
        assert_eq!(
            head2_reviewed["tracking"]["lifecycleSummary"]["finalShaReviewValid"],
            true
        );
        assert_eq!(
            head2_reviewed["tracking"]["lifecycleSummary"]["reviewStale"],
            false
        );

        let (st, bad_merge) = send_request(
            port,
            "POST",
            "/api/af/incidents/tracking",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "pullRequest": { "merged": true }
            })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::BAD_REQUEST,
            "merge without mergeSha must fail: {bad_merge}"
        );
        assert_eq!(bad_merge["error"]["code"], "merge_sha_required");

        let (st, merged) = send_request(
            port,
            "POST",
            "/api/af/incidents/tracking",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "pullRequest": { "merged": true, "mergeSha": "cccc333" }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "merge tracking failed: {merged}");
        assert_eq!(merged["tracking"]["lifecycleSummary"]["prMerged"], true);
        assert_eq!(merged["tracking"]["lifecycleSummary"]["deployed"], false);
        assert_eq!(
            merged["tracking"]["lifecycleSummary"]["rolloutVerified"],
            false
        );
        assert_eq!(merged["tracking"]["lifecycleSummary"]["issueClosed"], false);
        assert_eq!(
            merged["tracking"]["lifecycleSummary"]["stage"],
            "awaiting_rollout_verification"
        );

        let (st, rolled_out) = send_request(
            port,
            "POST",
            "/api/af/incidents/tracking",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "rollout": {
                    "deployed": true,
                    "buildVersion": "0.7.11",
                    "buildSha256": BUILD_SHA256,
                    "provenanceVerified": true,
                    "sampleId": "sample-main-1",
                    "observedBuildRef": BUILD_SHA256,
                    "contractPremiseObserved": true,
                    "normalResultConfirmed": true
                }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "rollout update failed: {rolled_out}");
        assert_eq!(rolled_out["tracking"]["lifecycleSummary"]["deployed"], true);
        assert_eq!(
            rolled_out["tracking"]["lifecycleSummary"]["rolloutVerified"],
            true
        );
        assert_eq!(
            rolled_out["tracking"]["lifecycleSummary"]["issueClosed"],
            false
        );
        assert_eq!(
            rolled_out["tracking"]["lifecycleSummary"]["stage"],
            "rollout_verified"
        );

        let (st, bad_close) = send_request(
            port,
            "POST",
            "/api/af/incidents/tracking",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "issueClosure": { "closed": true }
            })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::BAD_REQUEST,
            "closure without evidence must fail: {bad_close}"
        );
        assert_eq!(bad_close["error"]["code"], "closure_evidence_required");

        let (st, closed) = send_request(
            port,
            "POST",
            "/api/af/incidents/tracking",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "issueClosure": {
                    "closed": true,
                    "closedBy": "chonamdoo",
                    "closureEvidence": "post-merge main verification passed on cccc333"
                }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "explicit closure failed: {closed}");
        assert_eq!(closed["tracking"]["lifecycleSummary"]["issueClosed"], true);

        let (st, replayed_recurrence) = send_request(
            port,
            "POST",
            "/api/af/incidents/tracking",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "postMergeReplay": {
                    "mainSha": "dddd444",
                    "reproKey": "c36:stale-review-head-carryover",
                    "minimalInput": { "headSha": "eeee555", "reviewedSha": "cccc333" },
                    "reproduced": true,
                    "platform": "web",
                    "provider": "codex",
                    "sideEffectCount": 0
                }
            })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::OK,
            "post-merge main replay recording failed: {replayed_recurrence}"
        );
        let proposal = &replayed_recurrence["tracking"]["reopenProposal"];
        assert_eq!(proposal["proposed"], true);
        assert_eq!(proposal["decision"], "reopen_with_approval");
        assert_eq!(proposal["requiresExplicitApproval"], true);
        assert_eq!(proposal["autoReopened"], false);
        assert_eq!(proposal["externalRequestsSent"], 0);
        assert_eq!(proposal["originalIssueRef"], "chonamdoo/agentflow-desk#844");
        assert_eq!(
            proposal["originalPrUrl"],
            "https://github.com/chonamdoo/agentflow-desk/pull/999"
        );
        assert_eq!(proposal["mergeSha"], "cccc333");
        assert_eq!(proposal["reproKey"], "c36:stale-review-head-carryover");
        assert_eq!(proposal["failedSha"], "e8decd1b5");
        assert_eq!(proposal["recurrenceSha"], "dddd444");
        assert_eq!(
            proposal["expectedEffect"],
            "Stale review must never carry over to a new HEAD"
        );

        let (st, eval_unverified) = send_request(
            port,
            "POST",
            "/api/af/incidents/evaluate-reopen",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "binaryVersion": "0.7.11",
                "provenanceVerified": false,
                "binaryFixIncluded": true
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(
            eval_unverified["evaluation"]["decision"],
            "needs_human_triage"
        );
        assert_eq!(eval_unverified["external_requests_sent"], 0);

        let (st, eval_diff_key) = send_request(
            port,
            "POST",
            "/api/af/incidents/evaluate-reopen",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "binaryVersion": "0.7.11",
                "provenanceVerified": true,
                "binaryFixIncluded": true,
                "reproKey": "c36:different-defect"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(eval_diff_key["evaluation"]["decision"], "link_new_issue");

        let (st, eval_old_build) = send_request(
            port,
            "POST",
            "/api/af/incidents/evaluate-reopen",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "binaryVersion": "0.7.9",
                "provenanceVerified": true,
                "binaryFixIncluded": false,
                "sameContractViolation": true
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(eval_old_build["evaluation"]["decision"], "aggregate_only");
        assert_eq!(eval_old_build["tracking"]["lateOldKitReports"], 1);

        let (st, eval_reopen) = send_request(
            port,
            "POST",
            "/api/af/incidents/evaluate-reopen",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "binaryVersion": "0.7.12",
                "binarySha256": BUILD_SHA256,
                "provenanceVerified": true,
                "binaryFixIncluded": true,
                "sameContractViolation": true,
                "reproKey": "c36:stale-review-head-carryover",
                "recurrenceSha": "ffff666"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(
            eval_reopen["evaluation"]["decision"],
            "reopen_with_approval"
        );
        assert_eq!(eval_reopen["external_requests_sent"], 0);
        assert_eq!(
            eval_reopen["evaluation"]["reopenProposal"]["originalIssueRef"],
            "chonamdoo/agentflow-desk#844"
        );
        assert_eq!(
            eval_reopen["evaluation"]["reopenProposal"]["originalPrUrl"],
            "https://github.com/chonamdoo/agentflow-desk/pull/999"
        );
        assert_eq!(
            eval_reopen["evaluation"]["reopenProposal"]["recurrenceSha"],
            "ffff666"
        );

        let (st, retro_incidents) = send_request(
            port,
            "GET",
            "/api/af/retro/incidents",
            Some(TEST_TOKEN),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(
            retro_incidents["tracking"][&draft_id]["reproduction"]["reproKey"],
            "c36:stale-review-head-carryover"
        );

        task.abort();
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn c44_plan_authoring_separated_from_repro_execution_and_inactive_duplicate_unapproved_signals_create_zero_work()
     {
        let (root, port, _state, task) = spawn_server("c44-sep", HostMode::Normal).await;

        for inactive_payload in [
            json!({ "summary": "inactive 1", "inactive": true }),
            json!({ "summary": "inactive 2", "signalActive": false }),
            json!({ "summary": "inactive 3", "connectorState": "paused" }),
        ] {
            let (st, resp) = send_request(
                port,
                "POST",
                "/api/af/incidents/report",
                Some(TEST_TOKEN),
                Some(&inactive_payload),
            )
            .await;
            assert_eq!(
                st,
                StatusCode::CONFLICT,
                "inactive signal must be blocked: {resp}"
            );
            assert_eq!(resp["error"]["code"], "inactive_signal_ignored");
            assert_eq!(resp["realWorkCreated"], false);
            assert_eq!(resp["sideEffectCount"], 0);
        }

        let (st, auto_exec) = send_request(
            port,
            "POST",
            "/api/af/incidents/report",
            Some(TEST_TOKEN),
            Some(&json!({
                "summary": "must not execute on plan authoring",
                "executeRepro": true
            })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "auto execution during report must fail: {auto_exec}"
        );
        assert_eq!(
            auto_exec["error"]["code"],
            "repro_execution_requires_separate_approval"
        );
        assert_eq!(auto_exec["realWorkCreated"], false);
        assert_eq!(auto_exec["sideEffectCount"], 0);

        let (st, store_empty) =
            send_request(port, "GET", "/api/af/incidents", Some(TEST_TOKEN), None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(
            store_empty["incidents"]
                .as_array()
                .expect("incidents")
                .len(),
            0
        );

        let signal_payload = json!({
            "summary": "Alert webhook triage signal",
            "webhookDeliveryId": "wh-c44-signal-1",
            "reproKey": "c44:duplicate-signal-guard",
            "failedSha": "39579b3c2"
        });
        let (st, first) = send_request(
            port,
            "POST",
            "/api/af/incidents/report",
            Some(TEST_TOKEN),
            Some(&signal_payload),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(first["duplicate"], false);
        assert_eq!(first["planAuthoredOnly"], true);
        assert_eq!(first["reproExecuted"], false);
        let draft_id = first["id"].as_str().expect("draft_id").to_string();

        for expected_seen in [2u64, 3u64] {
            let (st, dup) = send_request(
                port,
                "POST",
                "/api/af/incidents/report",
                Some(TEST_TOKEN),
                Some(&signal_payload),
            )
            .await;
            assert_eq!(st, StatusCode::OK);
            assert_eq!(dup["duplicate"], true);
            assert_eq!(dup["id"], draft_id);
            assert_eq!(dup["seenCount"], expected_seen);
            assert_eq!(dup["realWorkCreated"], false);
            assert_eq!(dup["sideEffectCount"], 0);
        }

        let (st, store_after_dup) =
            send_request(port, "GET", "/api/af/incidents", Some(TEST_TOKEN), None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(
            store_after_dup["incidents"]
                .as_array()
                .expect("incidents")
                .len(),
            1
        );

        let (st, plan_resp) = send_request(
            port,
            "POST",
            "/api/oncall/repro-plan",
            Some(TEST_TOKEN),
            Some(&json!({
                "title": "On-call repro plan for C44 separation",
                "incidentSummary": "503 error on /incidents near testid:incident-tracking-panel",
                "surface": "web"
            })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::CREATED,
            "create repro plan failed: {plan_resp}"
        );
        let plan_id = plan_resp["plan"]["planId"]
            .as_str()
            .expect("planId")
            .to_string();
        assert_eq!(
            plan_resp["plan"]["approvalStatus"],
            "awaiting_owner_approval"
        );

        let (st, linked_plan) = send_request(
            port,
            "POST",
            "/api/af/incidents/tracking",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "reproduction": { "reproPlanId": plan_id }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(
            linked_plan["tracking"]["reproduction"]["reproPlanId"],
            plan_id
        );
        assert_eq!(
            linked_plan["tracking"]["reproduction"]["planAuthoredOnly"],
            true
        );
        assert_eq!(
            linked_plan["tracking"]["reproduction"]["reproExecuted"],
            false
        );

        let (st, blocked_exec) = send_request(
            port,
            "POST",
            "/api/af/incidents/tracking",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "reproduction": { "reproExecuted": true }
            })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "unapproved repro execution must be blocked: {blocked_exec}"
        );
        assert_eq!(
            blocked_exec["error"]["code"],
            "repro_execution_requires_approval"
        );
        assert_eq!(blocked_exec["realWorkCreated"], false);
        assert_eq!(blocked_exec["sideEffectCount"], 0);

        let (st, decided) = send_request(
            port,
            "POST",
            &format!("/api/oncall/repro-runs/{plan_id}/decision"),
            Some(TEST_TOKEN),
            Some(&json!({ "decision": "approve", "reason": "owner approved sandbox repro" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "plan approval failed: {decided}");
        assert_eq!(decided["plan"]["approvalStatus"], "approved_for_sandbox");

        let (st, executed) = send_request(
            port,
            "POST",
            "/api/af/incidents/tracking",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "reproduction": {
                    "reproExecuted": true,
                    "status": "reproduced",
                    "sideEffectCount": 0
                }
            })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::OK,
            "approved repro execution failed: {executed}"
        );
        assert_eq!(
            executed["tracking"]["reproduction"]["reproExecutionApproved"],
            true
        );
        assert_eq!(executed["tracking"]["reproduction"]["reproExecuted"], true);
        assert_eq!(
            executed["tracking"]["reproduction"]["planAuthoredOnly"],
            false
        );
        assert_eq!(
            executed["tracking"]["reproduction"]["reproExecutionCount"],
            1
        );

        task.abort();
        let _ = fs::remove_dir_all(&root);
    }

    fn seed_historical_delivery(root: &std::path::Path, aid: &str, key: &str) {
        let dir = root.join("data");
        let mut snapshot = super::read_incidents_store(&dir);
        let approval = &mut snapshot["approvals"][aid];
        assert_eq!(approval["used"], false);
        approval["used"] = json!(true);
        let delivery_key = format!("webhook:{key}");
        snapshot["dispatchLedger"] = json!({
            "delivery_keys": { (delivery_key.clone()): "prior-request" },
            "total_external_requests_sent": 1,
            "records": [{
                "request_marker": "prior-request", "delivery_key": delivery_key,
                "target_repo": approval["target_repo"], "draft_id": approval["draft_id"],
                "approval_id": aid, "action": approval["action"],
                "issue_number": approval["existing_issue_number"], "state": "confirmed",
                "body_sha256": approval["body_sha256"], "external_requests_sent": 1,
                "created_at": approval["approved_at"], "updated_at": approval["approved_at"]
            }]
        });
        super::persist_store(&dir, &snapshot).unwrap();
    }

    #[tokio::test]
    async fn explicit_approval_gate_and_historical_webhook_dedup_on_publish() {
        let (root, port, _state, task) = spawn_server("publish-gate", HostMode::Normal).await;

        let (st, rep) = send_request(
            port,
            "POST",
            "/api/af/incidents/report",
            Some(TEST_TOKEN),
            Some(&json!({
                "title": "Recurrence publish gate test",
                "summary": "Must require explicit approval and publish webhook once",
                "reproKey": "c36:publish-once",
                "failedSha": "39579b3c2"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let draft_id = rep["id"].as_str().expect("id").to_string();

        let (st, _) = send_request(
            port,
            "POST",
            "/api/af/incidents/link",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "issueRef": "chonamdoo/agentflow-desk#844"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);

        let (st, disabled) = send_request(
            port,
            "POST",
            "/api/af/incidents/publish",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "targetRepo": "chonamdoo/agentflow-desk",
                "action": "reopen",
                "issueNumber": 844
            })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::CONFLICT,
            "publish while disabled must fail: {disabled}"
        );
        assert_eq!(disabled["error"]["code"], "publish_disabled");
        assert_eq!(disabled["external_requests_sent"], 0);

        let (st, cfg_resp) = send_request(
            port,
            "POST",
            "/api/af/incidents/publish-config",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "targetRepo": "chonamdoo/agentflow-desk",
                "writerId": "desk-local-writer",
                "enable": true
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "publish-config failed: {cfg_resp}");
        assert_eq!(cfg_resp["publishConfig"]["enabled"], true);

        let create = json!({
            "draftId": draft_id,
            "targetRepo": "chonamdoo/agentflow-desk",
            "action": "create",
            "issueNumber": null
        });
        let (st, approved) = send_request(
            port,
            "POST",
            "/api/af/incidents/approve",
            Some(TEST_TOKEN),
            Some(&create),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(approved["existing_issue_number"], Value::Null);
        let mut retry = create;
        retry["approvalId"] = approved["approvalId"].clone();
        retry["offline"] = json!(true);
        let (st, blocked) = send_request(
            port,
            "POST",
            "/api/af/incidents/publish",
            Some(TEST_TOKEN),
            Some(&retry),
        )
        .await;
        assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(blocked["error"]["code"], "publish_offline");
        assert_eq!(blocked["issue_number"], Value::Null);

        let (st, no_appr) = send_request(
            port,
            "POST",
            "/api/af/incidents/publish",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "targetRepo": "chonamdoo/agentflow-desk",
                "action": "reopen",
                "issueNumber": 844
            })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "publish without approvalId must be blocked: {no_appr}"
        );
        assert_eq!(no_appr["error"]["code"], "explicit_approval_required");
        assert_eq!(no_appr["external_requests_sent"], 0);

        let (st, bad_appr) = send_request(
            port,
            "POST",
            "/api/af/incidents/publish",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "targetRepo": "chonamdoo/agentflow-desk",
                "action": "reopen",
                "issueNumber": 844,
                "approvalId": "appr-0123456789abcdef"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN);
        assert_eq!(bad_appr["error"]["code"], "approval_not_found");
        assert_eq!(bad_appr["external_requests_sent"], 0);

        let (st, appr1) = send_request(
            port,
            "POST",
            "/api/af/incidents/approve",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "targetRepo": "chonamdoo/agentflow-desk",
                "action": "reopen",
                "issueNumber": 844
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "approve failed: {appr1}");
        assert_eq!(appr1["external_requests_sent"], 0);
        let approval_id_1 = appr1["approvalId"]
            .as_str()
            .expect("approvalId")
            .to_string();

        let (st, mismatch) = send_request(
            port,
            "POST",
            "/api/af/incidents/publish",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "targetRepo": "chonamdoo/agentflow-desk",
                "action": "update",
                "issueNumber": 844,
                "approvalId": approval_id_1
            })),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN);
        assert_eq!(mismatch["error"]["code"], "approval_mismatch");
        assert_eq!(mismatch["external_requests_sent"], 0);

        let (st, _) = send_request(
            port,
            "POST",
            "/api/af/incidents/tracking",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "reproduction": { "expectedEffect": "Changed after initial approval" }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);

        let (st, stale_body) = send_request(
            port,
            "POST",
            "/api/af/incidents/publish",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "targetRepo": "chonamdoo/agentflow-desk",
                "action": "reopen",
                "issueNumber": 844,
                "approvalId": approval_id_1
            })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::CONFLICT,
            "stale body approval must be blocked: {stale_body}"
        );
        assert_eq!(stale_body["error"]["code"], "approval_stale_body_changed");
        assert_eq!(stale_body["external_requests_sent"], 0);

        let (st, appr2) = send_request(
            port,
            "POST",
            "/api/af/incidents/approve",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "targetRepo": "chonamdoo/agentflow-desk",
                "action": "reopen",
                "issueNumber": 844
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let approval_id_2 = appr2["approvalId"]
            .as_str()
            .expect("approvalId2")
            .to_string();

        let (st, inactive_pub) = send_request(
            port,
            "POST",
            "/api/af/incidents/publish",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "targetRepo": "chonamdoo/agentflow-desk",
                "action": "reopen",
                "issueNumber": 844,
                "approvalId": approval_id_2,
                "inactive": true
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT);
        assert_eq!(inactive_pub["error"]["code"], "publish_disabled");
        assert_eq!(inactive_pub["external_requests_sent"], 0);

        let (st, pub1) = send_request(
            port,
            "POST",
            "/api/af/incidents/publish",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "targetRepo": "chonamdoo/agentflow-desk",
                "action": "reopen",
                "issueNumber": 844,
                "approvalId": approval_id_2,
                "webhookDeliveryId": "wh-reopen-844-once"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::NOT_IMPLEMENTED);
        assert_eq!(pub1["error"]["code"], "publish_unsupported");
        assert_eq!(pub1["external_requests_sent"], 0);
        assert_eq!(pub1["sideEffectCount"], 0);
        seed_historical_delivery(&root, &approval_id_2, "wh-reopen-844-once");

        let (st, pub_dup_same_appr) = send_request(
            port,
            "POST",
            "/api/af/incidents/publish",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "targetRepo": "chonamdoo/agentflow-desk",
                "action": "reopen",
                "issueNumber": 844,
                "approvalId": approval_id_2,
                "webhookDeliveryId": "wh-reopen-844-once"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(pub_dup_same_appr["duplicate"], true);
        assert_eq!(pub_dup_same_appr["outcome"], "duplicate_suppressed");
        assert_eq!(pub_dup_same_appr["external_requests_sent"], 0);
        assert_eq!(pub_dup_same_appr["deliveriesForKey"], 1);
        assert_eq!(pub_dup_same_appr["totalExternalRequestsSent"], 1);

        let (st, appr3) = send_request(
            port,
            "POST",
            "/api/af/incidents/approve",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "targetRepo": "chonamdoo/agentflow-desk",
                "action": "reopen",
                "issueNumber": 844
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let approval_id_3 = appr3["approvalId"]
            .as_str()
            .expect("approvalId3")
            .to_string();

        let (st, pub_dup_new_appr) = send_request(
            port,
            "POST",
            "/api/af/incidents/publish",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "targetRepo": "chonamdoo/agentflow-desk",
                "action": "reopen",
                "issueNumber": 844,
                "approvalId": approval_id_3,
                "webhookDeliveryId": "wh-reopen-844-once"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(pub_dup_new_appr["duplicate"], true);
        assert_eq!(pub_dup_new_appr["outcome"], "duplicate_suppressed");
        assert_eq!(pub_dup_new_appr["external_requests_sent"], 0);
        assert_eq!(pub_dup_new_appr["totalExternalRequestsSent"], 1);

        let (st, reuse_used) = send_request(
            port,
            "POST",
            "/api/af/incidents/publish",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "targetRepo": "chonamdoo/agentflow-desk",
                "action": "reopen",
                "issueNumber": 844,
                "approvalId": approval_id_2,
                "webhookDeliveryId": "wh-different-delivery"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT);
        assert_eq!(reuse_used["error"]["code"], "approval_already_used");
        assert_eq!(reuse_used["external_requests_sent"], 0);

        let (st, store) =
            send_request(port, "GET", "/api/af/incidents", Some(TEST_TOKEN), None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(store["dispatchLedger"]["total_external_requests_sent"], 1);

        task.abort();
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn readonly_revoked_nonowner_offline_and_retry_counterexamples_produce_zero_side_effects()
    {
        let (root, port, _state, task) = spawn_server("counterexamples", HostMode::Normal).await;

        let (st, rep) = send_request(
            port,
            "POST",
            "/api/af/incidents/report",
            Some(TEST_TOKEN),
            Some(&json!({
                "title": "Side-effect zero counterexample incident",
                "summary": "Verify readonly, revoked, offline, and retry keep side effects at zero",
                "reproKey": "c36:zero-side-effects",
                "failedSha": "39579b3c2"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let draft_id = rep["id"].as_str().expect("draft_id").to_string();

        let (st, _) = send_request(
            port,
            "POST",
            "/api/af/incidents/publish-config",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "targetRepo": "chonamdoo/agentflow-desk",
                "writerId": "desk-local-writer",
                "enable": true
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);

        let (st, appr) = send_request(
            port,
            "POST",
            "/api/af/incidents/approve",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "targetRepo": "chonamdoo/agentflow-desk",
                "action": "create"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let approval_id = appr["approvalId"].as_str().expect("approvalId").to_string();

        let ro_token = pair_session(port, "mobile:readonly", "ReadOnlyPhone").await;
        let std_token = pair_session(port, "mobile:standard", "StandardPhone").await;

        let (st, ro_get) =
            send_request(port, "GET", "/api/af/incidents", Some(&ro_token), None).await;
        assert_eq!(
            st,
            StatusCode::OK,
            "readonly GET should be allowed: {ro_get}"
        );

        for (action, payload) in [
            ("report", json!({ "summary": "ro must fail" })),
            ("tracking", json!({ "draftId": draft_id, "assigned": true })),
            (
                "publish-config",
                json!({ "targetRepo": "chonamdoo/agentflow-desk", "enable": false }),
            ),
            (
                "approve",
                json!({ "draftId": draft_id, "targetRepo": "chonamdoo/agentflow-desk", "action": "create" }),
            ),
            (
                "publish",
                json!({ "draftId": draft_id, "targetRepo": "chonamdoo/agentflow-desk", "action": "create", "approvalId": approval_id }),
            ),
        ] {
            let (st, resp) = send_request(
                port,
                "POST",
                &format!("/api/af/incidents/{action}"),
                Some(&ro_token),
                Some(&payload),
            )
            .await;
            assert_eq!(
                st,
                StatusCode::FORBIDDEN,
                "mobile:readonly POST /api/af/incidents/{action} must be forbidden: {resp}"
            );
        }

        for (action, payload) in [
            (
                "publish-config",
                json!({ "targetRepo": "chonamdoo/agentflow-desk", "enable": false }),
            ),
            (
                "approve",
                json!({ "draftId": draft_id, "targetRepo": "chonamdoo/agentflow-desk", "action": "create" }),
            ),
            (
                "publish",
                json!({ "draftId": draft_id, "targetRepo": "chonamdoo/agentflow-desk", "action": "create", "approvalId": approval_id }),
            ),
            (
                "tracking",
                json!({ "draftId": draft_id, "issueClosure": { "closed": true, "closedBy": "std", "closureEvidence": "unprivileged" } }),
            ),
            (
                "tracking",
                json!({ "draftId": draft_id, "reproduction": { "reproExecuted": true } }),
            ),
        ] {
            let (st, resp) = send_request(
                port,
                "POST",
                &format!("/api/af/incidents/{action}"),
                Some(&std_token),
                Some(&payload),
            )
            .await;
            assert_eq!(
                st,
                StatusCode::FORBIDDEN,
                "mobile:standard privileged action {action} must require owner: {resp}"
            );
            assert_eq!(resp["error"]["code"], "owner_approval_required");
        }

        let (st, revoke_resp) = send_request(
            port,
            "DELETE",
            "/api/mobile/devices/current",
            Some(&std_token),
            None,
        )
        .await;
        assert_eq!(
            st,
            StatusCode::OK,
            "device revocation failed: {revoke_resp}"
        );

        let (st, revoked_post) = send_request(
            port,
            "POST",
            "/api/af/incidents/report",
            Some(&std_token),
            Some(&json!({ "summary": "revoked token must fail" })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::UNAUTHORIZED,
            "revoked mobile session must be rejected: {revoked_post}"
        );

        for retry_attempt in 1..=3 {
            let (st, offline_resp) = send_request(
                port,
                "POST",
                "/api/af/incidents/publish",
                Some(TEST_TOKEN),
                Some(&json!({
                    "draftId": draft_id,
                    "targetRepo": "chonamdoo/agentflow-desk",
                    "action": "create",
                    "approvalId": approval_id,
                    "webhookDeliveryId": "wh-offline-retry-1",
                    "offline": true
                })),
            )
            .await;
            assert_eq!(
                st,
                StatusCode::SERVICE_UNAVAILABLE,
                "offline publish retry #{retry_attempt} must fail cleanly: {offline_resp}"
            );
            assert_eq!(offline_resp["error"]["code"], "publish_offline");
            assert_eq!(offline_resp["external_requests_sent"], 0);
            assert_eq!(offline_resp["sideEffectCount"], 0);
            assert_eq!(offline_resp["outcome"], "blocked_offline");
            assert_eq!(offline_resp["state"]["failed"], "offline");
        }

        let (st, snapshot) =
            send_request(port, "GET", "/api/snapshot", Some(TEST_TOKEN), None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(snapshot["capabilities"]["schema"], 1);
        assert_eq!(
            snapshot["capabilities"]["items"]["af.incident_publish"],
            json!({
                "state": "unavailable",
                "reason": "disabled"
            })
        );

        let (st, store_before_online) =
            send_request(port, "GET", "/api/af/incidents", Some(TEST_TOKEN), None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(store_before_online["publishSupported"], false);
        assert_eq!(
            store_before_online["dispatchLedger"]["total_external_requests_sent"],
            0
        );
        assert_eq!(
            store_before_online["incidents"]
                .as_array()
                .expect("incidents")
                .len(),
            1
        );
        assert_eq!(
            store_before_online["approvals"][&draft_id]["approval_id"],
            approval_id
        );
        assert_eq!(store_before_online["approvals"][&draft_id]["used"], false);
        assert_eq!(
            store_before_online["approvalsById"][&approval_id]["approval_id"],
            approval_id
        );

        let (st, online_pub) = send_request(
            port,
            "POST",
            "/api/af/incidents/publish",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "targetRepo": "chonamdoo/agentflow-desk",
                "action": "create",
                "approvalId": approval_id,
                "webhookDeliveryId": "wh-offline-retry-1",
                "offline": false
            })),
        )
        .await;
        assert_eq!(st, StatusCode::NOT_IMPLEMENTED);
        assert_eq!(online_pub["error"]["code"], "publish_unsupported");
        assert_eq!(online_pub["external_requests_sent"], 0);
        assert_eq!(online_pub["sideEffectCount"], 0);
        assert_eq!(online_pub["realWorkCreated"], false);
        let (st, after_retry) =
            send_request(port, "GET", "/api/af/incidents", Some(TEST_TOKEN), None).await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(after_retry["publishSupported"], false);
        assert_eq!(after_retry["approvals"][&draft_id]["used"], false);
        assert_eq!(
            after_retry["approvals"][&draft_id],
            store_before_online["approvals"][&draft_id]
        );
        assert_eq!(
            after_retry["approvalsById"][&approval_id],
            store_before_online["approvalsById"][&approval_id]
        );
        assert_eq!(
            after_retry["dispatchLedger"],
            store_before_online["dispatchLedger"]
        );

        let (hold_root, hold_port, _hold_state, hold_task) =
            spawn_server("boot-hold", HostMode::BootHold).await;
        let (st, hold_resp) = send_request(
            hold_port,
            "POST",
            "/api/af/incidents/publish-config",
            Some(TEST_TOKEN),
            Some(&json!({ "targetRepo": "chonamdoo/agentflow-desk", "enable": true })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::CONFLICT,
            "boot hold must block publish-config: {hold_resp}"
        );
        assert_eq!(hold_resp["error"]["code"], "host_boot_hold");

        hold_task.abort();
        task.abort();
        let _ = fs::remove_dir_all(&hold_root);
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn web_and_android_contract_parity_for_incidents_overview_and_actions() {
        let (root, port, _state, task) = spawn_server("contract-parity", HostMode::Normal).await;

        let (st, empty_overview) =
            send_request(port, "GET", "/api/af/incidents", Some(TEST_TOKEN), None).await;
        assert_eq!(st, StatusCode::OK);
        assert!(
            empty_overview["drafts"].is_array(),
            "drafts must be array: {empty_overview}"
        );
        assert!(empty_overview["privateDrafts"].is_array());
        assert!(empty_overview["unobserved"].is_array());
        assert!(empty_overview["envOnly"].is_array());
        assert!(empty_overview["diagnosticDrafts"].is_array());
        assert_eq!(empty_overview["publishSupported"], false);
        assert_eq!(empty_overview["publishConfig"]["schema"], 1);
        assert_eq!(empty_overview["publishConfig"]["enabled"], false);
        assert_eq!(
            empty_overview["publishConfig"]["unattended_updates_enabled"],
            false
        );
        assert!(empty_overview["publishConfig"]["targets"].is_object());
        assert_eq!(empty_overview["dispatchLedger"]["schema"], 1);
        assert!(empty_overview["dispatchLedger"]["records"].is_array());
        assert_eq!(empty_overview["dispatchLedger"]["dropped_count"], 0);
        assert!(empty_overview["dispatchLedger"]["error_counts"].is_object());
        assert!(empty_overview["approvals"].is_object());
        assert!(empty_overview["tracking"].is_object());

        let (st, rep_share) = send_request(
            port,
            "POST",
            "/api/af/incidents/report",
            Some(TEST_TOKEN),
            Some(&json!({
                "title": "Shareable parity defect",
                "summary": "Web & Android contract check",
                "contractId": "desk_projection_parity",
                "reasonCode": "desk_surface_mismatch",
                "ownerRepo": "desk",
                "reproKey": "ew889:overview-array",
                "failedSha": "39579b3c2"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let share_id = rep_share["id"].as_str().expect("share_id").to_string();

        let (st, rep_priv) = send_request(
            port,
            "POST",
            "/api/af/incidents/report",
            Some(TEST_TOKEN),
            Some(&json!({
                "id": "priv-ew889-1",
                "title": "Private parity defect",
                "summary": "Sensitive report",
                "sensitive": true
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(rep_priv["id"], "priv-ew889-1");

        let (st, trk_resp) = send_request(
            port,
            "POST",
            "/api/af/incidents/tracking",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": share_id,
                "assigned": true,
                "assignedBy": "human",
                "reproduction": {
                    "status": "unreproduced",
                    "condition": "open /incidents on fresh server",
                    "baseSha": "39579b3c2",
                    "baseFailedTest": "incident_reopen_tracking"
                },
                "pullRequest": {
                    "url": null,
                    "author": null,
                    "approvalPolicyRef": "chonamdoo/agentflow-core#153",
                    "creationApprovedByHuman": false,
                    "merged": false,
                    "mergeSha": null
                },
                "independentReview": {
                    "reviewer": null,
                    "verdict": "pending",
                    "reviewedSha": null
                }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "tracking failed: {trk_resp}");
        assert_eq!(trk_resp["draftId"], share_id);
        assert_eq!(trk_resp["assigned"], true);
        assert_eq!(trk_resp["assignedBy"], "human");
        assert_eq!(trk_resp["reproduction"]["status"], "unreproduced");
        assert_eq!(trk_resp["reproduction"]["baseSha"], "39579b3c2");
        assert_eq!(
            trk_resp["pullRequest"]["approvalPolicyRef"],
            "chonamdoo/agentflow-core#153"
        );
        assert!(trk_resp["coreTrack"].is_null());
        assert!(trk_resp["deskTrack"].is_null());
        assert_eq!(trk_resp["lateOldKitReports"], 0);
        assert!(trk_resp["updatedAt"].is_string());

        let (st, link_resp) = send_request(
            port,
            "POST",
            "/api/af/incidents/link",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": share_id,
                "issueRef": "chonamdoo/agentflow-desk#844"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "link failed: {link_resp}");
        assert_eq!(link_resp["draft_id"], share_id);
        assert_eq!(link_resp["linked_issue"], "chonamdoo/agentflow-desk#844");
        assert_eq!(link_resp["visibility"], "shareable");
        assert!(link_resp["body"].is_string());

        let (st, cfg_resp) = send_request(
            port,
            "POST",
            "/api/af/incidents/publish-config",
            Some(TEST_TOKEN),
            Some(&json!({
                "targetRepo": "chonamdoo/agentflow-desk",
                "writerId": "desk-local-writer",
                "enable": true
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(cfg_resp["schema"], 1);
        assert_eq!(cfg_resp["enabled"], true);
        assert_eq!(cfg_resp["unattended_updates_enabled"], false);
        assert_eq!(
            cfg_resp["targets"]["chonamdoo/agentflow-desk"]["enabled"],
            true
        );

        let (st, repro_appr) = send_request(
            port,
            "POST",
            "/api/af/incidents/approve",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": share_id,
                "targetRepo": "chonamdoo/agentflow-desk",
                "action": "repro_execute"
            })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::OK,
            "repro_execute approve failed: {repro_appr}"
        );

        let (st, pub_appr) = send_request(
            port,
            "POST",
            "/api/af/incidents/approve",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": share_id,
                "targetRepo": "chonamdoo/agentflow-desk",
                "action": "reopen",
                "issueNumber": 844
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "publish approve failed: {pub_appr}");
        assert_eq!(pub_appr["schema"], 1);
        assert_eq!(pub_appr["draft_id"], share_id);
        assert_eq!(pub_appr["target_repo"], "chonamdoo/agentflow-desk");
        assert_eq!(pub_appr["action"], "reopen");
        assert_eq!(pub_appr["existing_issue_number"], 844);
        assert_eq!(pub_appr["visibility"], "shareable");
        assert_eq!(pub_appr["used"], false);
        let approval_id = pub_appr["approval_id"]
            .as_str()
            .expect("approval_id")
            .to_string();

        let (st, pub_resp) = send_request(
            port,
            "POST",
            "/api/af/incidents/publish",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": share_id,
                "targetRepo": "chonamdoo/agentflow-desk",
                "action": "reopen",
                "issueNumber": 844,
                "approvalId": approval_id
            })),
        )
        .await;
        assert_eq!(st, StatusCode::NOT_IMPLEMENTED);
        assert_eq!(pub_resp["outcome"], "unsupported");
        assert_eq!(pub_resp["target_repo"], "chonamdoo/agentflow-desk");
        assert_eq!(pub_resp["draft_id"], share_id);
        assert_eq!(pub_resp["issue_number"], 844);
        assert!(pub_resp.get("state").is_none());
        assert_eq!(pub_resp["external_requests_sent"], 0);

        let (st, full_overview) =
            send_request(port, "GET", "/api/af/incidents", Some(TEST_TOKEN), None).await;
        assert_eq!(st, StatusCode::OK);
        let drafts = full_overview["drafts"].as_array().expect("drafts array");
        assert_eq!(drafts.len(), 1);
        assert_eq!(drafts[0]["draft_id"], share_id);
        assert_eq!(drafts[0]["contract_id"], "desk_projection_parity");
        assert_eq!(drafts[0]["reason_code"], "desk_surface_mismatch");
        assert_eq!(drafts[0]["owner_repo"], "desk");
        assert_eq!(drafts[0]["status"], "confirmed");
        assert_eq!(drafts[0]["visibility"], "shareable");
        assert_eq!(drafts[0]["unique_occurrence_count"], 1);
        assert_eq!(drafts[0]["linked_issue"], "chonamdoo/agentflow-desk#844");
        assert!(drafts[0]["fingerprint"].is_string());
        assert!(drafts[0]["body"].is_string());

        let priv_drafts = full_overview["privateDrafts"]
            .as_array()
            .expect("privateDrafts array");
        assert_eq!(priv_drafts.len(), 1);
        assert_eq!(priv_drafts[0]["draft_id"], "priv-ew889-1");
        assert_eq!(priv_drafts[0]["visibility"], "private");

        assert_eq!(full_overview["approvals"][&share_id]["action"], "reopen");
        assert_eq!(full_overview["approvals"][&share_id]["used"], false);
        assert_eq!(full_overview["tracking"][&share_id]["draftId"], share_id);
        let ledger_records = full_overview["dispatchLedger"]["records"]
            .as_array()
            .expect("dispatch records");
        assert!(ledger_records.is_empty());
        assert_eq!(full_overview["dispatchLedger"]["delivery_keys"], json!({}));

        let (st, single_draft) = send_request(
            port,
            "GET",
            &format!("/api/af/incidents/drafts/{share_id}"),
            Some(TEST_TOKEN),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(single_draft["draft_id"], share_id);
        assert_eq!(single_draft["owner_repo"], "desk");
        assert_eq!(single_draft["visibility"], "shareable");

        task.abort();
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn negative_rejection_codes_cover_all_guardrails_with_zero_side_effects() {
        let (root, port, _state, task) = spawn_server("neg-codes", HostMode::Normal).await;

        let ro_err = execute_incident_action(
            &root.join("data"),
            "mobile:readonly",
            HostMode::Normal,
            "report",
            &json!({ "summary": "blocked" }),
        )
        .expect_err("readonly actor must be rejected");
        assert_eq!(ro_err.status, StatusCode::FORBIDDEN);
        assert_eq!(ro_err.code, "readonly_forbidden");

        let (st, bad_platform) = send_request(
            port,
            "POST",
            "/api/af/incidents/report",
            Some(TEST_TOKEN),
            Some(&json!({ "summary": "bad platform", "platform": "unknown_os" })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert_eq!(bad_platform["error"]["code"], "invalid_platform");

        let (st, bad_provider) = send_request(
            port,
            "POST",
            "/api/af/incidents/report",
            Some(TEST_TOKEN),
            Some(&json!({ "summary": "bad provider", "provider": "nonexistent_vendor" })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert_eq!(bad_provider["error"]["code"], "invalid_provider");

        let (st, bad_id) = send_request(
            port,
            "GET",
            "/api/af/incidents/drafts/-bad..id",
            Some(TEST_TOKEN),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert_eq!(bad_id["error"]["code"], "invalid_request");

        let (st, missing) = send_request(
            port,
            "GET",
            "/api/af/incidents/drafts/missing-draft-id",
            Some(TEST_TOKEN),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::NOT_FOUND);
        assert_eq!(missing["error"]["code"], "draft_not_found");

        let (st, rep) = send_request(
            port,
            "POST",
            "/api/af/incidents/report",
            Some(TEST_TOKEN),
            Some(&json!({ "summary": "validation base draft" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let draft_id = rep["id"].as_str().expect("id").to_string();

        let (st, missing_rev_sha) = send_request(
            port,
            "POST",
            "/api/af/incidents/tracking",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "independentReview": { "reviewer": "neon", "verdict": "approved" }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert_eq!(missing_rev_sha["error"]["code"], "review_sha_required");

        let (st, inactive_exec) = send_request(
            port,
            "POST",
            "/api/af/incidents/tracking",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "inactive": true,
                "reproduction": { "reproExecuted": true }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT);
        assert_eq!(inactive_exec["error"]["code"], "repro_execution_inactive");

        let (st, reopen_no_num) = send_request(
            port,
            "POST",
            "/api/af/incidents/approve",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "targetRepo": "chonamdoo/agentflow-desk",
                "action": "reopen"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert_eq!(
            reopen_no_num["error"]["code"],
            "issue_number_required_for_reopen"
        );

        let (st, _) = send_request(
            port,
            "POST",
            "/api/af/incidents/publish-config",
            Some(TEST_TOKEN),
            Some(&json!({
                "targetRepo": "chonamdoo/agentflow-desk",
                "writerId": "desk-local-writer",
                "enable": true
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);

        let (st, bad_appr_fmt) = send_request(
            port,
            "POST",
            "/api/af/incidents/publish",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "targetRepo": "chonamdoo/agentflow-desk",
                "action": "create",
                "approvalId": "not-an-approval-id"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN);
        assert_eq!(bad_appr_fmt["error"]["code"], "invalid_approval_id");

        let (st, _) = send_request(
            port,
            "POST",
            "/api/af/incidents/report",
            Some(TEST_TOKEN),
            Some(&json!({
                "id": "priv-neg-1",
                "summary": "private secret report",
                "sensitive": true
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);

        let (st, priv_appr) = send_request(
            port,
            "POST",
            "/api/af/incidents/approve",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": "priv-neg-1",
                "targetRepo": "chonamdoo/agentflow-desk",
                "action": "create"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN);
        assert_eq!(
            priv_appr["error"]["code"],
            "private_draft_publish_forbidden"
        );

        task.abort();
        let _ = fs::remove_dir_all(&root);
    }

    #[tokio::test]
    async fn r2_security_immutability_review_tracks_split_merge_corrupt_and_caps() {
        let (root, port, _state, task) = spawn_server("r2-reg", HostMode::Normal).await;

        let (st, nested_exec) = send_request(
            port,
            "POST",
            "/api/af/incidents/report",
            Some(TEST_TOKEN),
            Some(&json!({
                "summary": "nested reproExecuted bypass attempt",
                "reproduction": { "reproExecuted": true }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN);
        assert_eq!(
            nested_exec["error"]["code"],
            "repro_execution_requires_separate_approval"
        );
        assert_eq!(nested_exec["realWorkCreated"], false);

        let (st, nested_repro) = send_request(
            port,
            "POST",
            "/api/af/incidents/report",
            Some(TEST_TOKEN),
            Some(&json!({
                "summary": "nested status reproduced bypass attempt",
                "reproduction": { "status": "reproduced" }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN);
        assert_eq!(
            nested_repro["error"]["code"],
            "repro_execution_requires_separate_approval"
        );

        let (st, rep_a) = send_request(
            port,
            "POST",
            "/api/af/incidents/report",
            Some(TEST_TOKEN),
            Some(&json!({
                "summary": "R2 primary draft A",
                "reproKey": "r2:primary",
                "failedSha": "39579b3c2"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let draft_a = rep_a["id"].as_str().expect("draft_a").to_string();

        let (st, bypass_status) = send_request(
            port,
            "POST",
            "/api/af/incidents/tracking",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_a,
                "reproduction": { "status": "reproduced" }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN);
        assert_eq!(
            bypass_status["error"]["code"],
            "repro_execution_requires_approval"
        );

        let (st, no_reviewer) = send_request(
            port,
            "POST",
            "/api/af/incidents/tracking",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_a,
                "pullRequest": { "headSha": "aaaa111" },
                "independentReview": { "verdict": "approved", "reviewedSha": "aaaa111" }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert_eq!(no_reviewer["error"]["code"], "reviewer_required");

        let (st, approved_before_author) = send_request(
            port,
            "POST",
            "/api/af/incidents/tracking",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_a,
                "pullRequest": { "headSha": "aaaa111" },
                "independentReview": {
                    "reviewer": "alice",
                    "verdict": "approved",
                    "reviewedSha": "aaaa111"
                }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(
            approved_before_author["tracking"]["lifecycleSummary"]["finalShaReviewValid"],
            true
        );

        let (st, backfill_self) = send_request(
            port,
            "POST",
            "/api/af/incidents/tracking",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_a,
                "pullRequest": { "author": "alice" }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT);
        assert_eq!(backfill_self["error"]["code"], "self_review_forbidden");

        let (st, head_move_with_pending) = send_request(
            port,
            "POST",
            "/api/af/incidents/tracking",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_a,
                "pullRequest": { "author": "bob", "headSha": "bbbb222" },
                "independentReview": { "reviewer": null, "verdict": "pending", "reviewedSha": null }
            })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::OK,
            "head move with pending failed: {head_move_with_pending}"
        );
        assert_eq!(
            head_move_with_pending["tracking"]["independentReview"]["stale"],
            true
        );
        assert_eq!(
            head_move_with_pending["tracking"]["independentReview"]["staleReviewHistory"]
                .as_array()
                .expect("stale history")
                .len(),
            1
        );
        assert_eq!(
            head_move_with_pending["tracking"]["lifecycleSummary"]["finalShaReviewValid"],
            false
        );

        let (st, _) = send_request(
            port,
            "POST",
            "/api/af/incidents/tracking",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_a,
                "pullRequest": { "merged": true, "mergeSha": "cccc333" },
                "issueClosure": {
                    "closed": true,
                    "closedBy": "chonamdoo",
                    "closureEvidence": "verified on cccc333"
                }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);

        let (st, unmerge) = send_request(
            port,
            "POST",
            "/api/af/incidents/tracking",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_a,
                "pullRequest": { "merged": false }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT);
        assert_eq!(unmerge["error"]["code"], "immutable_merge_history");

        let (st, rewrite_merge_sha) = send_request(
            port,
            "POST",
            "/api/af/incidents/tracking",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_a,
                "pullRequest": { "mergeSha": "dddd444" }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT);
        assert_eq!(
            rewrite_merge_sha["error"]["code"],
            "immutable_merge_history"
        );

        let (st, unclose) = send_request(
            port,
            "POST",
            "/api/af/incidents/tracking",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_a,
                "issueClosure": { "closed": false }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT);
        assert_eq!(unclose["error"]["code"], "immutable_closure_history");

        let std_token = pair_session(port, "mobile:standard", "StdR2Phone").await;
        for payload in [
            json!({ "draftId": draft_a, "issueClosure": { "closed": false } }),
            json!({ "draftId": draft_a, "pullRequest": { "headSha": "eeee555" } }),
            json!({ "draftId": draft_a, "independentReview": { "reviewer": "neon", "verdict": "approved", "reviewedSha": "bbbb222" } }),
            json!({ "draftId": draft_a, "rollout": { "deployed": true } }),
            json!({ "draftId": draft_a, "coreTrack": { "issueRef": "chonamdoo/agentflow-core#1" } }),
            json!({ "draftId": draft_a, "coreTrack": Value::Null }),
            json!({ "draftId": draft_a, "deskTrack": Value::Null }),
            json!({ "draftId": draft_a, "fixVerification": { "sameTestPassed": true } }),
            json!({ "draftId": draft_a, "postMergeReplay": { "mainSha": "eeee555", "reproduced": false } }),
        ] {
            let (st, resp) = send_request(
                port,
                "POST",
                "/api/af/incidents/tracking",
                Some(&std_token),
                Some(&payload),
            )
            .await;
            assert_eq!(
                st,
                StatusCode::FORBIDDEN,
                "non-owner must be blocked: {resp}"
            );
            assert_eq!(resp["error"]["code"], "owner_approval_required");
        }

        let (st, bad_policy) = send_request(
            port,
            "POST",
            "/api/af/incidents/tracking",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_a,
                "coreTrack": {
                    "issueRef": "chonamdoo/agentflow-core#10",
                    "pullRequest": { "approvalPolicyRef": "evil/repo#1" }
                }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert_eq!(bad_policy["error"]["code"], "invalid_request");

        let (st, ok_track) = send_request(
            port,
            "POST",
            "/api/af/incidents/tracking",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_a,
                "coreTrack": {
                    "issueRef": "chonamdoo/agentflow-core#10",
                    "pullRequest": {
                        "url": "https://github.com/chonamdoo/agentflow-core/pull/11",
                        "author": "worker-core"
                    }
                }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(
            ok_track["tracking"]["coreTrack"]["pullRequest"]["approvalPolicyRef"],
            super::DEFAULT_APPROVAL_POLICY_REF
        );

        let (st, merged_tracks) = send_request(
            port,
            "POST",
            "/api/af/incidents/tracking",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_a,
                "coreTrack": {
                    "issueRef": "chonamdoo/agentflow-core#10",
                    "pullRequest": {
                        "url": "https://github.com/chonamdoo/agentflow-core/pull/11",
                        "author": "worker-core",
                        "headSha": "cccc111",
                        "merged": true,
                        "mergeSha": "cccc999"
                    }
                },
                "deskTrack": {
                    "issueRef": "chonamdoo/agentflow-desk#20",
                    "pullRequest": {
                        "url": "https://github.com/chonamdoo/agentflow-desk/pull/21",
                        "author": "worker-desk",
                        "headSha": "dddd111",
                        "merged": true,
                        "mergeSha": "dddd999"
                    }
                }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "merged tracks setup: {merged_tracks}");

        for null_track in [
            json!({ "draftId": draft_a, "coreTrack": Value::Null }),
            json!({ "draftId": draft_a, "deskTrack": Value::Null }),
        ] {
            let (st, blocked) = send_request(
                port,
                "POST",
                "/api/af/incidents/tracking",
                Some(TEST_TOKEN),
                Some(&null_track),
            )
            .await;
            assert_eq!(
                st,
                StatusCode::CONFLICT,
                "clearing merged track must fail: {blocked}"
            );
            assert_eq!(blocked["error"]["code"], "immutable_merge_history");
        }

        let long_id = format!("inc-{}", "a".repeat(120));
        let (st, _) = send_request(
            port,
            "POST",
            "/api/af/incidents/report",
            Some(TEST_TOKEN),
            Some(&json!({ "id": long_id, "summary": "long id split test" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);

        let (st, split_resp) = send_request(
            port,
            "POST",
            "/api/af/incidents/split",
            Some(TEST_TOKEN),
            Some(&json!({ "draftId": long_id, "occurrences": ["occ-1"] })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let split_id = split_resp["split"]["draft_id"]
            .as_str()
            .expect("split draft_id")
            .to_string();
        assert!(split_id.len() <= 128);
        assert!(super::is_valid_incident_id(&split_id));

        let (st, fetched_split) = send_request(
            port,
            "GET",
            &format!("/api/af/incidents/drafts/{split_id}"),
            Some(TEST_TOKEN),
            None,
        )
        .await;
        assert_eq!(
            st,
            StatusCode::OK,
            "split draft must be persisted: {fetched_split}"
        );

        let (st, bad_merge_missing) = send_request(
            port,
            "POST",
            "/api/af/incidents/merge",
            Some(TEST_TOKEN),
            Some(&json!({ "targetId": long_id, "sourceId": "nonexistent-source" })),
        )
        .await;
        assert_eq!(st, StatusCode::NOT_FOUND);
        assert_eq!(bad_merge_missing["error"]["code"], "draft_not_found");

        let (st, merged_resp) = send_request(
            port,
            "POST",
            "/api/af/incidents/merge",
            Some(TEST_TOKEN),
            Some(&json!({ "targetId": long_id, "sourceId": split_id })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "merge failed: {merged_resp}");
        assert!(
            merged_resp["aliases"]
                .as_array()
                .expect("aliases")
                .iter()
                .any(|a| a == &json!(split_id))
        );
        assert_eq!(merged_resp["unique_occurrence_count"], 2);
        let (st, merged_src_gone) = send_request(
            port,
            "GET",
            &format!("/api/af/incidents/drafts/{split_id}"),
            Some(TEST_TOKEN),
            None,
        )
        .await;
        assert_eq!(
            st,
            StatusCode::NOT_FOUND,
            "merged source must be removed: {merged_src_gone}"
        );

        let (st, bad_cfg_id) = send_request(
            port,
            "POST",
            "/api/af/incidents/publish-config",
            Some(TEST_TOKEN),
            Some(&json!({ "id": "-bad..id", "targetRepo": "chonamdoo/agentflow-desk", "enable": true })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert_eq!(bad_cfg_id["error"]["code"], "invalid_request");

        let (st, bad_diag_id) = send_request(
            port,
            "POST",
            "/api/af/incidents/forward-diagnostic",
            Some(TEST_TOKEN),
            Some(&json!({ "diagnosticDraftId": "-bad..id" })),
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST);
        assert_eq!(bad_diag_id["error"]["code"], "invalid_request");

        let (st, _) = send_request(
            port,
            "POST",
            "/api/af/incidents/publish-config",
            Some(TEST_TOKEN),
            Some(&json!({ "targetRepo": "chonamdoo/agentflow-desk", "writerId": "w1", "enable": true })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);

        let (st, rep_b) = send_request(
            port,
            "POST",
            "/api/af/incidents/report",
            Some(TEST_TOKEN),
            Some(&json!({ "summary": "R2 second draft B" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let draft_b = rep_b["id"].as_str().expect("draft_b").to_string();

        let (st, appr_a) = send_request(
            port,
            "POST",
            "/api/af/incidents/approve",
            Some(TEST_TOKEN),
            Some(&json!({ "draftId": draft_a, "targetRepo": "chonamdoo/agentflow-desk", "action": "create" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let aid_a = appr_a["approvalId"].as_str().expect("aid_a").to_string();

        let (st, pub_a) = send_request(
            port,
            "POST",
            "/api/af/incidents/publish",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_a,
                "targetRepo": "chonamdoo/agentflow-desk",
                "action": "create",
                "approvalId": aid_a,
                "webhookDeliveryId": "wh-cross-draft-collision"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::NOT_IMPLEMENTED);
        assert_eq!(pub_a["external_requests_sent"], 0);
        seed_historical_delivery(&root, &aid_a, "wh-cross-draft-collision");

        let (st, appr_b) = send_request(
            port,
            "POST",
            "/api/af/incidents/approve",
            Some(TEST_TOKEN),
            Some(&json!({ "draftId": draft_b, "targetRepo": "chonamdoo/agentflow-desk", "action": "create" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let aid_b = appr_b["approvalId"].as_str().expect("aid_b").to_string();

        let (st, collision) = send_request(
            port,
            "POST",
            "/api/af/incidents/publish",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_b,
                "targetRepo": "chonamdoo/agentflow-desk",
                "action": "create",
                "approvalId": aid_b,
                "webhookDeliveryId": "wh-cross-draft-collision"
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT);
        assert_eq!(collision["error"]["code"], "delivery_key_conflict");
        assert_eq!(collision["external_requests_sent"], 0);

        let (hold_root, hold_port, _hold_state, hold_task) =
            spawn_server("boot-hold-repro", HostMode::BootHold).await;
        let (st, hold_rep) = send_request(
            hold_port,
            "POST",
            "/api/af/incidents/report",
            Some(TEST_TOKEN),
            Some(&json!({ "summary": "boot hold repro exec test" })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        let hold_id = hold_rep["id"].as_str().expect("hold_id").to_string();
        let (st, hold_exec) = send_request(
            hold_port,
            "POST",
            "/api/af/incidents/tracking",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": hold_id,
                "reproduction": { "reproExecuted": true }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT);
        assert_eq!(hold_exec["error"]["code"], "host_boot_hold");

        let corrupt_path = hold_root.join("data").join("af-incidents.json");
        fs::write(&corrupt_path, "{not-valid-json").expect("write corrupt store");
        let (st, corrupt_get) = send_request(
            hold_port,
            "GET",
            "/api/af/incidents",
            Some(TEST_TOKEN),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(corrupt_get["error"]["code"], "incidents_store_corrupt");
        let (st, corrupt_post) = send_request(
            hold_port,
            "POST",
            "/api/af/incidents/report",
            Some(TEST_TOKEN),
            Some(&json!({ "summary": "must not wipe corrupt store" })),
        )
        .await;
        assert_eq!(st, StatusCode::INTERNAL_SERVER_ERROR);
        assert_eq!(corrupt_post["error"]["code"], "incidents_store_corrupt");
        assert_eq!(
            fs::read_to_string(&corrupt_path).expect("read corrupt file"),
            "{not-valid-json"
        );

        let mut cap_store = super::empty_incidents_store();
        for idx in 0..(super::MAX_APPROVALS + 10) {
            let rec = super::IncidentApprovalRecord {
                schema: 1,
                approval_id: format!("appr-{idx:016x}"),
                draft_id: "d1".to_string(),
                target_repo: "chonamdoo/agentflow-desk".to_string(),
                action: "create".to_string(),
                existing_issue_number: None,
                visibility: "shareable".to_string(),
                body_sha256: BUILD_SHA256.to_string(),
                approved_by: "desktop_owner:local".to_string(),
                approved_at: format!("2026-12-13T00:00:{:02}Z", idx % 60),
                used: idx % 2 == 0,
                draft_body_snapshot: None,
            };
            super::store_approval(&mut cap_store, &rec);
        }
        assert_eq!(
            cap_store["approvals"].as_object().expect("approvals").len(),
            super::MAX_APPROVALS
        );
        for idx in 0..(super::MAX_SIGNALS_LEDGER + 10) {
            super::store_signal_entry(
                &mut cap_store,
                &format!("sig:{idx}"),
                &super::SignalDedupEntry {
                    draft_id: "d1".to_string(),
                    recorded_at: format!("2026-12-13T00:{:02}:00Z", idx % 60),
                    seen_count: 1,
                },
            );
        }
        assert_eq!(
            cap_store["signalsLedger"]
                .as_object()
                .expect("signals")
                .len(),
            super::MAX_SIGNALS_LEDGER
        );
        let mut cap_ledger = super::IncidentDispatchLedger::default();
        for idx in 0..(super::MAX_DELIVERY_KEYS + 10) {
            let k = format!("webhook:k-{idx:04}");
            cap_ledger
                .delivery_keys
                .insert(k.clone(), format!("req-{idx:04}"));
            super::prune_delivery_keys(&mut cap_ledger, &k);
        }
        assert_eq!(cap_ledger.delivery_keys.len(), super::MAX_DELIVERY_KEYS);

        hold_task.abort();
        task.abort();
        let _ = fs::remove_dir_all(&hold_root);
        let _ = fs::remove_dir_all(&root);
    }
}
