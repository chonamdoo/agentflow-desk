use super::{
    Action, Axis, DeskDb, Outcome, Provider, Reason, Request, Signals, State, digest, qa_hash,
    score, skill_hash,
};
use af_desk_db::ProjectRecord;
use af_protocol::providers::ProviderId;
use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::Read,
    path::Path,
    sync::Mutex,
};

pub(super) const ROOT: &str = "skill-evaluation";
const LIMIT: u64 = 4 * 1024 * 1024;
static WRITE: Mutex<()> = Mutex::new(());

#[derive(Serialize, Deserialize)]
struct Saved {
    project: String,
    state: State,
    checksum: String,
}

fn location(root: &Path, pid: &str) -> std::path::PathBuf {
    root.join(format!("{}.json", digest(&pid)))
}

fn load(root: &Path, pid: &str) -> Outcome<State> {
    let path = location(root, pid);
    if !path.try_exists().map_err(|_| "storage_error")? {
        return Ok(State::default());
    }
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    let file = opts.open(path).map_err(|_| "storage_error")?;
    let meta = file.metadata().map_err(|_| "storage_error")?;
    if !meta.is_file() || meta.len() > LIMIT {
        return Err("storage_error");
    }
    let saved: Saved = serde_json::from_reader(file.take(LIMIT)).map_err(|_| "storage_error")?;
    if saved.project != pid
        || saved.checksum != digest(&(pid, &saved.state))
        || !saved.state.config.valid()
        || saved.state.history.len() > 12
        || saved.state.batches.iter().filter(|b| !b.is_cli()).count() > 32
        || saved.state.batches.iter().filter(|b| b.is_cli()).count() > 32
        || saved.state.batches.iter().any(|b| !b.sealed())
        || saved.state.plan.as_ref().is_some_and(|plan| {
            plan.axis == Some(Axis::Cli) && !plan.qa_hash.as_deref().is_some_and(score::valid_hash)
        })
    {
        return Err("storage_error");
    }
    Ok(saved.state)
}

fn save(root: &Path, pid: &str, state: State) -> Outcome<()> {
    let record = Saved {
        project: pid.into(),
        checksum: digest(&(pid, &state)),
        state,
    };
    if serde_json::to_vec_pretty(&record)
        .map_err(|_| "storage_error")?
        .len() as u64
        > LIMIT
    {
        return Err("storage_error");
    }
    crate::durable_json::write_json_atomic_durable(&location(root, pid), &record, true)
        .map_err(|_| "storage_error")
}

fn idle(db: &DeskDb, pid: &str, minutes: u16, now: DateTime<Utc>) -> Outcome<bool> {
    db.with_conn(|conn|{
        let busy:bool=conn.query_row("SELECT EXISTS(SELECT 1 FROM sessions WHERE project_id=?1 AND archived_at IS NULL AND (status IN ('running','starting','queued') OR julianday(updated_at) >= julianday(?2)))",
            (pid,(now-chrono::Duration::minutes(minutes.into())).to_rfc3339()),|r|r.get(0))?;
        Ok(!busy)
    }).map_err(|_|"storage_error")
}

pub(super) fn repeated(db: &DeskDb, pid: &str, provider: Provider) -> Outcome<Option<String>> {
    db.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT t.id,t.status FROM turns t JOIN sessions s ON t.session_id=s.id WHERE s.project_id=?1 AND s.provider=?2 AND s.archived_at IS NULL ORDER BY t.started_at DESC,t.rowid DESC LIMIT 2",
        )?;
        let rows = stmt
            .query_map((pid, provider.id()), |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        Ok((rows.len() == 2 && rows.iter().all(|(_, s)| s == "failed")).then(|| digest(&rows)))
    })
    .map_err(|_| "storage_error")
}

pub(super) fn confirmed_failures(
    db: &DeskDb,
    pid: &str,
    provider: Provider,
) -> Outcome<BTreeMap<String, i64>> {
    db.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT p.id, \
                    COALESCE(NULLIF(TRIM(json_extract(p.payload_json, '$.failedProvider')), ''), s.provider), \
                    CASE \
                        WHEN typeof(json_extract(p.payload_json, '$.reportCount')) = 'integer' \
                        THEN CAST(json_extract(p.payload_json, '$.reportCount') AS INTEGER) \
                        ELSE 1 \
                    END \
             FROM self_improvement_proposals p \
             LEFT JOIN sessions s \
               ON s.id = json_extract(p.payload_json, '$.sourceSessionId') \
              AND s.project_id = p.project_id \
             WHERE p.project_id = ?1 \
               AND p.kind = 'impossible_task' \
               AND p.status = 'proposed' \
               AND json_extract(p.payload_json, '$.reasonCategory') IN ('verification_gap', 'real_model_limit') \
               AND COALESCE(json_extract(p.payload_json, '$.authorId'), '') <> 'system:review_cap' \
             ORDER BY p.id ASC",
        )?;
        let mut out = BTreeMap::new();
        let rows = stmt
            .query_map((pid,), |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, Option<String>>(1)?,
                    row.get::<_, i64>(2)?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        for (id, raw_provider, report_count) in rows {
            let matched = raw_provider
                .as_deref()
                .and_then(ProviderId::resolve)
                .is_some_and(|resolved| resolved == provider.0);
            if matched {
                out.insert(id, report_count.max(1));
            }
        }
        Ok(out)
    })
    .map_err(|_| "storage_error")
}

#[derive(Serialize)]
struct ProviderDefaultsScope<'a> {
    provider: Option<&'a str>,
    model: Option<&'a str>,
    effort: Option<&'a str>,
    account_id: Option<&'a str>,
}

fn provider_defaults(
    obj: Option<&serde_json::Map<String, Value>>,
) -> Option<ProviderDefaultsScope<'_>> {
    let obj = obj?;
    let provider = obj
        .get("provider")
        .or_else(|| obj.get("defaultProvider"))
        .and_then(Value::as_str);
    let model = obj
        .get("model")
        .or_else(|| obj.get("defaultModel"))
        .and_then(Value::as_str);
    let effort = obj
        .get("effort")
        .or_else(|| obj.get("defaultEffort"))
        .and_then(Value::as_str);
    let account_id = obj.get("accountId").and_then(Value::as_str);
    (provider.is_some() || model.is_some() || effort.is_some() || account_id.is_some()).then_some(
        ProviderDefaultsScope {
            provider,
            model,
            effort,
            account_id,
        },
    )
}

#[derive(Serialize)]
struct SettingsScope<'a> {
    execution_backend: &'a str,
    agent_ci_env: bool,
    autonomy_mode: &'a str,
    autonomy: Option<&'a str>,
    default_provider: Option<&'a str>,
    default_model: Option<&'a str>,
    default_effort: Option<&'a str>,
    default_accounts: &'a BTreeMap<String, String>,
    no_comment_policy: bool,
    kill_switch: bool,
    owner_autonomy_cap: Option<&'static str>,
    unattended_autonomy_cap: Option<&'static str>,
    default_autonomy: Option<&'static str>,
    default_session_provider: String,
    settings_project_autonomy: Option<&'static str>,
    settings_project_defaults: Option<ProviderDefaultsScope<'a>>,
    provider_project_override: Option<ProviderDefaultsScope<'a>>,
    provider_project_agent_override: Option<ProviderDefaultsScope<'a>>,
    provider_role_agent_defaults: Option<ProviderDefaultsScope<'a>>,
    disabled_providers: BTreeSet<String>,
    provider_default_models: BTreeMap<String, String>,
    provider_allowlist: Option<BTreeSet<(String, String, String)>>,
    token_saver_level: &'static str,
    skills_auto_load: bool,
    completion_checks_enabled: bool,
    completion_checks_hash: Option<String>,
    agy_read_only_sandbox: Option<bool>,
    claude_force_live_preflight: Option<bool>,
    auto_compact_threshold_percent: Option<u64>,
    response_style_preset: String,
    response_style_custom_hash: String,
    factory_kill_switch: bool,
}

fn project_settings_digest(dir: &Path, project: &ProjectRecord) -> Option<String> {
    let server = af_desk_db::settings::try_read_settings_json(dir).ok()?;
    let default_autonomy = af_desk_db::settings::normalize_autonomy_level(
        server
            .get("autonomy")
            .and_then(|a| a.get("default"))
            .and_then(Value::as_str),
    );
    let default_session_provider = af_desk_db::settings::resolve_default_provider_for_kind(
        af_desk_db::settings::DefaultProviderKind::Session,
        &server,
    );
    let settings_project_entry =
        af_desk_db::settings::read_project_settings_entry(&server, &project.id);
    let settings_project_autonomy = settings_project_entry
        .and_then(|entry| entry.get("autonomy").and_then(Value::as_str))
        .and_then(|raw| af_desk_db::settings::normalize_autonomy_level(Some(raw)));
    let provider_project_obj = server
        .get("providers")
        .and_then(|p| p.get("projects"))
        .and_then(|p| p.get(&project.id))
        .and_then(Value::as_object);
    let provider_role_agent_obj = server
        .get("providers")
        .and_then(|p| p.get("roles"))
        .and_then(|r| r.get("agent"))
        .and_then(Value::as_object);
    let disabled_providers = af_desk_db::settings::disabled_providers_from_settings(&server)
        .into_iter()
        .collect();
    let provider_allowlist =
        af_desk_db::settings::read_provider_allowlist(&server).map(|entries| {
            entries
                .into_iter()
                .map(|entry| (entry.provider, entry.model, entry.account))
                .collect()
        });
    let skills_auto_load = server
        .get("skills")
        .and_then(|s| s.get("autoLoad"))
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let completion_checks =
        af_desk_db::completion_checks::read_project_completion_checks_setting(&server, &project.id);
    let agy_read_only_sandbox = server
        .get("providers")
        .and_then(|p| p.get("agyReadOnlySandbox"))
        .and_then(Value::as_bool);
    let claude_force_live_preflight = server
        .get("providers")
        .and_then(|p| p.get("claudeForceLivePreflight"))
        .and_then(Value::as_bool);
    let auto_compact_threshold_percent = server
        .pointer("/compaction/autoCompactThresholdPercent")
        .or_else(|| server.get("autoCompactThresholdPercent"))
        .and_then(Value::as_u64);
    let response_style = af_desk_db::settings::read_response_style_settings(&server);
    let factory_kill_switch = server
        .get("factory")
        .and_then(|factory| factory.get("killSwitch"))
        .and_then(Value::as_bool)
        .unwrap_or(false);
    Some(digest(&SettingsScope {
        execution_backend: &project.execution.backend,
        agent_ci_env: project.agent_ci_env,
        autonomy_mode: &project.autonomy_mode,
        autonomy: project.autonomy.as_deref(),
        default_provider: project.default_provider.as_deref(),
        default_model: project.default_model.as_deref(),
        default_effort: project.default_effort.as_deref(),
        default_accounts: &project.default_accounts,
        no_comment_policy: project.no_comment_policy,
        kill_switch: project.kill_switch,
        owner_autonomy_cap: af_desk_db::settings::read_owner_autonomy_cap(&server),
        unattended_autonomy_cap: af_desk_db::settings::read_unattended_autonomy_cap(&server),
        default_autonomy,
        default_session_provider,
        settings_project_autonomy,
        settings_project_defaults: provider_defaults(settings_project_entry),
        provider_project_override: provider_defaults(provider_project_obj),
        provider_project_agent_override: provider_defaults(
            provider_project_obj
                .and_then(|obj| obj.get("agent"))
                .and_then(Value::as_object),
        ),
        provider_role_agent_defaults: provider_defaults(provider_role_agent_obj),
        disabled_providers,
        provider_default_models: af_desk_db::settings::read_provider_default_models(&server),
        provider_allowlist,
        token_saver_level: af_desk_db::settings::read_token_saver_level(
            &server,
            "agent",
            Some(&project.id),
        )
        .as_str(),
        skills_auto_load,
        completion_checks_enabled: completion_checks.enabled,
        completion_checks_hash: completion_checks.approved_hash,
        agy_read_only_sandbox,
        claude_force_live_preflight,
        auto_compact_threshold_percent,
        response_style_preset: response_style.preset,
        response_style_custom_hash: digest(&response_style.custom_text),
        factory_kill_switch,
    }))
}

pub(super) struct Bundles {
    pub skill: Outcome<String>,
    pub qa: Outcome<String>,
}

fn signals_with(
    db: &DeskDb,
    pid: &str,
    state: &State,
    discovered: &Signals,
    settings: Option<String>,
    bundles: Bundles,
) -> Outcome<Signals> {
    let mut signals = Signals {
        skill: bundles.skill?,
        qa: bundles.qa.ok(),
        settings,
        ..Default::default()
    };
    for &p in &state.config.providers {
        if let Some(cli) = discovered.cli.get(&p).or_else(|| state.signals.cli.get(&p)) {
            signals.cli.insert(p, cli.clone());
        }
        if let Some(names) = discovered
            .models
            .get(&p)
            .or_else(|| state.signals.models.get(&p))
        {
            signals.models.insert(p, names.clone());
        }
        if state.config.on_failure {
            if let Some(key) = repeated(db, pid, p)? {
                signals.failures.insert(p, key);
            }
            let mut confirmed_map = state
                .signals
                .confirmed_failures
                .get(&p)
                .cloned()
                .unwrap_or_default();
            for (id, count) in confirmed_failures(db, pid, p)? {
                confirmed_map
                    .entry(id)
                    .and_modify(|prev| *prev = (*prev).max(count))
                    .or_insert(count);
            }
            if !confirmed_map.is_empty() {
                signals.confirmed_failures.insert(p, confirmed_map);
            }
        }
    }
    Ok(signals)
}

fn view_signals(
    state: &State,
    discovered: &Signals,
    settings: Option<String>,
    bundles: Bundles,
) -> Option<Signals> {
    let mut current = Signals {
        skill: bundles.skill.ok()?,
        qa: bundles.qa.ok(),
        settings,
        ..Default::default()
    };
    for &p in &state.config.providers {
        if let Some(cli) = discovered.cli.get(&p).or_else(|| state.signals.cli.get(&p)) {
            current.cli.insert(p, cli.clone());
        }
        if let Some(names) = discovered
            .models
            .get(&p)
            .or_else(|| state.signals.models.get(&p))
        {
            current.models.insert(p, names.clone());
        }
    }
    Some(current)
}

pub(super) enum AccessMode {
    Automatic,
    Request(Request),
    Read { persist_drift: bool },
}

pub(super) fn access(
    dir: &Path,
    db: &DeskDb,
    pid: &str,
    discovered: Signals,
    request: Option<Request>,
    automatic: bool,
) -> Outcome<Value> {
    let mode = match (request, automatic) {
        (Some(req), _) => AccessMode::Request(req),
        (None, true) => AccessMode::Automatic,
        (None, false) => AccessMode::Read {
            persist_drift: !crate::mcp_schema_compat::is_class_b_disabled(),
        },
    };
    access_for_mode(dir, db, pid, discovered, mode)
}

pub(super) fn access_for_mode(
    dir: &Path,
    db: &DeskDb,
    pid: &str,
    discovered: Signals,
    mode: AccessMode,
) -> Outcome<Value> {
    access_with_mode(dir, db, pid, discovered, mode, || Bundles {
        skill: skill_hash(),
        qa: qa_hash(),
    })
}

#[cfg(test)]
pub(super) fn access_with(
    dir: &Path,
    db: &DeskDb,
    pid: &str,
    discovered: Signals,
    request: Option<Request>,
    automatic: bool,
    bundles: impl FnOnce() -> Bundles,
) -> Outcome<Value> {
    let mode = match (request, automatic) {
        (Some(req), _) => AccessMode::Request(req),
        (None, true) => AccessMode::Automatic,
        (None, false) => AccessMode::Read {
            persist_drift: !crate::mcp_schema_compat::is_class_b_disabled(),
        },
    };
    access_with_mode(dir, db, pid, discovered, mode, bundles)
}

fn access_with_mode(
    dir: &Path,
    db: &DeskDb,
    pid: &str,
    discovered: Signals,
    mode: AccessMode,
    bundles: impl FnOnce() -> Bundles,
) -> Outcome<Value> {
    let root = dir.join(ROOT);
    let project = db.get_project(pid).map_err(|_| "project_missing")?;
    if project.archived_at.is_some() {
        return Err("project_missing");
    }
    if project.kill_switch && !matches!(mode, AccessMode::Read { .. }) {
        return Err("project_paused");
    }
    let _guard = WRITE.lock().map_err(|_| "storage_error")?;
    if root.is_symlink() {
        return Err("storage_error");
    }
    let settings = project_settings_digest(dir, &project);
    let mut state = load(&root, pid)?;
    let now = Utc::now();
    state.refresh(now);
    let mut has_current = false;
    let is_automatic = matches!(mode, AccessMode::Automatic);
    match mode {
        AccessMode::Request(req) => {
            if state.revision != req.revision {
                return Err("stale_revision");
            }
            let change = matches!(req.action, Action::Save { .. } | Action::Restore {});
            if change {
                state.apply(pid, req.action, now)?;
                if state.config.enabled {
                    let next = signals_with(db, pid, &state, &discovered, settings, bundles())?;
                    state.sync_signals(next);
                    has_current = true;
                } else if let Some(observed) =
                    view_signals(&state, &discovered, settings, bundles())
                {
                    state.sync_signals(observed);
                    has_current = true;
                } else {
                    state.retire_cli();
                }
            } else {
                let next = signals_with(db, pid, &state, &discovered, settings, bundles())?;
                if state.config.enabled
                    && let Action::Import { plan_id, .. } = &req.action
                    && let Some(plan) = state.plan.as_ref()
                    && plan.id == *plan_id
                    && plan.project_id == pid
                    && plan.expires_at > now
                    && plan.providers == state.config.providers
                {
                    if plan.axis == Some(Axis::Cli)
                        && !next.qa.as_deref().is_some_and(score::valid_hash)
                    {
                        return Err("qa_missing");
                    }
                    if !state.plan_matches_signals(plan, &next) {
                        state.observe(next);
                        state.revision = state.revision.checked_add(1).ok_or("storage_error")?;
                        save(&root, pid, state)?;
                        return Err("stale_plan");
                    }
                }
                if state.config.enabled
                    && matches!(req.action, Action::ApproveProfile {})
                    && next.settings.is_none()
                {
                    return Err("storage_error");
                }
                state.observe(next);
                state.apply(pid, req.action, now)?;
                has_current = true;
            }
        }
        AccessMode::Automatic => {
            if !state.config.enabled {
                return Ok(Value::Null);
            }
            let next = signals_with(db, pid, &state, &discovered, settings, bundles())?;
            let changed = state.signals != next;
            let had_plan = state.plan.is_some();
            state.observe(next);
            let changed = changed || (had_plan && state.plan.is_none());
            if let Some(reason) = state.pending
                && state.has_capacity()
                && idle(db, pid, state.config.idle_minutes, now)?
            {
                state.run(reason, now)?;
            } else if !changed {
                return Ok(Value::Null);
            }
        }
        AccessMode::Read { persist_drift } => {
            let current = view_signals(&state, &discovered, settings, bundles());
            if persist_drift
                && let Some(mut next) = current.clone()
                && state.signals.cli_context() != next.cli_context()
                && state.has_cli_state()
            {
                next.failures = state.signals.failures.clone();
                next.confirmed_failures = state.signals.confirmed_failures.clone();
                if state.config.enabled {
                    state.observe(next);
                } else {
                    state.sync_signals(next);
                }
                state.revision = state.revision.checked_add(1).ok_or("storage_error")?;
                let response = state.response_for(Some(&state.signals), now);
                save(&root, pid, state)?;
                return Ok(response);
            }
            return Ok(state.response_for(current.as_ref(), now));
        }
    }
    state.revision = state.revision.checked_add(1).ok_or("storage_error")?;
    let result = if is_automatic {
        Value::Null
    } else {
        state.response_for(has_current.then_some(&state.signals), now)
    };
    save(&root, pid, state)?;
    Ok(result)
}

pub fn snapshot_project_settings(dir: &Path, db: &DeskDb, pid: &str) -> Option<Option<String>> {
    let root = dir.join(ROOT);
    if root.is_symlink() || !location(&root, pid).is_file() {
        return None;
    }
    let project = db.get_project(pid).ok()?;
    Some(project_settings_digest(dir, &project))
}

pub fn snapshot_tracked_settings(dir: &Path, db: &DeskDb) -> Vec<(String, Option<String>)> {
    let root = dir.join(ROOT);
    if root.is_symlink() || !root.is_dir() {
        return Vec::new();
    }
    let Ok(projects) = db.list_projects(false) else {
        return Vec::new();
    };
    projects
        .into_iter()
        .filter(|p| location(&root, &p.id).is_file())
        .map(|p| {
            let digest = project_settings_digest(dir, &p);
            (p.id, digest)
        })
        .collect()
}

fn persist_cli_retirement(
    root: &Path,
    pid: &str,
    mut state: State,
    after_digest: Option<String>,
    mark_pending: bool,
) {
    let now = Utc::now();
    state.refresh(now);
    let had_cli_state = state.has_cli_state();
    state.retire_cli();
    if state.config.enabled && state.config.on_cli && mark_pending {
        state.pending = Some(Reason::Cli);
    }
    state.signals.settings = after_digest;
    if !had_cli_state && !state.config.enabled {
        return;
    }
    if let Some(rev) = state.revision.checked_add(1) {
        state.revision = rev;
        if let Err(code) = save(root, pid, state) {
            eprintln!("skill evaluation settings invalidation failed ({code})");
        }
    } else {
        eprintln!("skill evaluation settings invalidation failed (storage_error)");
    }
}

pub fn retire_cli_after_tracked_write(dir: &Path, db: &DeskDb, pid: &str) {
    let root = dir.join(ROOT);
    if root.is_symlink() || !location(&root, pid).is_file() {
        return;
    }
    let Ok(project) = db.get_project(pid) else {
        eprintln!("skill evaluation settings invalidation failed (project_missing)");
        return;
    };
    let after_digest = project_settings_digest(dir, &project);
    let Ok(_guard) = WRITE.lock() else {
        eprintln!("skill evaluation settings invalidation failed (storage_error)");
        return;
    };
    let Ok(state) = load(&root, pid) else {
        eprintln!("skill evaluation settings invalidation failed (storage_error)");
        return;
    };
    persist_cli_retirement(&root, pid, state, after_digest, true);
}

pub fn retire_all_cli_after_tracked_write(dir: &Path, db: &DeskDb) {
    let root = dir.join(ROOT);
    if root.is_symlink() || !root.is_dir() {
        return;
    }
    let Ok(projects) = db.list_projects(false) else {
        eprintln!("skill evaluation settings invalidation failed (storage_error)");
        return;
    };
    for project in projects {
        retire_cli_after_tracked_write(dir, db, &project.id);
    }
}

pub fn notify_project_settings_changed(
    dir: &Path,
    db: &DeskDb,
    pid: &str,
    before: Option<Option<String>>,
) {
    let Some(before_digest) = before else {
        return;
    };
    let root = dir.join(ROOT);
    if root.is_symlink() || !location(&root, pid).is_file() {
        return;
    }
    let Ok(project) = db.get_project(pid) else {
        return;
    };
    let after_digest = project_settings_digest(dir, &project);
    let Ok(_guard) = WRITE.lock() else {
        eprintln!("skill evaluation settings invalidation failed (storage_error)");
        return;
    };
    let Ok(state) = load(&root, pid) else {
        eprintln!("skill evaluation settings invalidation failed (storage_error)");
        return;
    };
    let mutated = before_digest != after_digest;
    let drifted = state.signals.settings.is_some() && state.signals.settings != after_digest;
    if !mutated && !drifted {
        return;
    }
    let mark_pending = state.signals.settings.is_some() || mutated;
    persist_cli_retirement(&root, pid, state, after_digest, mark_pending);
}

pub fn notify_settings_changed(dir: &Path, db: &DeskDb, before: &[(String, Option<String>)]) {
    for (pid, before_digest) in before {
        notify_project_settings_changed(dir, db, pid, Some(before_digest.clone()));
    }
}

pub(super) fn tick(dir: &Path, db: &DeskDb, observed: Signals) {
    let root = dir.join(ROOT);
    if root.is_symlink() || !root.is_dir() {
        return;
    }
    if let Ok(projects) = db.list_projects(false) {
        for p in projects {
            if !p.kill_switch
                && location(&root, &p.id).is_file()
                && let Err(code) = access(dir, db, &p.id, observed.clone(), None, true)
            {
                eprintln!("skill evaluation deferred ({code})");
            }
        }
    }
}
