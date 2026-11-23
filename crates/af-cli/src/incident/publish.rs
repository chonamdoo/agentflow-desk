use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use af_install::fsutil;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::model::{IncidentDraft, Visibility, contains_disallowed_leak, render_allowlisted_body};
use super::store::{IncidentStore, ensure_dir_mode, read_json_or_default, write_json_atomic};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PublishAction {
    Create,
    Update,
    Reopen,
}

impl PublishAction {
    pub fn parse(raw: &str) -> Option<Self> {
        match raw {
            "create" => Some(Self::Create),
            "update" => Some(Self::Update),
            "reopen" => Some(Self::Reopen),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Update => "update",
            Self::Reopen => "reopen",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DispatchErrorKind {
    Offline,
    PermissionDenied,
    RateLimited,
    QueueSaturated,
    ResponseLost,
    Other,
}

impl DispatchErrorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Offline => "offline",
            Self::PermissionDenied => "permission_denied",
            Self::RateLimited => "rate_limited",
            Self::QueueSaturated => "queue_saturated",
            Self::ResponseLost => "response_lost",
            Self::Other => "other",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DispatchState {
    PendingConfirmation,
    Confirmed,
    Failed(DispatchErrorKind),
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct TargetRepoConfig {
    pub enabled: bool,
    pub writer_id: String,
    pub authoritative_state_root: String,
    pub writer_registry_dir: Option<String>,
    pub allowed_fields: BTreeSet<String>,
    pub max_pending_queue: usize,
    pub min_comment_interval_secs: u64,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct PublishConfig {
    pub schema: u32,
    pub enabled: bool,
    pub unattended_updates_enabled: bool,
    pub targets: BTreeMap<String, TargetRepoConfig>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ApprovalRecord {
    pub schema: u32,
    pub approval_id: String,
    pub draft_id: String,
    pub target_repo: String,
    pub action: PublishAction,
    pub existing_issue_number: Option<u64>,
    pub visibility: Visibility,
    pub body_sha256: String,
    pub approved_by: String,
    pub approved_at: String,
    pub used: bool,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct DispatchRecord {
    pub request_marker: String,
    pub target_repo: String,
    pub draft_id: String,
    pub fingerprint: String,
    pub action: PublishAction,
    pub issue_number: Option<u64>,
    pub occurrence_ids: BTreeSet<String>,
    pub state: DispatchState,
    pub body_sha256: String,
    pub created_at: String,
    pub updated_at: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct DispatchLedger {
    pub schema: u32,
    pub records: Vec<DispatchRecord>,
    pub dropped_count: u64,
    pub error_counts: BTreeMap<String, u64>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct WriterLease {
    pub schema: u32,
    pub target_repo: String,
    pub writer_id: String,
    pub authoritative_state_root: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteIssue {
    pub number: u64,
    pub closed: bool,
    pub body: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransportError {
    pub kind: DispatchErrorKind,
    pub message: String,
}

pub trait IssueTransport {
    fn search_by_terms(
        &mut self,
        target_repo: &str,
        terms: &[String],
    ) -> Result<Option<RemoteIssue>, TransportError>;
    fn find_by_marker(
        &mut self,
        target_repo: &str,
        marker: &str,
    ) -> Result<Option<RemoteIssue>, TransportError>;
    fn create_issue(
        &mut self,
        target_repo: &str,
        title: &str,
        body: &str,
    ) -> Result<u64, TransportError>;
    fn comment_issue(
        &mut self,
        target_repo: &str,
        issue_number: u64,
        body: &str,
    ) -> Result<(), TransportError>;
    fn reopen_issue(
        &mut self,
        target_repo: &str,
        issue_number: u64,
        body: &str,
    ) -> Result<(), TransportError>;
}

pub struct GhCliTransport;

impl IssueTransport for GhCliTransport {
    fn search_by_terms(
        &mut self,
        target_repo: &str,
        terms: &[String],
    ) -> Result<Option<RemoteIssue>, TransportError> {
        for term in terms {
            let out = Command::new("gh")
                .args([
                    "issue",
                    "list",
                    "--repo",
                    target_repo,
                    "--state",
                    "all",
                    "--search",
                    term,
                    "--json",
                    "number,state,body",
                    "--limit",
                    "5",
                ])
                .output()
                .map_err(|e| TransportError {
                    kind: DispatchErrorKind::Offline,
                    message: format!("gh exec failed: {e}"),
                })?;
            if !out.status.success() {
                return Err(classify_gh_stderr(&String::from_utf8_lossy(&out.stderr)));
            }
            let arr: Vec<Value> =
                serde_json::from_slice(&out.stdout).map_err(|e| TransportError {
                    kind: DispatchErrorKind::Other,
                    message: format!("gh output parse failed: {e}"),
                })?;
            for item in arr {
                let body = item.get("body").and_then(Value::as_str).unwrap_or("");
                if body.contains(term)
                    && let Some(num) = item.get("number").and_then(Value::as_u64)
                {
                    let closed = item
                        .get("state")
                        .and_then(Value::as_str)
                        .is_some_and(|s| s.eq_ignore_ascii_case("closed"));
                    return Ok(Some(RemoteIssue {
                        number: num,
                        closed,
                        body: body.to_owned(),
                    }));
                }
            }
        }
        Ok(None)
    }

    fn find_by_marker(
        &mut self,
        target_repo: &str,
        marker: &str,
    ) -> Result<Option<RemoteIssue>, TransportError> {
        self.search_by_terms(target_repo, &[marker.to_owned()])
    }

    fn create_issue(
        &mut self,
        target_repo: &str,
        title: &str,
        body: &str,
    ) -> Result<u64, TransportError> {
        let out = Command::new("gh")
            .args([
                "issue",
                "create",
                "--repo",
                target_repo,
                "--title",
                title,
                "--body",
                body,
            ])
            .output()
            .map_err(|e| TransportError {
                kind: DispatchErrorKind::ResponseLost,
                message: format!("gh create exec failed: {e}"),
            })?;
        if !out.status.success() {
            return Err(classify_gh_stderr(&String::from_utf8_lossy(&out.stderr)));
        }
        let url = String::from_utf8_lossy(&out.stdout);
        url.trim()
            .rsplit('/')
            .next()
            .and_then(|s| s.parse::<u64>().ok())
            .ok_or_else(|| TransportError {
                kind: DispatchErrorKind::ResponseLost,
                message: "cannot parse created issue number".into(),
            })
    }

    fn comment_issue(
        &mut self,
        target_repo: &str,
        issue_number: u64,
        body: &str,
    ) -> Result<(), TransportError> {
        let num = issue_number.to_string();
        let out = Command::new("gh")
            .args([
                "issue",
                "comment",
                &num,
                "--repo",
                target_repo,
                "--body",
                body,
            ])
            .output()
            .map_err(|e| TransportError {
                kind: DispatchErrorKind::ResponseLost,
                message: format!("gh comment exec failed: {e}"),
            })?;
        if !out.status.success() {
            return Err(classify_gh_stderr(&String::from_utf8_lossy(&out.stderr)));
        }
        Ok(())
    }

    fn reopen_issue(
        &mut self,
        target_repo: &str,
        issue_number: u64,
        body: &str,
    ) -> Result<(), TransportError> {
        let num = issue_number.to_string();
        let out = Command::new("gh")
            .args([
                "issue",
                "reopen",
                &num,
                "--repo",
                target_repo,
                "--comment",
                body,
            ])
            .output()
            .map_err(|e| TransportError {
                kind: DispatchErrorKind::ResponseLost,
                message: format!("gh reopen exec failed: {e}"),
            })?;
        if !out.status.success() {
            return Err(classify_gh_stderr(&String::from_utf8_lossy(&out.stderr)));
        }
        Ok(())
    }
}

fn classify_gh_stderr(stderr: &str) -> TransportError {
    let lower = stderr.to_ascii_lowercase();
    let kind = if lower.contains("403")
        || lower.contains("permission")
        || lower.contains("forbidden")
        || lower.contains("unauthorized")
    {
        DispatchErrorKind::PermissionDenied
    } else if lower.contains("rate limit")
        || lower.contains("429")
        || lower.contains("secondary rate")
    {
        DispatchErrorKind::RateLimited
    } else if lower.contains("network")
        || lower.contains("dns")
        || lower.contains("connection refused")
        || lower.contains("no such host")
    {
        DispatchErrorKind::Offline
    } else if lower.contains("timeout") || lower.contains("eof") || lower.contains("reset by peer")
    {
        DispatchErrorKind::ResponseLost
    } else {
        DispatchErrorKind::Other
    };
    TransportError {
        kind,
        message: stderr.trim().chars().take(200).collect(),
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct RecurrenceProvenance {
    pub binary_version: String,
    pub binary_sha256: Option<String>,
    pub kit_version: Option<String>,
    pub kit_sha256: Option<String>,
    pub desk_version: Option<String>,
    pub desk_sha256: Option<String>,
    pub provenance_verified: bool,
    pub binary_fix_included: Option<bool>,
    pub kit_fix_included: Option<bool>,
    pub desk_fix_included: Option<bool>,
    pub same_contract_violation: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReopenDecision {
    ReopenWithApproval,
    AggregateOnly,
    LinkNewIssue,
    NeedsHumanTriage,
}

pub fn evaluate_reopen(prov: &RecurrenceProvenance) -> ReopenDecision {
    if !prov.same_contract_violation {
        return ReopenDecision::LinkNewIssue;
    }
    if !prov.provenance_verified {
        return ReopenDecision::NeedsHumanTriage;
    }
    let desk_present = prov.desk_version.is_some() || prov.desk_sha256.is_some();
    match (prov.binary_fix_included, prov.kit_fix_included) {
        (None, _) | (_, None) => ReopenDecision::NeedsHumanTriage,
        (Some(true), Some(false)) => ReopenDecision::AggregateOnly,
        (Some(true), Some(true)) => {
            if desk_present {
                match prov.desk_fix_included {
                    Some(true) => ReopenDecision::ReopenWithApproval,
                    Some(false) => ReopenDecision::AggregateOnly,
                    None => ReopenDecision::NeedsHumanTriage,
                }
            } else if prov.desk_fix_included == Some(false) {
                ReopenDecision::AggregateOnly
            } else {
                ReopenDecision::ReopenWithApproval
            }
        }
        (Some(false), _) => ReopenDecision::AggregateOnly,
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct PublishOutcome {
    pub outcome: String,
    pub target_repo: String,
    pub draft_id: String,
    pub request_marker: Option<String>,
    pub issue_number: Option<u64>,
    pub state: Option<DispatchState>,
    pub external_requests_sent: u64,
}

pub struct PublishStore {
    state_root: PathBuf,
    incidents_root: PathBuf,
}

#[derive(Clone, Debug)]
pub struct PublishRequest<'a> {
    pub draft_id: &'a str,
    pub target_repo: &'a str,
    pub action: PublishAction,
    pub existing_issue_number: Option<u64>,
    pub approval_id: &'a str,
    pub now_ts: &'a str,
}

impl PublishStore {
    pub fn from_state_root(state_root: &Path) -> Self {
        Self {
            state_root: state_root.to_path_buf(),
            incidents_root: state_root.join("incidents"),
        }
    }

    pub fn from_process() -> Result<Self, (String, u8)> {
        let state =
            af_install::state_root::state_root(&af_install::state_root::Env::from_process())
                .map_err(|e| (format!("publish store state_root: {e}"), 1))?;
        Ok(Self::from_state_root(&state))
    }

    fn config_path(&self) -> PathBuf {
        self.incidents_root.join("publish_config.json")
    }

    fn approvals_dir(&self) -> PathBuf {
        self.incidents_root.join("approvals")
    }

    fn ledger_path(&self) -> PathBuf {
        self.incidents_root.join("dispatch_ledger.json")
    }

    fn lock_path(&self) -> PathBuf {
        self.incidents_root.join(".publish.lock")
    }

    fn ensure_dirs(&self) -> Result<(), (String, u8)> {
        ensure_dir_mode(&self.incidents_root, 0o700)?;
        ensure_dir_mode(&self.approvals_dir(), 0o700)?;
        Ok(())
    }

    fn with_lock<T>(&self, f: impl FnOnce() -> Result<T, (String, u8)>) -> Result<T, (String, u8)> {
        self.ensure_dirs()?;
        let deadline = std::time::Instant::now() + Duration::from_secs(15);
        let lock = crate::control::TimedLock::acquire_until(
            &self.lock_path(),
            "incident-publish",
            deadline,
            crate::control::HolderKillPolicy::AfterOwnerAge,
        )
        .map_err(|e| match e {
            crate::control::LockError::Busy(m) => (format!("busy: {m}"), 3),
            crate::control::LockError::Io(ioe) => (format!("incident publish lock: {ioe}"), 1),
        })?;
        let out = f();
        drop(lock);
        out
    }

    pub fn read_config(&self) -> Result<PublishConfig, (String, u8)> {
        read_json_or_default(&self.config_path(), || PublishConfig {
            schema: 1,
            enabled: false,
            unattended_updates_enabled: false,
            targets: BTreeMap::new(),
        })
    }

    pub fn configure_target(
        &self,
        target_repo: &str,
        writer_id: &str,
        writer_registry_dir: Option<&Path>,
        enable: bool,
    ) -> Result<PublishConfig, (String, u8)> {
        validate_repo_slug(target_repo)?;
        self.with_lock(|| {
            let canonical_root = fs::canonicalize(&self.state_root)
                .unwrap_or_else(|_| self.state_root.clone())
                .to_string_lossy()
                .into_owned();
            let mut cfg = self.read_config()?;
            cfg.schema = 1;
            if enable {
                cfg.enabled = true;
            }
            let mut allowed_fields = BTreeSet::new();
            for f in [
                "schema",
                "draft_id",
                "fingerprint",
                "aliases",
                "contract_id",
                "observation_point_id",
                "reason_code",
                "owner_repo",
                "status",
                "unique_occurrence_count",
                "versions",
                "request_marker",
            ] {
                allowed_fields.insert(f.to_owned());
            }
            if let Some(reg_dir) = writer_registry_dir {
                claim_single_writer(reg_dir, target_repo, writer_id, &canonical_root)?;
            }
            cfg.targets.insert(
                target_repo.to_owned(),
                TargetRepoConfig {
                    enabled: enable,
                    writer_id: writer_id.to_owned(),
                    authoritative_state_root: canonical_root,
                    writer_registry_dir: writer_registry_dir
                        .map(|p| p.to_string_lossy().into_owned()),
                    allowed_fields,
                    max_pending_queue: 32,
                    min_comment_interval_secs: 300,
                },
            );
            write_json_atomic(&self.config_path(), &cfg)?;
            Ok(cfg)
        })
    }

    pub fn read_ledger(&self) -> Result<DispatchLedger, (String, u8)> {
        read_json_or_default(&self.ledger_path(), || DispatchLedger {
            schema: 1,
            records: Vec::new(),
            dropped_count: 0,
            error_counts: BTreeMap::new(),
        })
    }

    pub fn approve(
        &self,
        draft_id: &str,
        target_repo: &str,
        action: PublishAction,
        existing_issue_number: Option<u64>,
        approved_at: &str,
    ) -> Result<ApprovalRecord, (String, u8)> {
        validate_repo_slug(target_repo)?;
        if matches!(action, PublishAction::Update | PublishAction::Reopen)
            && existing_issue_number.is_none()
        {
            return Err((format!("{} requires --issue <number>", action.as_str()), 2));
        }
        self.with_lock(|| {
            let incident_store = IncidentStore::from_state_root(&self.state_root);
            let draft = incident_store.show_scoped(draft_id, true)?;
            if draft.visibility != Visibility::Shareable {
                return Err((
                    "private_draft_forbidden: sensitive/private drafts cannot be approved for external publishing"
                        .into(),
                    2,
                ));
            }
            let fp = draft.fingerprint.as_deref().ok_or_else(|| {
                (
                    "unclassified_draft_forbidden: draft must have a contract fingerprint before approval"
                        .into(),
                    2,
                )
            })?;
            let marker = compute_request_marker(target_repo, fp, action, &draft);
            let payload = render_publish_body(&draft, &marker)?;
            let body_sha256 = fsutil::sha256_hex(payload.as_bytes());
            let approval_id = format!(
                "appr-{}",
                &fsutil::sha256_hex(
                    format!(
                        "{draft_id}|{target_repo}|{}|{body_sha256}|{approved_at}",
                        action.as_str()
                    )
                    .as_bytes()
                )[..16]
            );
            let rec = ApprovalRecord {
                schema: 1,
                approval_id: approval_id.clone(),
                draft_id: draft_id.to_owned(),
                target_repo: target_repo.to_owned(),
                action,
                existing_issue_number,
                visibility: draft.visibility,
                body_sha256,
                approved_by: "human_outside_scope".into(),
                approved_at: approved_at.to_owned(),
                used: false,
            };
            write_json_atomic(
                &self.approvals_dir().join(format!("{approval_id}.json")),
                &rec,
            )?;
            Ok(rec)
        })
    }

    pub fn publish_with_transport(
        &self,
        req: &PublishRequest<'_>,
        transport: &mut impl IssueTransport,
    ) -> Result<PublishOutcome, (String, u8)> {
        self.with_lock(|| self.publish_locked(req, transport))
    }

    fn publish_locked(
        &self,
        req: &PublishRequest<'_>,
        transport: &mut impl IssueTransport,
    ) -> Result<PublishOutcome, (String, u8)> {
        let PublishRequest {
            draft_id,
            target_repo,
            action,
            existing_issue_number,
            approval_id,
            now_ts,
        } = *req;
        validate_repo_slug(target_repo)?;
        validate_approval_id(approval_id)?;
        if matches!(action, PublishAction::Update | PublishAction::Reopen)
            && existing_issue_number.is_none()
        {
            return Err((format!("{} requires --issue <number>", action.as_str()), 2));
        }

        let cfg = self.read_config()?;
        let Some(target) = cfg.targets.get(target_repo) else {
            return Ok(PublishOutcome {
                outcome: "disabled_by_default".into(),
                target_repo: target_repo.into(),
                draft_id: draft_id.into(),
                request_marker: None,
                issue_number: None,
                state: None,
                external_requests_sent: 0,
            });
        };
        if !cfg.enabled || !target.enabled {
            return Ok(PublishOutcome {
                outcome: "disabled_by_default".into(),
                target_repo: target_repo.into(),
                draft_id: draft_id.into(),
                request_marker: None,
                issue_number: None,
                state: None,
                external_requests_sent: 0,
            });
        }

        let canonical_root = fs::canonicalize(&self.state_root)
            .unwrap_or_else(|_| self.state_root.clone())
            .to_string_lossy()
            .into_owned();
        if target.authoritative_state_root != canonical_root {
            return Ok(PublishOutcome {
                outcome: "not_authoritative_writer".into(),
                target_repo: target_repo.into(),
                draft_id: draft_id.into(),
                request_marker: None,
                issue_number: None,
                state: None,
                external_requests_sent: 0,
            });
        }
        if let Some(reg_dir) = &target.writer_registry_dir
            && !verify_single_writer(
                Path::new(reg_dir),
                target_repo,
                &target.writer_id,
                &canonical_root,
            )?
        {
            return Ok(PublishOutcome {
                outcome: "not_authoritative_writer".into(),
                target_repo: target_repo.into(),
                draft_id: draft_id.into(),
                request_marker: None,
                issue_number: None,
                state: None,
                external_requests_sent: 0,
            });
        }

        let incident_store = IncidentStore::from_state_root(&self.state_root);
        let draft = incident_store.show_scoped(draft_id, true)?;
        if draft.visibility != Visibility::Shareable {
            return Err((
                "visibility_changed: private drafts cannot be published externally".into(),
                2,
            ));
        }
        let fp = draft
            .fingerprint
            .as_deref()
            .ok_or_else(|| ("draft lacks fingerprint".into(), 2))?
            .to_owned();
        let marker = compute_request_marker(target_repo, &fp, action, &draft);
        let body = render_publish_body(&draft, &marker)?;
        let body_sha256 = fsutil::sha256_hex(body.as_bytes());

        let approval_path = self.approvals_dir().join(format!("{approval_id}.json"));
        let mut approval: ApprovalRecord = read_json_strict(&approval_path)?;
        if approval.used
            || approval.draft_id != draft.draft_id
            || approval.target_repo != target_repo
            || approval.action != action
            || approval.existing_issue_number != existing_issue_number
            || approval.visibility != draft.visibility
            || approval.body_sha256 != body_sha256
        {
            return Err((
                "approval_mismatch: draft content, visibility, action, target, or issue changed after approval; re-approval required"
                    .into(),
                2,
            ));
        }

        let mut ledger = self.read_ledger()?;
        let occ_ids: BTreeSet<String> = draft
            .occurrences
            .iter()
            .map(|o| o.occurrence_id.clone())
            .collect();

        if let Some(confirmed) = ledger.records.iter().find(|r| {
            r.target_repo == target_repo
                && r.fingerprint == fp
                && r.state == DispatchState::Confirmed
                && occ_ids.is_subset(&r.occurrence_ids)
        }) {
            return Ok(PublishOutcome {
                outcome: "already_dispatched".into(),
                target_repo: target_repo.into(),
                draft_id: draft_id.into(),
                request_marker: Some(confirmed.request_marker.clone()),
                issue_number: confirmed.issue_number,
                state: Some(DispatchState::Confirmed),
                external_requests_sent: 0,
            });
        }

        if let Some(pending_idx) = ledger.records.iter().position(|r| {
            r.target_repo == target_repo
                && r.fingerprint == fp
                && r.state == DispatchState::PendingConfirmation
        }) {
            let pending_marker = ledger.records[pending_idx].request_marker.clone();
            match transport.find_by_marker(target_repo, &pending_marker) {
                Ok(Some(remote)) => {
                    ledger.records[pending_idx].issue_number = Some(remote.number);
                    ledger.records[pending_idx].state = DispatchState::Confirmed;
                    ledger.records[pending_idx].updated_at = now_ts.to_owned();
                    write_json_atomic(&self.ledger_path(), &ledger)?;
                    approval.used = true;
                    write_json_atomic(&approval_path, &approval)?;
                    return Ok(PublishOutcome {
                        outcome: "confirmed_from_pending".into(),
                        target_repo: target_repo.into(),
                        draft_id: draft_id.into(),
                        request_marker: Some(pending_marker),
                        issue_number: Some(remote.number),
                        state: Some(DispatchState::Confirmed),
                        external_requests_sent: 1,
                    });
                }
                Ok(None) => {
                    return Ok(PublishOutcome {
                        outcome: "pending_confirmation".into(),
                        target_repo: target_repo.into(),
                        draft_id: draft_id.into(),
                        request_marker: Some(pending_marker),
                        issue_number: ledger.records[pending_idx].issue_number,
                        state: Some(DispatchState::PendingConfirmation),
                        external_requests_sent: 1,
                    });
                }
                Err(err) => {
                    *ledger
                        .error_counts
                        .entry(err.kind.as_str().to_owned())
                        .or_insert(0) += 1;
                    write_json_atomic(&self.ledger_path(), &ledger)?;
                    return Ok(PublishOutcome {
                        outcome: "pending_confirmation".into(),
                        target_repo: target_repo.into(),
                        draft_id: draft_id.into(),
                        request_marker: Some(pending_marker),
                        issue_number: ledger.records[pending_idx].issue_number,
                        state: Some(DispatchState::PendingConfirmation),
                        external_requests_sent: 1,
                    });
                }
            }
        }

        let pending_count = ledger
            .records
            .iter()
            .filter(|r| r.state == DispatchState::PendingConfirmation)
            .count();
        if pending_count >= target.max_pending_queue {
            ledger.dropped_count += 1;
            *ledger
                .error_counts
                .entry(DispatchErrorKind::QueueSaturated.as_str().to_owned())
                .or_insert(0) += 1;
            write_json_atomic(&self.ledger_path(), &ledger)?;
            return Ok(PublishOutcome {
                outcome: "queue_saturated".into(),
                target_repo: target_repo.into(),
                draft_id: draft_id.into(),
                request_marker: None,
                issue_number: None,
                state: Some(DispatchState::Failed(DispatchErrorKind::QueueSaturated)),
                external_requests_sent: 0,
            });
        }

        if action == PublishAction::Create
            && let Some(linked) = draft.linked_issue.as_deref()
            && let Some(num) = linked_issue_number_for_repo(linked, target_repo)
        {
            return Ok(PublishOutcome {
                outcome: "existing_issue_found".into(),
                target_repo: target_repo.into(),
                draft_id: draft_id.into(),
                request_marker: Some(marker),
                issue_number: Some(num),
                state: None,
                external_requests_sent: 0,
            });
        }

        if action == PublishAction::Update && target.min_comment_interval_secs > 0 {
            let now_secs = parse_rfc3339_secs(now_ts);
            let throttled = ledger.records.iter().rev().find(|r| {
                r.target_repo == target_repo
                    && r.fingerprint == fp
                    && r.action == PublishAction::Update
                    && matches!(
                        r.state,
                        DispatchState::Confirmed | DispatchState::PendingConfirmation
                    )
            });
            if let (Some(now_s), Some(last)) = (now_secs, throttled)
                && let Some(last_s) = parse_rfc3339_secs(&last.updated_at)
                && now_s.saturating_sub(last_s) < target.min_comment_interval_secs
            {
                return Ok(PublishOutcome {
                    outcome: "comment_throttled".into(),
                    target_repo: target_repo.into(),
                    draft_id: draft_id.into(),
                    request_marker: Some(marker),
                    issue_number: existing_issue_number,
                    state: Some(DispatchState::Failed(DispatchErrorKind::RateLimited)),
                    external_requests_sent: 0,
                });
            }
        }

        let mut search_terms = vec![fp.clone()];
        search_terms.extend(draft.aliases.iter().cloned());
        let mut requests_sent: u64 = 1;
        let existing_remote = match transport.search_by_terms(target_repo, &search_terms) {
            Ok(found) => found,
            Err(err) => {
                *ledger
                    .error_counts
                    .entry(err.kind.as_str().to_owned())
                    .or_insert(0) += 1;
                write_json_atomic(&self.ledger_path(), &ledger)?;
                return Ok(PublishOutcome {
                    outcome: format!("transport_{}", err.kind.as_str()),
                    target_repo: target_repo.into(),
                    draft_id: draft_id.into(),
                    request_marker: Some(marker),
                    issue_number: existing_issue_number,
                    state: Some(DispatchState::Failed(err.kind)),
                    external_requests_sent: requests_sent,
                });
            }
        };

        if action == PublishAction::Create
            && let Some(remote) = existing_remote
        {
            return Ok(PublishOutcome {
                outcome: "existing_issue_found".into(),
                target_repo: target_repo.into(),
                draft_id: draft_id.into(),
                request_marker: Some(marker),
                issue_number: Some(remote.number),
                state: None,
                external_requests_sent: requests_sent,
            });
        }

        ledger.records.push(DispatchRecord {
            request_marker: marker.clone(),
            target_repo: target_repo.to_owned(),
            draft_id: draft_id.to_owned(),
            fingerprint: fp.clone(),
            action,
            issue_number: existing_issue_number,
            occurrence_ids: occ_ids,
            state: DispatchState::PendingConfirmation,
            body_sha256: body_sha256.clone(),
            created_at: now_ts.to_owned(),
            updated_at: now_ts.to_owned(),
        });
        let rec_idx = ledger.records.len() - 1;
        write_json_atomic(&self.ledger_path(), &ledger)?;

        requests_sent += 1;
        let title = format!(
            "[incident] {} ({})",
            draft.contract_id.as_str(),
            draft.reason_code.as_str()
        );
        let send_res: Result<u64, TransportError> = match action {
            PublishAction::Create => transport.create_issue(target_repo, &title, &body),
            PublishAction::Update => {
                let num = existing_issue_number
                    .ok_or_else(|| ("update requires --issue <number>".into(), 2))?;
                transport
                    .comment_issue(target_repo, num, &body)
                    .map(|()| num)
            }
            PublishAction::Reopen => {
                let num = existing_issue_number
                    .ok_or_else(|| ("reopen requires --issue <number>".into(), 2))?;
                transport
                    .reopen_issue(target_repo, num, &body)
                    .map(|()| num)
            }
        };

        match send_res {
            Ok(issue_num) => {
                ledger.records[rec_idx].issue_number = Some(issue_num);
                ledger.records[rec_idx].state = DispatchState::Confirmed;
                ledger.records[rec_idx].updated_at = now_ts.to_owned();
                write_json_atomic(&self.ledger_path(), &ledger)?;
                approval.used = true;
                write_json_atomic(&approval_path, &approval)?;
                Ok(PublishOutcome {
                    outcome: "confirmed".into(),
                    target_repo: target_repo.into(),
                    draft_id: draft_id.into(),
                    request_marker: Some(marker),
                    issue_number: Some(issue_num),
                    state: Some(DispatchState::Confirmed),
                    external_requests_sent: requests_sent,
                })
            }
            Err(err) if err.kind == DispatchErrorKind::ResponseLost => {
                *ledger
                    .error_counts
                    .entry(err.kind.as_str().to_owned())
                    .or_insert(0) += 1;
                ledger.records[rec_idx].state = DispatchState::PendingConfirmation;
                ledger.records[rec_idx].updated_at = now_ts.to_owned();
                write_json_atomic(&self.ledger_path(), &ledger)?;
                Ok(PublishOutcome {
                    outcome: "pending_confirmation".into(),
                    target_repo: target_repo.into(),
                    draft_id: draft_id.into(),
                    request_marker: Some(marker),
                    issue_number: existing_issue_number,
                    state: Some(DispatchState::PendingConfirmation),
                    external_requests_sent: requests_sent,
                })
            }
            Err(err) => {
                *ledger
                    .error_counts
                    .entry(err.kind.as_str().to_owned())
                    .or_insert(0) += 1;
                ledger.records[rec_idx].state = DispatchState::Failed(err.kind);
                ledger.records[rec_idx].updated_at = now_ts.to_owned();
                write_json_atomic(&self.ledger_path(), &ledger)?;
                Ok(PublishOutcome {
                    outcome: format!("transport_{}", err.kind.as_str()),
                    target_repo: target_repo.into(),
                    draft_id: draft_id.into(),
                    request_marker: Some(marker),
                    issue_number: existing_issue_number,
                    state: Some(DispatchState::Failed(err.kind)),
                    external_requests_sent: requests_sent,
                })
            }
        }
    }
}

pub fn compute_request_marker(
    target_repo: &str,
    fingerprint: &str,
    action: PublishAction,
    draft: &IncidentDraft,
) -> String {
    let mut occs: Vec<&str> = draft
        .occurrences
        .iter()
        .map(|o| o.occurrence_id.as_str())
        .collect();
    occs.sort();
    let seed = format!(
        "{target_repo}|{fingerprint}|{}|{}",
        action.as_str(),
        occs.join(",")
    );
    format!(
        "af-incident-req:{}",
        &fsutil::sha256_hex(seed.as_bytes())[..24]
    )
}

pub fn render_publish_body(draft: &IncidentDraft, marker: &str) -> Result<String, (String, u8)> {
    let base = render_allowlisted_body(draft);
    let mut parsed: Value =
        serde_json::from_str(&base).map_err(|e| (format!("render_publish_body parse: {e}"), 1))?;
    if let Some(obj) = parsed.as_object_mut() {
        obj.insert("request_marker".into(), json!(marker));
    }
    let rendered = serde_json::to_string_pretty(&parsed)
        .map_err(|e| (format!("render_publish_body serialize: {e}"), 1))?;
    if contains_disallowed_leak(&rendered) {
        return Err((
            "allowlist_violation: rendered publish body failed leak recheck; 0 requests sent"
                .into(),
            2,
        ));
    }
    Ok(rendered)
}

fn validate_repo_slug(repo: &str) -> Result<(), (String, u8)> {
    let Some((owner, name)) = repo.split_once('/') else {
        return Err(("target repo must have form <owner>/<repo>".into(), 2));
    };
    let ok = |s: &str| {
        !s.is_empty()
            && s.len() <= 64
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    };
    if !ok(owner) || !ok(name) {
        return Err(("invalid target repo slug".into(), 2));
    }
    Ok(())
}

fn writer_lease_path(reg_dir: &Path, target_repo: &str) -> PathBuf {
    let key = &fsutil::sha256_hex(target_repo.as_bytes())[..24];
    reg_dir.join(format!("writer-{key}.json"))
}

fn validate_approval_id(id: &str) -> Result<(), (String, u8)> {
    let valid = id.strip_prefix("appr-").is_some_and(|hex| {
        hex.len() == 16
            && hex
                .bytes()
                .all(|b| b.is_ascii_hexdigit() && !b.is_ascii_uppercase())
    });
    if !valid {
        return Err((
            "invalid_approval_id: approval id must match appr-<16 lowercase hex>".into(),
            2,
        ));
    }
    Ok(())
}

fn linked_issue_number_for_repo(linked: &str, target_repo: &str) -> Option<u64> {
    let prefix = format!("{target_repo}#");
    linked.strip_prefix(&prefix)?.parse::<u64>().ok()
}

fn parse_rfc3339_secs(ts: &str) -> Option<u64> {
    let b = ts.as_bytes();
    if b.len() < 20
        || b[4] != b'-'
        || b[7] != b'-'
        || b[10] != b'T'
        || b[13] != b':'
        || b[16] != b':'
    {
        return None;
    }
    let year: i64 = ts[0..4].parse().ok()?;
    let month: i64 = ts[5..7].parse().ok()?;
    let day: i64 = ts[8..10].parse().ok()?;
    let hour: i64 = ts[11..13].parse().ok()?;
    let min: i64 = ts[14..16].parse().ok()?;
    let sec: i64 = ts[17..19].parse().ok()?;
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || hour > 23 || min > 59 || sec > 59 {
        return None;
    }
    let y = year - i64::from(month <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let m = month + if month > 2 { -3 } else { 9 };
    let doy = (153 * m + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    let total = days * 86_400 + hour * 3_600 + min * 60 + sec;
    u64::try_from(total).ok()
}

fn claim_single_writer(
    reg_dir: &Path,
    target_repo: &str,
    writer_id: &str,
    canonical_root: &str,
) -> Result<(), (String, u8)> {
    ensure_dir_mode(reg_dir, 0o700)?;
    let path = writer_lease_path(reg_dir, target_repo);
    let lease = WriterLease {
        schema: 1,
        target_repo: target_repo.to_owned(),
        writer_id: writer_id.to_owned(),
        authoritative_state_root: canonical_root.to_owned(),
    };
    let bytes = serde_json::to_vec_pretty(&lease)
        .map_err(|e| (format!("serialize writer lease: {e}"), 1))?;
    match OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(&path)
    {
        Ok(mut f) => {
            f.write_all(&bytes)
                .and_then(|()| f.write_all(b"\n"))
                .and_then(|()| f.sync_all())
                .map_err(|e| (format!("write writer lease: {e}"), 1))?;
            drop(f);
            let dir = fs::File::open(reg_dir).map_err(|e| (format!("open reg dir: {e}"), 1))?;
            dir.sync_all()
                .map_err(|e| (format!("sync reg dir: {e}"), 1))?;
            Ok(())
        }
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {
            let existing: WriterLease = read_json_strict(&path)?;
            if existing.writer_id != writer_id
                || existing.authoritative_state_root != canonical_root
            {
                return Err((
                    format!(
                        "single_writer_conflict: target {target_repo} is already claimed by writer {}",
                        existing.writer_id
                    ),
                    2,
                ));
            }
            Ok(())
        }
        Err(e) => Err((format!("claim writer lease: {e}"), 1)),
    }
}

fn verify_single_writer(
    reg_dir: &Path,
    target_repo: &str,
    writer_id: &str,
    canonical_root: &str,
) -> Result<bool, (String, u8)> {
    let path = writer_lease_path(reg_dir, target_repo);
    let mut file = match fsutil::open_nofollow(&path) {
        Ok(f) => f,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err((format!("open writer lease {}: {e}", path.display()), 1)),
    };
    let meta = file
        .metadata()
        .map_err(|e| (format!("fstat writer lease: {e}"), 1))?;
    if !meta.is_file() {
        return Ok(false);
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|e| (format!("read writer lease: {e}"), 1))?;
    let lease: WriterLease =
        serde_json::from_slice(&bytes).map_err(|e| (format!("parse writer lease: {e}"), 2))?;
    Ok(lease.target_repo == target_repo
        && lease.writer_id == writer_id
        && lease.authoritative_state_root == canonical_root)
}

fn read_json_strict<T: for<'de> Deserialize<'de>>(path: &Path) -> Result<T, (String, u8)> {
    let mut file = fsutil::open_nofollow(path)
        .map_err(|e| (format!("missing or unsafe file {}: {e}", path.display()), 2))?;
    let meta = file
        .metadata()
        .map_err(|e| (format!("fstat {}: {e}", path.display()), 2))?;
    if !meta.is_file() {
        return Err((format!("missing or unsafe file: {}", path.display()), 2));
    }
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|e| (format!("read {}: {e}", path.display()), 1))?;
    serde_json::from_slice(&bytes).map_err(|e| (format!("parse {}: {e}", path.display()), 2))
}
