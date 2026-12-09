use std::fs;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Component, Path, PathBuf};
use std::sync::Arc;

use af_desk_db::{
    DeskDb, read_account_failover_settings, read_disabled_providers, read_settings_json,
};
use af_protocol::host_mode::HostMode;
use af_protocol::policy::{
    AccountCandidate, AllowlistEntry, ApprovalAskPolicy, AutonomyInput, AutonomyLevel,
    ElevationGrant, ModelResolutionInput, PolicyDecision, PolicyDenyReason, PolicyInput,
    PolicyModelTarget, ProtectedPathInput, StopInput, effective_policy, normalize_provider_key,
};
use serde::Serialize;
use serde_json::{Value, json};

pub const POLICY_SHADOW_MISMATCH_EVENT_TYPE: &str = "policy.shadow_mismatch";
pub const IMPLICIT_DEFAULT_MODEL: &str = "__provider_default__";
pub const IMPLICIT_DEFAULT_ACCOUNT: &str = "__default_account__";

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
                let actual_model =
                    non_empty_trimmed(actual.model.as_deref()).unwrap_or(IMPLICIT_DEFAULT_MODEL);
                if actual_model != rm.model {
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
    let outcome = catch_unwind(AssertUnwindSafe(|| {
        let decision = effective_policy(input);
        let mismatches = compare_policy_vs_actual(&decision, actual);
        if !mismatches.is_empty() {
            let payload = build_mismatch_payload(site, &ctx, &decision, actual, &mismatches);
            let _ = db.append_event(session_id, POLICY_SHADOW_MISMATCH_EVENT_TYPE, &payload);
        }
        ShadowDiff {
            decision,
            mismatches,
        }
    }));
    match outcome {
        Ok(diff) => Some(diff),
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

pub async fn evaluate_and_record_shadow_async(
    db: Arc<DeskDb>,
    site: &'static str,
    session_id: Option<String>,
    ctx: ShadowContext,
    input: PolicyInput,
    actual: ActualExecution,
) {
    let _ = tokio::task::spawn_blocking(move || {
        let _ = evaluate_and_record_shadow(&db, site, session_id.as_deref(), ctx, &input, &actual);
    })
    .await;
}

pub fn resolve_path_for_policy(path: &Path) -> String {
    if let Ok(canon) = fs::canonicalize(path) {
        return canon.to_string_lossy().to_string();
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
                }
            }
        }
    }
    current.to_string_lossy().to_string()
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

pub fn read_owner_autonomy_cap(settings: &Value) -> AutonomyLevel {
    AutonomyLevel::from_str_lossy(
        settings
            .get("autonomy")
            .and_then(|a| a.get("ownerCap"))
            .and_then(Value::as_str),
    )
    .unwrap_or(AutonomyLevel::Full)
}

pub fn read_unattended_autonomy_cap(settings: &Value) -> AutonomyLevel {
    AutonomyLevel::from_str_lossy(
        settings
            .get("autonomy")
            .and_then(|a| a.get("unattendedCap"))
            .and_then(Value::as_str),
    )
    .unwrap_or(AutonomyLevel::Supervised)
}

pub fn read_automations_globally_paused(settings: &Value) -> bool {
    settings
        .get("automations")
        .and_then(|a| a.get("enabled"))
        .and_then(Value::as_bool)
        == Some(false)
}

fn parse_configured_allowlist(settings: &Value) -> Option<Vec<AllowlistEntry>> {
    let arr = settings
        .get("providers")
        .and_then(|p| p.get("allowlist"))
        .and_then(Value::as_array)?;
    let mut entries = Vec::with_capacity(arr.len());
    for item in arr {
        let Some(provider) = item.get("provider").and_then(Value::as_str) else {
            continue;
        };
        let Some(model) = item.get("model").and_then(Value::as_str) else {
            continue;
        };
        let account = item
            .get("account")
            .and_then(Value::as_str)
            .unwrap_or(IMPLICIT_DEFAULT_ACCOUNT);
        entries.push(AllowlistEntry {
            provider: normalize_provider_key(provider),
            model: model.trim().to_string(),
            account: account.trim().to_string(),
        });
    }
    Some(entries)
}

fn read_configured_default_model(settings: &Value, norm_provider: &str) -> Option<String> {
    settings
        .get("providers")
        .and_then(|p| p.get("defaultModels"))
        .and_then(|m| m.get(norm_provider))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

pub fn build_model_resolution_input(
    settings: &Value,
    disabled: &[String],
    provider: &str,
    requested_model: Option<&str>,
    requested_account: Option<&str>,
    account_ready: bool,
    backup_accounts: Vec<AccountCandidate>,
) -> ModelResolutionInput {
    let norm_provider = normalize_provider_key(provider);
    let failover = read_account_failover_settings(settings);
    let backup_switch_enabled = failover.is_auto_switch_enabled(&norm_provider);
    let req_account = non_empty_trimmed(requested_account)
        .unwrap_or(IMPLICIT_DEFAULT_ACCOUNT)
        .to_string();
    let req_model_clean = non_empty_trimmed(requested_model).map(ToString::to_string);

    let (allowlist, default_model) = if let Some(explicit) = parse_configured_allowlist(settings) {
        (
            explicit,
            read_configured_default_model(settings, &norm_provider),
        )
    } else {
        let provider_disabled = disabled
            .iter()
            .any(|d| normalize_provider_key(d) == norm_provider);
        let effective_model = req_model_clean
            .clone()
            .unwrap_or_else(|| IMPLICIT_DEFAULT_MODEL.to_string());
        let mut initial = Vec::new();
        if !provider_disabled && !norm_provider.is_empty() {
            initial.push(AllowlistEntry {
                provider: norm_provider.clone(),
                model: effective_model.clone(),
                account: req_account.clone(),
            });
            if backup_switch_enabled {
                for b in &backup_accounts {
                    initial.push(AllowlistEntry {
                        provider: norm_provider.clone(),
                        model: effective_model.clone(),
                        account: b.account.clone(),
                    });
                }
            }
        }
        let default_model = if req_model_clean.is_none() {
            Some(IMPLICIT_DEFAULT_MODEL.to_string())
        } else {
            None
        };
        (initial, default_model)
    };

    ModelResolutionInput {
        provider: norm_provider,
        requested_model: req_model_clean,
        default_model,
        requested_account: AccountCandidate {
            account: req_account,
            ready: account_ready,
        },
        backup_switch_enabled,
        backup_accounts,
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
        let settings = read_settings_json(params.data_dir);
        let disabled = read_disabled_providers(params.data_dir);
        let estop = read_estop_fail_closed(params.db);
        let model_input = build_model_resolution_input(
            &settings,
            &disabled,
            params.requested_provider,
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
                owner_cap: read_owner_autonomy_cap(&settings),
                unattended_cap: read_unattended_autonomy_cap(&settings),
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
        let settings = read_settings_json(params.data_dir);
        let disabled = read_disabled_providers(params.data_dir);
        let estop = read_estop_fail_closed(params.db);
        let explicit_provider =
            non_empty_trimmed(params.explicit_provider).map(normalize_provider_key);
        let explicit_model_str = non_empty_trimmed(params.explicit_model);
        let model = match (explicit_provider.as_deref(), explicit_model_str) {
            (Some(prov), Some(model_str)) => Some(build_model_resolution_input(
                &settings,
                &disabled,
                prov,
                Some(model_str),
                None,
                true,
                Vec::new(),
            )),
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
                provider: explicit_provider,
                model,
            },
            protected_paths: ProtectedPathInput {
                resolved_write_targets,
                protected_login_dirs,
            },
            autonomy: AutonomyInput {
                requested: AutonomyLevel::WorkspaceAuto,
                owner_cap: read_owner_autonomy_cap(&settings),
                unattended_cap: read_unattended_autonomy_cap(&settings),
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

pub fn extract_explicit_flag_value<'a>(argv: &'a [String], flag: &str) -> Option<&'a str> {
    let prefix = format!("{flag}=");
    let mut iter = argv.iter();
    while let Some(arg) = iter.next() {
        if arg == flag {
            return iter.next().map(String::as_str);
        }
        if let Some(rest) = arg.strip_prefix(&prefix) {
            return Some(rest);
        }
    }
    None
}

pub fn extract_explicit_worker_model(argv: &[String]) -> Option<String> {
    let raw = extract_explicit_flag_value(argv, "--model")?;
    let cleaned = raw.strip_prefix("worker=").unwrap_or(raw).trim();
    (!cleaned.is_empty()).then(|| cleaned.to_string())
}

pub fn bot_requested_harness_and_model(
    db: &DeskDb,
    bot_id: &str,
) -> (Option<String>, Option<String>, Option<String>, bool) {
    let bot_paused = db
        .get_bot(bot_id)
        .ok()
        .and_then(|v| {
            v.get("state")
                .and_then(Value::as_str)
                .map(|s| !s.eq_ignore_ascii_case("active"))
        })
        .unwrap_or(false);
    match db.get_bot_provider_preference(bot_id) {
        Ok(Some(pref)) => (pref.harness, pref.model, pref.account_id, bot_paused),
        _ => (None, None, None, bot_paused),
    }
}

pub fn deny_reason_to_code(reason: PolicyDenyReason) -> &'static str {
    reason.as_str()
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
}
