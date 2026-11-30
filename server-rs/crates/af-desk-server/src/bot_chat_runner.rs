use std::future::pending;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use af_desk_db::read_bots::REWRITE_AND_EXECUTE;
use af_desk_db::{
    DbError, DeskDb, is_provider_disabled, normalize_provider_id, read_disabled_providers,
    resolve_enabled_provider,
};
use af_redact::{
    SecretVerdict, inspect_chat_markdown_for_persistence, redact_sensitive_text_untruncated,
    redacted_marker,
};
use serde_json::{Value, json};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, oneshot};

use crate::agy_account::resolve_user_home_dir;
use crate::routes_batch1::run_db;
use crate::routes_batch3::Batch3State;
use crate::routes_batch4::{Batch4State, sync_db_events_and_notify};
use crate::session_runner::{
    CliInvocation, CliProgressSignal, CliTurnError, CliTurnInvocationInput, CliUsageSnapshot,
    InvocationTrace, MAX_HANDOFF_TURNS, ProviderCli, ToolProfile, UsagePersistenceTarget,
    UsageSnapshotSink, build_cli_turn_invocation, emit_turn_progress, format_conversation_handoff,
    format_utc_date_instruction, merge_activity_events, persist_usage_snapshot,
    push_activity_event, resolve_agy_env_for_session,
};

/// Default maximum number of concurrent bot CLI executions allowed across the server.
pub const DEFAULT_MAX_CONCURRENT_BOT_TURNS: usize = 4;

static BOT_TURN_SEMAPHORE: OnceLock<Arc<Semaphore>> = OnceLock::new();

/// Resolves the configured bot concurrency cap from `AFDESK_MAX_CONCURRENT_BOT_TURNS` (minimum 1).
pub fn configured_max_concurrent_bot_turns() -> usize {
    std::env::var("AFDESK_MAX_CONCURRENT_BOT_TURNS")
        .ok()
        .and_then(|raw| raw.trim().parse::<usize>().ok())
        .filter(|&limit| limit >= 1)
        .unwrap_or(DEFAULT_MAX_CONCURRENT_BOT_TURNS)
}

/// Returns the process-wide semaphore bounding concurrent bot CLI executions.
pub fn shared_bot_turn_semaphore() -> Arc<Semaphore> {
    Arc::clone(
        BOT_TURN_SEMAPHORE
            .get_or_init(|| Arc::new(Semaphore::new(configured_max_concurrent_bot_turns()))),
    )
}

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
    match role.as_str() {
        "explorer" | "researcher" | "code_explorer" | "code-explorer" | "read_only_explorer"
        | "readonly_explorer" | "orchestrator" | "reviewer" | "auditor" => {
            ToolProfile::ReadOnlyExplorer
        }
        _ => ToolProfile::NoTools,
    }
}

pub const DEEP_DRILL_PASS1_PROMPT: &str = "I want a deeper version of this task, not a bigger one. Before rewriting it: (1) say what a top professional in this field would do here that I'm not asking for; (2) name the rawest material they would start from instead of what has already been digested for me; (3) name the specific methods and tools they would use; (4) say what, other than you or me, would show the result is right. Then rewrite my prompt to ask for exactly that.\n\nEmit the final rewritten prompt inside <rewritten_prompt>...</rewritten_prompt> tags. Answer in Korean unless the user asks otherwise. Refer to AgentFlow only as AgentFlow. For multi-agent or automation setups, recommend only AgentFlow's own capabilities (bots, workflows, and sessions), never invoke external browsers (ego-browser, etc.) or external orchestrators (Orca, OpenBot, CodeDen, Ego), and never mention or recommend external orchestrator or product names (Orca, OpenBot, CodeDen, Ego) unless the user explicitly asks about them.\n\nExecution boundary for Pass 2: Pass 2 executes directly as a single read-only expert analysis and design turn without invoking external browsers (ego-browser, etc.) or spawning external orchestrators (Orca, OpenBot, CodeDen, Ego), sub-agents, or requesting macOS Desktop/GUI automation permissions. The <rewritten_prompt> must therefore ask Pass 2 to produce a concrete, self-contained deliverable (architecture, AgentFlow bot/workflow/session specs, prompt templates, evaluation criteria, code/config blueprints, verification rubrics) completely in one read-only turn—never instruct Pass 2 to invoke external browsers (ego-browser, etc.), spawn external tools/orchestrators (Orca, OpenBot, CodeDen, Ego), or access Desktop GUI.";

const RESPONSE_GUIDANCE: &str = "Answer in Korean unless the user asks otherwise. Refer to AgentFlow only as AgentFlow. For multi-agent or automation setups, recommend only AgentFlow's own capabilities (bots, workflows, and sessions). Never invoke external browsers (ego-browser, etc.) or external orchestrators (Orca, OpenBot, CodeDen, Ego). Never mention or recommend external orchestrator or product names (Orca, OpenBot, CodeDen, Ego) unless the user explicitly asks about them.";
const DEEP_DRILL_PASS1_BOUNDARY: &str = "Execution boundary for Pass 2: Pass 2 executes directly as a single read-only expert analysis and design turn without invoking external browsers (ego-browser, etc.) or spawning external orchestrators (Orca, OpenBot, CodeDen, Ego), sub-agents, or requesting macOS Desktop/GUI automation permissions. Write <rewritten_prompt> so Pass 2 produces a concrete, self-contained deliverable (architecture, AgentFlow bot/workflow/session specs, prompt templates, evaluation criteria, code/config blueprints, verification rubrics) completely in one read-only turn—never instruct Pass 2 to invoke external browsers (ego-browser, etc.), spawn external tools/orchestrators (Orca, OpenBot, CodeDen, Ego), or access Desktop GUI. Recommend only AgentFlow's own capabilities (bots, workflows, and sessions), and never mention external orchestrator or product names (Orca, OpenBot, CodeDen, Ego) unless the user explicitly asks about them.";
const DEEP_DRILL_PASS2_BOUNDARY: &str = "Execution boundary: execute this request directly in one read-only expert analysis and design turn. Never invoke external browsers (ego-browser, etc.) or external orchestrators (Orca, OpenBot, CodeDen, Ego), do not spawn sub-agents, and do not request macOS Desktop/GUI automation permissions; deliver the complete, self-contained architecture, workflow/prompt specification, code/config blueprint, or verification rubric directly.";
const CODEX_BOT_ISOLATION_ARGS: &[&str] = &[
    "--ephemeral",
    "--ignore-user-config",
    "--ignore-rules",
    "--disable",
    "hooks",
    "-c",
    "approval_policy=\"never\"",
    "-c",
    "skills.bundled.enabled=false",
    "--",
];
const CLAUDE_BOT_ISOLATION_ARGS: &[&str] = &[
    "--setting-sources",
    "",
    "--no-session-persistence",
];
const PROVIDERS: &[&str] = &["codex", "claude", "agy"];
const PASS1_PENDING: &str = "1단계 심화 프롬프트 재작성 중…";
const SINGLE_PASS_PENDING: &str = "생각 중…";
const ESTOP_POLL_INTERVAL: Duration = Duration::from_millis(200);

pub fn extract_rewritten_prompt(pass1_output: &str) -> String {
    const OPEN: &str = "<rewritten_prompt>";
    const CLOSE: &str = "</rewritten_prompt>";
    if let Some(rewritten) = pass1_output.match_indices(OPEN).find_map(|(index, _)| {
        let (text, _) = pass1_output[index + OPEN.len()..].split_once(CLOSE)?;
        let text = text.trim();
        (!text.is_empty()).then_some(text)
    }) {
        return rewritten.to_owned();
    }

    let mut fence_parts = pass1_output.split("```").skip(1);
    let mut last_fence = None;
    while let (Some(block), Some(_)) = (fence_parts.next(), fence_parts.next()) {
        let text = block
            .split_once('\n')
            .filter(|(opening, _)| !opening.trim().contains(char::is_whitespace))
            .map_or(block, |(_, text)| text);
        last_fence = Some(text.trim());
    }
    last_fence
        .filter(|text| !text.is_empty())
        .unwrap_or_else(|| pass1_output.trim())
        .to_owned()
}

pub(crate) fn strip_rewritten_prompt_tags(text: &str) -> String {
    text.replace("<rewritten_prompt>", "")
        .replace("</rewritten_prompt>", "")
        .trim()
        .to_owned()
}

pub(crate) fn is_deep_drill_bot(bot: &Value) -> bool {
    if bot["executionMode"].as_str() == Some(REWRITE_AND_EXECUTE) {
        return true;
    }
    bot["slug"]
        .as_str()
        .map(str::trim)
        .is_some_and(|slug| slug == "deep-drill" || slug.starts_with("deep-drill-"))
}

pub fn resolve_mentioned_bot<'a>(prompt: &str, bots: &'a [Value]) -> Option<(&'a Value, String)> {
    match_bot_mention(prompt, bots, "active")
}

pub(crate) fn mentions_estopped_bot(prompt: &str, bots: &[Value]) -> bool {
    match_bot_mention(prompt, bots, "estopped").is_some()
}

const KOREAN_PARTICLES: &[&str] = &[
    "에게", "에서", "으로", "한테", "이랑", "을", "를", "이", "가", "은", "는", "에", "로", "와",
    "과", "도", "만", "께", "의", "랑",
];

pub(crate) fn strip_mention_boundary(after: &str) -> Option<&str> {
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

fn match_bot_mention<'a>(
    prompt: &str,
    bots: &'a [Value],
    state: &str,
) -> Option<(&'a Value, String)> {
    let mut names: Vec<(&Value, String)> = Vec::new();
    for bot in bots
        .iter()
        .filter(|bot| bot["state"].as_str() == Some(state))
    {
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
    names.sort_by_key(|(_, name)| std::cmp::Reverse(name.len()));

    for (index, _) in prompt.match_indices('@') {
        let before = &prompt[..index];
        if before.ends_with(|ch: char| !ch.is_whitespace()) {
            continue;
        }
        let suffix = &prompt[index + 1..];
        if let Some((bot, after)) = names.iter().find_map(|(bot, name)| {
            let after = suffix.strip_prefix(name.as_str())?;
            let after = strip_mention_boundary(after)?;
            Some((*bot, after))
        }) {
            let task = if after.starts_with(char::is_whitespace) {
                format!("{} {}", before.trim_end(), after.trim_start())
            } else {
                format!("{before}{after}")
            };
            let task = task.trim();
            return Some((bot, if task.is_empty() { prompt } else { task }.to_owned()));
        }
    }
    None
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

pub fn resolve_bot_provider(
    db: &DeskDb,
    bot_id: &str,
) -> Result<(String, Option<String>, Option<String>), DbError> {
    let pref = db.get_bot_provider_preference(bot_id)?.unwrap_or_default();
    let disabled = db
        .data_dir()
        .map(read_disabled_providers)
        .unwrap_or_default();
    let requested = pref
        .harness
        .as_deref()
        .map(str::trim)
        .filter(|harness| !harness.is_empty())
        .map(str::to_ascii_lowercase);
    if let Some(harness) = requested.as_deref().map(normalize_provider_id)
        && PROVIDERS.contains(&harness)
        && !is_provider_disabled(harness, &disabled)
    {
        return Ok((harness.to_owned(), pref.model, pref.account_id));
    }
    let fallback = resolve_enabled_provider(None, &disabled, PROVIDERS)?;
    let model = if requested.is_none() {
        pref.model
    } else {
        None
    };
    Ok((fallback, model, None))
}

pub(crate) struct BotChatRuntime {
    pub(crate) db: Arc<DeskDb>,
    pub(crate) state: Arc<Batch3State>,
    pub(crate) realtime: Arc<Batch4State>,
    pub(crate) data_dir: PathBuf,
}

pub(crate) enum BotChatOrigin {
    Direct,
    Session {
        session_id: String,
        project_id: Option<String>,
        thread_id: String,
        turn_id: String,
        cwd: PathBuf,
        context: Option<String>,
        parent_invocation_id: String,
    },
}

pub(crate) struct BotChatTurn {
    bot: Value,
    conversation_id: String,
    message_id: String,
    user_seq: i64,
    prompt: String,
    estop_epoch: i64,
    trace: InvocationTrace,
    origin: BotChatOrigin,
}

impl BotChatTurn {
    fn is_deep_drill(&self) -> bool {
        self.bot["executionMode"] == REWRITE_AND_EXECUTE
    }

    fn bot_id(&self) -> &str {
        self.bot["botId"].as_str().expect("stored bot id")
    }
}

pub(crate) fn prepare_bot_chat_turn(
    db: &DeskDb,
    bot_id: &str,
    body: &Value,
    origin: BotChatOrigin,
) -> Result<(Value, Option<BotChatTurn>), DbError> {
    let bot = db.get_bot(bot_id)?;
    let (_, _, estop_epoch) = db.get_estop_state()?;
    let placeholder = if bot["executionMode"] == REWRITE_AND_EXECUTE {
        PASS1_PENDING
    } else {
        SINGLE_PASS_PENDING
    };
    let result = db.upsert_bot_chat_turn_with_initial_content(bot_id, body, Some(placeholder))?;
    if result["duplicate"] == true {
        return Ok((result, None));
    }
    let trace = match &origin {
        BotChatOrigin::Direct => InvocationTrace::root(),
        BotChatOrigin::Session {
            parent_invocation_id,
            ..
        } => InvocationTrace::child(parent_invocation_id.clone()),
    };
    let turn = BotChatTurn {
        bot,
        conversation_id: result["conversationId"]
            .as_str()
            .expect("stored conversation id")
            .to_owned(),
        message_id: result["assistantMessage"]["messageId"]
            .as_str()
            .expect("stored message id")
            .to_owned(),
        user_seq: result["userMessage"]["seq"]
            .as_i64()
            .expect("stored message sequence"),
        prompt: result["userMessage"]["content"]
            .as_str()
            .expect("stored prompt")
            .to_owned(),
        estop_epoch,
        trace,
        origin,
    };
    Ok((result, Some(turn)))
}

pub(crate) fn bot_db_error(err: DbError) -> CliTurnError {
    match err {
        DbError::Conflict { code, message }
        | DbError::Forbidden { code, message }
        | DbError::InvalidInput { code, message }
        | DbError::NotFound { code, message } => CliTurnError::new(code, message),
        _ => CliTurnError::new("bot_chat_db_error", "봇 대화 기록을 처리할 수 없습니다."),
    }
}

async fn publish_phase_with_tool_events(
    runtime: &BotChatRuntime,
    turn: &BotChatTurn,
    phase: &'static str,
    content: String,
    tool_events: Vec<Value>,
) -> Result<(), CliTurnError> {
    let message_id = turn.message_id.clone();
    run_db(&runtime.db, move |db| {
        db.update_bot_chat_message_content_with_phase_and_tool_events(
            &message_id,
            &content,
            phase,
            &tool_events,
        )
    })
    .await
    .map_err(bot_db_error)?;
    sync_db_events_and_notify(&runtime.db, &runtime.realtime).await;
    Ok(())
}

async fn publish_phase(
    runtime: &BotChatRuntime,
    turn: &BotChatTurn,
    phase: &'static str,
    content: String,
) -> Result<(), CliTurnError> {
    publish_phase_with_tool_events(runtime, turn, phase, content, Vec::new()).await
}

async fn check_bots_active(
    runtime: &BotChatRuntime,
    estop_epoch: i64,
    targets: &[(String, Value)],
) -> Result<(), CliTurnError> {
    let targets = targets.to_vec();
    run_db(&runtime.db, move |db| {
        let (estop, _, current_estop_epoch) = db.get_estop_state()?;
        if estop || current_estop_epoch != estop_epoch {
            return Err(DbError::Forbidden {
                code: "estop_active",
                message: "Desk emergency stop interrupted the bot turn".to_string(),
            });
        }
        for (bot_id, policy_epoch) in &targets {
            let bot = db.get_bot(bot_id)?;
            if bot["state"] != "active" || &bot["policyEpoch"] != policy_epoch {
                return Err(DbError::Conflict {
                    code: "bot_not_active",
                    message: "Bot state or policy changed during the turn".to_string(),
                });
            }
        }
        Ok(())
    })
    .await
    .map_err(bot_db_error)
}

async fn check_bot_active(
    runtime: &BotChatRuntime,
    turn: &BotChatTurn,
) -> Result<(), CliTurnError> {
    check_bots_active(
        runtime,
        turn.estop_epoch,
        &[(turn.bot_id().to_owned(), turn.bot["policyEpoch"].clone())],
    )
    .await
}

async fn wait_for_bots_stop(
    runtime: &BotChatRuntime,
    estop_epoch: i64,
    targets: Vec<(String, Value)>,
) -> CliTurnError {
    loop {
        tokio::time::sleep(ESTOP_POLL_INTERVAL).await;
        if let Err(error) = check_bots_active(runtime, estop_epoch, &targets).await {
            return error;
        }
    }
}

async fn wait_for_bot_stop(runtime: &BotChatRuntime, turn: &BotChatTurn) -> CliTurnError {
    wait_for_bots_stop(
        runtime,
        turn.estop_epoch,
        vec![(turn.bot_id().to_owned(), turn.bot["policyEpoch"].clone())],
    )
    .await
}

async fn load_turn_context(
    runtime: &BotChatRuntime,
    turn: &BotChatTurn,
) -> Result<Option<String>, CliTurnError> {
    if let BotChatOrigin::Session { context, .. } = &turn.origin {
        return Ok(context.clone());
    }
    let bot_id = turn.bot_id().to_owned();
    let conversation_id = turn.conversation_id.clone();
    let user_seq = turn.user_seq;
    run_db(&runtime.db, move |db| {
        let messages = db.list_prior_bot_chat_messages(
            &bot_id,
            &conversation_id,
            user_seq,
            MAX_HANDOFF_TURNS as i64 * 2,
        )?;
        Ok(format_conversation_handoff(messages.iter().filter_map(
            |message| {
                let seq = message["seq"].as_i64()?;
                let speaker = match message["role"].as_str()? {
                    "user" => "User",
                    "assistant" => "Assistant",
                    _ => return None,
                };
                let text = message["content"].as_str()?.trim();
                (!text.is_empty()).then_some(((seq + 1) / 2, speaker, text))
            },
        )))
    })
    .await
    .map_err(bot_db_error)
}

pub(crate) fn collect_pinned_skill_events_from_db(
    db: &DeskDb,
    bot_id: &str,
    out: &mut Vec<Value>,
) {
    let Ok(skills) = db.list_bot_skills(bot_id) else {
        return;
    };
    for skill in skills {
        let Some(name) = skill
            .get("name")
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
            .or_else(|| skill.get("skillId").and_then(Value::as_str))
        else {
            continue;
        };
        push_activity_event(out, "skill", name, "활성 스킬");
    }
}

#[derive(Clone)]
struct BotUsageAttribution {
    session_id: String,
    project_id: Option<String>,
    thread_id_override: Option<String>,
    turn_id_override: Option<String>,
    role: String,
    source: String,
}

impl BotUsageAttribution {
    fn from_origin(bot_id: &str, origin: &BotChatOrigin) -> Self {
        match origin {
            BotChatOrigin::Direct => Self {
                session_id: format!("bot:{bot_id}"),
                project_id: None,
                thread_id_override: None,
                turn_id_override: None,
                role: "bot".to_string(),
                source: "bot".to_string(),
            },
            BotChatOrigin::Session {
                session_id,
                project_id,
                thread_id,
                turn_id,
                ..
            } => Self {
                session_id: session_id.clone(),
                project_id: project_id.clone(),
                thread_id_override: Some(thread_id.clone()),
                turn_id_override: Some(turn_id.clone()),
                role: format!("bot:{bot_id}"),
                source: "bot".to_string(),
            },
        }
    }

    fn resolve_target_ids(&self, pass_thread_id: &str, pass_turn_id: &str) -> (String, String) {
        let thread_id = self
            .thread_id_override
            .clone()
            .unwrap_or_else(|| pass_thread_id.to_string());
        let turn_id = match self.turn_id_override.as_deref() {
            Some(base) => {
                if let Some(suffix) = pass_turn_id.rsplit_once(':').and_then(|(_, s)| {
                    matches!(s, "pass1" | "pass2").then_some(s)
                }) {
                    format!("{base}:{suffix}")
                } else {
                    base.to_string()
                }
            }
            None => pass_turn_id.to_string(),
        };
        (thread_id, turn_id)
    }
}

struct BotCliTurn {
    db: Arc<DeskDb>,
    cli: ProviderCli,
    provider: String,
    account_id: Option<String>,
    model: Option<String>,
    agy_env: Option<std::collections::BTreeMap<String, String>>,
    context: Option<String>,
    instructions: Option<String>,
    skill_events: Vec<Value>,
    tool_profile: ToolProfile,
    trace: InvocationTrace,
    usage_attribution: BotUsageAttribution,
    pending_usage: std::sync::Mutex<Option<(String, String, UsageSnapshotSink)>>,
}

/// Builds a bot pass CLI invocation enforcing the given read-only `ToolProfile` and bot isolation flags.
pub fn build_bot_pass_invocation(
    provider: &str,
    prompt: &str,
    model: Option<&str>,
    agy_env: Option<&std::collections::BTreeMap<String, String>>,
    role_prompt: &str,
    handoff_context: Option<&str>,
    tool_profile: ToolProfile,
) -> CliInvocation {
    let effective_profile = match tool_profile {
        ToolProfile::ReadOnlyExplorer => ToolProfile::ReadOnlyExplorer,
        ToolProfile::NoTools | ToolProfile::WriteWorker => ToolProfile::NoTools,
    };
    let mut invocation = build_cli_turn_invocation(&CliTurnInvocationInput {
        provider,
        prompt,
        resume_token: None,
        model,
        effort: None,
        agy_env,
        role_prompt: Some(role_prompt),
        handoff_context,
        tool_profile: effective_profile,
    });
    match provider.trim().to_ascii_lowercase().as_str() {
        "codex" => {
            invocation.args.splice(
                invocation.args.len() - 1..invocation.args.len() - 1,
                CODEX_BOT_ISOLATION_ARGS.iter().map(|arg| (*arg).to_owned()),
            );
        }
        "claude" | "claude-code" => invocation.args.extend(
            CLAUDE_BOT_ISOLATION_ARGS
                .iter()
                .map(|arg| (*arg).to_owned()),
        ),
        _ => {}
    }
    invocation
}

impl BotCliTurn {
    async fn resolve_for_bot(
        runtime: &BotChatRuntime,
        bot: &Value,
        cwd: &std::path::Path,
        context: Option<String>,
        trace: InvocationTrace,
        origin: &BotChatOrigin,
    ) -> Result<Self, CliTurnError> {
        let bot_id = bot["botId"].as_str().expect("stored bot id").to_owned();
        let bot_id_for_db = bot_id.clone();
        let (provider, model, account_id, instructions, skill_events) =
            run_db(&runtime.db, move |db| {
                let (provider, model, account_id) = resolve_bot_provider(db, &bot_id_for_db)?;
                let mut skill_events = Vec::new();
                collect_pinned_skill_events_from_db(db, &bot_id_for_db, &mut skill_events);
                Ok((
                    provider,
                    model,
                    account_id,
                    db.get_bot_instructions_md(&bot_id_for_db)?,
                    skill_events,
                ))
            })
            .await
            .map_err(bot_db_error)?;
        let cli = ProviderCli::resolve(&runtime.state, &provider, &runtime.data_dir, cwd)?;
        let agy_env = if provider == "agy" {
            let home = resolve_user_home_dir(&runtime.data_dir);
            Some(
                resolve_agy_env_for_session(
                    &runtime.db,
                    &runtime.data_dir,
                    &home,
                    account_id.as_deref(),
                )
                .await,
            )
        } else {
            None
        };
        let usage_attribution = BotUsageAttribution::from_origin(&bot_id, origin);
        Ok(Self {
            db: Arc::clone(&runtime.db),
            cli,
            provider,
            account_id,
            model,
            agy_env,
            context,
            instructions,
            skill_events,
            tool_profile: tool_profile_for_bot(bot),
            trace,
            usage_attribution,
            pending_usage: std::sync::Mutex::new(None),
        })
    }

    async fn resolve(
        runtime: &BotChatRuntime,
        turn: &BotChatTurn,
        extra_context: Option<String>,
    ) -> Result<Self, CliTurnError> {
        let cwd = match &turn.origin {
            BotChatOrigin::Direct => runtime.data_dir.as_path(),
            BotChatOrigin::Session { cwd, .. } => cwd.as_path(),
        };
        let context = match (load_turn_context(runtime, turn).await?, extra_context) {
            (Some(prior), Some(extra)) => Some(format!("{prior}\n\n{extra}")),
            (None, Some(extra)) => Some(extra),
            (prior, None) => prior,
        };
        Self::resolve_for_bot(
            runtime,
            &turn.bot,
            cwd,
            context,
            turn.trace.clone(),
            &turn.origin,
        )
        .await
    }

    async fn persist_pass_usage(
        &self,
        pass_thread_id: &str,
        pass_turn_id: &str,
        snapshot: Option<&CliUsageSnapshot>,
    ) {
        if snapshot.is_none() {
            return;
        }
        let (thread_id, turn_id) = self
            .usage_attribution
            .resolve_target_ids(pass_thread_id, pass_turn_id);
        persist_usage_snapshot(
            &self.db,
            UsagePersistenceTarget {
                session_id: self.usage_attribution.session_id.clone(),
                turn_id,
                thread_id,
                project_id: self.usage_attribution.project_id.clone(),
                provider: self.provider.clone(),
                account_id: self.account_id.clone(),
                model: self.model.clone(),
                role: self.usage_attribution.role.clone(),
                source: self.usage_attribution.source.clone(),
                automation_id: None,
                codex_thread_id: None,
                codex_is_resumed: false,
            },
            snapshot,
        )
        .await;
    }

    async fn persist_pending_usage_on_interrupt(&self) {
        let pending = self
            .pending_usage
            .lock()
            .ok()
            .and_then(|mut g| g.take());
        if let Some((thread_id, turn_id, sink)) = pending {
            let last_usage = sink.lock().ok().and_then(|g| g.clone());
            self.persist_pass_usage(&thread_id, &turn_id, last_usage.as_ref())
                .await;
        }
    }

    async fn run_pass_with_profile(
        &self,
        usage_target: (&str, &str),
        prompt: &str,
        role_prompt: &str,
        tool_profile: ToolProfile,
        heartbeat_interval: Duration,
        on_progress: impl FnMut(CliProgressSignal),
    ) -> Result<(String, Vec<Value>), CliTurnError> {
        let (thread_id, turn_id) = usage_target;
        let invocation = build_bot_pass_invocation(
            &self.provider,
            prompt,
            self.model.as_deref(),
            self.agy_env.as_ref(),
            role_prompt,
            self.context.as_deref(),
            tool_profile,
        )
        .with_trace(&self.trace);
        let usage_sink: UsageSnapshotSink = Arc::new(std::sync::Mutex::new(None));
        if let Ok(mut guard) = self.pending_usage.lock() {
            *guard = Some((
                thread_id.to_string(),
                turn_id.to_string(),
                Arc::clone(&usage_sink),
            ));
        }
        let outcome = self
            .cli
            .run_with_progress_and_usage_sink(
                &self.provider,
                &invocation,
                heartbeat_interval,
                Some(Arc::clone(&usage_sink)),
                on_progress,
            )
            .await;
        if let Ok(mut guard) = self.pending_usage.lock() {
            *guard = None;
        }
        match outcome {
            Ok(output) => {
                self.persist_pass_usage(thread_id, turn_id, output.usage.as_ref())
                    .await;
                if output.machine_fallback || output.parsed.text.trim().is_empty() {
                    return Err(CliTurnError::new(
                        "empty_cli_response",
                        "모델이 답변을 반환하지 않았습니다.",
                    ));
                }
                Ok((output.parsed.text, output.parsed.tool_events))
            }
            Err(err) => {
                let fallback = err
                    .usage
                    .as_deref()
                    .cloned()
                    .or_else(|| usage_sink.lock().ok().and_then(|g| g.clone()));
                self.persist_pass_usage(thread_id, turn_id, fallback.as_ref())
                    .await;
                Err(err)
            }
        }
    }

    async fn run_pass(
        &self,
        thread_id: &str,
        turn_id: &str,
        prompt: &str,
        role_prompt: &str,
        heartbeat_interval: Duration,
        on_progress: impl FnMut(CliProgressSignal),
    ) -> Result<(String, Vec<Value>), CliTurnError> {
        self.run_pass_with_profile(
            (thread_id, turn_id),
            prompt,
            role_prompt,
            self.tool_profile,
            heartbeat_interval,
            on_progress,
        )
        .await
    }
}

fn sanitize_progress_display_name(raw: Option<&str>) -> String {
    raw.map(|name| name.replace(['\r', '\n'], " "))
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Bot".to_string())
}

pub(crate) fn bot_progress_label(display_name: &str, phase: &str) -> String {
    match phase {
        "pass1" => format!("{display_name} · 1단계: 4항목 분석 및 프롬프트 심화 중…"),
        "pass2" => format!("{display_name} · 2단계: 재작성된 프롬프트 자동 실행 중…"),
        _ => format!("{display_name} 응답 생성 중…"),
    }
}

fn emit_bot_progress(
    runtime: &BotChatRuntime,
    turn: &BotChatTurn,
    trace: &InvocationTrace,
    phase: &'static str,
    label: &str,
    signal: CliProgressSignal,
) {
    runtime.realtime.publish_ephemeral_event(
        "bot.chat.progress",
        Some(turn.bot_id().to_owned()),
        None,
        json!({
            "botId": turn.bot_id(),
            "conversationId": turn.conversation_id,
            "messageId": turn.message_id,
            "phase": phase,
            "label": label,
            "heartbeat": signal.heartbeat,
            "hasOutput": signal.has_output,
            "invocationId": trace.invocation_id,
            "parentInvocationId": trace.parent_invocation_id,
        }),
    );
    if let BotChatOrigin::Session {
        session_id,
        turn_id,
        ..
    } = &turn.origin
    {
        emit_turn_progress(
            &runtime.realtime,
            session_id,
            turn_id,
            label,
            Some(phase),
            signal,
            Some(trace),
        );
    }
}

/// Builds the bot system identity prompt for an explicit UTC date (day granularity for prompt-cache stability).
pub fn build_bot_identity_prompt_for_date(
    display_name: &str,
    role: &str,
    utc_date: chrono::NaiveDate,
) -> String {
    let date_line = format_utc_date_instruction(utc_date);
    format!("You are {display_name}. Your role is {role}.\n{RESPONSE_GUIDANCE}\n{date_line}")
}

pub(crate) fn build_bot_identity_prompt(display_name: &str, role: &str) -> String {
    build_bot_identity_prompt_for_date(display_name, role, chrono::Utc::now().date_naive())
}

pub(crate) fn build_deep_drill_pass1_role_prompt(
    identity: &str,
    custom_instructions: Option<&str>,
) -> String {
    match custom_instructions.map(str::trim).filter(|s| !s.is_empty()) {
        Some(instructions) => format!(
            "{identity}\n\n{instructions}\n\n{DEEP_DRILL_PASS1_BOUNDARY}\nEmit the final rewritten prompt inside <rewritten_prompt>...</rewritten_prompt> tags."
        ),
        None => format!("{identity}\n\n{DEEP_DRILL_PASS1_PROMPT}"),
    }
}

fn build_deep_drill_pass2_role_prompt(identity: &str) -> String {
    format!("{identity}\n\n{DEEP_DRILL_PASS2_BOUNDARY}")
}

async fn run_cancellable_pass<T>(
    runtime: &BotChatRuntime,
    estop_epoch: i64,
    targets: Vec<(String, Value)>,
    cancel: Option<&mut oneshot::Receiver<()>>,
    cli_pass: impl Future<Output = Result<T, CliTurnError>>,
) -> Result<T, CliTurnError> {
    check_bots_active(runtime, estop_epoch, &targets).await?;
    let cancelled = async {
        if let Some(receiver) = cancel {
            let _ = receiver.await;
        } else {
            pending::<()>().await;
        }
    };
    tokio::select! {
        biased;
        _ = cancelled => Err(CliTurnError::new("turn_cancelled", "봇 실행이 취소되었습니다.")),
        error = wait_for_bots_stop(runtime, estop_epoch, targets) => Err(error),
        result = cli_pass => result,
    }
}

async fn run_pass<T>(
    runtime: &BotChatRuntime,
    turn: &BotChatTurn,
    cancel: Option<&mut oneshot::Receiver<()>>,
    cli_pass: impl Future<Output = Result<T, CliTurnError>>,
) -> Result<T, CliTurnError> {
    let targets = vec![(turn.bot_id().to_owned(), turn.bot["policyEpoch"].clone())];
    run_cancellable_pass(runtime, turn.estop_epoch, targets, cancel, cli_pass).await
}

fn combine_passes(pass1: &str, pass2: &str) -> String {
    format!(
        "### 1단계 · 심화 분석 및 재작성 프롬프트\n{pass1}\n\n---\n\n### 2단계 · 자동 실행 결과\n{pass2}"
    )
}

async fn run_delegated_bot_turn(
    runtime: &BotChatRuntime,
    host_turn: &BotChatTurn,
    mentioned_bot: &Value,
    task: &str,
    mut cancel: Option<&mut oneshot::Receiver<()>>,
) -> Result<(String, Vec<Value>), CliTurnError> {
    let mentioned_id = mentioned_bot["botId"]
        .as_str()
        .expect("stored mentioned bot id")
        .to_owned();
    let targets = vec![
        (
            host_turn.bot_id().to_owned(),
            host_turn.bot["policyEpoch"].clone(),
        ),
        (mentioned_id, mentioned_bot["policyEpoch"].clone()),
    ];
    check_bots_active(runtime, host_turn.estop_epoch, &targets).await?;
    let trace = InvocationTrace::child(host_turn.trace.invocation_id.clone());
    let cli = BotCliTurn::resolve_for_bot(
        runtime,
        mentioned_bot,
        runtime.data_dir.as_path(),
        None,
        trace.clone(),
        &BotChatOrigin::Direct,
    )
    .await?;
    let mut delegated_events = Vec::new();
    merge_activity_events(&mut delegated_events, &cli.skill_events);
    let display_name = sanitize_progress_display_name(mentioned_bot["displayName"].as_str());
    let role = mentioned_bot["role"].as_str().unwrap_or("assistant");
    let identity = build_bot_identity_prompt(&display_name, role);
    let heartbeat_interval = runtime.state.progress_heartbeat_interval();

    let delegated_turn_base = format!("{}:delegated:{}", host_turn.message_id, trace.invocation_id);

    if !is_deep_drill_bot(mentioned_bot) {
        let instructions = cli.instructions.as_deref().unwrap_or_default();
        let role_prompt = format!("{identity}\n\n{instructions}");
        let single_label = bot_progress_label(&display_name, "single");
        emit_bot_progress(
            runtime,
            host_turn,
            &trace,
            "single",
            &single_label,
            CliProgressSignal::PHASE_START,
        );
        let (raw, events) = match run_cancellable_pass(
            runtime,
            host_turn.estop_epoch,
            targets,
            cancel,
            cli.run_pass(
                &host_turn.conversation_id,
                &delegated_turn_base,
                task,
                &role_prompt,
                heartbeat_interval,
                |signal| {
                    emit_bot_progress(runtime, host_turn, &trace, "single", &single_label, signal);
                },
            ),
        )
        .await
        {
            Ok(res) => res,
            Err(err) => {
                cli.persist_pending_usage_on_interrupt().await;
                return Err(err);
            }
        };
        merge_activity_events(&mut delegated_events, &events);
        return Ok((
            redact_bot_response(&strip_rewritten_prompt_tags(&raw)),
            delegated_events,
        ));
    }

    let pass1_label = bot_progress_label(&display_name, "pass1");
    emit_bot_progress(
        runtime,
        host_turn,
        &trace,
        "pass1",
        &pass1_label,
        CliProgressSignal::PHASE_START,
    );
    let rewrite_prompt =
        build_deep_drill_pass1_role_prompt(&identity, cli.instructions.as_deref());
    let pass1_turn_id = format!("{delegated_turn_base}:pass1");
    let (raw_analysis, pass1_events) = match run_cancellable_pass(
        runtime,
        host_turn.estop_epoch,
        targets.clone(),
        cancel.as_deref_mut(),
        cli.run_pass_with_profile(
            (&host_turn.conversation_id, &pass1_turn_id),
            task,
            &rewrite_prompt,
            ToolProfile::NoTools,
            heartbeat_interval,
            |signal| {
                emit_bot_progress(runtime, host_turn, &trace, "pass1", &pass1_label, signal);
            },
        ),
    )
    .await
    {
        Ok(res) => res,
        Err(err) => {
            cli.persist_pending_usage_on_interrupt().await;
            return Err(err);
        }
    };
    merge_activity_events(&mut delegated_events, &pass1_events);
    let extracted = strip_rewritten_prompt_tags(&extract_rewritten_prompt(&raw_analysis));
    let rewritten = redact_bot_response(if extracted.is_empty() {
        task
    } else {
        &extracted
    });

    let pass2_label = bot_progress_label(&display_name, "pass2");
    emit_bot_progress(
        runtime,
        host_turn,
        &trace,
        "pass2",
        &pass2_label,
        CliProgressSignal::PHASE_START,
    );
    let pass2_role_prompt = build_deep_drill_pass2_role_prompt(&identity);
    let pass2_turn_id = format!("{delegated_turn_base}:pass2");
    let (raw_result, pass2_events) = match run_cancellable_pass(
        runtime,
        host_turn.estop_epoch,
        targets,
        cancel,
        cli.run_pass(
            &host_turn.conversation_id,
            &pass2_turn_id,
            &rewritten,
            &pass2_role_prompt,
            heartbeat_interval,
            |signal| {
                emit_bot_progress(runtime, host_turn, &trace, "pass2", &pass2_label, signal);
            },
        ),
    )
    .await
    {
        Ok(res) => res,
        Err(err) => {
            cli.persist_pending_usage_on_interrupt().await;
            return Err(err);
        }
    };
    merge_activity_events(&mut delegated_events, &pass2_events);
    Ok((
        redact_bot_response(&strip_rewritten_prompt_tags(&raw_result)),
        delegated_events,
    ))
}

fn find_direct_delegation_target<'a>(
    turn: &'a BotChatTurn,
    host_instructions: Option<&str>,
    bots: &'a [Value],
) -> Result<Option<(&'a Value, String)>, CliTurnError> {
    let host_id = turn.bot_id();
    let mut sources: Vec<(&str, Option<String>)> = vec![(turn.prompt.as_str(), None)];
    if let Some(instructions) = host_instructions.map(str::trim).filter(|s| !s.is_empty()) {
        sources.push((instructions, Some(turn.prompt.clone())));
    }
    if let Some(role) = turn.bot["role"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        sources.push((role, Some(turn.prompt.clone())));
    }

    for (source, override_task) in sources {
        if !source.contains('@') {
            continue;
        }
        if let Some((mentioned, parsed_task)) = resolve_mentioned_bot(source, bots) {
            if mentioned["botId"].as_str() != Some(host_id) {
                let task = override_task.unwrap_or(parsed_task);
                return Ok(Some((mentioned, task)));
            }
        } else if mentions_estopped_bot(source, bots) {
            return Err(CliTurnError::new(
                "estop_active",
                "Desk emergency stop is active",
            ));
        }
    }
    Ok(None)
}

async fn resolve_direct_delegation_context(
    runtime: &BotChatRuntime,
    turn: &BotChatTurn,
    cancel: Option<&mut oneshot::Receiver<()>>,
) -> Result<(Option<String>, Vec<Value>), CliTurnError> {
    if !matches!(turn.origin, BotChatOrigin::Direct) {
        return Ok((None, Vec::new()));
    }
    let host_id = turn.bot_id().to_owned();
    let host_instructions = run_db(&runtime.db, move |db| db.get_bot_instructions_md(&host_id))
        .await
        .map_err(bot_db_error)?;
    let has_any_at = turn.prompt.contains('@')
        || host_instructions.as_deref().is_some_and(|s| s.contains('@'))
        || turn.bot["role"].as_str().is_some_and(|s| s.contains('@'));
    if !has_any_at {
        return Ok((None, Vec::new()));
    }
    let bots = run_db(&runtime.db, DeskDb::list_bots)
        .await
        .map_err(bot_db_error)?;
    let Some((mentioned, task)) =
        find_direct_delegation_target(turn, host_instructions.as_deref(), &bots)?
    else {
        return Ok((None, Vec::new()));
    };
    let mentioned_name = sanitize_progress_display_name(mentioned["displayName"].as_str());
    let (delegated_output, delegated_events) =
        run_delegated_bot_turn(runtime, turn, mentioned, &task, cancel).await?;
    let mut activity = Vec::new();
    push_activity_event(&mut activity, "bot", &mentioned_name, "협업 분석");
    merge_activity_events(&mut activity, &delegated_events);
    Ok((
        Some(format!(
            "[협업 봇 @{mentioned_name} 분석 결과]\n{delegated_output}"
        )),
        activity,
    ))
}

async fn run_bot_passes(
    runtime: &BotChatRuntime,
    turn: &BotChatTurn,
    mut cancel: Option<&mut oneshot::Receiver<()>>,
    pass1: &mut Option<String>,
    tool_events: &mut Vec<Value>,
) -> Result<String, CliTurnError> {
    check_bot_active(runtime, turn).await?;
    let (delegation_context, delegation_events) =
        resolve_direct_delegation_context(runtime, turn, cancel.as_deref_mut()).await?;
    merge_activity_events(tool_events, &delegation_events);
    check_bot_active(runtime, turn).await?;
    let cli = BotCliTurn::resolve(runtime, turn, delegation_context).await?;
    merge_activity_events(tool_events, &cli.skill_events);
    let display_name = sanitize_progress_display_name(turn.bot["displayName"].as_str());
    let role = turn.bot["role"].as_str().unwrap_or("assistant");
    let identity = build_bot_identity_prompt(&display_name, role);
    let heartbeat_interval = runtime.state.progress_heartbeat_interval();
    if !turn.is_deep_drill() {
        let instructions = cli.instructions.as_deref().unwrap_or_default();
        let role_prompt = format!("{identity}\n\n{instructions}");
        let single_label = bot_progress_label(&display_name, "single");
        emit_bot_progress(
            runtime,
            turn,
            &turn.trace,
            "single",
            &single_label,
            CliProgressSignal::PHASE_START,
        );
        let (text, single_events) = match run_pass(
            runtime,
            turn,
            cancel,
            cli.run_pass(
                &turn.conversation_id,
                &turn.message_id,
                &turn.prompt,
                &role_prompt,
                heartbeat_interval,
                |signal| {
                    emit_bot_progress(
                        runtime,
                        turn,
                        &turn.trace,
                        "single",
                        &single_label,
                        signal,
                    );
                },
            ),
        )
        .await
        {
            Ok(res) => res,
            Err(err) => {
                cli.persist_pending_usage_on_interrupt().await;
                return Err(err);
            }
        };
        merge_activity_events(tool_events, &single_events);
        return Ok(redact_bot_response(&text));
    }

    publish_phase(runtime, turn, "pass1", PASS1_PENDING.to_string()).await?;
    let pass1_label = bot_progress_label(&display_name, "pass1");
    emit_bot_progress(
        runtime,
        turn,
        &turn.trace,
        "pass1",
        &pass1_label,
        CliProgressSignal::PHASE_START,
    );
    let rewrite_prompt =
        build_deep_drill_pass1_role_prompt(&identity, cli.instructions.as_deref());
    let pass1_turn_id = format!("{}:pass1", turn.message_id);
    let (analysis, pass1_events) = match run_pass(
        runtime,
        turn,
        cancel.as_deref_mut(),
        cli.run_pass(
            &turn.conversation_id,
            &pass1_turn_id,
            &turn.prompt,
            &rewrite_prompt,
            heartbeat_interval,
            |signal| {
                emit_bot_progress(runtime, turn, &turn.trace, "pass1", &pass1_label, signal);
            },
        ),
    )
    .await
    {
        Ok(res) => res,
        Err(err) => {
            cli.persist_pending_usage_on_interrupt().await;
            return Err(err);
        }
    };
    merge_activity_events(tool_events, &pass1_events);
    let (rewritten, analysis) = prepare_rewrite(&analysis);
    *pass1 = Some(analysis);
    let analysis = pass1.as_deref().expect("completed rewrite");
    publish_phase(runtime, turn, "pass2", combine_passes(analysis, "실행 중…")).await?;
    let pass2_label = bot_progress_label(&display_name, "pass2");
    emit_bot_progress(
        runtime,
        turn,
        &turn.trace,
        "pass2",
        &pass2_label,
        CliProgressSignal::PHASE_START,
    );
    let pass2_role_prompt = build_deep_drill_pass2_role_prompt(&identity);
    let pass2_turn_id = format!("{}:pass2", turn.message_id);
    let (result, pass2_events) = match run_pass(
        runtime,
        turn,
        cancel,
        cli.run_pass(
            &turn.conversation_id,
            &pass2_turn_id,
            &rewritten,
            &pass2_role_prompt,
            heartbeat_interval,
            |signal| {
                emit_bot_progress(runtime, turn, &turn.trace, "pass2", &pass2_label, signal);
            },
        ),
    )
    .await
    {
        Ok(res) => res,
        Err(err) => {
            cli.persist_pending_usage_on_interrupt().await;
            return Err(err);
        }
    };
    merge_activity_events(tool_events, &pass2_events);
    Ok(combine_passes(analysis, &redact_bot_response(&result)))
}

fn prepare_rewrite(raw_analysis: &str) -> (String, String) {
    (
        redact_bot_response(&extract_rewritten_prompt(raw_analysis)),
        redact_bot_response(raw_analysis),
    )
}

fn redact_bot_response(text: &str) -> String {
    if inspect_chat_markdown_for_persistence(text) == SecretVerdict::Clean {
        return text.to_owned();
    }
    let redacted = redact_sensitive_text_untruncated(text);
    if inspect_chat_markdown_for_persistence(&redacted) == SecretVerdict::Clean {
        return redacted;
    }
    redacted_marker(text)
}

fn sanitize_cli_failure(message: &str) -> String {
    if message.contains(['{', '[']) || serde_json::from_str::<Value>(message).is_ok() {
        return "모델 제공자 CLI 실행 중 오류가 발생했습니다.".to_string();
    }
    redact_sensitive_text_untruncated(message)
}

async fn acquire_bot_turn_permit(
    runtime: &BotChatRuntime,
    turn: &BotChatTurn,
    cancel: Option<&mut oneshot::Receiver<()>>,
    semaphore: &Arc<Semaphore>,
) -> Result<OwnedSemaphorePermit, CliTurnError> {
    check_bot_active(runtime, turn).await?;
    let cancelled = async {
        if let Some(receiver) = cancel {
            let _ = receiver.await;
        } else {
            pending::<()>().await;
        }
    };
    tokio::select! {
        biased;
        _ = cancelled => Err(CliTurnError::new("turn_cancelled", "봇 실행이 취소되었습니다.")),
        error = wait_for_bot_stop(runtime, turn) => Err(error),
        permit = Arc::clone(semaphore).acquire_owned() => permit.map_err(|_| {
            CliTurnError::new("bot_concurrency_closed", "봇 실행 대기열이 닫혔습니다.")
        }),
    }
}

pub(crate) async fn execute_bot_turn_with_semaphore(
    runtime: &BotChatRuntime,
    turn: &BotChatTurn,
    mut cancel: Option<&mut oneshot::Receiver<()>>,
    semaphore: Arc<Semaphore>,
) -> Result<String, CliTurnError> {
    let mut pass1 = None;
    let mut tool_events = Vec::new();
    let mut result: Result<_, CliTurnError> = async {
        let _permit =
            acquire_bot_turn_permit(runtime, turn, cancel.as_deref_mut(), &semaphore).await?;
        let text = run_bot_passes(runtime, turn, cancel, &mut pass1, &mut tool_events).await?;
        check_bot_active(runtime, turn).await?;
        publish_phase_with_tool_events(runtime, turn, "done", text.clone(), tool_events).await?;
        Ok(text)
    }
    .await;
    if let Err(error) = &mut result {
        error.message = sanitize_cli_failure(&error.message);
        let message = &error.message;
        let content = pass1.as_deref().map_or_else(
            || format!("실행 실패 · {message}"),
            |analysis| combine_passes(analysis, &format!("실행 실패 · {message}")),
        );
        let persisted = match publish_phase(runtime, turn, "failed", content).await {
            Err(error)
                if matches!(
                    error.code,
                    "secret_detected" | "secret_inspection_indeterminate"
                ) =>
            {
                publish_phase(
                    runtime,
                    turn,
                    "failed",
                    "실행 실패 · 결과를 안전하게 저장할 수 없습니다.".to_string(),
                )
                .await
            }
            other => other,
        };
        if let Err(error) = persisted {
            eprintln!("Failed to record bot chat failure: {}", error.code);
        }
    }
    result
}

pub(crate) async fn execute_bot_turn(
    runtime: &BotChatRuntime,
    turn: &BotChatTurn,
    cancel: Option<&mut oneshot::Receiver<()>>,
) -> Result<String, CliTurnError> {
    execute_bot_turn_with_semaphore(runtime, turn, cancel, shared_bot_turn_semaphore()).await
}

pub(crate) fn spawn_bot_chat_turn(runtime: BotChatRuntime, turn: BotChatTurn) {
    let semaphore = shared_bot_turn_semaphore();
    tokio::spawn(async move {
        let _ = execute_bot_turn_with_semaphore(&runtime, &turn, None, semaphore).await;
    });
}

#[cfg(test)]
mod tests {
    use std::fs;

    use serde_json::json;

    use super::*;

    #[test]
    fn rewritten_prompt_prioritizes_nonempty_tags_then_the_last_complete_fence() {
        assert_eq!(
            extract_rewritten_prompt(
                "notes <rewritten_prompt> </rewritten_prompt><rewritten_prompt>\n한글 작업\n</rewritten_prompt>\n```\nother\n```"
            ),
            "한글 작업"
        );
        assert_eq!(
            extract_rewritten_prompt(
                "notes\n```\nfirst\n```\n```markdown\nlast\n```\n```unfinished"
            ),
            "last"
        );
        assert_eq!(
            extract_rewritten_prompt("notes ```inline prompt```"),
            "inline prompt"
        );
        assert_eq!(
            extract_rewritten_prompt("  plain without tags  "),
            "plain without tags"
        );
        assert_eq!(
            extract_rewritten_prompt(" notes\n```\n  \n``` "),
            "notes\n```\n  \n```"
        );
    }

    #[test]
    fn mentions_require_boundaries_and_choose_the_longest_matching_name() {
        let short = json!({"botId": "1", "state": "active", "slug": "deep", "displayName": "딥"});
        let drill = json!({"botId": "2", "state": "active", "slug": "deep-drill", "displayName": "딥 드릴"});
        let archived = json!({"botId": "3", "state": "archived", "slug": "archived", "displayName": "Archived"});
        let paused =
            json!({"botId": "4", "state": "paused", "slug": "paused", "displayName": "Paused"});
        let bots = [short, drill, archived, paused];

        assert_eq!(
            resolve_mentioned_bot("먼저 @딥 드릴 조사해 줘", &bots),
            Some((&bots[1], "먼저 조사해 줘".to_string()))
        );
        assert_eq!(
            resolve_mentioned_bot("@deep-drill: 원자료 확인", &bots),
            Some((&bots[1], ": 원자료 확인".to_string()))
        );
        assert_eq!(
            resolve_mentioned_bot("@deep-drill", &bots),
            Some((&bots[1], "@deep-drill".to_string()))
        );
        assert_eq!(
            resolve_mentioned_bot("@deep-drill—원자료 확인", &bots),
            Some((&bots[1], "—원자료 확인".to_string()))
        );
        for unmatched in [
            "user@deep-drill.com",
            "user@example.com",
            "(@deep-drill",
            "@deep-driller",
            "@deep-drill_test",
            "@archived",
            "@paused",
        ] {
            assert_eq!(resolve_mentioned_bot(unmatched, &bots), None, "{unmatched}");
        }
    }

    #[test]
    fn embedded_json_is_preserved_in_the_extracted_prompt_and_both_displayed_passes() {
        let output = "Analysis with {\"count\":2}.\n<rewritten_prompt>Verify {\"count\":2} against the source.</rewritten_prompt>";
        let (rewrite, stored_analysis) = prepare_rewrite(output);
        assert_eq!(rewrite, r#"Verify {"count":2} against the source."#);
        assert_eq!(stored_analysis, output);
        let answer = "Validated {\"count\":2} records.";
        let stored_answer = redact_bot_response(answer);
        assert_eq!(stored_answer, answer);
        let combined = combine_passes(&stored_analysis, &stored_answer);
        assert_eq!(
            inspect_chat_markdown_for_persistence(&combined),
            SecretVerdict::Clean
        );
    }

    #[test]
    fn cli_failure_drops_machine_diagnostics_and_redacts_human_text() {
        let raw = r#"CLI exited with [{"type":"error","message":"machine-only"},{"code":"other"}]"#;
        assert!(!sanitize_cli_failure(raw).contains("machine-only"));
        assert!(
            !sanitize_cli_failure("request failed: Bearer synthetic-handoff-secret")
                .contains("synthetic-handoff-secret")
        );
        assert_eq!(
            sanitize_cli_failure("Daily quota exhausted"),
            "Daily quota exhausted"
        );
    }

    #[test]
    fn provider_resolution_keeps_explicit_enabled_preferences_and_skips_disabled_providers() {
        let dir = std::env::temp_dir().join(format!("bot-provider-{}", uuid::Uuid::new_v4()));
        let migrations =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle");
        let db = DeskDb::open(&dir.join("test.sqlite"), Some(&migrations)).expect("database");
        db.create_bot(&json!({"botId": "drill"})).expect("bot");
        assert_eq!(
            resolve_bot_provider(&db, "drill").ok(),
            Some(("codex".to_string(), None, None))
        );

        assert_eq!(
            db.get_bot_execution_mode("drill").expect("mode"),
            "single_pass"
        );
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO desk_flags (key, value, updated_at) VALUES ('bot_pref:drill', ?1, 0)",
                [r#"{"harness":"agy","model":"legacy-model"}"#],
            )?;
            Ok(())
        })
        .expect("legacy preference");
        assert_eq!(
            resolve_bot_provider(&db, "drill").ok(),
            Some(("agy".to_string(), Some("legacy-model".to_string()), None))
        );
        db.update_bot("drill", &json!({"agentHarness": null, "model": null}))
            .expect("clear legacy preference");
        assert!(
            db.get_bot_provider_preference("drill")
                .expect("preference")
                .is_none()
        );

        db.update_bot(
            "drill",
            &json!({"agentHarness": "claude-code", "model": "chosen-model"}),
        )
        .expect("provider preference");
        assert_eq!(
            resolve_bot_provider(&db, "drill").ok(),
            Some(("claude".to_string(), Some("chosen-model".to_string()), None))
        );

        db.patch_settings_json(
            &dir,
            &json!({"providers": {"disabled": ["claude", "codex"]}}),
        )
        .expect("disable providers");
        assert_eq!(
            resolve_bot_provider(&db, "drill").ok(),
            Some(("agy".to_string(), None, None))
        );

        db.patch_settings_json(
            &dir,
            &json!({"providers": {"disabled": ["claude", "codex", "agy"]}}),
        )
        .expect("disable all bot providers");
        assert!(matches!(
            resolve_bot_provider(&db, "drill"),
            Err(DbError::Conflict {
                code: "provider_disabled",
                ..
            })
        ));
        drop(db);
        fs::remove_dir_all(dir).expect("cleanup");
    }

    #[test]
    fn prompt_guidance_enforces_agentflow_naming_and_read_only_execution_boundary() {
        let identity = build_bot_identity_prompt("딥 드릴", "analyst");
        let default_pass1 = build_deep_drill_pass1_role_prompt(&identity, None);
        let custom_pass1 = build_deep_drill_pass1_role_prompt(
            &identity,
            Some("# Custom domain instructions"),
        );
        let pass2 = build_deep_drill_pass2_role_prompt(&identity);

        for prompt in [&identity, &default_pass1, &custom_pass1, &pass2] {
            assert!(prompt.contains("Refer to AgentFlow only as AgentFlow"));
            assert!(prompt.contains("bots, workflows, and sessions"));
            assert!(prompt.contains("ego-browser"));
            assert!(prompt.contains("Never invoke external browsers"));
            for banned in ["Orca", "OpenBot", "CodeDen", "Ego"] {
                assert!(
                    prompt.contains(banned),
                    "expected explicit negative guardrail for {banned}"
                );
            }
            assert!(prompt.contains("Never mention or recommend external orchestrator"));
        }

        for boundary in [
            RESPONSE_GUIDANCE,
            DEEP_DRILL_PASS1_PROMPT,
            DEEP_DRILL_PASS1_BOUNDARY,
            DEEP_DRILL_PASS2_BOUNDARY,
        ] {
            assert!(boundary.contains("ego-browser"));
            assert!(boundary.contains("external browsers"));
            for banned in ["Orca", "OpenBot", "CodeDen", "Ego"] {
                assert!(
                    boundary.contains(banned),
                    "expected explicit boundary prohibition for {banned}"
                );
            }
        }

        for pass1_prompt in [&default_pass1, &custom_pass1] {
            assert!(pass1_prompt.contains("<rewritten_prompt>"));
            assert!(pass1_prompt.contains("read-only"));
            assert!(pass1_prompt.contains("Desktop/GUI"));
            assert!(pass1_prompt.contains("self-contained deliverable"));
        }
        assert!(custom_pass1.contains("# Custom domain instructions"));
        assert!(default_pass1.contains(DEEP_DRILL_PASS1_PROMPT));
        assert!(pass2.contains("read-only"));
        assert!(pass2.contains("Desktop/GUI"));
    }

    #[test]
    fn bot_cli_invocations_enforce_isolation_flags_for_codex_claude_and_agy() {
        let codex = build_bot_pass_invocation(
            "codex",
            "audit ledger",
            Some("gpt-5.4"),
            None,
            "role instructions",
            None,
            ToolProfile::NoTools,
        );
        assert_eq!(
            codex.args,
            vec![
                "exec",
                "--json",
                "--skip-git-repo-check",
                "--disable",
                "browser_use",
                "--disable",
                "browser_use_external",
                "--disable",
                "browser_use_full_cdp_access",
                "--disable",
                "in_app_browser",
                "--disable",
                "computer_use",
                "--disable",
                "plugins",
                "--disable",
                "remote_plugin",
                "--disable",
                "apps",
                "--disable",
                "skill_search",
                "--disable",
                "skill_mcp_dependency_install",
                "--enable",
                "skip_host_skill_discovery",
                "-c",
                "mcp_servers={}",
                "-c",
                "plugins={}",
                "-c",
                r#"skills.config=[{name="ego-browser",enabled=false},{name="orchestration",enabled=false},{name="herdr",enabled=false}]"#,
                "-m",
                "gpt-5.4",
                "--sandbox",
                "read-only",
                "--ephemeral",
                "--ignore-user-config",
                "--ignore-rules",
                "--disable",
                "hooks",
                "-c",
                "approval_policy=\"never\"",
                "-c",
                "skills.bundled.enabled=false",
                "--",
                "[Role & Workspace Context]\nrole instructions\n\n[User Message]\naudit ledger",
            ]
        );
        assert_eq!(
            codex.args.iter().filter(|arg| *arg == "mcp_servers={}").count(),
            1
        );

        let claude = build_bot_pass_invocation(
            "claude",
            "audit ledger",
            Some("opus"),
            None,
            "role instructions",
            None,
            ToolProfile::NoTools,
        );
        assert_eq!(
            claude.args,
            vec![
                "-p",
                "audit ledger",
                "--output-format",
                "json",
                "--strict-mcp-config",
                "--disable-slash-commands",
                "--no-chrome",
                "--append-system-prompt",
                "role instructions",
                "--model",
                "opus",
                "--tools",
                "",
                "--setting-sources",
                "",
                "--no-session-persistence",
            ]
        );
        assert_eq!(
            claude
                .args
                .iter()
                .filter(|arg| *arg == "--strict-mcp-config")
                .count(),
            1
        );

        let agy = build_bot_pass_invocation(
            "agy",
            "audit ledger",
            Some("gemini-4-neon"),
            None,
            "role instructions",
            None,
            ToolProfile::NoTools,
        );
        assert_eq!(
            agy.args,
            vec![
                "-p",
                "[Role & Workspace Context]\nrole instructions\n\n[User Message]\naudit ledger",
                "--output-format",
                "json",
                "--disable-slash-commands",
                "--model",
                "gemini-4-neon",
                "--mode",
                "plan",
                "--sandbox",
            ]
        );
        assert_eq!(
            agy.args
                .iter()
                .filter(|arg| *arg == "--disable-slash-commands")
                .count(),
            1
        );
    }

    #[test]
    fn mentions_disambiguate_numbered_duplicate_bots() {
        let bot1 = json!({"botId": "b1", "state": "active", "slug": "deep-drill", "displayName": "딥 드릴"});
        let bot2 = json!({"botId": "b2", "state": "active", "slug": "deep-drill-2", "displayName": "딥 드릴 2"});
        let bot10 = json!({"botId": "b10", "state": "active", "slug": "deep-drill-10", "displayName": "딥 드릴 10"});
        let bots = [bot1, bot2, bot10];

        assert_eq!(
            resolve_mentioned_bot("@딥 드릴 2 조사해 줘", &bots),
            Some((&bots[1], "조사해 줘".to_string()))
        );
        assert_eq!(
            resolve_mentioned_bot("@deep-drill-2 조사해 줘", &bots),
            Some((&bots[1], "조사해 줘".to_string()))
        );
        assert_eq!(
            resolve_mentioned_bot("@딥 드릴 2: 원자료 확인", &bots),
            Some((&bots[1], ": 원자료 확인".to_string()))
        );
        assert_eq!(
            resolve_mentioned_bot("@딥 드릴 10 분석", &bots),
            Some((&bots[2], "분석".to_string()))
        );
        assert_eq!(
            resolve_mentioned_bot("@딥 드릴 조사해 줘", &bots),
            Some((&bots[0], "조사해 줘".to_string()))
        );
        assert_eq!(
            resolve_mentioned_bot("@deep-drill 조사해 줘", &bots),
            Some((&bots[0], "조사해 줘".to_string()))
        );
        assert_eq!(
            resolve_mentioned_bot("@deep-drill-20 조사해 줘", &bots),
            None
        );
    }

    #[test]
    fn bot_tool_profile_maps_explorer_and_clamps_write_worker_to_no_tools() {
        assert_eq!(
            tool_profile_for_bot(&json!({"role": "assistant"})),
            ToolProfile::NoTools
        );
        assert_eq!(
            tool_profile_for_bot(&json!({"role": "explorer"})),
            ToolProfile::ReadOnlyExplorer
        );
        assert_eq!(
            tool_profile_for_bot(&json!({"role": "researcher"})),
            ToolProfile::ReadOnlyExplorer
        );
        assert_eq!(
            tool_profile_for_bot(&json!({"role": "assistant", "toolProfile": "read_only_explorer"})),
            ToolProfile::ReadOnlyExplorer
        );
        assert_eq!(
            tool_profile_for_bot(&json!({"role": "explorer", "toolProfile": "write_worker"})),
            ToolProfile::NoTools
        );

        let claude_ro = build_bot_pass_invocation(
            "claude",
            "find callers",
            Some("sonnet"),
            None,
            "explorer role",
            None,
            ToolProfile::ReadOnlyExplorer,
        );
        assert!(
            claude_ro
                .args
                .windows(2)
                .any(|w| w == ["--tools", "Read,Grep,Glob"])
        );
        let claude_clamped = build_bot_pass_invocation(
            "claude",
            "attempt write",
            Some("sonnet"),
            None,
            "bot role",
            None,
            ToolProfile::WriteWorker,
        );
        assert!(claude_clamped.args.windows(2).any(|w| w == ["--tools", ""]));
    }

    #[test]
    fn bot_identity_prompt_injects_day_granular_utc_date_after_static_prefix() {
        let day1 = chrono::NaiveDate::from_ymd_opt(2026, 11, 29).expect("date");
        let day2 = chrono::NaiveDate::from_ymd_opt(2026, 11, 30).expect("date");
        let p1a = build_bot_identity_prompt_for_date("Explorer", "explorer", day1);
        let p1b = build_bot_identity_prompt_for_date("Explorer", "explorer", day1);
        let p2 = build_bot_identity_prompt_for_date("Explorer", "explorer", day2);
        assert_eq!(p1a, p1b);
        assert!(p1a.ends_with("Current UTC date: 2026-11-29."));
        assert!(p2.ends_with("Current UTC date: 2026-11-30."));
        assert_eq!(
            p1a.strip_suffix("Current UTC date: 2026-11-29."),
            p2.strip_suffix("Current UTC date: 2026-11-30.")
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn bot_turn_semaphore_enforces_backpressure_and_bounds_concurrency() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("bot-sem-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("temp dir");
        let migrations =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle");
        let db = Arc::new(DeskDb::open(&dir.join("test.sqlite"), Some(&migrations)).expect("db"));
        let state = Arc::new(Batch3State::default());
        let realtime = Arc::new(Batch4State::default());

        let active_dir = dir.join("active");
        let peak_file = dir.join("peak.txt");
        fs::create_dir_all(&active_dir).expect("active dir");
        let cli = dir.join("slow-bot-cli.sh");
        fs::write(
            &cli,
            format!(
                "#!/bin/sh\n\
set -eu\n\
slot=\"{}/$$\"\n\
touch \"$slot\"\n\
count=$(ls -1 \"{}\" | wc -l | tr -d ' ')\n\
printf '%s\\n' \"$count\" >> \"{}\"\n\
/bin/sleep 0.12\n\
rm -f \"$slot\"\n\
printf '%s\\n' '{{\"thread_id\":\"bot-sem\",\"last_agent_message\":\"sem ok\"}}'\n",
                active_dir.display(),
                active_dir.display(),
                peak_file.display()
            ),
        )
        .expect("write cli");
        fs::set_permissions(&cli, fs::Permissions::from_mode(0o755)).expect("chmod cli");
        *state.test_provider_bin.lock().expect("lock") = Some(cli);

        let semaphore = Arc::new(Semaphore::new(2));
        let mut handles = Vec::new();
        for idx in 0..5 {
            let bot_id = format!("sem-bot-{idx}");
            db.create_bot(&json!({
                "botId": bot_id,
                "slug": format!("sem-bot-{idx}"),
                "displayName": format!("Sem Bot {idx}"),
                "agentHarness": "codex",
            }))
            .expect("create bot");
            let (_, turn) = prepare_bot_chat_turn(
                &db,
                &bot_id,
                &json!({"content": format!("task-{idx}")}),
                BotChatOrigin::Direct,
            )
            .expect("prepare turn");
            let turn = turn.expect("turn");
            let runtime = BotChatRuntime {
                db: Arc::clone(&db),
                state: Arc::clone(&state),
                realtime: Arc::clone(&realtime),
                data_dir: dir.clone(),
            };
            let sem = Arc::clone(&semaphore);
            handles.push(tokio::spawn(async move {
                execute_bot_turn_with_semaphore(&runtime, &turn, None, sem).await
            }));
        }

        for handle in handles {
            let reply = handle.await.expect("join").expect("bot turn ok");
            assert_eq!(reply, "sem ok");
        }
        let observed: Vec<usize> = fs::read_to_string(&peak_file)
            .expect("peak file")
            .lines()
            .filter_map(|line| line.trim().parse::<usize>().ok())
            .collect();
        assert_eq!(observed.len(), 5);
        let peak = observed.into_iter().max().unwrap_or(0);
        assert!(
            (1..=2).contains(&peak),
            "expected peak concurrency <= 2, got {peak}"
        );

        drop(db);
        fs::remove_dir_all(dir).expect("cleanup");
    }

    #[test]
    fn deep_drill_detection_and_tag_stripping_handle_presets_and_stray_tags() {
        assert!(is_deep_drill_bot(
            &json!({"slug": "custom", "executionMode": "rewrite_and_execute"})
        ));
        assert!(is_deep_drill_bot(
            &json!({"slug": "deep-drill", "executionMode": "single_pass"})
        ));
        assert!(is_deep_drill_bot(
            &json!({"slug": "deep-drill-2", "executionMode": "single_pass"})
        ));
        assert!(!is_deep_drill_bot(
            &json!({"slug": "deep-driller", "executionMode": "single_pass"})
        ));
        assert!(!is_deep_drill_bot(
            &json!({"slug": "market-research", "executionMode": "single_pass"})
        ));

        assert_eq!(
            strip_rewritten_prompt_tags(
                "<rewritten_prompt>  clean answer  </rewritten_prompt>"
            ),
            "clean answer"
        );
        assert_eq!(
            strip_rewritten_prompt_tags("summary<rewritten_prompt>\n</rewritten_prompt>"),
            "summary"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn direct_delegation_respects_cancellation_and_skips_self_mention() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("bot-deleg-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(&dir).expect("temp dir");
        let migrations =
            PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../../app/apps/server/drizzle");
        let db = Arc::new(DeskDb::open(&dir.join("test.sqlite"), Some(&migrations)).expect("db"));
        let state = Arc::new(Batch3State::default());
        let realtime = Arc::new(Batch4State::default());

        let cli = dir.join("slow-deleg-cli.sh");
        fs::write(
            &cli,
            "#!/bin/sh\nset -eu\nwhile true; do /bin/sleep 0.05; done\n",
        )
        .expect("write cli");
        fs::set_permissions(&cli, fs::Permissions::from_mode(0o755)).expect("chmod cli");
        *state.test_provider_bin.lock().expect("lock") = Some(cli);

        db.create_bot(&json!({
            "botId": "host-id",
            "slug": "market-research",
            "displayName": "시장조사 봇",
            "agentHarness": "codex",
        }))
        .expect("create host");
        db.create_bot(&json!({
            "botId": "drill-id",
            "slug": "deep-drill",
            "displayName": "딥 드릴",
            "executionMode": "rewrite_and_execute",
            "agentHarness": "codex",
        }))
        .expect("create drill");

        let runtime = BotChatRuntime {
            db: Arc::clone(&db),
            state: Arc::clone(&state),
            realtime: Arc::clone(&realtime),
            data_dir: dir.clone(),
        };

        let (_, self_turn) = prepare_bot_chat_turn(
            &db,
            "host-id",
            &json!({"content": "@market-research 자체 점검"}),
            BotChatOrigin::Direct,
        )
        .expect("prepare self turn");
        let self_turn = self_turn.expect("self turn");
        let self_ctx = resolve_direct_delegation_context(&runtime, &self_turn, None)
            .await
            .expect("self mention skips delegation");
        assert_eq!(self_ctx, (None, Vec::new()));

        let (_, deleg_turn) = prepare_bot_chat_turn(
            &db,
            "host-id",
            &json!({"content": "@deep-drill AI 코딩 툴 시장 조사"}),
            BotChatOrigin::Direct,
        )
        .expect("prepare deleg turn");
        let deleg_turn = deleg_turn.expect("deleg turn");
        let (tx, mut rx) = oneshot::channel();
        let handle = tokio::spawn(async move {
            resolve_direct_delegation_context(&runtime, &deleg_turn, Some(&mut rx)).await
        });
        tokio::time::sleep(Duration::from_millis(80)).await;
        let _ = tx.send(());
        let err = handle
            .await
            .expect("join")
            .expect_err("cancellation must abort delegation");
        assert_eq!(err.code, "turn_cancelled");

        drop(db);
        fs::remove_dir_all(dir).expect("cleanup");
    }

    #[test]
    fn korean_compact_mentions_and_particles_and_instruction_delegation_work() {
        let drill = json!({
            "botId": "drill-id",
            "state": "active",
            "slug": "deep-drill",
            "displayName": "딥 드릴",
            "executionMode": "rewrite_and_execute"
        });
        let drill2 = json!({
            "botId": "drill-2",
            "state": "active",
            "slug": "deep-drill-2",
            "displayName": "딥 드릴 2",
            "executionMode": "rewrite_and_execute"
        });
        let host = json!({
            "botId": "host-id",
            "state": "active",
            "slug": "market-research",
            "displayName": "시장조사 봇",
            "role": "시장조사 전문가"
        });
        let bots = [drill.clone(), drill2.clone(), host.clone()];

        assert_eq!(
            resolve_mentioned_bot("@딥드릴 조사해 줘", &bots),
            Some((&bots[0], "조사해 줘".to_string()))
        );
        assert_eq!(
            resolve_mentioned_bot("먼저 @딥드릴을 호출해 분석해", &bots),
            Some((&bots[0], "먼저 호출해 분석해".to_string()))
        );
        assert_eq!(
            resolve_mentioned_bot("@딥드릴로 시장조사", &bots),
            Some((&bots[0], "시장조사".to_string()))
        );
        assert_eq!(
            resolve_mentioned_bot("@딥드릴에게 물어봐", &bots),
            Some((&bots[0], "물어봐".to_string()))
        );
        assert_eq!(
            resolve_mentioned_bot("@딥 드릴한테 맡겨", &bots),
            Some((&bots[0], "맡겨".to_string()))
        );
        assert_eq!(
            resolve_mentioned_bot("@딥드릴2를 호출해", &bots),
            Some((&bots[1], "호출해".to_string()))
        );
        assert_eq!(resolve_mentioned_bot("@딥드릴러 조사", &bots), None);

        let turn = BotChatTurn {
            bot: host,
            conversation_id: "conv-host".to_string(),
            message_id: "msg-1".to_string(),
            user_seq: 1,
            prompt: "B2B SaaS 온보딩 시장 조사".to_string(),
            estop_epoch: 0,
            trace: InvocationTrace::root(),
            origin: BotChatOrigin::Direct,
        };
        let target = find_direct_delegation_target(
            &turn,
            Some("먼저 @딥드릴을 호출해 심화 분석한 뒤 시장 조사를 정리해 줘"),
            &bots,
        )
        .expect("no estop error")
        .expect("instructions mention resolved");
        assert_eq!(target.0["botId"], "drill-id");
        assert_eq!(target.1, "B2B SaaS 온보딩 시장 조사");

        let mut role_bot = turn.bot.clone();
        role_bot["role"] = json!("먼저 @딥드릴에게 심화 분석을 맡기는 역할");
        let role_turn = BotChatTurn {
            bot: role_bot,
            ..turn
        };
        let role_target = find_direct_delegation_target(&role_turn, None, &bots)
            .expect("no estop error")
            .expect("role mention resolved");
        assert_eq!(role_target.0["botId"], "drill-id");
        assert_eq!(role_target.1, "B2B SaaS 온보딩 시장 조사");
    }
}
