use std::borrow::Cow;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use af_desk_db::read_bots::BotProviderPreference;
use af_desk_db::{DbError, DeskDb, normalize_provider_id, read_disabled_providers};
use serde_json::{Value, json};

pub use crate::cli_turn_types::{CliTurnError, ToolProfile};
use crate::http_primitives::run_db;
pub use crate::providers::drivers::{bind_api_key_env_for_spec, resolve_account_env_for_spec};
use crate::providers::{
    AccountRuntimeEnv as ProviderAccountRuntimeEnv, BotTurnContext, ResolvedPermission,
    SubscriptionGuard, SupportedProvider,
};
use crate::workspace_isolation::{
    BotCwdKind, BotCwdProvenance, classify_executed_cwd, narrow_bot_cwd_kind,
};

pub const ROOM_RESPONSE_GUIDANCE: &str = "Answer in Korean unless the user asks otherwise. Refer to Nara only as Nara. Recommend only Nara's own capabilities (bots, group rooms, workflows, and sessions). Whenever the question involves market trends, competitors, pricing, user reviews, recent news, GitHub issues/PRs, or verifiable external facts and WebSearch/WebFetch tools are available, run WebSearch and WebFetch first and ground every claim in live figures, dates, and source URLs rather than answering from memory; explicitly mark any unverified item. Do not modify files, spawn sub-agents, or request Desktop GUI permissions. Avoid empty filler acknowledgements; contribute concrete evidence, findings, or the single most useful next action from your role.";

/// Resolves the structural `ToolProfile` for a bot definition (never escalates to `WriteWorker`).
pub fn tool_profile_for_bot(bot: &Value) -> ToolProfile {
    if let Some(explicit) = bot
        .get("toolProfile")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return match explicit.to_ascii_lowercase().as_str() {
            "read_only_explorer" | "readonly_explorer" | "read-only-explorer" => {
                ToolProfile::ReadOnlyExplorer
            }
            _ => ToolProfile::NoTools,
        };
    }
    let role = bot
        .get("role")
        .and_then(Value::as_str)
        .map(|s| s.trim().to_ascii_lowercase())
        .unwrap_or_default();
    if matches!(
        role.as_str(),
        "explorer"
            | "researcher"
            | "code_explorer"
            | "code-explorer"
            | "read_only_explorer"
            | "readonly_explorer"
            | "orchestrator"
            | "reviewer"
            | "auditor"
    ) {
        return ToolProfile::ReadOnlyExplorer;
    }
    if role == "write_worker" || role == "assistant" || role.is_empty() {
        return ToolProfile::NoTools;
    }
    const READ_ONLY_ROLE_KEYWORDS: &[&str] = &[
        "explorer",
        "research",
        "review",
        "audit",
        "investigat",
        "debug",
        "architect",
        "bug",
        "조사",
        "분석",
        "리서치",
        "감시",
        "설계",
        "리뷰",
        "버그",
        "개선",
        "탐색",
        "검사",
        "감사",
        "진단",
        "점검",
    ];
    if READ_ONLY_ROLE_KEYWORDS.iter().any(|kw| role.contains(kw)) {
        ToolProfile::ReadOnlyExplorer
    } else {
        ToolProfile::NoTools
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LegacySubagentHarness {
    Cursor,
}

impl LegacySubagentHarness {
    pub(crate) fn from_id(raw: &str) -> Option<Self> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "cursor" => Some(Self::Cursor),
            _ => None,
        }
    }

    pub(crate) const fn id(self) -> &'static str {
        match self {
            Self::Cursor => "cursor",
        }
    }

    fn isolated_profile_env(
        self,
        data_dir: &Path,
        profile_dir: Option<&str>,
    ) -> BTreeMap<String, String> {
        let mut env = BTreeMap::new();
        let Some(raw) = profile_dir.map(str::trim).filter(|s| !s.is_empty()) else {
            return env;
        };
        let p = PathBuf::from(raw);
        let resolved = if p.is_absolute() { p } else { data_dir.join(p) };
        let val = resolved.display().to_string();
        match self {
            Self::Cursor => {
                env.insert("CURSOR_CONFIG_DIR".to_string(), val);
                env.insert(
                    "XDG_CONFIG_HOME".to_string(),
                    resolved.join("config").display().to_string(),
                );
            }
        }
        env
    }

    fn bind_api_key_env(self, env: &mut BTreeMap<String, String>, api_key: &str) {
        match self {
            Self::Cursor => {
                env.insert("CURSOR_API_KEY".to_string(), api_key.to_string());
            }
        }
    }
}

pub fn resolve_mentioned_bot<'a>(prompt: &str, bots: &'a [Value]) -> Option<(&'a Value, String)> {
    match_bot_mention(prompt, bots, "active")
}

pub fn mentions_estopped_bot(prompt: &str, bots: &[Value]) -> bool {
    match_bot_mention(prompt, bots, "estopped").is_some()
}

const KOREAN_PARTICLES: &[&str] = &[
    "님에게",
    "님께",
    "님은",
    "님이",
    "에게",
    "에서",
    "으로",
    "한테",
    "이랑",
    "님",
    "씨",
    "야",
    "아",
    "을",
    "를",
    "이",
    "가",
    "은",
    "는",
    "에",
    "로",
    "와",
    "과",
    "도",
    "만",
    "께",
    "의",
    "랑",
];

pub fn is_mention_prefix_boundary(ch: char) -> bool {
    ch.is_whitespace() || matches!(ch, '(' | '[' | '"' | '\'' | '“' | '‘' | '「' | '『')
}

pub fn strip_mention_boundary(after: &str) -> Option<&str> {
    if after.chars().next().is_none_or(mention_boundary) {
        return Some(after);
    }
    KOREAN_PARTICLES.iter().find_map(|particle| {
        let rest = after.strip_prefix(particle)?;
        rest.chars()
            .next()
            .is_none_or(mention_boundary)
            .then_some(rest)
    })
}

fn mask_mention_non_text_ranges(prompt: &str) -> Vec<bool> {
    let bytes = prompt.as_bytes();
    let mut masked = vec![false; bytes.len()];
    let mut i = 0usize;
    let mut in_fence = false;
    let mut in_inline_code = false;
    while i < bytes.len() {
        if !in_inline_code && bytes[i..].starts_with(b"```") {
            for slot in &mut masked[i..(i + 3).min(bytes.len())] {
                *slot = true;
            }
            in_fence = !in_fence;
            i += 3;
            continue;
        }
        if in_fence {
            masked[i] = true;
            i += 1;
            continue;
        }
        if bytes[i] == b'`' {
            masked[i] = true;
            in_inline_code = !in_inline_code;
            i += 1;
            continue;
        }
        if in_inline_code {
            masked[i] = true;
            i += 1;
            continue;
        }
        if bytes[i..].starts_with(b"http://")
            || bytes[i..].starts_with(b"https://")
            || bytes[i..].starts_with(b"mailto:")
        {
            while i < bytes.len() && !bytes[i].is_ascii_whitespace() {
                masked[i] = true;
                i += 1;
            }
            continue;
        }
        i += 1;
    }
    masked
}

pub fn strip_prefix_case_insensitive<'a>(haystack: &'a str, needle: &str) -> Option<&'a str> {
    let mut h_chars = haystack.char_indices();
    let mut n_chars = needle.chars();
    let mut last_end = 0usize;
    loop {
        match n_chars.next() {
            None => return Some(&haystack[last_end..]),
            Some(nc) => {
                let (idx, hc) = h_chars.next()?;
                if hc.to_lowercase().ne(nc.to_lowercase()) {
                    return None;
                }
                last_end = idx + hc.len_utf8();
            }
        }
    }
}

fn match_bot_mention<'a>(
    prompt: &str,
    bots: &'a [Value],
    state: &'static str,
) -> Option<(&'a Value, String)> {
    let (bot, before, after) = bot_mentions(prompt, bots, MentionMode::Session(state))
        .next()?
        .ok()?;
    Some((bot, mention_task(prompt, before, after)))
}

pub(crate) fn mention_task(prompt: &str, before: &str, after: &str) -> String {
    let task = if after.starts_with(char::is_whitespace) {
        format!("{} {}", before.trim_end(), after.trim_start())
    } else {
        format!("{before}{after}")
    };
    match task.trim() {
        "" => prompt.to_owned(),
        trimmed if trimmed.len() == task.len() => task,
        trimmed => trimmed.to_owned(),
    }
}

#[derive(Clone, Copy)]
pub(crate) enum MentionMode {
    Direct,
    Session(&'static str),
}

pub(crate) fn bot_mentions<'a, 'p>(
    prompt: &'p str,
    bots: &'a [Value],
    mode: MentionMode,
) -> impl Iterator<Item = Result<(&'a Value, &'p str, &'p str), DbError>> {
    let direct = matches!(mode, MentionMode::Direct);
    let mut names: Vec<(&Value, String)> = Vec::new();
    for bot in bots {
        if let MentionMode::Session(state) = mode
            && bot["state"] != state
        {
            continue;
        }
        for field in ["slug", "displayName"] {
            if let Some(name) = bot[field].as_str().filter(|name| !name.is_empty()) {
                names.push((bot, name.to_owned()));
                let compact: String = name.split_whitespace().collect();
                if !compact.is_empty() && compact != name {
                    names.push((bot, compact));
                }
            }
        }
    }
    names.sort_by_key(|(_, name)| std::cmp::Reverse(name.chars().count()));
    let masked = mask_mention_non_text_ranges(prompt);

    prompt.match_indices('@').filter_map(move |(index, _)| {
        let before = &prompt[..index];
        if masked[index]
            || before.ends_with(|ch: char| {
                !(is_mention_prefix_boundary(ch) || direct && matches!(ch, ',' | '，' | '、'))
            })
        {
            return None;
        }
        if direct && before.rsplit('\n').next()?.trim_start().starts_with('>') {
            return None;
        }
        let suffix = &prompt[index + 1..];
        if direct && let Some(explicit) = suffix.strip_prefix('{') {
            let exact = explicit.split_once('}').and_then(|(id, tail)| {
                let after = strip_mention_boundary(tail)?;
                let bot = bots.iter().find(|bot| bot["botId"] == id)?;
                Some((bot, before, after))
            });
            return Some(exact.ok_or_else(|| DbError::InvalidInput {
                code: "invalid_bot_mention",
                message: "봇 ID를 확인하고 @{봇 ID} 형식으로 다시 지정하세요.".to_string(),
            }));
        }
        let mut best: Option<(&Value, &str, usize)> = None;
        for (bot, name) in &names {
            if best.is_some_and(|(_, _, len)| name.chars().count() < len) {
                break;
            }
            let Some(after) =
                strip_prefix_case_insensitive(suffix, name).and_then(strip_mention_boundary)
            else {
                continue;
            };
            if !direct {
                return Some(Ok((*bot, before, after)));
            }
            if let Some((other, _, _)) = best
                && other["botId"] != bot["botId"]
            {
                return Some(Err(DbError::InvalidInput {
                    code: "ambiguous_bot_mention",
                    message: format!(
                        "같은 이름의 봇이 있어요. 봇 ID로 한 명만 지정하세요. 예: @{{{}}}, @{{{}}}",
                        other["botId"].as_str().expect("stored bot id"),
                        bot["botId"].as_str().expect("stored bot id"),
                    ),
                }));
            }
            best = Some((*bot, after, name.chars().count()));
        }
        best.map(|(bot, after, _)| Ok((bot, before, after)))
    })
}

fn mention_boundary(ch: char) -> bool {
    ch.is_whitespace()
        || (ch.is_ascii_punctuation() && !matches!(ch, '_' | '-' | '@'))
        || matches!(
            ch,
            '。' | '、'
                | '，'
                | '！'
                | '？'
                | '：'
                | '；'
                | '…'
                | '—'
                | '–'
                | '·'
                | '”'
                | '’'
                | '）'
                | '」'
                | '』'
                | '〉'
                | '》'
        )
}

#[derive(Debug, Clone, Copy)]
pub enum BotSelectionGate {
    Unchanged,
    InstalledConflict,
    Unavailable(
        af_protocol::capabilities::CapabilityId,
        af_protocol::capabilities::CapabilityUnavailableReason,
    ),
    DirectApi(crate::direct_api::DirectApiRuntime),
}

pub(crate) fn direct_api_runtime_from_harness(
    raw: &str,
) -> Option<crate::direct_api::DirectApiRuntime> {
    crate::direct_api::DirectApiRuntime::from_harness(raw)
}

pub fn binding_selection_conflict_error() -> DbError {
    DbError::Conflict {
        code: af_desk_db::direct_api_binding::BINDING_SELECTION_CONFLICT,
        message: "The bot's provider preference and its binding select different direct API runtimes, models, or accounts".to_string(),
    }
}

pub fn direct_api_selection_gate(
    db: &DeskDb,
    bot_id: &str,
    disabled: Option<&[String]>,
) -> Result<BotSelectionGate, DbError> {
    direct_api_selection_gate_with_probe(
        db,
        bot_id,
        disabled,
        &crate::capability::ProbeCtx::default(),
    )
}

pub fn direct_api_selection_gate_with_probe(
    db: &DeskDb,
    bot_id: &str,
    disabled: Option<&[String]>,
    probe: &crate::capability::ProbeCtx<'_>,
) -> Result<BotSelectionGate, DbError> {
    let selection = match db.bot_runtime_selection(bot_id)? {
        af_desk_db::direct_api_binding::BotRuntimeSelection::Unchanged => {
            return Ok(BotSelectionGate::Unchanged);
        }
        af_desk_db::direct_api_binding::BotRuntimeSelection::InstalledConflict => None,
        af_desk_db::direct_api_binding::BotRuntimeSelection::DirectApi(selection) => {
            Some(selection)
        }
    };
    crate::policy_shadow::enforce_stop_with_input(af_protocol::policy::StopInput {
        host_mode: af_protocol::host_mode::HostMode::Normal,
        estop: crate::policy_shadow::read_estop_fail_closed(db),
        scope_paused: crate::policy_shadow::is_bot_scope_paused(db, bot_id),
        project_paused: false,
    })
    .map_err(crate::policy_shadow::stop_deny_db_error)?;
    let Some(selection) = selection else {
        return Ok(BotSelectionGate::InstalledConflict);
    };
    let stored_disabled;
    let disabled = match disabled {
        Some(list) => list,
        None => {
            stored_disabled = db
                .data_dir()
                .map(read_disabled_providers)
                .unwrap_or_default();
            stored_disabled.as_slice()
        }
    };
    direct_api_runtime_gate(db, &selection, disabled, probe)
}

fn direct_api_runtime_gate(
    db: &DeskDb,
    selection: &af_desk_db::direct_api_binding::DirectApiSelection,
    disabled: &[String],
    probe: &crate::capability::ProbeCtx<'_>,
) -> Result<BotSelectionGate, DbError> {
    af_protocol::policy::provider_decision(&selection.harness, disabled)
        .map_err(crate::policy_shadow::stop_deny_db_error)?;
    if let Some((capability, reason)) =
        crate::capability::direct_api_runtime_unavailable_with_probe(&selection.harness, probe)
    {
        return Ok(BotSelectionGate::Unavailable(capability, reason));
    }
    if !af_desk_db::direct_api_binding::direct_api_host_allowed(db.data_dir(), &selection.harness) {
        return Err(DbError::Conflict {
            code: af_desk_db::direct_api_binding::DIRECT_API_HOST_NOT_ALLOWED,
            message: format!(
                "Runtime {} needs its fixed host in providers.httpEndpointHosts",
                selection.harness
            ),
        });
    }
    if selection.conflict {
        return Err(binding_selection_conflict_error());
    }
    if let Some(runtime) = direct_api_runtime_from_harness(&selection.harness) {
        return Ok(BotSelectionGate::DirectApi(runtime));
    }
    Err(DbError::Conflict {
        code: "provider_contract_unsupported",
        message: format!(
            "Runtime {} has no model transport on this server",
            selection.harness
        ),
    })
}

pub fn ensure_direct_api_can_answer(
    db: &DeskDb,
    selection: &af_desk_db::direct_api_binding::DirectApiSelection,
    disabled: &[String],
    direct_api: &crate::direct_api::DirectApiRuntimeState,
) -> Result<(), DbError> {
    let probe_data =
        direct_api.probe_snapshot(Some(db), db.data_dir(), Some(direct_api.keystore()));
    let probe = crate::capability::ProbeCtx::default().with_direct_api(probe_data);
    match direct_api_runtime_gate(db, selection, disabled, &probe)? {
        BotSelectionGate::Unavailable(capability, reason) => {
            Err(direct_api_unavailable_db_error(capability, reason))
        }
        BotSelectionGate::Unchanged
        | BotSelectionGate::InstalledConflict
        | BotSelectionGate::DirectApi(_) => Ok(()),
    }
}

pub fn direct_api_unavailable_db_error(
    capability: af_protocol::capabilities::CapabilityId,
    reason: af_protocol::capabilities::CapabilityUnavailableReason,
) -> DbError {
    DbError::CapabilityUnavailable {
        capability,
        reason,
        message: format!(
            "Direct API runtime {} is unavailable ({})",
            capability.id(),
            reason.as_str()
        ),
    }
}

pub(crate) fn gated_bot_provider(
    db: &DeskDb,
    bot_id: &str,
    disabled: Option<&[String]>,
    resolve: impl FnOnce() -> Result<(String, Option<String>, Option<String>), DbError>,
) -> Result<(String, Option<String>, Option<String>), DbError> {
    match direct_api_selection_gate(db, bot_id, disabled)? {
        BotSelectionGate::Unchanged => resolve(),
        BotSelectionGate::InstalledConflict => {
            resolve()?;
            Err(binding_selection_conflict_error())
        }
        BotSelectionGate::Unavailable(capability, reason) => {
            Err(direct_api_unavailable_db_error(capability, reason))
        }
        BotSelectionGate::DirectApi(_) => Err(DbError::Conflict {
            code: "provider_contract_unsupported",
            message: "Direct API runtimes do not use installed CLI provider resolution".to_string(),
        }),
    }
}

pub fn resolve_bot_provider_target(
    db: &DeskDb,
    bot_id: &str,
) -> Result<(String, Option<String>, Option<String>), DbError> {
    gated_bot_provider(db, bot_id, None, || {
        let pref = db.bot_answer_selection(bot_id)?.into_installed_preference();
        resolve_bot_provider_target_with(db, pref)
    })
}

pub(crate) fn read_bot_settings_or_empty(db: &DeskDb) -> Value {
    db.data_dir()
        .map(af_desk_db::read_settings_json)
        .unwrap_or_else(|| json!({}))
}

pub fn resolve_bot_provider_target_with_settings<'a>(
    db: &DeskDb,
    pref: BotProviderPreference,
    read_settings: impl FnOnce() -> Cow<'a, Value>,
) -> Result<(String, Option<String>, Option<String>), DbError> {
    let requested = pref
        .harness
        .as_deref()
        .map(str::trim)
        .filter(|harness| !harness.is_empty())
        .map(str::to_ascii_lowercase);
    if let Some(raw) = requested.as_deref() {
        let provider = SupportedProvider::from_id(raw).map_err(|_| DbError::InvalidInput {
            code: "unknown_provider",
            message: format!("Unknown provider '{raw}'"),
        })?;
        return Ok((provider.id().to_owned(), pref.model, pref.account_id));
    }
    if let Some(ref aid) = pref.account_id
        && let Ok(acct) = db.get_provider_account(aid)
        && let Some(kind) = acct.get("providerKind").and_then(Value::as_str)
    {
        let normalized = normalize_provider_id(&kind.trim().to_ascii_lowercase()).to_string();
        let provider =
            SupportedProvider::from_id(&normalized).map_err(|_| DbError::InvalidInput {
                code: "unknown_provider",
                message: format!("Unknown provider '{normalized}'"),
            })?;
        return Ok((provider.id().to_owned(), pref.model, Some(aid.clone())));
    }
    let settings = read_settings();
    let default_provider = crate::policy_shadow::resolve_default_provider_for_kind(
        crate::policy_shadow::DefaultProviderKind::Bot,
        &settings,
    );
    let provider =
        SupportedProvider::from_id(&default_provider).map_err(|_| DbError::InvalidInput {
            code: "unknown_provider",
            message: format!("Unknown provider '{default_provider}'"),
        })?;
    Ok((provider.id().to_owned(), pref.model, pref.account_id))
}

pub fn resolve_bot_provider_target_with(
    db: &DeskDb,
    pref: BotProviderPreference,
) -> Result<(String, Option<String>, Option<String>), DbError> {
    resolve_bot_provider_target_with_settings(db, pref, || {
        Cow::Owned(read_bot_settings_or_empty(db))
    })
}

#[derive(Clone)]
pub enum BotChatOrigin {
    Direct,
    Routine,
    WorkflowStep {
        workflow_run_id: String,
        handoff_id: String,
        step_index: i64,
        generation: i64,
        taint: i64,
        authority_ceiling: i64,
    },
    Session {
        session_id: String,
        project_id: Option<String>,
        thread_id: String,
        turn_id: String,
        cwd: PathBuf,
        cwd_kind: BotCwdKind,
        project_read_dir: Option<PathBuf>,
        is_bound_project: bool,
        session_permission: ResolvedPermission,
        plan_mode: bool,
        context: Option<String>,
        parent_invocation_id: String,
    },
}

impl BotChatOrigin {
    pub(crate) fn cwd_provenance(
        &self,
        data_dir: &Path,
        bot_id: &str,
        is_bound_project: bool,
    ) -> BotCwdProvenance {
        if is_bound_project {
            return BotCwdProvenance::ProjectBound;
        }
        match self {
            Self::Session {
                session_id,
                project_id,
                is_bound_project: origin_bound,
                ..
            } => {
                if *origin_bound
                    || project_id
                        .as_deref()
                        .map(str::trim)
                        .is_some_and(|s| !s.is_empty())
                {
                    BotCwdProvenance::ProjectBound
                } else {
                    BotCwdProvenance::isolated_scratch_session(data_dir, session_id)
                }
            }
            Self::Direct | Self::Routine | Self::WorkflowStep { .. } => {
                BotCwdProvenance::isolated_bot(data_dir, bot_id)
            }
        }
    }

    pub(crate) fn executed_cwd_kind(
        &self,
        cwd: &Path,
        data_dir: &Path,
        bot_id: &str,
        is_bound_project: bool,
    ) -> BotCwdKind {
        let provenance = self.cwd_provenance(data_dir, bot_id, is_bound_project);
        match self {
            Self::Session {
                cwd: carried_cwd,
                cwd_kind,
                ..
            } => {
                let fresh = classify_executed_cwd(cwd, &provenance);
                let carried_matches = if cwd == carried_cwd {
                    true
                } else {
                    match (
                        std::fs::canonicalize(cwd),
                        std::fs::canonicalize(carried_cwd),
                    ) {
                        (Ok(actual), Ok(expected)) => actual == expected,
                        _ => false,
                    }
                };
                if !carried_matches {
                    return narrow_bot_cwd_kind(BotCwdKind::Unverified, fresh);
                }
                narrow_bot_cwd_kind(*cwd_kind, fresh)
            }
            Self::Direct | Self::Routine | Self::WorkflowStep { .. } => {
                classify_executed_cwd(cwd, &provenance)
            }
        }
    }

    pub(crate) fn run_project_id<'a>(&'a self, bot: &'a Value) -> Option<&'a str> {
        match self {
            Self::Session { project_id, .. } => project_id.as_deref(),
            Self::Direct | Self::Routine | Self::WorkflowStep { .. } => bot["projectId"].as_str(),
        }
    }

    pub(crate) fn project_read_dir(&self) -> Option<&Path> {
        match self {
            Self::Direct | Self::Routine | Self::WorkflowStep { .. } => None,
            Self::Session {
                project_read_dir, ..
            } => project_read_dir.as_deref(),
        }
    }

    pub(crate) fn turn_context(&self) -> BotTurnContext {
        match self {
            Self::Direct => BotTurnContext::Direct,
            Self::Routine | Self::WorkflowStep { .. } => BotTurnContext::Routine,
            Self::Session {
                session_permission,
                plan_mode,
                ..
            } => BotTurnContext::Session {
                session_permission: *session_permission,
                plan_mode: *plan_mode,
            },
        }
    }
}

pub(crate) fn bot_db_error(err: DbError) -> CliTurnError {
    match err {
        DbError::Conflict { code, message }
        | DbError::Forbidden { code, message }
        | DbError::InvalidInput { code, message }
        | DbError::NotFound { code, message } => CliTurnError::new(code, message),
        DbError::CapabilityUnavailable { message, .. } => {
            CliTurnError::new("capability_unavailable", message)
        }
        _ => CliTurnError::new("bot_chat_db_error", "봇 대화 기록을 처리할 수 없습니다."),
    }
}

pub const BOT_COMPACTION_TOKEN_THRESHOLD: i64 = af_protocol::usage::BOT_COMPACTION_TOKEN_THRESHOLD;
pub const DEFAULT_MODEL_CONTEXT_WINDOW: i64 = af_protocol::usage::DEFAULT_BOT_CONTEXT_WINDOW_TOKENS;

/// Estimates the model context window in tokens for 1:1 bot resume compaction threshold checks.
pub fn model_context_window_for_id(model: Option<&str>) -> i64 {
    af_desk_db::resolve_known_model_context_window("", model)
        .unwrap_or(DEFAULT_MODEL_CONTEXT_WINDOW)
}

/// Computes the proportional compaction token threshold for a model context window.
pub fn compaction_token_threshold_for_window(model_context_window: i64) -> i64 {
    af_protocol::usage::bot_compaction_token_threshold_for_window(model_context_window)
}

/// Returns `true` when context tokens reach the window-scaled compaction threshold and require checkpoint re-seeding.
pub fn should_reseed_bot_resume(last_input_tokens: i64, model_context_window: i64) -> bool {
    let threshold = compaction_token_threshold_for_window(model_context_window);
    !crate::mcp_schema_compat::is_class_b_off() && last_input_tokens >= threshold
}

fn resolve_account_extra_env(
    data_dir: &Path,
    provider: &str,
    profile_dir: Option<&str>,
) -> BTreeMap<String, String> {
    if let Ok(official) = SupportedProvider::from_id(provider) {
        return resolve_account_env_for_spec(
            official.descriptor().account_env,
            data_dir,
            profile_dir,
        );
    }
    if let Some(legacy) = LegacySubagentHarness::from_id(provider) {
        return legacy.isolated_profile_env(data_dir, profile_dir);
    }
    BTreeMap::new()
}

fn provider_subscription_env_removals(norm_provider: &str, isolated: bool) -> Vec<String> {
    if let Ok(official) = SupportedProvider::from_id(norm_provider) {
        return official
            .descriptor()
            .account_env
            .subscription_removals(isolated);
    }
    Vec::new()
}

fn provider_isolated_subscription_env_removals(norm_provider: &str) -> Vec<String> {
    provider_subscription_env_removals(norm_provider, true)
}

pub(crate) fn resolve_vault_secret_str(
    secret_keys: &BTreeMap<String, Value>,
    vault_ref: Option<&str>,
) -> Option<String> {
    let key_name = vault_ref?
        .trim()
        .strip_prefix("vault:")
        .unwrap_or(vault_ref?.trim());
    if key_name.is_empty() {
        return None;
    }
    secret_keys
        .get(key_name)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

fn bind_api_key_env(
    env: &mut BTreeMap<String, String>,
    env_remove: &mut Vec<String>,
    norm_provider: &str,
    api_key: &str,
    endpoint_url: Option<&str>,
) -> Result<(), CliTurnError> {
    if let Ok(official) = SupportedProvider::from_id(norm_provider) {
        bind_api_key_env_for_spec(
            env,
            env_remove,
            official.descriptor().account_env.api_key,
            api_key,
            endpoint_url,
        );
        return Ok(());
    }
    if let Some(legacy) = LegacySubagentHarness::from_id(norm_provider) {
        legacy.bind_api_key_env(env, api_key);
        return Ok(());
    }
    Err(CliTurnError::new(
        "account_binding_unsupported",
        format!("프로바이더 '{norm_provider}'에 대한 API 키 실행 환경 바인딩을 지원하지 않습니다."),
    ))
}

pub(crate) fn is_supported_isolated_provider(norm_provider: &str) -> bool {
    SupportedProvider::from_id(norm_provider).is_ok()
        || LegacySubagentHarness::from_id(norm_provider).is_some()
}

pub struct ResolvedAccountRuntimeEnv {
    pub env: ProviderAccountRuntimeEnv,
    pub auth_generation: Option<i64>,
}

pub async fn resolve_account_runtime_env(
    db: &Arc<DeskDb>,
    data_dir: &Path,
    provider: &str,
    account_id: Option<&str>,
    profile_dir: Option<&str>,
    subscription_only: bool,
) -> Result<ProviderAccountRuntimeEnv, CliTurnError> {
    resolve_account_runtime_env_with_generation(
        db,
        data_dir,
        provider,
        account_id,
        profile_dir,
        subscription_only,
    )
    .await
    .map(|resolved| resolved.env)
}

pub async fn resolve_account_runtime_env_with_generation(
    db: &Arc<DeskDb>,
    data_dir: &Path,
    provider: &str,
    account_id: Option<&str>,
    profile_dir: Option<&str>,
    subscription_only: bool,
) -> Result<ResolvedAccountRuntimeEnv, CliTurnError> {
    let norm_provider = normalize_provider_id(&provider.trim().to_ascii_lowercase()).to_string();
    let mut env = resolve_account_extra_env(data_dir, &norm_provider, profile_dir);
    let mut env_remove = Vec::new();
    let guards_subscription = SupportedProvider::from_id(&norm_provider).is_ok_and(|official| {
        official.descriptor().account_env.subscription_guard
            == SubscriptionGuard::StripEnvAndPreflight
    });
    let Some(aid) = account_id.map(str::trim).filter(|s| !s.is_empty()) else {
        crate::bot_account_gate::ensure_default_account_usable(data_dir, &norm_provider)?;
        if subscription_only || guards_subscription {
            env_remove = provider_subscription_env_removals(&norm_provider, false);
        }
        if guards_subscription && let Ok(provider) = SupportedProvider::from_id(&norm_provider) {
            let host_account_id = format!("default:{}", provider.id());
            if provider.should_preflight_subscription_turn(data_dir, &host_account_id, &env)
                && let Some(default_acc) = provider.default_host_account_value()
            {
                let probe_env = crate::setup_status::SetupProbeEnv::for_production(data_dir);
                if let Err(pre_err) = provider
                    .preflight_subscription_turn(&default_acc, data_dir, &probe_env)
                    .await
                {
                    return Err(CliTurnError::new(pre_err.code, pre_err.message));
                }
            }
        }
        return Ok(ResolvedAccountRuntimeEnv {
            env: ProviderAccountRuntimeEnv { env, env_remove },
            auth_generation: Some(0),
        });
    };
    let aid_owned = aid.to_string();
    let provider_owned = norm_provider.clone();
    let data_dir_owned = data_dir.to_path_buf();
    let acc_value = run_db(
        db,
        move |d| match crate::bot_account_gate::load_usable_account_on_db(
            d,
            Some(&data_dir_owned),
            &aid_owned,
            &provider_owned,
        ) {
            Ok(acc) => Ok(Ok(acc)),
            Err(crate::bot_account_gate::AccountGateError::Blocked(err)) => Ok(Err(err)),
            Err(crate::bot_account_gate::AccountGateError::Db(err)) => Err(err),
        },
    )
    .await
    .map_err(bot_db_error)??;
    let acc = &acc_value;
    let is_isolated_dir =
        acc.get("profileIsolation").and_then(Value::as_str) == Some("isolated_dir");
    if is_isolated_dir {
        if !is_supported_isolated_provider(&norm_provider) {
            return Err(CliTurnError::new(
                "account_binding_unsupported",
                format!(
                    "프로바이더 '{norm_provider}'에 대한 격리 프로필 바인딩을 지원하지 않습니다."
                ),
            ));
        }
        let isolated_dir = profile_dir
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(ToString::to_string)
            .or_else(|| account_profile_dir_if_isolated(acc));
        let Some(pdir) = isolated_dir else {
            return Err(CliTurnError::new(
                "account_binding_unsupported",
                format!("선택한 계정({aid})의 격리 프로필 경로가 비어 있습니다."),
            ));
        };
        for (k, v) in resolve_account_extra_env(data_dir, &norm_provider, Some(&pdir)) {
            env.entry(k).or_insert(v);
        }
    }
    let auth_generation = Some(
        acc.get("authGeneration")
            .and_then(Value::as_i64)
            .unwrap_or(1)
            .max(1),
    );
    let auth_mode = acc.get("authMode").and_then(Value::as_str);
    if subscription_only && auth_mode != Some("subscription_cli") {
        return Err(CliTurnError::new(
            "account_unavailable",
            "선택한 구독 계정을 사용할 수 없습니다.",
        ));
    }
    if auth_mode == Some("api_key") {
        let secret_keys = read_vault_secret_keys(data_dir);
        let vault_ref = acc.get("vaultSecretRef").and_then(Value::as_str);
        let Some(api_key) = resolve_vault_secret_str(&secret_keys, vault_ref) else {
            return Err(CliTurnError::new(
                "auth_required",
                format!("선택한 계정({aid})의 API 키를 볼트에서 찾을 수 없습니다."),
            ));
        };
        let endpoint = acc.get("endpointUrl").and_then(Value::as_str);
        if let Some(ep) = endpoint.map(str::trim).filter(|s| !s.is_empty()) {
            let allowed_hosts =
                af_desk_db::read_http_endpoint_hosts(&af_desk_db::read_settings_json(data_dir));
            if let Err(msg) = af_desk_db::check_endpoint_url_against_hosts(ep, &allowed_hosts) {
                return Err(CliTurnError::new("endpoint_host_not_allowed", msg));
            }
        }
        bind_api_key_env(
            &mut env,
            &mut env_remove,
            &norm_provider,
            &api_key,
            endpoint,
        )?;
    } else if subscription_only || guards_subscription {
        env_remove = provider_subscription_env_removals(&norm_provider, is_isolated_dir);
        if guards_subscription
            && let Ok(provider) = SupportedProvider::from_id(&norm_provider)
            && provider.should_preflight_subscription_turn(data_dir, aid, &env)
        {
            let probe_env = crate::setup_status::SetupProbeEnv::for_production(data_dir);
            if let Err(pre_err) = provider
                .preflight_subscription_turn(acc, data_dir, &probe_env)
                .await
            {
                if pre_err.identity_mismatch {
                    crate::session_runner::retire_mismatched_quota(db, aid, auth_generation).await;
                }
                return Err(CliTurnError::new(pre_err.code, pre_err.message));
            }
        }
    } else if auth_mode == Some("subscription_cli") && is_isolated_dir {
        env_remove.extend(provider_isolated_subscription_env_removals(&norm_provider));
    }
    Ok(ResolvedAccountRuntimeEnv {
        env: ProviderAccountRuntimeEnv { env, env_remove },
        auth_generation,
    })
}

pub(crate) fn read_vault_secret_keys(data_dir: &Path) -> BTreeMap<String, Value> {
    let file = data_dir.join(crate::provider_secrets_store::SECRETS_FILE_NAME);
    let Ok(raw) = std::fs::read_to_string(file) else {
        return BTreeMap::new();
    };
    serde_json::from_str::<BTreeMap<String, Value>>(&raw).unwrap_or_default()
}

pub(crate) fn account_profile_dir_if_isolated(acc: &Value) -> Option<String> {
    if acc.get("profileIsolation").and_then(Value::as_str) != Some("isolated_dir") {
        return None;
    }
    acc.get("profileDir")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}
