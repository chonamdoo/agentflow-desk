use std::collections::{BTreeMap, BTreeSet};

use af_adr_lint::diff::FileStatus;
use af_adr_lint::rules::is_forbidden_secret_filename;
use af_arch_lint::glob::normalize_posix_path;
use af_desk_db::completion_checks::{
    COMPLETION_CHECK_TURN_KIND, CompletionCheckChainRecord, CompletionCheckFailureSummary,
    REASON_LIMIT_REACHED, REASON_NO_PROGRESS, REASON_RETRY_UNAVAILABLE, REASON_STOPPED,
    STATE_REPORTED, STATUS_FAILED, STATUS_NOT_RUN, STATUS_PASSED, parse_last_result,
};
use af_desk_db::models::{ProjectRecord, TurnRecord};
use af_redact::redact_sensitive_text_untruncated;
use af_review_gate::manifest::{
    DiffIntegrity, ExcludeReason, ItemDisposition, MANIFEST_SCHEMA, ManifestItem, ReviewManifest,
};
use af_review_gate::policy::GatePolicy;
use af_review_gate::tier::{RiskTier, TierReason, classify_tier};
use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const RISK_BRIEFING_SCHEMA: u32 = 1;
pub const MAX_HARDEST_TO_UNDO_PATHS: usize = 50;
pub const MAX_VERIFIED_SCOPE_ITEMS: usize = 50;
pub const MAX_UNVERIFIED_SCOPE_ITEMS: usize = 50;

pub const REASON_NO_COMPLETION_CHECKS_RUN: &str = "no_completion_checks_run";
pub const REASON_CONFIG_CHANGED: &str = "config_changed";
pub const REASON_NEWER_TURN: &str = "newer_turn";
pub const REASON_CHECK_IN_PROGRESS: &str = "check_in_progress";
pub const STATUS_STALE: &str = "stale";

const EXTRA_HARD_TO_UNDO_GLOBS: [&str; 6] = [
    "**/auth.*",
    "**/auth_*",
    "**/security.*",
    "**/security_*",
    "**/signing.*",
    "**/policy.*",
];

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HardToUndoPath {
    pub path: String,
    pub reason: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub matched_glob: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScopeCheckEntry {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub command: Option<String>,
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub timed_out: Option<bool>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chain_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub origin_turn_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RiskBriefing {
    pub schema: u32,
    pub risk_tier: RiskTier,
    pub hardest_to_undo_paths: Vec<HardToUndoPath>,
    pub hardest_to_undo_total_count: usize,
    pub hardest_to_undo_truncated: bool,
    pub diff_incomplete: bool,
    pub verified_scope: Vec<ScopeCheckEntry>,
    pub unverified_scope: Vec<ScopeCheckEntry>,
    pub verified_truncated: bool,
    pub unverified_truncated: bool,
}

pub struct RiskBriefingInput<'a> {
    pub files: &'a [Value],
    pub diff_incomplete: bool,
    pub configured_commands: &'a [String],
    pub configured_hash: Option<&'a str>,
    pub latest_chain: Option<&'a CompletionCheckChainRecord>,
    pub latest_non_check_turn_id: Option<&'a str>,
    pub target_turn_id: Option<&'a str>,
}

pub async fn compute_risk_briefing_async(
    project: Option<ProjectRecord>,
    files: Vec<Value>,
    diff_incomplete: bool,
    latest_chain: Option<CompletionCheckChainRecord>,
    latest_non_check_turn_id: Option<String>,
    target_turn_id: Option<String>,
) -> Option<RiskBriefing> {
    tokio::task::spawn_blocking(move || {
        let (configured_hash, configured_commands) = match project.as_ref() {
            Some(proj) => crate::completion_checks::project_check_commands_and_hash(proj),
            None => (None, Vec::new()),
        };
        build_risk_briefing(&RiskBriefingInput {
            files: &files,
            diff_incomplete,
            configured_commands: &configured_commands,
            configured_hash: configured_hash.as_deref(),
            latest_chain: latest_chain.as_ref(),
            latest_non_check_turn_id: latest_non_check_turn_id.as_deref(),
            target_turn_id: target_turn_id.as_deref(),
        })
    })
    .await
    .ok()
}

pub fn latest_non_check_turn_id(
    turns: &[TurnRecord],
    excluded_turn_ids: &[String],
) -> Option<String> {
    turns
        .iter()
        .rev()
        .find(|t| {
            t.status != "queued"
                && t.kind.as_deref() != Some(COMPLETION_CHECK_TURN_KIND)
                && !excluded_turn_ids.iter().any(|id| id == &t.id)
        })
        .map(|t| t.id.clone())
}

pub fn build_risk_briefing(input: &RiskBriefingInput<'_>) -> RiskBriefing {
    let policy = briefing_policy();
    let manifest = manifest_from_diff_files(input.files, input.diff_incomplete, &policy);
    let outcome = classify_tier(&manifest, &policy);

    let (hardest_to_undo_paths, hardest_to_undo_total_count, hardest_to_undo_truncated) =
        extract_hardest_to_undo_paths(&outcome.reasons);

    let (verified_scope, unverified_scope, verified_truncated, unverified_truncated) =
        build_check_scopes(input);

    RiskBriefing {
        schema: RISK_BRIEFING_SCHEMA,
        risk_tier: outcome.tier,
        hardest_to_undo_paths,
        hardest_to_undo_total_count,
        hardest_to_undo_truncated,
        diff_incomplete: input.diff_incomplete,
        verified_scope,
        unverified_scope,
        verified_truncated,
        unverified_truncated,
    }
}

fn briefing_policy() -> GatePolicy {
    let mut policy = GatePolicy::default();
    for glob in EXTRA_HARD_TO_UNDO_GLOBS {
        if !policy.tier.human_required_globs.iter().any(|g| g == glob) {
            policy.tier.human_required_globs.push(glob.to_string());
        }
    }
    policy
}

fn sanitize_path(raw: &str) -> String {
    let cleaned: String = raw.chars().filter(|c| !c.is_control()).collect();
    normalize_posix_path(cleaned.trim())
}

fn redact_display_text(raw: &str) -> String {
    let cleaned: String = raw.chars().filter(|c| !c.is_control()).collect();
    redact_sensitive_text_untruncated(cleaned.trim())
}

fn parse_file_status(raw: Option<&str>) -> FileStatus {
    match raw {
        Some("add" | "added") => FileStatus::Added,
        Some("delete" | "deleted") => FileStatus::Deleted,
        Some("rename" | "renamed") => FileStatus::Renamed,
        _ => FileStatus::Modified,
    }
}

fn manifest_from_diff_files(
    files: &[Value],
    diff_incomplete: bool,
    policy: &GatePolicy,
) -> ReviewManifest {
    let mut items = Vec::with_capacity(files.len());
    let mut policy_paths_touched = BTreeSet::new();

    for entry in files {
        let Some(raw_path) = entry.get("path").and_then(Value::as_str) else {
            continue;
        };
        let path = sanitize_path(raw_path);
        if path.is_empty() {
            continue;
        }
        let old_path = entry
            .get("previousPath")
            .or_else(|| entry.get("oldPath"))
            .and_then(Value::as_str)
            .map(sanitize_path)
            .filter(|old| !old.is_empty() && old != &path);

        if policy.is_policy_path(&path) {
            policy_paths_touched.insert(path.clone());
        }
        if let Some(ref old) = old_path
            && policy.is_policy_path(old)
        {
            policy_paths_touched.insert(old.clone());
        }

        let is_secret = is_forbidden_secret_filename(&path)
            || old_path
                .as_deref()
                .is_some_and(is_forbidden_secret_filename);
        let is_binary = entry
            .get("binary")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let disposition = if is_secret {
            ItemDisposition::Excluded(ExcludeReason::SecretPath)
        } else if is_binary && !policy.is_always_reviewable(&path) {
            ItemDisposition::Excluded(ExcludeReason::Binary)
        } else {
            ItemDisposition::Reviewable
        };

        items.push(ManifestItem {
            path,
            old_path,
            status: parse_file_status(entry.get("change").and_then(Value::as_str)),
            disposition,
            hunks: Vec::new(),
            added: 0,
            removed: 0,
        });
    }

    items.sort_by(|a, b| {
        a.path
            .cmp(&b.path)
            .then_with(|| a.old_path.cmp(&b.old_path))
    });

    let integrity = if diff_incomplete {
        DiffIntegrity::Truncated
    } else {
        DiffIntegrity::Complete
    };

    ReviewManifest {
        schema: MANIFEST_SCHEMA.to_string(),
        base_sha: "diff-base".to_string(),
        head_sha: "diff-head".to_string(),
        range_base_sha: "diff-base".to_string(),
        round: 1,
        policy_sha256: policy.canonical_sha256(),
        diff_sha256: String::new(),
        integrity,
        items,
        policy_paths_touched: policy_paths_touched.into_iter().collect(),
    }
}

fn reason_priority(reason: &str) -> u8 {
    match reason {
        "secret_path" => 0,
        "migration_path" => 1,
        "auth_security_path" => 2,
        "ci_or_config_path" => 3,
        "policy_path" => 4,
        "legal_notice_path" => 5,
        _ => 6,
    }
}

fn classify_glob_reason(glob: &str) -> &'static str {
    let lower = glob.to_ascii_lowercase();
    if lower.contains("migration") || lower.contains("migrate.rs") || lower.contains("drizzle") {
        "migration_path"
    } else if lower.contains("auth")
        || lower.contains("security")
        || lower.contains("signing")
        || lower.contains("keys")
        || lower.contains("certs")
        || lower.contains("trusted_keys")
        || lower.contains("entitlements")
        || lower.contains(".pem")
        || lower.contains(".key")
        || lower.contains(".p12")
        || lower.contains(".jks")
        || lower.contains(".keystore")
        || lower.contains(".cer")
        || lower.contains(".crt")
        || lower.contains(".der")
        || lower.contains(".asc")
        || lower.contains(".gpg")
    {
        "auth_security_path"
    } else if lower.contains(".github")
        || lower.contains("workflow")
        || lower.contains("deploy")
        || lower.contains("dockerfile")
        || lower.contains("makefile")
        || lower.contains("build.rs")
        || lower.contains("cargo.toml")
        || lower.contains("package.json")
        || lower.contains("skills.lock.json")
        || lower.contains(".gitattributes")
    {
        "ci_or_config_path"
    } else if lower.contains("policy")
        || lower.contains("review.md")
        || lower.contains("agents.md")
        || lower.contains("claude.md")
        || lower.contains(".agent-flow")
        || lower.contains("af-adr-lint")
        || lower.contains("af-arch-lint")
        || lower.contains("af-review-gate")
        || lower.contains("lint-diff.sh")
        || lower.contains("check-adr-ci.sh")
        || lower.contains("check-skills-ci.sh")
        || lower.contains("contracts.md")
        || lower.contains("design/model")
        || lower.contains("contracts")
    {
        "policy_path"
    } else if lower.contains("license")
        || lower.contains("licence")
        || lower.contains("third_party_notices")
    {
        "legal_notice_path"
    } else {
        "human_required_path"
    }
}

fn classify_policy_path_reason(path: &str) -> &'static str {
    let lower = path.to_ascii_lowercase();
    if lower.starts_with(".github/") || lower.ends_with(".gitattributes") {
        "ci_or_config_path"
    } else {
        "policy_path"
    }
}

fn record_hard_to_undo(
    map: &mut BTreeMap<String, HardToUndoPath>,
    raw_path: &str,
    reason: &'static str,
    matched_glob: Option<String>,
) {
    let path = redact_display_text(raw_path);
    if path.is_empty() {
        return;
    }
    let candidate = HardToUndoPath {
        path: path.clone(),
        reason: reason.to_string(),
        matched_glob,
    };
    match map.get(&path) {
        Some(existing) if reason_priority(&existing.reason) <= reason_priority(reason) => {}
        _ => {
            map.insert(path, candidate);
        }
    }
}

fn extract_hardest_to_undo_paths(reasons: &[TierReason]) -> (Vec<HardToUndoPath>, usize, bool) {
    let mut by_path: BTreeMap<String, HardToUndoPath> = BTreeMap::new();
    for reason in reasons {
        match reason {
            TierReason::SecretPathTouched { path } => {
                record_hard_to_undo(&mut by_path, path, "secret_path", None);
            }
            TierReason::PolicyPathTouched { path } => {
                record_hard_to_undo(&mut by_path, path, classify_policy_path_reason(path), None);
            }
            TierReason::HumanRequiredPath { path, glob } => {
                record_hard_to_undo(
                    &mut by_path,
                    path,
                    classify_glob_reason(glob),
                    Some(glob.clone()),
                );
            }
            TierReason::DiffIncomplete { .. }
            | TierReason::IncrementalManifestNotAllowed { .. }
            | TierReason::InvalidManifestPath { .. }
            | TierReason::InvalidManifestMetadata { .. }
            | TierReason::DocsOnly { .. }
            | TierReason::NonDocPaths { .. }
            | TierReason::NoChangedPaths
            | TierReason::ReviewerEscalated { .. } => {}
        }
    }

    let mut entries: Vec<HardToUndoPath> = by_path.into_values().collect();
    entries.sort_by(|a, b| {
        reason_priority(&a.reason)
            .cmp(&reason_priority(&b.reason))
            .then_with(|| a.path.cmp(&b.path))
    });
    let total = entries.len();
    let truncated = total > MAX_HARDEST_TO_UNDO_PATHS;
    entries.truncate(MAX_HARDEST_TO_UNDO_PATHS);
    (entries, total, truncated)
}

fn scope_status_rank(status: &str) -> u8 {
    match status {
        STATUS_FAILED => 0,
        STATUS_STALE => 1,
        STATUS_NOT_RUN => 2,
        _ => 3,
    }
}

fn make_entry(
    command: Option<String>,
    status: &str,
    reason: Option<&str>,
    exit_code: Option<i32>,
    timed_out: Option<bool>,
    chain: Option<&CompletionCheckChainRecord>,
) -> ScopeCheckEntry {
    ScopeCheckEntry {
        command,
        status: status.to_string(),
        reason: reason.map(ToString::to_string),
        exit_code,
        timed_out,
        chain_id: chain.map(|c| c.id.clone()),
        origin_turn_id: chain.map(|c| c.origin_turn_id.clone()),
    }
}

fn push_unverified_commands_or_indicator(
    unverified: &mut Vec<ScopeCheckEntry>,
    commands: &[String],
    status: &str,
    reason: Option<&str>,
    chain: Option<&CompletionCheckChainRecord>,
) {
    if commands.is_empty() {
        unverified.push(make_entry(None, status, reason, None, None, chain));
        return;
    }
    for cmd in commands {
        unverified.push(make_entry(
            Some(cmd.clone()),
            status,
            reason,
            None,
            None,
            chain,
        ));
    }
}

fn build_check_scopes(
    input: &RiskBriefingInput<'_>,
) -> (Vec<ScopeCheckEntry>, Vec<ScopeCheckEntry>, bool, bool) {
    let commands: Vec<String> = input
        .configured_commands
        .iter()
        .map(|c| redact_display_text(c))
        .collect();
    let mut verified = Vec::new();
    let mut unverified = Vec::new();

    let Some(chain) = input.latest_chain else {
        push_unverified_commands_or_indicator(
            &mut unverified,
            &commands,
            STATUS_NOT_RUN,
            Some(REASON_NO_COMPLETION_CHECKS_RUN),
            None,
        );
        return finalize_scopes(verified, unverified);
    };

    if chain.state != STATE_REPORTED {
        push_unverified_commands_or_indicator(
            &mut unverified,
            &commands,
            STATUS_NOT_RUN,
            Some(REASON_CHECK_IN_PROGRESS),
            Some(chain),
        );
        return finalize_scopes(verified, unverified);
    }

    let config_stale = input
        .configured_hash
        .is_some_and(|h| h != chain.commands_hash)
        || (input.configured_hash.is_none() && chain.status.as_deref() == Some(STATUS_PASSED));
    let turn_stale = input.target_turn_id.is_none()
        && input
            .latest_non_check_turn_id
            .is_some_and(|tid| tid != chain.origin_turn_id);
    if config_stale || turn_stale {
        let stale_reason = if config_stale {
            REASON_CONFIG_CHANGED
        } else {
            REASON_NEWER_TURN
        };
        if !commands.is_empty() {
            push_unverified_commands_or_indicator(
                &mut unverified,
                &commands,
                STATUS_STALE,
                Some(stale_reason),
                Some(chain),
            );
        } else {
            let last = parse_last_result(chain);
            if !last.failures.is_empty() {
                for failure in &last.failures {
                    unverified.push(make_entry(
                        Some(redact_display_text(&failure.command)),
                        STATUS_STALE,
                        Some(stale_reason),
                        failure.exit_code,
                        Some(failure.timed_out),
                        Some(chain),
                    ));
                }
            } else {
                unverified.push(make_entry(
                    None,
                    STATUS_STALE,
                    Some(stale_reason),
                    None,
                    None,
                    Some(chain),
                ));
            }
        }
        return finalize_scopes(verified, unverified);
    }

    match chain.status.as_deref() {
        Some(STATUS_PASSED) => {
            for cmd in commands {
                verified.push(make_entry(
                    Some(cmd),
                    STATUS_PASSED,
                    None,
                    Some(0),
                    Some(false),
                    Some(chain),
                ));
            }
        }
        Some(STATUS_FAILED) => {
            let last = parse_last_result(chain);
            let mut failed_by_index: BTreeMap<usize, &CompletionCheckFailureSummary> =
                last.failures.iter().map(|f| (f.index, f)).collect();
            let full_loop_ran = matches!(
                chain.reason.as_deref(),
                Some(REASON_LIMIT_REACHED | REASON_NO_PROGRESS | REASON_RETRY_UNAVAILABLE)
            ) && !last.failures.is_empty();

            for (idx, cmd) in commands.iter().enumerate() {
                if let Some(failure) = failed_by_index.remove(&idx) {
                    unverified.push(make_entry(
                        Some(cmd.clone()),
                        STATUS_FAILED,
                        chain.reason.as_deref(),
                        failure.exit_code,
                        Some(failure.timed_out),
                        Some(chain),
                    ));
                } else if full_loop_ran {
                    verified.push(make_entry(
                        Some(cmd.clone()),
                        STATUS_PASSED,
                        None,
                        Some(0),
                        Some(false),
                        Some(chain),
                    ));
                } else {
                    unverified.push(make_entry(
                        Some(cmd.clone()),
                        STATUS_NOT_RUN,
                        chain.reason.as_deref(),
                        None,
                        None,
                        Some(chain),
                    ));
                }
            }

            for failure in failed_by_index.into_values() {
                unverified.push(make_entry(
                    Some(redact_display_text(&failure.command)),
                    STATUS_FAILED,
                    chain.reason.as_deref(),
                    failure.exit_code,
                    Some(failure.timed_out),
                    Some(chain),
                ));
            }

            if verified.is_empty() && unverified.is_empty() {
                unverified.push(make_entry(
                    None,
                    STATUS_FAILED,
                    chain.reason.as_deref(),
                    None,
                    None,
                    Some(chain),
                ));
            }
        }
        _ => {
            let reason = if chain.reason.as_deref() == Some(REASON_STOPPED) {
                chain
                    .stopped_by
                    .as_deref()
                    .or(chain.reason.as_deref())
                    .unwrap_or(STATUS_NOT_RUN)
            } else {
                chain.reason.as_deref().unwrap_or(STATUS_NOT_RUN)
            };
            push_unverified_commands_or_indicator(
                &mut unverified,
                &commands,
                STATUS_NOT_RUN,
                Some(reason),
                Some(chain),
            );
        }
    }

    finalize_scopes(verified, unverified)
}

fn finalize_scopes(
    mut verified: Vec<ScopeCheckEntry>,
    mut unverified: Vec<ScopeCheckEntry>,
) -> (Vec<ScopeCheckEntry>, Vec<ScopeCheckEntry>, bool, bool) {
    unverified.sort_by(|a, b| {
        scope_status_rank(&a.status)
            .cmp(&scope_status_rank(&b.status))
            .then_with(|| {
                a.command
                    .as_deref()
                    .unwrap_or("")
                    .cmp(b.command.as_deref().unwrap_or(""))
            })
    });

    let verified_truncated = verified.len() > MAX_VERIFIED_SCOPE_ITEMS;
    verified.truncate(MAX_VERIFIED_SCOPE_ITEMS);
    let unverified_truncated = unverified.len() > MAX_UNVERIFIED_SCOPE_ITEMS;
    unverified.truncate(MAX_UNVERIFIED_SCOPE_ITEMS);
    (
        verified,
        unverified,
        verified_truncated,
        unverified_truncated,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use af_desk_db::completion_checks::{STATE_CHECK_RUNNING, STATUS_NOT_RUN};
    use serde_json::json;

    fn sample_chain(
        id: &str,
        state: &str,
        status: Option<&str>,
        reason: Option<&str>,
        stopped_by: Option<&str>,
        commands_hash: &str,
        last_result_json: Option<&str>,
    ) -> CompletionCheckChainRecord {
        CompletionCheckChainRecord {
            id: id.to_string(),
            project_id: "proj-1".to_string(),
            session_id: "sess-1".to_string(),
            origin_turn_id: "t1".to_string(),
            state: state.to_string(),
            commands_hash: commands_hash.to_string(),
            returned_count: 1,
            last_return_code_fingerprint: None,
            last_return_failure_signature: None,
            estop_epoch: 0,
            origin_elevation_grant: "owner".to_string(),
            origin_autonomy: "auto".to_string(),
            stopped_by: stopped_by.map(ToString::to_string),
            stop_detail: None,
            auto_turn_ids_json: "[]".to_string(),
            status: status.map(ToString::to_string),
            reason: reason.map(ToString::to_string),
            check_pgid: None,
            check_boot_id: None,
            check_leader_lstart: None,
            check_restore_generation: None,
            check_unverified_since: None,
            last_result_json: last_result_json.map(ToString::to_string),
            created_at: "2026-12-27T00:00:00Z".to_string(),
            updated_at: "2026-12-27T00:00:00Z".to_string(),
            reported_at: (state == STATE_REPORTED).then(|| "2026-12-27T00:00:01Z".to_string()),
        }
    }

    fn sample_turn(id: &str, status: &str, kind: Option<&str>) -> TurnRecord {
        TurnRecord {
            session_id: "sess-1".to_string(),
            id: id.to_string(),
            thread_id: "thread-1".to_string(),
            status: status.to_string(),
            started_at: "2026-12-27T00:00:00Z".to_string(),
            completed_at: Some("2026-12-27T00:00:01Z".to_string()),
            error: None,
            fork_point: None,
            kind: kind.map(ToString::to_string),
            stop_reason: None,
        }
    }

    #[test]
    fn classifies_high_risk_paths_vs_docs_and_standard() {
        let docs = vec![json!({ "path": "docs/guide.md", "change": "modify", "binary": false })];
        let docs_briefing = build_risk_briefing(&RiskBriefingInput {
            files: &docs,
            diff_incomplete: false,
            configured_commands: &[],
            configured_hash: None,
            latest_chain: None,
            latest_non_check_turn_id: None,
            target_turn_id: None,
        });
        assert_eq!(docs_briefing.risk_tier, RiskTier::Low);
        assert!(docs_briefing.hardest_to_undo_paths.is_empty());
        assert_eq!(docs_briefing.unverified_scope.len(), 1);
        assert_eq!(docs_briefing.unverified_scope[0].status, STATUS_NOT_RUN);
        assert_eq!(
            docs_briefing.unverified_scope[0].reason.as_deref(),
            Some(REASON_NO_COMPLETION_CHECKS_RUN)
        );

        let standard =
            vec![json!({ "path": "src/author.rs", "change": "modify", "binary": false })];
        let standard_briefing = build_risk_briefing(&RiskBriefingInput {
            files: &standard,
            diff_incomplete: false,
            configured_commands: &[],
            configured_hash: None,
            latest_chain: None,
            latest_non_check_turn_id: None,
            target_turn_id: None,
        });
        assert_eq!(standard_briefing.risk_tier, RiskTier::Standard);
        assert!(standard_briefing.hardest_to_undo_paths.is_empty());

        let risky = vec![
            json!({ "path": ".github/workflows/ci.yml", "change": "modify", "binary": false }),
            json!({ "path": "src/auth.rs", "change": "modify", "binary": false }),
            json!({ "path": "migrations/001_init.sql", "change": "add", "binary": false }),
            json!({ "path": "docs/old.md", "previousPath": "migrations/002_drop.sql", "change": "rename", "binary": false }),
            json!({ "path": "README.md", "change": "modify", "binary": false }),
        ];
        let risky_briefing = build_risk_briefing(&RiskBriefingInput {
            files: &risky,
            diff_incomplete: false,
            configured_commands: &[],
            configured_hash: None,
            latest_chain: None,
            latest_non_check_turn_id: None,
            target_turn_id: None,
        });
        assert_eq!(risky_briefing.risk_tier, RiskTier::HumanRequired);
        let paths: Vec<(&str, &str)> = risky_briefing
            .hardest_to_undo_paths
            .iter()
            .map(|p| (p.path.as_str(), p.reason.as_str()))
            .collect();
        assert_eq!(
            paths,
            vec![
                ("migrations/001_init.sql", "migration_path"),
                ("migrations/002_drop.sql", "migration_path"),
                ("src/auth.rs", "auth_security_path"),
                (".github/workflows/ci.yml", "ci_or_config_path"),
            ]
        );
    }

    #[test]
    fn scope_distinguishes_passed_failed_not_run_stale_and_in_progress() {
        let cmds = vec!["cargo test".to_string(), "cargo clippy".to_string()];

        let passed_chain = sample_chain(
            "c1",
            STATE_REPORTED,
            Some(STATUS_PASSED),
            None,
            None,
            "hash-1",
            Some(r#"{"failures":[]}"#),
        );
        let passed = build_risk_briefing(&RiskBriefingInput {
            files: &[],
            diff_incomplete: false,
            configured_commands: &cmds,
            configured_hash: Some("hash-1"),
            latest_chain: Some(&passed_chain),
            latest_non_check_turn_id: Some("t1"),
            target_turn_id: None,
        });
        assert_eq!(passed.verified_scope.len(), 2);
        assert!(passed.unverified_scope.is_empty());
        assert_eq!(
            passed.verified_scope[0].command.as_deref(),
            Some("cargo test")
        );
        assert_eq!(
            passed.verified_scope[1].command.as_deref(),
            Some("cargo clippy")
        );

        let failed_json = r#"{"failures":[{"index":1,"command":"cargo clippy","exitCode":1,"timedOut":false,"logTailBytes":128}]}"#;
        let failed_chain = sample_chain(
            "c2",
            STATE_REPORTED,
            Some(STATUS_FAILED),
            Some(REASON_LIMIT_REACHED),
            None,
            "hash-1",
            Some(failed_json),
        );
        let failed = build_risk_briefing(&RiskBriefingInput {
            files: &[],
            diff_incomplete: false,
            configured_commands: &cmds,
            configured_hash: Some("hash-1"),
            latest_chain: Some(&failed_chain),
            latest_non_check_turn_id: Some("t1"),
            target_turn_id: None,
        });
        assert_eq!(failed.verified_scope.len(), 1);
        assert_eq!(
            failed.verified_scope[0].command.as_deref(),
            Some("cargo test")
        );
        assert_eq!(failed.unverified_scope.len(), 1);
        assert_eq!(
            failed.unverified_scope[0].command.as_deref(),
            Some("cargo clippy")
        );
        assert_eq!(failed.unverified_scope[0].status, STATUS_FAILED);
        assert_eq!(failed.unverified_scope[0].exit_code, Some(1));
        assert_eq!(failed.unverified_scope[0].timed_out, Some(false));

        let stopped_chain = sample_chain(
            "c3",
            STATE_REPORTED,
            Some(STATUS_NOT_RUN),
            Some(REASON_STOPPED),
            Some("approval_changed"),
            "hash-1",
            None,
        );
        let stopped = build_risk_briefing(&RiskBriefingInput {
            files: &[],
            diff_incomplete: false,
            configured_commands: &cmds,
            configured_hash: Some("hash-1"),
            latest_chain: Some(&stopped_chain),
            latest_non_check_turn_id: Some("t1"),
            target_turn_id: None,
        });
        assert!(stopped.verified_scope.is_empty());
        assert_eq!(stopped.unverified_scope.len(), 2);
        assert_eq!(
            stopped.unverified_scope[0].reason.as_deref(),
            Some("approval_changed")
        );

        let running_chain =
            sample_chain("c4", STATE_CHECK_RUNNING, None, None, None, "hash-1", None);
        let running = build_risk_briefing(&RiskBriefingInput {
            files: &[],
            diff_incomplete: false,
            configured_commands: &cmds,
            configured_hash: Some("hash-1"),
            latest_chain: Some(&running_chain),
            latest_non_check_turn_id: Some("t1"),
            target_turn_id: None,
        });
        assert!(running.verified_scope.is_empty());
        assert_eq!(
            running.unverified_scope[0].reason.as_deref(),
            Some(REASON_CHECK_IN_PROGRESS)
        );

        let config_stale = build_risk_briefing(&RiskBriefingInput {
            files: &[],
            diff_incomplete: false,
            configured_commands: &cmds,
            configured_hash: Some("hash-2"),
            latest_chain: Some(&passed_chain),
            latest_non_check_turn_id: Some("t1"),
            target_turn_id: None,
        });
        assert!(config_stale.verified_scope.is_empty());
        assert_eq!(config_stale.unverified_scope[0].status, STATUS_STALE);
        assert_eq!(
            config_stale.unverified_scope[0].reason.as_deref(),
            Some(REASON_CONFIG_CHANGED)
        );

        let turn_stale = build_risk_briefing(&RiskBriefingInput {
            files: &[],
            diff_incomplete: false,
            configured_commands: &cmds,
            configured_hash: Some("hash-1"),
            latest_chain: Some(&passed_chain),
            latest_non_check_turn_id: Some("t2"),
            target_turn_id: None,
        });
        assert!(turn_stale.verified_scope.is_empty());
        assert_eq!(turn_stale.unverified_scope[0].status, STATUS_STALE);
        assert_eq!(
            turn_stale.unverified_scope[0].reason.as_deref(),
            Some(REASON_NEWER_TURN)
        );

        let passed_without_config = build_risk_briefing(&RiskBriefingInput {
            files: &[],
            diff_incomplete: false,
            configured_commands: &[],
            configured_hash: None,
            latest_chain: Some(&passed_chain),
            latest_non_check_turn_id: Some("t1"),
            target_turn_id: None,
        });
        assert!(passed_without_config.verified_scope.is_empty());
        assert_eq!(
            passed_without_config.unverified_scope[0].status,
            STATUS_STALE
        );
        assert_eq!(
            passed_without_config.unverified_scope[0].reason.as_deref(),
            Some(REASON_CONFIG_CHANGED)
        );
    }

    #[test]
    fn caps_lists_deterministically_and_redacts_secrets_and_incomplete_diff() {
        let mut files: Vec<Value> = (0..60)
            .rev()
            .map(|i| {
                json!({
                    "path": format!(".github/workflows/wf-{i:02}.yml"),
                    "change": "modify",
                    "binary": false
                })
            })
            .collect();
        files.push(json!({
            "path": "migrations/000_first.sql",
            "change": "add",
            "binary": false
        }));
        files.push(json!({
            "path": ".env.production",
            "change": "add",
            "binary": false
        }));

        let secret_token = ["sk", "proj", "abcdefghijklmnopqrstuvwx123456"].join("-");
        let cmds: Vec<String> = (0..55)
            .map(|i| format!("API_KEY={secret_token} check-{i:02}"))
            .collect();
        let briefing = build_risk_briefing(&RiskBriefingInput {
            files: &files,
            diff_incomplete: true,
            configured_commands: &cmds,
            configured_hash: Some("hash-1"),
            latest_chain: None,
            latest_non_check_turn_id: None,
            target_turn_id: None,
        });

        assert_eq!(briefing.risk_tier, RiskTier::HumanRequired);
        assert!(briefing.diff_incomplete);
        assert_eq!(briefing.hardest_to_undo_total_count, 62);
        assert!(briefing.hardest_to_undo_truncated);
        assert_eq!(
            briefing.hardest_to_undo_paths.len(),
            MAX_HARDEST_TO_UNDO_PATHS
        );
        assert_eq!(briefing.hardest_to_undo_paths[0].reason, "secret_path");
        assert_eq!(briefing.hardest_to_undo_paths[1].reason, "migration_path");
        assert_eq!(
            briefing.hardest_to_undo_paths[2].path,
            ".github/workflows/wf-00.yml"
        );

        assert!(briefing.unverified_truncated);
        assert_eq!(briefing.unverified_scope.len(), MAX_UNVERIFIED_SCOPE_ITEMS);
        for entry in &briefing.unverified_scope {
            let cmd = entry.command.as_deref().unwrap_or("");
            assert!(!cmd.contains(&secret_token), "secret leaked: {cmd}");
        }
    }

    #[test]
    fn latest_non_check_turn_skips_queued_and_completion_check_turns() {
        let turns = vec![
            sample_turn("t1", "completed", None),
            sample_turn("t-auto", "completed", Some(COMPLETION_CHECK_TURN_KIND)),
            sample_turn("t-excluded", "completed", None),
            sample_turn("t-queued", "queued", None),
        ];
        assert_eq!(
            latest_non_check_turn_id(&turns, &["t-excluded".to_string()]).as_deref(),
            Some("t1")
        );
    }
}
