use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use af_desk_db::write_sessions::TurnOrigin;
use af_desk_db::{
    DbError, DeskDb, read_account_failover_settings, read_disabled_providers,
    read_provider_allowlist, read_provider_default_model, read_settings_json,
};
use af_protocol::host_mode::HostMode;
use af_protocol::policy::{
    AccountCandidate, AllowlistEntry, ApprovalAskPolicy, AutonomyInput, AutonomyLevel,
    ElevationGrant, ModelResolutionInput, PolicyDecision, PolicyDenyReason, PolicyInput,
    PolicyModelTarget, ProtectedPathInput, ResolvedModel, StopInput, effective_policy,
    has_protected_write_target, normalize_provider_key,
};
use bytes::Bytes;
use http::StatusCode;
use http_body_util::Full;
use hyper::Response;
use serde::Serialize;
use serde_json::{Value, json};

pub const POLICY_SHADOW_MISMATCH_EVENT_TYPE: &str = "policy.shadow_mismatch";
pub use af_desk_db::{DefaultProviderKind, resolve_default_provider_for_kind};

pub const IMPLICIT_DEFAULT_MODEL: &str = "__provider_default__";
pub const IMPLICIT_DEFAULT_ACCOUNT: &str = "__default_account__";
const MAX_SYMLINK_HOPS: usize = 16;

#[derive(Debug, Clone, Default)]
pub struct ShadowContext {
    pub bot_id: Option<String>,
    pub project_id: Option<String>,
    pub reference_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ActualExecution {
    pub will_start: bool,
    pub deny_reason: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub account: Option<String>,
    pub autonomy: Option<AutonomyLevel>,
    pub ask: Option<ApprovalAskPolicy>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShadowDiff {
    pub decision: PolicyDecision,
    pub mismatches: Vec<&'static str>,
}

fn non_empty_trimmed(raw: Option<&str>) -> Option<&str> {
    raw.map(str::trim).filter(|s| !s.is_empty())
}

fn normalize_deny_code_for_compare(raw: &str) -> &str {
    match raw.trim() {
        "estop" => "estop_active",
        "paused" => "scope_paused",
        "host_mode_blocked" => "host_boot_hold",
        "forbidden_file" => "protected_path",
        other => other,
    }
}

pub fn compare_policy_vs_actual(
    decision: &PolicyDecision,
    actual: &ActualExecution,
) -> Vec<&'static str> {
    let mut mismatches = Vec::new();
    match decision {
        PolicyDecision::Deny(reason) => {
            if actual.will_start {
                mismatches.push("policy_deny_but_actual_start");
            } else if let Some(actual_code) = actual.deny_reason.as_deref()
                && normalize_deny_code_for_compare(actual_code) != reason.as_str()
            {
                mismatches.push("deny_reason_mismatch");
            }
        }
        PolicyDecision::Allow {
            resolved_model,
            autonomy,
            ask,
        } => {
            if !actual.will_start {
                mismatches.push("policy_allow_but_actual_deny");
                return mismatches;
            }
            if let Some(rm) = resolved_model {
                if let Some(actual_provider) = actual.provider.as_deref()
                    && normalize_provider_key(actual_provider) != rm.provider
                {
                    mismatches.push("provider_mismatch");
                }
                fn norm_shadow_model(raw: Option<&str>) -> &str {
                    match non_empty_trimmed(raw) {
                        None => af_desk_db::CLI_DEFAULT_MODEL_TOKEN,
                        Some(s)
                            if s == IMPLICIT_DEFAULT_MODEL || s.eq_ignore_ascii_case("default") =>
                        {
                            af_desk_db::CLI_DEFAULT_MODEL_TOKEN
                        }
                        Some(s) => s,
                    }
                }
                if norm_shadow_model(actual.model.as_deref())
                    != norm_shadow_model(Some(rm.model.as_str()))
                {
                    mismatches.push("model_mismatch");
                }
                if let Some(actual_account) = actual.account.as_deref() {
                    let norm_acc =
                        non_empty_trimmed(Some(actual_account)).unwrap_or(IMPLICIT_DEFAULT_ACCOUNT);
                    if norm_acc != rm.account {
                        mismatches.push("account_mismatch");
                    }
                }
            }
            if let Some(actual_autonomy) = actual.autonomy
                && actual_autonomy != *autonomy
            {
                mismatches.push("autonomy_mismatch");
            }
            if let Some(actual_ask) = actual.ask
                && actual_ask != *ask
            {
                mismatches.push("ask_policy_mismatch");
            }
        }
    }
    mismatches
}

fn build_mismatch_payload(
    site: &'static str,
    ctx: &ShadowContext,
    decision: &PolicyDecision,
    actual: &ActualExecution,
    mismatches: &[&'static str],
) -> Value {
    let (
        policy_decision,
        policy_deny_reason,
        policy_provider,
        policy_model,
        policy_account,
        policy_autonomy,
        policy_ask,
    ) = match decision {
        PolicyDecision::Deny(reason) => {
            ("deny", Some(reason.as_str()), None, None, None, None, None)
        }
        PolicyDecision::Allow {
            resolved_model,
            autonomy,
            ask,
        } => (
            "allow",
            None,
            resolved_model.as_ref().map(|m| m.provider.as_str()),
            resolved_model.as_ref().map(|m| m.model.as_str()),
            resolved_model.as_ref().map(|m| m.account.as_str()),
            Some(autonomy.as_str()),
            Some(match ask {
                ApprovalAskPolicy::Owner => "owner",
                ApprovalAskPolicy::Reject => "reject",
            }),
        ),
    };
    json!({
        "site": site,
        "mismatches": mismatches,
        "policyDecision": policy_decision,
        "policyDenyReason": policy_deny_reason,
        "policyProvider": policy_provider,
        "policyModel": policy_model,
        "policyAccount": policy_account,
        "policyAutonomy": policy_autonomy,
        "policyAsk": policy_ask,
        "actualWillStart": actual.will_start,
        "actualDenyReason": actual.deny_reason,
        "actualProvider": actual.provider,
        "actualModel": actual.model,
        "actualAccount": actual.account,
        "actualAutonomy": actual.autonomy.map(AutonomyLevel::as_str),
        "actualAsk": actual.ask.map(|a| match a {
            ApprovalAskPolicy::Owner => "owner",
            ApprovalAskPolicy::Reject => "reject",
        }),
        "botId": ctx.bot_id,
        "projectId": ctx.project_id,
        "referenceId": ctx.reference_id,
    })
}

pub fn evaluate_and_record_shadow(
    db: &DeskDb,
    site: &'static str,
    session_id: Option<&str>,
    ctx: ShadowContext,
    input: &PolicyInput,
    actual: &ActualExecution,
) -> Option<ShadowDiff> {
    let computed = catch_unwind(AssertUnwindSafe(|| {
        let decision = effective_policy(input);
        let mismatches = compare_policy_vs_actual(&decision, actual);
        let payload = (!mismatches.is_empty())
            .then(|| build_mismatch_payload(site, &ctx, &decision, actual, &mismatches));
        (
            ShadowDiff {
                decision,
                mismatches,
            },
            payload,
        )
    }));
    match computed {
        Ok((diff, Some(payload))) => {
            let _ = db.append_event(session_id, POLICY_SHADOW_MISMATCH_EVENT_TYPE, &payload);
            Some(diff)
        }
        Ok((diff, None)) => Some(diff),
        Err(_) => {
            eprintln!("policy shadow evaluation panicked at site={site}");
            None
        }
    }
}

pub fn run_shadow_guarded<F>(site: &'static str, f: F)
where
    F: FnOnce(),
{
    if catch_unwind(AssertUnwindSafe(f)).is_err() {
        eprintln!("policy shadow hook panicked at site={site}");
    }
}

pub fn spawn_shadow_task<F>(site: &'static str, f: F)
where
    F: FnOnce() + Send + 'static,
{
    match tokio::runtime::Handle::try_current() {
        Ok(handle) => {
            drop(handle.spawn_blocking(move || {
                run_shadow_guarded(site, f);
            }));
        }
        Err(_) => {
            run_shadow_guarded(site, f);
        }
    }
}

pub fn resolve_path_for_policy(path: &Path) -> String {
    resolve_path_with_hops(path, 0)
        .to_string_lossy()
        .to_string()
}

fn resolve_path_with_hops(path: &Path, depth: usize) -> PathBuf {
    if let Ok(canon) = fs::canonicalize(path) {
        return canon;
    }
    let mut current = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::Prefix(p) => current.push(p.as_os_str()),
            Component::RootDir => current.push(comp.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if let Ok(canon) = fs::canonicalize(&current) {
                    current = canon;
                }
                current.pop();
            }
            Component::Normal(seg) => {
                current.push(seg);
                if let Ok(canon) = fs::canonicalize(&current) {
                    current = canon;
                } else if depth < MAX_SYMLINK_HOPS
                    && let Ok(meta) = fs::symlink_metadata(&current)
                    && meta.file_type().is_symlink()
                    && let Ok(link_target) = fs::read_link(&current)
                {
                    let next = if link_target.is_absolute() {
                        link_target
                    } else {
                        current
                            .parent()
                            .unwrap_or_else(|| Path::new("/"))
                            .join(link_target)
                    };
                    current = resolve_path_with_hops(&next, depth + 1);
                }
            }
        }
    }
    current
}

pub fn collect_protected_login_dirs(data_dir: &Path) -> Vec<String> {
    let mut dirs = Vec::new();
    if let Ok(home) = std::env::var("HOME")
        && !home.trim().is_empty()
    {
        let home_path = PathBuf::from(home);
        for rel in [".claude", ".codex", ".gemini/antigravity-cli"] {
            dirs.push(resolve_path_for_policy(&home_path.join(rel)));
        }
    }
    let vault_dir = data_dir.join("vault");
    dirs.push(resolve_path_for_policy(&vault_dir));
    dirs
}

pub fn read_estop_fail_closed(db: &DeskDb) -> bool {
    match db.get_estop_state() {
        Ok((active, _, _)) => active,
        Err(_) => true,
    }
}

pub fn read_automations_globally_paused(settings: &Value) -> bool {
    settings
        .get("automations")
        .and_then(|a| a.get("enabled"))
        .and_then(Value::as_bool)
        == Some(false)
}

pub fn normalize_requested_model(raw: Option<&str>) -> Option<String> {
    raw.map(str::trim)
        .filter(|s| {
            !s.is_empty() && !s.eq_ignore_ascii_case("default") && !s.eq_ignore_ascii_case("auto")
        })
        .map(ToString::to_string)
}

pub fn normalize_policy_account_key(raw: Option<&str>) -> String {
    match raw.map(str::trim).filter(|s| !s.is_empty()) {
        None => IMPLICIT_DEFAULT_ACCOUNT.to_string(),
        Some(s)
            if s.eq_ignore_ascii_case("default")
                || s.eq_ignore_ascii_case(IMPLICIT_DEFAULT_ACCOUNT) =>
        {
            IMPLICIT_DEFAULT_ACCOUNT.to_string()
        }
        Some(s) => s.to_string(),
    }
}

pub fn resolved_model_for_cli(resolved: &ResolvedModel) -> Option<String> {
    let trimmed = resolved.model.trim();
    if trimmed.is_empty()
        || trimmed == IMPLICIT_DEFAULT_MODEL
        || trimmed.eq_ignore_ascii_case(af_desk_db::CLI_DEFAULT_MODEL_TOKEN)
    {
        None
    } else {
        Some(trimmed.to_string())
    }
}

pub fn resolved_account_for_cli(resolved: &ResolvedModel) -> Option<String> {
    if resolved.account == IMPLICIT_DEFAULT_ACCOUNT || resolved.account.trim().is_empty() {
        None
    } else {
        Some(resolved.account.clone())
    }
}

pub fn read_default_provider_from_settings(settings: &Value) -> String {
    af_desk_db::read_default_provider_from_settings(settings)
}

pub fn build_model_resolution_input(
    settings: &Value,
    provider: &str,
    requested_model: Option<&str>,
    requested_account: Option<&str>,
    account_ready: bool,
    backup_accounts: Vec<AccountCandidate>,
) -> ModelResolutionInput {
    let norm_provider = normalize_provider_key(provider);
    let failover = read_account_failover_settings(settings);
    let backup_switch_enabled = failover.is_auto_switch_enabled(&norm_provider);
    let req_account = normalize_policy_account_key(requested_account);
    let req_model_clean = normalize_requested_model(requested_model);
    let default_model = read_provider_default_model(settings, &norm_provider)
        .or_else(|| Some(af_desk_db::CLI_DEFAULT_MODEL_TOKEN.to_string()));
    let normalized_backups: Vec<AccountCandidate> = backup_accounts
        .into_iter()
        .map(|candidate| AccountCandidate {
            account: normalize_policy_account_key(Some(&candidate.account)),
            ready: candidate.ready,
        })
        .collect();
    let allowlist: Vec<AllowlistEntry> = read_provider_allowlist(settings)
        .unwrap_or_default()
        .into_iter()
        .map(|entry| AllowlistEntry {
            provider: normalize_provider_key(&entry.provider),
            model: entry.model,
            account: normalize_policy_account_key(Some(&entry.account)),
        })
        .collect();

    ModelResolutionInput {
        provider: norm_provider,
        requested_model: req_model_clean,
        default_model,
        requested_account: AccountCandidate {
            account: req_account,
            ready: account_ready,
        },
        backup_switch_enabled,
        backup_accounts: normalized_backups,
        allowlist,
    }
}

pub struct ProviderShadowParams<'a> {
    pub db: &'a DeskDb,
    pub data_dir: &'a Path,
    pub host_mode: HostMode,
    pub site: &'static str,
    pub session_id: Option<&'a str>,
    pub ctx: ShadowContext,
    pub scope_paused: bool,
    pub project_paused: bool,
    pub requested_provider: &'a str,
    pub requested_model: Option<&'a str>,
    pub requested_account: Option<&'a str>,
    pub account_ready: bool,
    pub backup_accounts: Vec<AccountCandidate>,
    pub write_target: Option<&'a Path>,
    pub requested_autonomy: AutonomyLevel,
    pub shape_cap: AutonomyLevel,
    pub parent_cap: AutonomyLevel,
    pub grant: ElevationGrant,
    pub attended: bool,
    pub is_blackbox: bool,
    pub actual: ActualExecution,
}

pub fn evaluate_provider_site_shadow(params: ProviderShadowParams<'_>) -> Option<ShadowDiff> {
    let site = params.site;
    let outcome = catch_unwind(AssertUnwindSafe(move || {
        let norm_provider = normalize_provider_key(params.requested_provider);
        if norm_provider.is_empty() {
            return None;
        }
        let settings = params
            .db
            .ensure_initial_provider_policy_seeded(params.data_dir)
            .unwrap_or_else(|_| read_settings_json(params.data_dir));
        let disabled = read_disabled_providers(params.data_dir);
        let estop = read_estop_fail_closed(params.db);
        let model_input = build_model_resolution_input(
            &settings,
            &norm_provider,
            params.requested_model,
            params.requested_account,
            params.account_ready,
            params.backup_accounts,
        );
        let resolved_write_targets = params
            .write_target
            .map(|p| vec![resolve_path_for_policy(p)])
            .unwrap_or_default();
        let protected_login_dirs = if resolved_write_targets.is_empty() {
            Vec::new()
        } else {
            collect_protected_login_dirs(params.data_dir)
        };
        let input = PolicyInput {
            stop: StopInput {
                host_mode: params.host_mode,
                estop,
                scope_paused: params.scope_paused,
                project_paused: params.project_paused,
            },
            disabled_providers: disabled,
            target: PolicyModelTarget::Provider(model_input),
            protected_paths: ProtectedPathInput {
                resolved_write_targets,
                protected_login_dirs,
            },
            autonomy: AutonomyInput {
                requested: params.requested_autonomy,
                owner_cap: AutonomyLevel::Full,
                unattended_cap: AutonomyLevel::Full,
                shape_cap: params.shape_cap,
                parent_cap: params.parent_cap,
                grant: params.grant,
                attended: params.attended,
                is_blackbox: params.is_blackbox,
            },
        };
        evaluate_and_record_shadow(
            params.db,
            params.site,
            params.session_id,
            params.ctx,
            &input,
            &params.actual,
        )
    }));
    match outcome {
        Ok(diff) => diff,
        Err(_) => {
            eprintln!("policy shadow provider evaluation panicked at site={site}");
            None
        }
    }
}

pub struct AfStartShadowParams<'a> {
    pub db: &'a DeskDb,
    pub data_dir: &'a Path,
    pub host_mode: HostMode,
    pub site: &'static str,
    pub ctx: ShadowContext,
    pub scope_paused: bool,
    pub project_paused: bool,
    pub explicit_provider: Option<&'a str>,
    pub explicit_model: Option<&'a str>,
    pub write_target: Option<&'a Path>,
    pub actual: ActualExecution,
}

pub fn evaluate_af_start_site_shadow(params: AfStartShadowParams<'_>) -> Option<ShadowDiff> {
    let site = params.site;
    let outcome = catch_unwind(AssertUnwindSafe(move || {
        let settings = params
            .db
            .ensure_initial_provider_policy_seeded(params.data_dir)
            .unwrap_or_else(|_| read_settings_json(params.data_dir));
        let disabled = read_disabled_providers(params.data_dir);
        let estop = read_estop_fail_closed(params.db);
        let explicit_provider =
            non_empty_trimmed(params.explicit_provider).map(normalize_provider_key);
        let explicit_model_str = non_empty_trimmed(params.explicit_model);
        let model = match (explicit_provider.as_deref(), explicit_model_str) {
            (Some(prov), Some(model_str)) if !prov.is_empty() => {
                Some(build_model_resolution_input(
                    &settings,
                    prov,
                    Some(model_str),
                    None,
                    true,
                    Vec::new(),
                ))
            }
            _ => None,
        };
        let resolved_write_targets = params
            .write_target
            .map(|p| vec![resolve_path_for_policy(p)])
            .unwrap_or_default();
        let protected_login_dirs = if resolved_write_targets.is_empty() {
            Vec::new()
        } else {
            collect_protected_login_dirs(params.data_dir)
        };
        let input = PolicyInput {
            stop: StopInput {
                host_mode: params.host_mode,
                estop,
                scope_paused: params.scope_paused,
                project_paused: params.project_paused,
            },
            disabled_providers: disabled,
            target: PolicyModelTarget::AfPinned {
                provider: explicit_provider.filter(|p| !p.is_empty()),
                model,
            },
            protected_paths: ProtectedPathInput {
                resolved_write_targets,
                protected_login_dirs,
            },
            autonomy: AutonomyInput {
                requested: AutonomyLevel::WorkspaceAuto,
                owner_cap: AutonomyLevel::Full,
                unattended_cap: AutonomyLevel::Full,
                shape_cap: AutonomyLevel::Full,
                parent_cap: AutonomyLevel::Full,
                grant: ElevationGrant::Owner,
                attended: true,
                is_blackbox: false,
            },
        };
        evaluate_and_record_shadow(
            params.db,
            params.site,
            None,
            params.ctx,
            &input,
            &params.actual,
        )
    }));
    match outcome {
        Ok(diff) => diff,
        Err(_) => {
            eprintln!("policy shadow af_start evaluation panicked at site={site}");
            None
        }
    }
}

pub fn evaluate_protected_path_shadow(
    db: &DeskDb,
    data_dir: &Path,
    site: &'static str,
    ctx: ShadowContext,
    write_target: &Path,
    actual_will_write: bool,
) -> Option<ShadowDiff> {
    let computed = catch_unwind(AssertUnwindSafe(|| {
        let protected_input = ProtectedPathInput {
            resolved_write_targets: vec![resolve_path_for_policy(write_target)],
            protected_login_dirs: collect_protected_login_dirs(data_dir),
        };
        let decision = if has_protected_write_target(&protected_input) {
            PolicyDecision::Deny(PolicyDenyReason::ProtectedPath)
        } else {
            PolicyDecision::Allow {
                resolved_model: None,
                autonomy: AutonomyLevel::WorkspaceAuto,
                ask: ApprovalAskPolicy::Owner,
            }
        };
        let actual = ActualExecution {
            will_start: actual_will_write,
            deny_reason: (!actual_will_write).then(|| "forbidden_file".to_string()),
            provider: None,
            model: None,
            account: None,
            autonomy: None,
            ask: None,
        };
        let mismatches = compare_policy_vs_actual(&decision, &actual);
        let payload = (!mismatches.is_empty())
            .then(|| build_mismatch_payload(site, &ctx, &decision, &actual, &mismatches));
        (
            ShadowDiff {
                decision,
                mismatches,
            },
            payload,
        )
    }));
    match computed {
        Ok((diff, Some(payload))) => {
            let _ = db.append_event(None, POLICY_SHADOW_MISMATCH_EVENT_TYPE, &payload);
            Some(diff)
        }
        Ok((diff, None)) => Some(diff),
        Err(_) => {
            eprintln!("policy shadow protected_path evaluation panicked at site={site}");
            None
        }
    }
}

pub fn extract_explicit_flag_value<'a>(argv: &'a [String], flag: &str) -> Option<&'a str> {
    let prefix = format!("{flag}=");
    let mut iter = argv.iter();
    while let Some(arg) = iter.next() {
        if arg == "--exec-arg" && flag != "--exec-arg" {
            let _ = iter.next();
            continue;
        }
        if arg == flag {
            return iter.next().map(String::as_str);
        }
        if let Some(rest) = arg.strip_prefix(&prefix) {
            return Some(rest);
        }
    }
    None
}

fn extract_exec_arg_values(argv: &[String]) -> Vec<&str> {
    let mut values = Vec::new();
    let mut iter = argv.iter();
    while let Some(arg) = iter.next() {
        if arg == "--exec-arg" {
            if let Some(val) = iter.next() {
                values.push(val.as_str());
            }
        } else if let Some(val) = arg.strip_prefix("--exec-arg=") {
            values.push(val);
        }
    }
    values
}

pub fn extract_explicit_worker_model(argv: &[String]) -> Option<String> {
    if let Some(raw) = extract_explicit_flag_value(argv, "--model") {
        let cleaned = raw.strip_prefix("worker=").unwrap_or(raw).trim();
        if !cleaned.is_empty() {
            return Some(cleaned.to_string());
        }
    }
    let exec_args = extract_exec_arg_values(argv);
    let mut idx = 0usize;
    while idx < exec_args.len() {
        let tok = exec_args[idx];
        if (tok == "--model" || tok == "-m") && idx + 1 < exec_args.len() {
            let cleaned = exec_args[idx + 1].trim();
            if !cleaned.is_empty() {
                return Some(cleaned.to_string());
            }
            idx += 2;
            continue;
        }
        if let Some(rest) = tok
            .strip_prefix("--model=")
            .or_else(|| tok.strip_prefix("-m="))
        {
            let cleaned = rest.trim();
            if !cleaned.is_empty() {
                return Some(cleaned.to_string());
            }
        }
        if (tok == "-c" || tok == "--config")
            && idx + 1 < exec_args.len()
            && let Some(rest) = exec_args[idx + 1].strip_prefix("model=")
        {
            let cleaned = rest.trim().trim_matches('"');
            if !cleaned.is_empty() {
                return Some(cleaned.to_string());
            }
            idx += 2;
            continue;
        }
        idx += 1;
    }
    None
}

pub fn is_bot_scope_paused(db: &DeskDb, bot_id: &str) -> bool {
    db.get_bot(bot_id)
        .ok()
        .and_then(|v| {
            v.get("state")
                .and_then(Value::as_str)
                .map(|s| s.eq_ignore_ascii_case("paused"))
        })
        .unwrap_or(false)
}

pub fn bot_requested_harness_and_model(
    db: &DeskDb,
    bot_id: &str,
) -> (Option<String>, Option<String>, Option<String>, bool) {
    let bot_paused = is_bot_scope_paused(db, bot_id);
    match db.get_bot_provider_preference(bot_id) {
        Ok(Some(pref)) => (pref.harness, pref.model, pref.account_id, bot_paused),
        _ => (None, None, None, bot_paused),
    }
}

pub fn enforce_stop_with_input(stop: StopInput) -> Result<(), PolicyDenyReason> {
    let input = PolicyInput {
        stop,
        disabled_providers: Vec::new(),
        target: PolicyModelTarget::AfPinned {
            provider: None,
            model: None,
        },
        protected_paths: ProtectedPathInput::default(),
        autonomy: AutonomyInput {
            requested: AutonomyLevel::ReadOnly,
            owner_cap: AutonomyLevel::Full,
            unattended_cap: AutonomyLevel::Full,
            shape_cap: AutonomyLevel::Full,
            parent_cap: AutonomyLevel::Full,
            grant: ElevationGrant::Owner,
            attended: true,
            is_blackbox: false,
        },
    };
    match effective_policy(&input) {
        PolicyDecision::Deny(reason) if reason.is_stop_reason() => Err(reason),
        _ => Ok(()),
    }
}

pub struct ProviderPolicyParams<'a> {
    pub db: &'a DeskDb,
    pub data_dir: &'a Path,
    pub host_mode: HostMode,
    pub scope_paused: bool,
    pub project_paused: bool,
    pub requested_provider: &'a str,
    pub requested_model: Option<&'a str>,
    pub requested_account: Option<&'a str>,
    pub account_ready: bool,
    pub backup_accounts: Vec<AccountCandidate>,
}

pub fn enforce_provider_policy_with_stop(
    stop: StopInput,
    data_dir: &Path,
    requested_provider: &str,
    requested_model: Option<&str>,
    requested_account: Option<&str>,
    account_ready: bool,
    backup_accounts: Vec<AccountCandidate>,
) -> Result<ResolvedModel, PolicyDenyReason> {
    let settings = read_settings_json(data_dir);
    let disabled = read_disabled_providers(data_dir);
    let model_input = build_model_resolution_input(
        &settings,
        requested_provider,
        requested_model,
        requested_account,
        account_ready,
        backup_accounts,
    );
    let input = PolicyInput {
        stop,
        disabled_providers: disabled,
        target: PolicyModelTarget::Provider(model_input),
        protected_paths: ProtectedPathInput::default(),
        autonomy: AutonomyInput {
            requested: AutonomyLevel::ReadOnly,
            owner_cap: AutonomyLevel::Full,
            unattended_cap: AutonomyLevel::Full,
            shape_cap: AutonomyLevel::Full,
            parent_cap: AutonomyLevel::Full,
            grant: ElevationGrant::Owner,
            attended: true,
            is_blackbox: false,
        },
    };
    match effective_policy(&input) {
        PolicyDecision::Allow {
            resolved_model: Some(resolved),
            ..
        } => Ok(resolved),
        PolicyDecision::Deny(reason) => Err(reason),
        PolicyDecision::Allow {
            resolved_model: None,
            ..
        } => Err(PolicyDenyReason::ModelNotAllowed),
    }
}

pub fn enforce_provider_policy(
    params: ProviderPolicyParams<'_>,
) -> Result<ResolvedModel, PolicyDenyReason> {
    let _ = params
        .db
        .ensure_initial_provider_policy_seeded(params.data_dir);
    enforce_provider_policy_with_stop(
        StopInput {
            host_mode: params.host_mode,
            estop: read_estop_fail_closed(params.db),
            scope_paused: params.scope_paused,
            project_paused: params.project_paused,
        },
        params.data_dir,
        params.requested_provider,
        params.requested_model,
        params.requested_account,
        params.account_ready,
        params.backup_accounts,
    )
}

pub struct AfStartPolicyParams<'a> {
    pub db: &'a DeskDb,
    pub data_dir: &'a Path,
    pub host_mode: HostMode,
    pub scope_paused: bool,
    pub project_paused: bool,
    pub explicit_provider: Option<&'a str>,
    pub explicit_model: Option<&'a str>,
}

pub fn enforce_af_start_policy_with_stop(
    stop: StopInput,
    data_dir: &Path,
    explicit_provider: Option<&str>,
    explicit_model: Option<&str>,
) -> Result<Option<ResolvedModel>, PolicyDenyReason> {
    let settings = read_settings_json(data_dir);
    let disabled = read_disabled_providers(data_dir);
    let norm_provider = non_empty_trimmed(explicit_provider)
        .map(normalize_provider_key)
        .filter(|p| !p.is_empty());
    let clean_model = normalize_requested_model(explicit_model);
    let model = match (norm_provider.as_deref(), clean_model.as_deref()) {
        (Some(prov), Some(model_str)) => Some(build_model_resolution_input(
            &settings,
            prov,
            Some(model_str),
            None,
            true,
            Vec::new(),
        )),
        _ => None,
    };
    let input = PolicyInput {
        stop,
        disabled_providers: disabled,
        target: PolicyModelTarget::AfPinned {
            provider: norm_provider,
            model,
        },
        protected_paths: ProtectedPathInput::default(),
        autonomy: AutonomyInput {
            requested: AutonomyLevel::WorkspaceAuto,
            owner_cap: AutonomyLevel::Full,
            unattended_cap: AutonomyLevel::Full,
            shape_cap: AutonomyLevel::Full,
            parent_cap: AutonomyLevel::Full,
            grant: ElevationGrant::Owner,
            attended: true,
            is_blackbox: false,
        },
    };
    match effective_policy(&input) {
        PolicyDecision::Allow { resolved_model, .. } => Ok(resolved_model),
        PolicyDecision::Deny(reason) => Err(reason),
    }
}

pub fn enforce_af_start_policy(
    params: AfStartPolicyParams<'_>,
) -> Result<Option<ResolvedModel>, PolicyDenyReason> {
    let _ = params
        .db
        .ensure_initial_provider_policy_seeded(params.data_dir);
    enforce_af_start_policy_with_stop(
        StopInput {
            host_mode: params.host_mode,
            estop: read_estop_fail_closed(params.db),
            scope_paused: params.scope_paused,
            project_paused: params.project_paused,
        },
        params.data_dir,
        params.explicit_provider,
        params.explicit_model,
    )
}

pub fn enforce_stop_policy(
    db: &DeskDb,
    host_mode: HostMode,
    scope_paused: bool,
    project_paused: bool,
) -> Result<(), PolicyDenyReason> {
    enforce_stop_with_input(StopInput {
        host_mode,
        estop: read_estop_fail_closed(db),
        scope_paused,
        project_paused,
    })
}

#[derive(Debug)]
pub enum StopEnforceError {
    Denied(PolicyDenyReason),
    StateUnavailable(DbError),
}

impl StopEnforceError {
    pub fn http_response(self, csp_host: Option<&str>, skip_csp: bool) -> Response<Full<Bytes>> {
        match self {
            Self::Denied(reason) => stop_deny_http_response(reason, csp_host, skip_csp),
            Self::StateUnavailable(err) => match err {
                DbError::NotFound { code, message } => crate::routes_wave0::json_error_opts(
                    StatusCode::NOT_FOUND,
                    code,
                    &message,
                    csp_host,
                    skip_csp,
                ),
                DbError::InvalidInput { code, message } => crate::routes_wave0::json_error_opts(
                    StatusCode::BAD_REQUEST,
                    code,
                    &message,
                    csp_host,
                    skip_csp,
                ),
                DbError::Conflict { code, message } => crate::routes_wave0::json_error_opts(
                    StatusCode::CONFLICT,
                    code,
                    &message,
                    csp_host,
                    skip_csp,
                ),
                DbError::Forbidden { code, message } => crate::routes_wave0::json_error_opts(
                    StatusCode::FORBIDDEN,
                    code,
                    &message,
                    csp_host,
                    skip_csp,
                ),
                DbError::Gone { code, message } => crate::routes_wave0::json_error_opts(
                    StatusCode::GONE,
                    code,
                    &message,
                    csp_host,
                    skip_csp,
                ),
                DbError::InsufficientStorage { code, message } => {
                    crate::routes_wave0::json_error_opts(
                        StatusCode::INSUFFICIENT_STORAGE,
                        code,
                        &message,
                        csp_host,
                        skip_csp,
                    )
                }
                other => crate::routes_wave0::json_error_opts(
                    StatusCode::INTERNAL_SERVER_ERROR,
                    "database_error",
                    &other.to_string(),
                    csp_host,
                    skip_csp,
                ),
            },
        }
    }

    pub fn code(&self, unavailable_code: &'static str) -> &'static str {
        match self {
            Self::Denied(reason) => reason.as_str(),
            Self::StateUnavailable(_) => unavailable_code,
        }
    }

    pub fn message(&self) -> String {
        match self {
            Self::Denied(reason) => stop_deny_message(*reason).to_string(),
            Self::StateUnavailable(err) => {
                format!("Stop policy state unavailable: {err}")
            }
        }
    }
}

pub fn enforce_stop_run_db_result(
    res: Result<Result<(), PolicyDenyReason>, DbError>,
) -> Result<(), StopEnforceError> {
    match res {
        Ok(Ok(())) => Ok(()),
        Ok(Err(reason)) => Err(StopEnforceError::Denied(reason)),
        Err(err) => Err(StopEnforceError::StateUnavailable(err)),
    }
}

pub const fn stop_deny_message(reason: PolicyDenyReason) -> &'static str {
    match reason {
        PolicyDenyReason::HostBootHold => {
            "Host is in boot-hold mode; resume the host before starting new work."
        }
        PolicyDenyReason::EstopActive => "Desk emergency stop is active.",
        PolicyDenyReason::ScopePaused => "Execution scope is paused.",
        PolicyDenyReason::ProjectPaused => "Project execution scope is paused.",
        PolicyDenyReason::ProviderDisabled => "Provider is disabled.",
        PolicyDenyReason::ModelNotAllowed => "Model is not allowed.",
        PolicyDenyReason::AccountUnavailable => "Account is unavailable.",
        PolicyDenyReason::ProtectedPath => "Target path is protected.",
    }
}

pub fn stop_deny_db_error(reason: PolicyDenyReason) -> DbError {
    match reason {
        PolicyDenyReason::EstopActive | PolicyDenyReason::ProtectedPath => DbError::Forbidden {
            code: reason.as_str(),
            message: stop_deny_message(reason).to_string(),
        },
        _ => DbError::Conflict {
            code: reason.as_str(),
            message: stop_deny_message(reason).to_string(),
        },
    }
}

pub fn stop_deny_http_response(
    reason: PolicyDenyReason,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Response<Full<Bytes>> {
    let status = reason
        .http_status()
        .and_then(|code| StatusCode::from_u16(code).ok())
        .unwrap_or(StatusCode::CONFLICT);
    crate::routes_wave0::json_error_opts(
        status,
        reason.as_str(),
        stop_deny_message(reason),
        csp_host,
        skip_csp,
    )
}

pub async fn activate_estop_and_sweep(
    db: &Arc<DeskDb>,
    state: &crate::routes_batch3::Batch3State,
    realtime: &Arc<crate::event_hub::Batch4State>,
) -> Result<Value, DbError> {
    let set_res = crate::routes_batch1::run_db(db, |d| d.set_estop(true)).await;
    state.notify_estop_sweep();
    let (cancelled_session_ids, done_waiters) =
        crate::session_runner::cancel_non_af_active_turns_on_estop(state);
    crate::bot_chat_runner::cancel_all_active_bot_turns(state);
    crate::room_runner::cancel_all_active_room_runs(state);
    realtime.computer_use.terminate_all_helpers().await;
    if !done_waiters.is_empty() {
        let _ = tokio::time::timeout(std::time::Duration::from_millis(1200), async {
            for rx in done_waiters {
                let _ = rx.await;
            }
        })
        .await;
    }

    let res = set_res?;
    crate::orchestration::fleet_runtime::sync_global_hold_with_estop(
        db,
        &state.orchestration().fleet,
    )
    .await;

    let sweep_result = crate::routes_batch1::run_db(db, move |d| {
        let mut first_err = None;
        let mut touched_ids = Vec::new();
        let mut open_ids = d.list_non_af_sessions_with_open_turns()?;
        for cid in &cancelled_session_ids {
            if !open_ids.contains(cid) {
                open_ids.push(cid.clone());
            }
        }
        for id in open_ids {
            if let Ok(sess) = d.get_session(&id)
                && sess.is_af_bound()
            {
                continue;
            }
            touched_ids.push(id.clone());
            match d.append_session_turn_message(
                &id,
                "interrupt",
                &json!({
                    "reason": "estop_active",
                    "message": "Desk emergency stop is active"
                }),
                TurnOrigin::Host,
            ) {
                Ok(_) => {}
                Err(DbError::Conflict {
                    code: "role_session_archived" | "session_archived",
                    ..
                })
                | Err(DbError::NotFound { .. }) => {}
                Err(err) => {
                    first_err.get_or_insert(err);
                }
            }
        }
        if let Err(err) = d.cancel_active_automation_runs_for_estop() {
            first_err.get_or_insert(err);
        }
        first_err.map_or(Ok(touched_ids), Err)
    })
    .await;

    if let Ok(ref touched_ids) = sweep_result {
        for id in touched_ids {
            state.clear_queued_turn_wakes(id);
        }
    }
    crate::event_hub::sync_db_events_and_notify(db, realtime).await;
    sweep_result?;
    Ok(res)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_db() -> (tempfile_dir::TempDir, DeskDb) {
        let dir = tempfile_dir::TempDir::new("policy-shadow");
        let db = DeskDb::open(&dir.path.join("agentflow.db"), None).expect("open db");
        (dir, db)
    }

    mod tempfile_dir {
        use std::path::PathBuf;
        use std::sync::atomic::{AtomicU64, Ordering};

        static SEQ: AtomicU64 = AtomicU64::new(1);

        pub struct TempDir {
            pub path: PathBuf,
        }

        impl TempDir {
            pub fn new(label: &str) -> Self {
                let n = SEQ.fetch_add(1, Ordering::Relaxed);
                let path = std::env::temp_dir().join(format!(
                    "af-policy-shadow-test-{label}-{}-{n}",
                    std::process::id()
                ));
                std::fs::create_dir_all(&path).expect("create temp dir");
                Self { path }
            }
        }

        impl Drop for TempDir {
            fn drop(&mut self) {
                let _ = std::fs::remove_dir_all(&self.path);
            }
        }
    }

    #[test]
    fn records_mismatch_event_on_estop_and_stays_silent_when_matching() {
        let (dir, db) = temp_db();
        let actual_start = ActualExecution {
            will_start: true,
            deny_reason: None,
            provider: Some("claude".to_string()),
            model: Some("claude-sonnet-4-6".to_string()),
            account: None,
            autonomy: Some(AutonomyLevel::Supervised),
            ask: Some(ApprovalAskPolicy::Owner),
        };
        let ok_diff = evaluate_provider_site_shadow(ProviderShadowParams {
            db: &db,
            data_dir: &dir.path,
            host_mode: HostMode::Normal,
            site: "session_turn",
            session_id: None,
            ctx: ShadowContext::default(),
            scope_paused: false,
            project_paused: false,
            requested_provider: "claude",
            requested_model: Some("claude-sonnet-4-6"),
            requested_account: None,
            account_ready: true,
            backup_accounts: Vec::new(),
            write_target: None,
            requested_autonomy: AutonomyLevel::Supervised,
            shape_cap: AutonomyLevel::Full,
            parent_cap: AutonomyLevel::Full,
            grant: ElevationGrant::Owner,
            attended: true,
            is_blackbox: false,
            actual: actual_start.clone(),
        })
        .expect("shadow diff");
        assert!(ok_diff.mismatches.is_empty());
        let events = db.list_events_after(0, 100).expect("list events");
        assert!(
            events
                .iter()
                .all(|e| e.event_type != POLICY_SHADOW_MISMATCH_EVENT_TYPE)
        );

        db.set_estop(true).expect("set estop");
        let bad_diff = evaluate_provider_site_shadow(ProviderShadowParams {
            db: &db,
            data_dir: &dir.path,
            host_mode: HostMode::Normal,
            site: "automation_run",
            session_id: None,
            ctx: ShadowContext {
                reference_id: Some("auto-1".to_string()),
                ..Default::default()
            },
            scope_paused: false,
            project_paused: false,
            requested_provider: "claude",
            requested_model: Some("claude-sonnet-4-6"),
            requested_account: None,
            account_ready: true,
            backup_accounts: Vec::new(),
            write_target: None,
            requested_autonomy: AutonomyLevel::Supervised,
            shape_cap: AutonomyLevel::Full,
            parent_cap: AutonomyLevel::Full,
            grant: ElevationGrant::Absent,
            attended: false,
            is_blackbox: false,
            actual: actual_start,
        })
        .expect("shadow diff under estop");
        assert_eq!(bad_diff.mismatches, vec!["policy_deny_but_actual_start"]);
        let events_after = db.list_events_after(0, 100).expect("list events");
        let shadow_events: Vec<_> = events_after
            .iter()
            .filter(|e| e.event_type == POLICY_SHADOW_MISMATCH_EVENT_TYPE)
            .collect();
        assert_eq!(shadow_events.len(), 1);
        assert_eq!(
            shadow_events[0].payload.get("policyDenyReason"),
            Some(&json!("estop_active"))
        );
        assert_eq!(
            shadow_events[0].payload.get("site"),
            Some(&json!("automation_run"))
        );
    }

    #[test]
    fn run_shadow_guarded_swallows_panics() {
        run_shadow_guarded("panic_test", || {
            panic!("simulated shadow bug");
        });
    }

    #[cfg(unix)]
    #[test]
    fn protected_path_shadow_follows_dangling_symlink_into_git_dir() {
        use std::os::unix::fs::symlink;

        let (dir, db) = temp_db();
        let link_path = dir.path.join("benign-link.txt");
        let dangling_git_target = dir.path.join(".git").join("config");
        symlink(&dangling_git_target, &link_path).expect("create dangling symlink");

        let diff = evaluate_protected_path_shadow(
            &db,
            &dir.path,
            "agent_config_write",
            ShadowContext::default(),
            &link_path,
            true,
        )
        .expect("protected path shadow diff");
        assert_eq!(
            diff.decision,
            PolicyDecision::Deny(PolicyDenyReason::ProtectedPath)
        );
        assert_eq!(diff.mismatches, vec!["policy_deny_but_actual_start"]);
    }

    #[test]
    fn enforce_stop_run_db_result_preserves_state_unavailable_without_misreporting_estop() {
        let err = enforce_stop_run_db_result(Err(DbError::Io(std::io::Error::other(
            "blocking pool panic",
        ))))
        .expect_err("must fail closed");
        assert!(matches!(err, StopEnforceError::StateUnavailable(_)));
        assert_eq!(
            err.code("estop_state_unavailable"),
            "estop_state_unavailable"
        );
        assert_ne!(err.code("internal_error"), "estop_active");
        let resp = err.http_response(None, true);
        assert_eq!(resp.status(), StatusCode::INTERNAL_SERVER_ERROR);
    }
}
