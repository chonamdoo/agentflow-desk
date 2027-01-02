use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use af_desk_db::completion_checks::{
    COMPLETION_CHECK_TURN_KIND, CompletionCheckChainRecord, CompletionCheckFailureSummary,
    REASON_LIMIT_REACHED, REASON_NO_PROGRESS, REASON_RETRY_UNAVAILABLE, REASON_STOPPED,
    STATE_REPORTED, STATUS_FAILED, STATUS_NOT_RUN, STATUS_PASSED, parse_last_result,
};
use af_desk_db::models::{ProjectRecord, TurnRecord};
use af_diff_text::diff::FileStatus;
use af_diff_text::glob::normalize_posix_path;
use af_diff_text::secret_names::is_forbidden_secret_filename;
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
pub const REASON_CODE_CHANGED: &str = "code_changed";
pub const REASON_NEWER_TURN: &str = "newer_turn";
pub const REASON_CHECK_IN_PROGRESS: &str = "check_in_progress";
pub const REASON_SUPERSEDED_BY_RETRY: &str = "superseded_by_retry";
pub const REASON_CHECK_STATE_UNAVAILABLE: &str = "check_state_unavailable";
pub const STATUS_STALE: &str = "stale";

const EXTRA_HARD_TO_UNDO_GLOBS: [&str; 6] = [
    "**/auth.*",
    "**/auth_*",
    "**/security.*",
    "**/security_*",
    "**/signing.*",
    "**/policy.*",
];

const REPO_SPECIFIC_GLOBS: [&str; 16] = [
    "tools/lint-diff.sh",
    "tools/check-adr-ci.sh",
    "server-rs/crates/af-adr-lint/**",
    "server-rs/crates/af-arch-lint/**",
    "server-rs/crates/af-diff-text/**",
    "server-rs/crates/af-review-gate/**",
    "tools/check-skills-ci.sh",
    "tools/test-skills-ci-smoke.sh",
    "app/apps/server/drizzle/**",
    "server-rs/crates/af-desk-db/migrations/**",
    "server-rs/crates/af-desk-db/src/migrate.rs",
    "design/SPEC/CONTRACTS.md",
    "design/model/**",
    "app/packages/contracts/**",
    "skills/skills.lock.json",
    "server-rs/Cargo.toml",
];

const SECRET_ENV_SUBSTRINGS: [&str; 12] = [
    "PASSWORD",
    "PASSWD",
    "SECRET",
    "TOKEN",
    "API_KEY",
    "APIKEY",
    "PRIVATE_KEY",
    "CREDENTIAL",
    "AUTHORIZATION",
    "AUTH_HEADER",
    "BEARER",
    "COOKIE",
];

const SHELL_WRAPPERS: [&str; 15] = [
    "sh",
    "bash",
    "zsh",
    "dash",
    "ksh",
    "ash",
    "fish",
    "csh",
    "tcsh",
    "cmd",
    "cmd.exe",
    "pwsh",
    "pwsh.exe",
    "powershell",
    "powershell.exe",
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
    pub repo_root: Option<&'a Path>,
    pub diff_incomplete: bool,
    pub configured_commands: &'a [String],
    pub configured_hash: Option<&'a str>,
    pub hide_commands: bool,
    pub latest_chain: Option<&'a CompletionCheckChainRecord>,
    pub latest_non_check_turn_id: Option<&'a str>,
    pub target_turn_id: Option<&'a str>,
    pub current_code_fingerprint: Option<&'a str>,
    pub enforce_code_fingerprint: bool,
    pub lookup_error: bool,
}

pub struct RiskBriefingRequest {
    pub project: Option<ProjectRecord>,
    pub data_dir: PathBuf,
    pub is_owner: bool,
    pub repo_root: Option<PathBuf>,
    pub files: Vec<Value>,
    pub diff_incomplete: bool,
    pub latest_chain: Option<CompletionCheckChainRecord>,
    pub latest_non_check_turn_id: Option<String>,
    pub target_turn_id: Option<String>,
    pub current_code_fingerprint: Option<String>,
    pub enforce_code_fingerprint: bool,
    pub lookup_error: bool,
}

async fn resolve_project_policy_root(project: Option<&ProjectRecord>) -> Option<PathBuf> {
    let proj = project.filter(|p| !p.path.trim().is_empty())?;
    let proj_path = PathBuf::from(&proj.path);
    match crate::git_checkpoint::git_top_level(&proj_path).await {
        Ok(top) => Some(top),
        Err(_) => Some(proj_path),
    }
}

pub async fn compute_risk_briefing_async(req: RiskBriefingRequest) -> Option<RiskBriefing> {
    let fallback_policy_root = match req.repo_root.as_deref() {
        Some(root) if root.exists() => {
            if is_agentflow_desk_repo(Some(root))
                || crate::git_checkpoint::git_top_level(root).await.is_ok()
            {
                None
            } else {
                resolve_project_policy_root(req.project.as_ref()).await
            }
        }
        _ => resolve_project_policy_root(req.project.as_ref()).await,
    };
    tokio::task::spawn_blocking(move || {
        let (configured_hash, configured_commands, commands_visible) = match req.project.as_ref() {
            Some(proj) => crate::completion_checks::project_check_commands_and_hash_for_actor(
                proj,
                &req.data_dir,
                req.is_owner,
            ),
            None => (None, Vec::new(), req.is_owner),
        };
        let canonical_root = req
            .repo_root
            .as_deref()
            .and_then(|root| std::fs::canonicalize(root).ok())
            .or(req.repo_root);
        let fallback_policy_root = fallback_policy_root
            .as_deref()
            .and_then(|root| std::fs::canonicalize(root).ok())
            .or(fallback_policy_root);
        build_risk_briefing_with_policy_root(
            &RiskBriefingInput {
                files: &req.files,
                repo_root: canonical_root.as_deref(),
                diff_incomplete: req.diff_incomplete,
                configured_commands: &configured_commands,
                configured_hash: configured_hash.as_deref(),
                hide_commands: !commands_visible,
                latest_chain: req.latest_chain.as_ref(),
                latest_non_check_turn_id: req.latest_non_check_turn_id.as_deref(),
                target_turn_id: req.target_turn_id.as_deref(),
                current_code_fingerprint: req.current_code_fingerprint.as_deref(),
                enforce_code_fingerprint: req.enforce_code_fingerprint,
                lookup_error: req.lookup_error,
            },
            fallback_policy_root.as_deref(),
        )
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
    build_risk_briefing_with_policy_root(input, None)
}

fn build_risk_briefing_with_policy_root(
    input: &RiskBriefingInput<'_>,
    policy_repo_root: Option<&Path>,
) -> RiskBriefing {
    let policy = briefing_policy(input.repo_root, policy_repo_root);
    let (manifest, has_external_path) =
        manifest_from_diff_files(input.files, input.repo_root, input.diff_incomplete, &policy);
    let outcome = classify_tier(&manifest, &policy);

    let (
        hardest_to_undo_paths,
        hardest_to_undo_total_count,
        hardest_to_undo_truncated,
        has_deleted_path,
    ) = extract_hardest_to_undo_paths(&outcome.reasons, &manifest.items);

    let risk_tier = if has_deleted_path {
        RiskTier::HumanRequired
    } else {
        outcome.tier
    };

    let (verified_scope, unverified_scope, verified_truncated, unverified_truncated) =
        build_check_scopes(input);

    RiskBriefing {
        schema: RISK_BRIEFING_SCHEMA,
        risk_tier,
        hardest_to_undo_paths,
        hardest_to_undo_total_count,
        hardest_to_undo_truncated,
        diff_incomplete: input.diff_incomplete || has_external_path,
        verified_scope,
        unverified_scope,
        verified_truncated,
        unverified_truncated,
    }
}

fn is_agentflow_desk_repo(repo_root: Option<&Path>) -> bool {
    let Some(root) = repo_root else {
        return false;
    };
    let has_regular_file =
        |rel: &str| std::fs::symlink_metadata(root.join(rel)).is_ok_and(|meta| meta.is_file());
    has_regular_file("server-rs/crates/af-desk-server/Cargo.toml")
        && has_regular_file("server-rs/crates/af-review-gate/Cargo.toml")
}

fn briefing_policy(repo_root: Option<&Path>, policy_repo_root: Option<&Path>) -> GatePolicy {
    let mut policy = GatePolicy::default();
    let is_self_repo =
        is_agentflow_desk_repo(repo_root) || is_agentflow_desk_repo(policy_repo_root);
    if !is_self_repo {
        policy
            .policy_paths
            .retain(|glob| !REPO_SPECIFIC_GLOBS.contains(&glob.as_str()));
        policy
            .tier
            .human_required_globs
            .retain(|glob| !REPO_SPECIFIC_GLOBS.contains(&glob.as_str()));
    }
    for glob in EXTRA_HARD_TO_UNDO_GLOBS {
        if !policy.tier.human_required_globs.iter().any(|g| g == glob) {
            policy.tier.human_required_globs.push(glob.to_string());
        }
    }
    policy
}

fn strip_root_prefix(normalized: &str, root: &Path) -> Option<String> {
    let root_norm = normalize_posix_path(&root.to_string_lossy());
    if root_norm.is_empty() || !normalized.starts_with(&root_norm) {
        return None;
    }
    let rest = &normalized[root_norm.len()..];
    if let Some(rel) = rest.strip_prefix('/') {
        return Some(normalize_posix_path(rel));
    }
    rest.is_empty().then(String::new)
}

fn sanitize_repo_path(raw: &str, repo_root: Option<&Path>) -> String {
    let cleaned: String = raw.chars().filter(|c| !c.is_control()).collect();
    let normalized = normalize_posix_path(cleaned.trim());
    if let Some(root) = repo_root {
        if let Some(rel) = strip_root_prefix(&normalized, root) {
            return rel;
        }
        if let Ok(canon) = std::fs::canonicalize(root)
            && let Some(rel) = strip_root_prefix(&normalized, &canon)
        {
            return rel;
        }
        let root_norm = normalize_posix_path(&root.to_string_lossy());
        if let Some(without_private) = root_norm.strip_prefix("/private")
            && without_private.starts_with('/')
            && std::fs::canonicalize(without_private).ok().as_deref() == Some(root)
            && let Some(rel) = strip_root_prefix(&normalized, Path::new(without_private))
        {
            return rel;
        }
    }
    normalized
}

fn is_secret_path(path: &str) -> bool {
    let norm = normalize_posix_path(path);
    let Some(file_name) = Path::new(&norm).file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    is_forbidden_secret_filename(file_name)
}

fn is_unresolved_external_path(path: &str) -> bool {
    path.starts_with('/')
        || path.split(['/', '\\']).any(|seg| seg == "..")
        || (path.len() >= 3 && path.as_bytes()[1] == b':' && path.as_bytes()[2] == b'/')
}

fn normalize_command_whitespace(raw: &str) -> String {
    let cleaned: String = raw
        .chars()
        .filter_map(|c| match c {
            '\n' | '\r' | '\t' => Some(' '),
            c if c.is_control() => None,
            c => Some(c),
        })
        .collect();
    cleaned.trim().to_string()
}

fn redact_display_text(raw: &str) -> String {
    let cleaned = normalize_command_whitespace(raw);
    redact_sensitive_text_untruncated(&cleaned)
}

fn split_shell_tokens_checked(input: &str) -> Option<Vec<String>> {
    let mut tokens = Vec::new();
    let mut cur = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut escaped = false;

    for ch in input.chars() {
        if escaped {
            cur.push(ch);
            escaped = false;
            continue;
        }
        if !in_single && ch == '\\' {
            cur.push(ch);
            escaped = true;
            continue;
        }
        if !in_double && ch == '\'' {
            in_single = !in_single;
            cur.push(ch);
            continue;
        }
        if !in_single && ch == '"' {
            in_double = !in_double;
            cur.push(ch);
            continue;
        }
        if !in_single && !in_double && ch.is_whitespace() {
            if !cur.is_empty() {
                tokens.push(std::mem::take(&mut cur));
            }
            continue;
        }
        cur.push(ch);
    }

    if in_single || in_double || escaped {
        return None;
    }
    if !cur.is_empty() {
        tokens.push(cur);
    }
    Some(tokens)
}

fn strip_matching_quotes(tok: &str) -> &str {
    if tok.len() >= 2
        && ((tok.starts_with('"') && tok.ends_with('"'))
            || (tok.starts_with('\'') && tok.ends_with('\'')))
    {
        &tok[1..tok.len() - 1]
    } else {
        tok
    }
}

fn is_secret_env_key(key: &str) -> bool {
    if key.is_empty()
        || !key
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return false;
    }
    let norm = key.replace('-', "_");
    if af_redact::spans::is_sensitive_key(&norm) || af_redact::is_sensitive_header_name(key) {
        return true;
    }
    let upper = norm.to_ascii_uppercase();
    SECRET_ENV_SUBSTRINGS.iter().any(|sub| upper.contains(sub))
}

fn is_sensitive_cli_flag(raw_flag: &str) -> bool {
    if !raw_flag.starts_with('-') {
        return false;
    }
    let trimmed = raw_flag.trim_start_matches('-');
    if trimmed.len() <= 1 {
        return false;
    }
    let norm = trimmed.replace('-', "_");
    if af_redact::spans::is_sensitive_key(&norm) || af_redact::is_sensitive_header_name(trimmed) {
        return true;
    }
    let lower = norm.to_ascii_lowercase();
    if matches!(lower.as_str(), "pwd" | "passwd" | "auth" | "bearer") {
        return true;
    }
    let upper = norm.to_ascii_uppercase();
    SECRET_ENV_SUBSTRINGS.iter().any(|sub| upper.contains(sub))
}

fn is_sensitive_header_label(tok: &str) -> bool {
    let Some(name) = strip_matching_quotes(tok).strip_suffix(':') else {
        return false;
    };
    let name = name.trim();
    if name.is_empty() {
        return false;
    }
    af_redact::is_sensitive_header_name(name) || is_secret_env_key(name)
}

fn is_shell_wrapper_bin(tok: &str) -> bool {
    let base = tok
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(tok)
        .to_ascii_lowercase();
    SHELL_WRAPPERS.contains(&base.as_str()) || base == "eval"
}

fn has_shell_control_syntax(script: &str) -> bool {
    script.contains("$(")
        || script.contains('`')
        || script.contains(';')
        || script.contains("&&")
        || script.contains("||")
        || script.contains('|')
}

fn part_contains_sensitive_flag_or_key(part: &str) -> bool {
    let cleaned = part.trim_matches(['"', '\'', '\\']);
    if is_sensitive_cli_flag(cleaned) || is_sensitive_header_label(cleaned) {
        return true;
    }
    let segments: Vec<&str> = cleaned.split('=').collect();
    if segments.len() == 1 {
        return false;
    }
    segments.iter().enumerate().any(|(idx, raw_seg)| {
        let seg = raw_seg.trim_matches(['"', '\'', '\\']);
        is_sensitive_cli_flag(seg)
            || is_sensitive_header_label(seg)
            || (idx + 1 < segments.len() && is_secret_env_key(seg))
    })
}

fn is_pure_single_header_token(unquoted: &str) -> bool {
    let Some(colon) = unquoted.find(':') else {
        return false;
    };
    let name = unquoted[..colon].trim();
    let value = unquoted[colon + 1..].trim();
    if name.is_empty()
        || value.is_empty()
        || !name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        || !(af_redact::is_sensitive_header_name(name) || is_secret_env_key(name))
    {
        return false;
    }
    !value
        .split_whitespace()
        .any(part_contains_sensitive_flag_or_key)
}

fn token_contains_sensitive_flag_or_key(unquoted: &str) -> bool {
    if !unquoted.chars().any(char::is_whitespace) || is_pure_single_header_token(unquoted) {
        return false;
    }
    unquoted
        .split_whitespace()
        .any(part_contains_sensitive_flag_or_key)
}

fn redact_header_token(tok: &str) -> Option<String> {
    let quote = tok
        .chars()
        .next()
        .filter(|c| *c == '"' || *c == '\'')
        .filter(|q| tok.ends_with(*q) && tok.len() >= 2);
    let inner = if quote.is_some() {
        &tok[1..tok.len() - 1]
    } else {
        tok
    };
    let lower = inner.to_ascii_lowercase();
    let tail_q = quote.map(|q| q.to_string()).unwrap_or_default();
    let lead_q = quote.map(|q| q.to_string()).unwrap_or_default();

    if let Some(pos) = lower.find("bearer ") {
        let prefix_end = pos + "bearer ".len();
        let rest = inner[prefix_end..].trim();
        if !rest.is_empty() {
            return Some(format!(
                "{lead_q}{}[REDACTED]{tail_q}",
                &inner[..prefix_end]
            ));
        }
    }

    if let Some(colon) = inner.find(':') {
        let name = inner[..colon].trim();
        let value = inner[colon + 1..].trim();
        if !value.is_empty()
            && (af_redact::is_sensitive_header_name(name) || is_secret_env_key(name))
        {
            return Some(format!("{lead_q}{}: [REDACTED]{tail_q}", &inner[..colon]));
        }
    }

    None
}

pub fn sanitize_command_for_display(raw: &str) -> Option<String> {
    if raw.contains('\n') || raw.contains('\r') {
        return None;
    }
    let base = normalize_command_whitespace(raw);
    if base.is_empty() || has_shell_control_syntax(&base) {
        return None;
    }
    let tokens = split_shell_tokens_checked(&base)?;
    let mut out = Vec::with_capacity(tokens.len());
    let mut redact_next = false;

    for tok in tokens {
        let unquoted = strip_matching_quotes(&tok);
        let lower = unquoted.to_ascii_lowercase();

        if is_shell_wrapper_bin(unquoted) || token_contains_sensitive_flag_or_key(unquoted) {
            return None;
        }

        if redact_next {
            out.push("[REDACTED]".to_string());
            redact_next = false;
            continue;
        }

        if let Some(redacted_header) = redact_header_token(&tok) {
            out.push(redacted_header);
            continue;
        }

        if is_sensitive_header_label(unquoted) {
            out.push(tok);
            redact_next = true;
            continue;
        }

        if let Some((key, _val)) = unquoted.split_once('=')
            && (is_sensitive_cli_flag(key) || is_secret_env_key(key))
        {
            out.push(format!("{key}=[REDACTED]"));
            continue;
        }

        if is_sensitive_cli_flag(unquoted) || lower == "bearer" {
            out.push(tok);
            redact_next = true;
            continue;
        }

        out.push(tok);
    }

    Some(redact_sensitive_text_untruncated(&out.join(" ")))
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
    repo_root: Option<&Path>,
    diff_incomplete: bool,
    policy: &GatePolicy,
) -> (ReviewManifest, bool) {
    let mut items = Vec::with_capacity(files.len());
    let mut policy_paths_touched = BTreeSet::new();
    let mut has_external_path = false;

    for entry in files {
        let Some(raw_path) = entry.get("path").and_then(Value::as_str) else {
            continue;
        };
        let path = sanitize_repo_path(raw_path, repo_root);
        if path.is_empty() {
            continue;
        }
        if is_unresolved_external_path(&path) {
            has_external_path = true;
        }
        let old_path = entry
            .get("previousPath")
            .or_else(|| entry.get("oldPath"))
            .and_then(Value::as_str)
            .map(|raw| sanitize_repo_path(raw, repo_root))
            .filter(|old| !old.is_empty() && old != &path);
        if old_path.as_deref().is_some_and(is_unresolved_external_path) {
            has_external_path = true;
        }

        if policy.is_policy_path(&path) {
            policy_paths_touched.insert(path.clone());
        }
        if let Some(ref old) = old_path
            && policy.is_policy_path(old)
        {
            policy_paths_touched.insert(old.clone());
        }

        let is_secret = is_secret_path(&path) || old_path.as_deref().is_some_and(is_secret_path);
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

    let integrity = if diff_incomplete || has_external_path {
        DiffIntegrity::Truncated
    } else {
        DiffIntegrity::Complete
    };

    (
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
        },
        has_external_path,
    )
}

fn reason_priority(reason: &str) -> u8 {
    match reason {
        "secret_path" => 0,
        "migration_path" => 1,
        "auth_security_path" => 2,
        "ci_or_config_path" => 3,
        "policy_path" => 4,
        "legal_notice_path" => 5,
        "deleted_path" => 6,
        _ => 7,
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

fn extract_hardest_to_undo_paths(
    reasons: &[TierReason],
    items: &[ManifestItem],
) -> (Vec<HardToUndoPath>, usize, bool, bool) {
    let mut by_path: BTreeMap<String, HardToUndoPath> = BTreeMap::new();
    let mut has_deleted_path = false;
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
    for item in items {
        if item.status == FileStatus::Deleted && !redact_display_text(&item.path).is_empty() {
            has_deleted_path = true;
            record_hard_to_undo(&mut by_path, &item.path, "deleted_path", None);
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
    (entries, total, truncated, has_deleted_path)
}

fn scope_status_rank(status: &str) -> u8 {
    match status {
        STATUS_FAILED => 0,
        STATUS_STALE => 1,
        STATUS_NOT_RUN => 2,
        _ => 3,
    }
}

fn chain_last_code_turn_id(chain: &CompletionCheckChainRecord) -> String {
    chain
        .auto_turn_ids()
        .into_iter()
        .last()
        .unwrap_or_else(|| chain.origin_turn_id.clone())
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
    commands: &[Option<String>],
    status: &str,
    reason: Option<&str>,
    chain: Option<&CompletionCheckChainRecord>,
) {
    if commands.is_empty() {
        unverified.push(make_entry(None, status, reason, None, None, chain));
        return;
    }
    for cmd in commands {
        unverified.push(make_entry(cmd.clone(), status, reason, None, None, chain));
    }
}

fn is_code_stale(input: &RiskBriefingInput<'_>, recorded_code_fingerprint: Option<&str>) -> bool {
    if !input.enforce_code_fingerprint {
        return false;
    }
    !matches!(
        (input.current_code_fingerprint, recorded_code_fingerprint),
        (Some(curr), Some(recorded)) if !curr.is_empty() && curr == recorded
    )
}

fn build_check_scopes(
    input: &RiskBriefingInput<'_>,
) -> (Vec<ScopeCheckEntry>, Vec<ScopeCheckEntry>, bool, bool) {
    let mut verified = Vec::new();
    let mut unverified = Vec::new();

    if input.lookup_error {
        unverified.push(make_entry(
            None,
            STATUS_NOT_RUN,
            Some(REASON_CHECK_STATE_UNAVAILABLE),
            None,
            None,
            None,
        ));
        return finalize_scopes(verified, unverified);
    }

    let commands: Vec<Option<String>> = if input.hide_commands {
        Vec::new()
    } else {
        input
            .configured_commands
            .iter()
            .map(|c| sanitize_command_for_display(c))
            .collect()
    };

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

    if let Some(target_tid) = input.target_turn_id {
        let last_code_turn = chain_last_code_turn_id(chain);
        if target_tid != last_code_turn {
            push_unverified_commands_or_indicator(
                &mut unverified,
                &commands,
                STATUS_FAILED,
                Some(REASON_SUPERSEDED_BY_RETRY),
                Some(chain),
            );
            return finalize_scopes(verified, unverified);
        }
    }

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

    let last = parse_last_result(chain);
    let config_stale = input
        .configured_hash
        .is_some_and(|h| h != chain.commands_hash)
        || (input.configured_hash.is_none() && chain.status.as_deref() == Some(STATUS_PASSED));
    let turn_stale = input.target_turn_id.is_none()
        && input
            .latest_non_check_turn_id
            .is_some_and(|tid| tid != chain.origin_turn_id);
    let full_loop_ran = chain.status.as_deref() == Some(STATUS_FAILED)
        && matches!(
            chain.reason.as_deref(),
            Some(REASON_LIMIT_REACHED | REASON_NO_PROGRESS | REASON_RETRY_UNAVAILABLE)
        )
        && !last.failures.is_empty();
    let code_stale = (chain.status.as_deref() == Some(STATUS_PASSED) || full_loop_ran)
        && is_code_stale(input, last.code_fingerprint.as_deref());

    if config_stale || turn_stale || code_stale {
        let stale_reason = if config_stale {
            REASON_CONFIG_CHANGED
        } else if turn_stale {
            REASON_NEWER_TURN
        } else {
            REASON_CODE_CHANGED
        };
        if !commands.is_empty() {
            push_unverified_commands_or_indicator(
                &mut unverified,
                &commands,
                STATUS_STALE,
                Some(stale_reason),
                Some(chain),
            );
        } else if !last.failures.is_empty() {
            for failure in &last.failures {
                let cmd = (!input.hide_commands)
                    .then(|| sanitize_command_for_display(&failure.command))
                    .flatten();
                unverified.push(make_entry(
                    cmd,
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
        return finalize_scopes(verified, unverified);
    }

    match chain.status.as_deref() {
        Some(STATUS_PASSED) => {
            if commands.is_empty() && input.hide_commands {
                verified.push(make_entry(
                    None,
                    STATUS_PASSED,
                    None,
                    Some(0),
                    Some(false),
                    Some(chain),
                ));
            } else {
                for cmd in commands {
                    verified.push(make_entry(
                        cmd,
                        STATUS_PASSED,
                        None,
                        Some(0),
                        Some(false),
                        Some(chain),
                    ));
                }
            }
        }
        Some(STATUS_FAILED) => {
            let mut failed_by_index: BTreeMap<usize, &CompletionCheckFailureSummary> =
                last.failures.iter().map(|f| (f.index, f)).collect();

            for (idx, cmd) in commands.iter().enumerate() {
                if let Some(failure) = failed_by_index.remove(&idx) {
                    unverified.push(make_entry(
                        cmd.clone(),
                        STATUS_FAILED,
                        chain.reason.as_deref(),
                        failure.exit_code,
                        Some(failure.timed_out),
                        Some(chain),
                    ));
                } else if full_loop_ran {
                    verified.push(make_entry(
                        cmd.clone(),
                        STATUS_PASSED,
                        None,
                        Some(0),
                        Some(false),
                        Some(chain),
                    ));
                } else {
                    unverified.push(make_entry(
                        cmd.clone(),
                        STATUS_NOT_RUN,
                        chain.reason.as_deref(),
                        None,
                        None,
                        Some(chain),
                    ));
                }
            }

            for failure in failed_by_index.into_values() {
                let cmd = (!input.hide_commands)
                    .then(|| sanitize_command_for_display(&failure.command))
                    .flatten();
                unverified.push(make_entry(
                    cmd,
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

    fn base_input<'a>(files: &'a [Value], cmds: &'a [String]) -> RiskBriefingInput<'a> {
        RiskBriefingInput {
            files,
            repo_root: None,
            diff_incomplete: false,
            configured_commands: cmds,
            configured_hash: None,
            hide_commands: false,
            latest_chain: None,
            latest_non_check_turn_id: None,
            target_turn_id: None,
            current_code_fingerprint: None,
            enforce_code_fingerprint: false,
            lookup_error: false,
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
        let docs_briefing = build_risk_briefing(&base_input(&docs, &[]));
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
        let standard_briefing = build_risk_briefing(&base_input(&standard, &[]));
        assert_eq!(standard_briefing.risk_tier, RiskTier::Standard);
        assert!(standard_briefing.hardest_to_undo_paths.is_empty());

        let risky = vec![
            json!({ "path": ".github/workflows/ci.yml", "change": "modify", "binary": false }),
            json!({ "path": "src/auth.rs", "change": "modify", "binary": false }),
            json!({ "path": "migrations/001_init.sql", "change": "add", "binary": false }),
            json!({ "path": "docs/old.md", "previousPath": "migrations/002_drop.sql", "change": "rename", "binary": false }),
            json!({ "path": "README.md", "change": "modify", "binary": false }),
        ];
        let risky_briefing = build_risk_briefing(&base_input(&risky, &[]));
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
    fn classifies_nested_secret_files_without_false_positive_on_auth_messages_json() {
        let files = vec![
            json!({ "path": "services/api/.env.production", "change": "add", "binary": false }),
            json!({ "path": "config/.env", "change": "modify", "binary": false }),
            json!({ "path": "infra/id_rsa", "change": "add", "binary": false }),
            json!({ "path": "android/key.properties", "change": "modify", "binary": false }),
            json!({ "path": "src/auth/messages.json", "change": "modify", "binary": false }),
        ];
        let briefing = build_risk_briefing(&base_input(&files, &[]));
        assert_eq!(briefing.risk_tier, RiskTier::HumanRequired);
        let mapped: BTreeMap<&str, &str> = briefing
            .hardest_to_undo_paths
            .iter()
            .map(|p| (p.path.as_str(), p.reason.as_str()))
            .collect();
        assert_eq!(
            mapped.get("services/api/.env.production"),
            Some(&"secret_path")
        );
        assert_eq!(mapped.get("config/.env"), Some(&"secret_path"));
        assert_eq!(mapped.get("infra/id_rsa"), Some(&"secret_path"));
        assert_eq!(mapped.get("android/key.properties"), Some(&"secret_path"));
        assert_eq!(
            mapped.get("src/auth/messages.json"),
            Some(&"auth_security_path")
        );
    }

    #[test]
    fn normalizes_absolute_paths_against_repo_root() {
        let files = vec![
            json!({ "path": "/repo/.github/workflows/release.yml", "change": "modify", "binary": false }),
            json!({ "path": "/repo/migrations/001.sql", "change": "delete", "binary": false }),
        ];
        let briefing = build_risk_briefing(&RiskBriefingInput {
            repo_root: Some(Path::new("/repo")),
            ..base_input(&files, &[])
        });
        assert_eq!(briefing.risk_tier, RiskTier::HumanRequired);
        let paths: Vec<(&str, &str)> = briefing
            .hardest_to_undo_paths
            .iter()
            .map(|p| (p.path.as_str(), p.reason.as_str()))
            .collect();
        assert_eq!(
            paths,
            vec![
                ("migrations/001.sql", "migration_path"),
                (".github/workflows/release.yml", "ci_or_config_path"),
            ]
        );

        for trav in [
            "src/../../outside.rs",
            "src/../.github/workflows/release.yml",
        ] {
            let trav_files = vec![json!({ "path": trav, "change": "modify", "binary": false })];
            let trav_briefing = build_risk_briefing(&RiskBriefingInput {
                repo_root: Some(Path::new("/repo")),
                ..base_input(&trav_files, &[])
            });
            assert!(
                trav_briefing.diff_incomplete,
                "expected incomplete for {trav}"
            );
            assert_eq!(trav_briefing.risk_tier, RiskTier::HumanRequired);
        }
    }

    #[test]
    fn scope_distinguishes_passed_failed_not_run_stale_in_progress_and_code_fingerprint() {
        let cmds = vec!["cargo test".to_string(), "cargo clippy".to_string()];

        let passed_chain = sample_chain(
            "c1",
            STATE_REPORTED,
            Some(STATUS_PASSED),
            None,
            None,
            "hash-1",
            Some(r#"{"failures":[],"codeFingerprint":"fp-1"}"#),
        );
        let passed = build_risk_briefing(&RiskBriefingInput {
            configured_hash: Some("hash-1"),
            latest_chain: Some(&passed_chain),
            latest_non_check_turn_id: Some("t1"),
            current_code_fingerprint: Some("fp-1"),
            enforce_code_fingerprint: true,
            ..base_input(&[], &cmds)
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

        let code_changed = build_risk_briefing(&RiskBriefingInput {
            configured_hash: Some("hash-1"),
            latest_chain: Some(&passed_chain),
            latest_non_check_turn_id: Some("t1"),
            current_code_fingerprint: Some("fp-2"),
            enforce_code_fingerprint: true,
            ..base_input(&[], &cmds)
        });
        assert!(code_changed.verified_scope.is_empty());
        assert_eq!(code_changed.unverified_scope[0].status, STATUS_STALE);
        assert_eq!(
            code_changed.unverified_scope[0].reason.as_deref(),
            Some(REASON_CODE_CHANGED)
        );

        let missing_fp = build_risk_briefing(&RiskBriefingInput {
            configured_hash: Some("hash-1"),
            latest_chain: Some(&passed_chain),
            latest_non_check_turn_id: Some("t1"),
            current_code_fingerprint: None,
            enforce_code_fingerprint: true,
            ..base_input(&[], &cmds)
        });
        assert!(missing_fp.verified_scope.is_empty());
        assert_eq!(missing_fp.unverified_scope[0].status, STATUS_STALE);
        assert_eq!(
            missing_fp.unverified_scope[0].reason.as_deref(),
            Some(REASON_CODE_CHANGED)
        );

        let failed_json = r#"{"failures":[{"index":1,"command":"cargo clippy","exitCode":1,"timedOut":false,"logTailBytes":128}],"codeFingerprint":"fp-1"}"#;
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
            configured_hash: Some("hash-1"),
            latest_chain: Some(&failed_chain),
            latest_non_check_turn_id: Some("t1"),
            current_code_fingerprint: Some("fp-1"),
            enforce_code_fingerprint: true,
            ..base_input(&[], &cmds)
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

        let failed_code_changed = build_risk_briefing(&RiskBriefingInput {
            configured_hash: Some("hash-1"),
            latest_chain: Some(&failed_chain),
            latest_non_check_turn_id: Some("t1"),
            current_code_fingerprint: Some("fp-9"),
            enforce_code_fingerprint: true,
            ..base_input(&[], &cmds)
        });
        assert!(failed_code_changed.verified_scope.is_empty());
        assert_eq!(failed_code_changed.unverified_scope[0].status, STATUS_STALE);
        assert_eq!(
            failed_code_changed.unverified_scope[0].reason.as_deref(),
            Some(REASON_CODE_CHANGED)
        );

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
            configured_hash: Some("hash-1"),
            latest_chain: Some(&stopped_chain),
            latest_non_check_turn_id: Some("t1"),
            ..base_input(&[], &cmds)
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
            configured_hash: Some("hash-1"),
            latest_chain: Some(&running_chain),
            latest_non_check_turn_id: Some("t1"),
            ..base_input(&[], &cmds)
        });
        assert!(running.verified_scope.is_empty());
        assert_eq!(
            running.unverified_scope[0].reason.as_deref(),
            Some(REASON_CHECK_IN_PROGRESS)
        );

        let config_stale = build_risk_briefing(&RiskBriefingInput {
            configured_hash: Some("hash-2"),
            latest_chain: Some(&passed_chain),
            latest_non_check_turn_id: Some("t1"),
            ..base_input(&[], &cmds)
        });
        assert!(config_stale.verified_scope.is_empty());
        assert_eq!(config_stale.unverified_scope[0].status, STATUS_STALE);
        assert_eq!(
            config_stale.unverified_scope[0].reason.as_deref(),
            Some(REASON_CONFIG_CHANGED)
        );

        let turn_stale = build_risk_briefing(&RiskBriefingInput {
            configured_hash: Some("hash-1"),
            latest_chain: Some(&passed_chain),
            latest_non_check_turn_id: Some("t2"),
            ..base_input(&[], &cmds)
        });
        assert!(turn_stale.verified_scope.is_empty());
        assert_eq!(turn_stale.unverified_scope[0].status, STATUS_STALE);
        assert_eq!(
            turn_stale.unverified_scope[0].reason.as_deref(),
            Some(REASON_NEWER_TURN)
        );

        let passed_without_config = build_risk_briefing(&RiskBriefingInput {
            configured_hash: None,
            latest_chain: Some(&passed_chain),
            latest_non_check_turn_id: Some("t1"),
            ..base_input(&[], &[])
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

        let lookup_err = build_risk_briefing(&RiskBriefingInput {
            lookup_error: true,
            ..base_input(&[], &cmds)
        });
        assert!(lookup_err.verified_scope.is_empty());
        assert_eq!(lookup_err.unverified_scope.len(), 1);
        assert_eq!(
            lookup_err.unverified_scope[0].reason.as_deref(),
            Some(REASON_CHECK_STATE_UNAVAILABLE)
        );
    }

    #[test]
    fn turn_scope_attributes_passed_only_to_last_code_turn() {
        let cmds = vec!["cargo test".to_string()];
        let mut chain = sample_chain(
            "c-retry",
            STATE_REPORTED,
            Some(STATUS_PASSED),
            None,
            None,
            "hash-1",
            Some(r#"{"failures":[]}"#),
        );
        chain.auto_turn_ids_json = r#"["t-retry-1","t-retry-2"]"#.to_string();

        let origin = build_risk_briefing(&RiskBriefingInput {
            configured_hash: Some("hash-1"),
            latest_chain: Some(&chain),
            target_turn_id: Some("t1"),
            ..base_input(&[], &cmds)
        });
        assert!(origin.verified_scope.is_empty());
        assert_eq!(origin.unverified_scope[0].status, STATUS_FAILED);
        assert_eq!(
            origin.unverified_scope[0].reason.as_deref(),
            Some(REASON_SUPERSEDED_BY_RETRY)
        );

        let middle = build_risk_briefing(&RiskBriefingInput {
            configured_hash: Some("hash-1"),
            latest_chain: Some(&chain),
            target_turn_id: Some("t-retry-1"),
            ..base_input(&[], &cmds)
        });
        assert!(middle.verified_scope.is_empty());
        assert_eq!(
            middle.unverified_scope[0].reason.as_deref(),
            Some(REASON_SUPERSEDED_BY_RETRY)
        );

        let last = build_risk_briefing(&RiskBriefingInput {
            configured_hash: Some("hash-1"),
            latest_chain: Some(&chain),
            target_turn_id: Some("t-retry-2"),
            ..base_input(&[], &cmds)
        });
        assert_eq!(last.verified_scope.len(), 1);
        assert_eq!(last.verified_scope[0].status, STATUS_PASSED);
        assert!(last.unverified_scope.is_empty());
    }

    #[test]
    fn hides_unapproved_commands_and_redacts_space_separated_secret_args() {
        assert_eq!(
            sanitize_command_for_display("cargo test --token supersecret123 --release").as_deref(),
            Some("cargo test --token [REDACTED] --release")
        );
        assert_eq!(
            sanitize_command_for_display("pytest --password \"my secret\" --api-key abcdef")
                .as_deref(),
            Some("pytest --password [REDACTED] --api-key [REDACTED]")
        );
        assert_eq!(
            sanitize_command_for_display("curl -H \"Authorization: Bearer topsecret\" https://x")
                .as_deref(),
            Some("curl -H \"Authorization: Bearer [REDACTED]\" https://x")
        );
        assert_eq!(
            sanitize_command_for_display("cargo test -p af-desk-routes").as_deref(),
            Some("cargo test -p af-desk-routes")
        );
        assert_eq!(
            sanitize_command_for_display("cargo test --password \"unclosed"),
            None
        );
        assert_eq!(
            sanitize_command_for_display("sh -c 'tool --password sample123'"),
            None
        );
        assert_eq!(
            sanitize_command_for_display("bash -lc \"deploy --token abc123\""),
            None
        );
        assert_eq!(
            sanitize_command_for_display("CI=1 bash -lc \"deploy --token abc123\""),
            None
        );
        assert_eq!(
            sanitize_command_for_display("sudo sh -c 'tool --password sample123'"),
            None
        );
        assert_eq!(
            sanitize_command_for_display("timeout 600 bash -c \"echo hi\""),
            None
        );
        assert_eq!(
            sanitize_command_for_display("cd app && sh -c 'echo hi'"),
            None
        );
        assert_eq!(
            sanitize_command_for_display("bash -c \"tool --password \\\"a b\\\"\""),
            None
        );
        assert_eq!(sanitize_command_for_display("sh -c 'echo a\necho b'"), None);
        assert_eq!(
            sanitize_command_for_display("wrapper \"run --password secret\""),
            None
        );
        assert_eq!(
            sanitize_command_for_display("tool --password /bin/bash"),
            None
        );
        assert_eq!(
            sanitize_command_for_display("tool \"--password hunter2\""),
            None
        );
        assert_eq!(
            sanitize_command_for_display("tool \"--password hunter2 --retries=3\""),
            None
        );
        assert_eq!(
            sanitize_command_for_display("make test ARGS=\"--token abc123\""),
            None
        );
        assert_eq!(
            sanitize_command_for_display("make test ARGS=\"EXTRA=--token abc123\""),
            None
        );
        assert_eq!(
            sanitize_command_for_display(
                "curl -H \"Authorization: Bearer abc ARGS=--token abc123\" https://x"
            ),
            None
        );
        assert_eq!(
            sanitize_command_for_display(
                "wrapper \"curl --password hunter2 -H 'Authorization: Bearer abc'\""
            ),
            None
        );
        assert_eq!(
            sanitize_command_for_display("curl -H \"Authorization: Bearer abc123\" https://x")
                .as_deref(),
            Some("curl -H \"Authorization: Bearer [REDACTED]\" https://x")
        );
        assert_eq!(
            sanitize_command_for_display("tool \"--password\" sample123").as_deref(),
            Some("tool \"--password\" [REDACTED]")
        );
        assert_eq!(
            sanitize_command_for_display("tool \"--token=sample123\"").as_deref(),
            Some("tool --token=[REDACTED]")
        );
        assert_eq!(
            sanitize_command_for_display("curl -H \"X-Api-Key: abc123\" https://x").as_deref(),
            Some("curl -H \"X-Api-Key: [REDACTED]\" https://x")
        );
        let auth_next =
            sanitize_command_for_display("curl -H Authorization: secret_next_tok https://x")
                .expect("sanitized auth header");
        assert!(!auth_next.contains("secret_next_tok"), "{auth_next}");
        assert!(auth_next.contains("[REDACTED"), "{auth_next}");
        assert_eq!(sanitize_command_for_display("x\n--token abc123"), None);
        assert_eq!(
            sanitize_command_for_display("tool\t--password\tabc123").as_deref(),
            Some("tool --password [REDACTED]")
        );
        assert_eq!(
            sanitize_command_for_display("tool --github-token abc123").as_deref(),
            Some("tool --github-token [REDACTED]")
        );
        assert_eq!(
            sanitize_command_for_display("tool --db-password hunter2").as_deref(),
            Some("tool --db-password [REDACTED]")
        );
        assert_eq!(
            sanitize_command_for_display("sh -c 'echo $(cat .env); curl https://x'"),
            None
        );
        assert_eq!(sanitize_command_for_display("eval 'curl --token x'"), None);

        let failed_json = r#"{"failures":[{"index":0,"command":"deploy --token leakme","exitCode":1,"timedOut":false,"logTailBytes":10}]}"#;
        let failed_chain = sample_chain(
            "c-mob",
            STATE_REPORTED,
            Some(STATUS_FAILED),
            Some(REASON_LIMIT_REACHED),
            None,
            "hash-1",
            Some(failed_json),
        );
        let hidden = build_risk_briefing(&RiskBriefingInput {
            configured_hash: Some("hash-1"),
            hide_commands: true,
            latest_chain: Some(&failed_chain),
            ..base_input(&[], &[])
        });
        assert_eq!(hidden.unverified_scope.len(), 1);
        assert_eq!(hidden.unverified_scope[0].command, None);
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
            diff_incomplete: true,
            configured_hash: Some("hash-1"),
            ..base_input(&files, &cmds)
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
