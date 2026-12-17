use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path};

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use crate::fake_cli::{
    FakeAction, FakeProviderSpec, FakeScriptRule, GhInvocationRecord, SUPPORTED_PROVIDERS,
};

pub const SUPPORTED_SCHEMA_VERSION: u32 = 1;
pub const MAX_LIVE_TURNS_LIMIT: u32 = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum JourneyTier {
    #[serde(rename = "T0_fake")]
    T0Fake,
    #[serde(rename = "T1_live")]
    T1Live,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum LocalSiteKind {
    LocalFakeBlog,
    LocalFakeEditor,
    LocalResearchFixtures,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum StepTier {
    #[default]
    #[serde(rename = "T0")]
    T0,
    #[serde(rename = "T1")]
    T1,
    #[serde(rename = "both")]
    Both,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct GitRepoFixture {
    pub name: String,
    pub init_git: bool,
    pub initial_files: BTreeMap<String, String>,
    pub symlinks: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct StageSkillFixture {
    pub id: String,
    pub source: String,
    pub bot_id: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct FixturesSpec {
    pub git_repos: Vec<GitRepoFixture>,
    pub local_sites: Vec<LocalSiteKind>,
    pub fake_providers: BTreeMap<String, FakeProviderSpec>,
    pub fake_script: Vec<FakeScriptRule>,
    pub fake_af: bool,
    pub fake_af_all_board: Option<Value>,
    pub fake_gh: bool,
    pub fake_gh_issues: Vec<Value>,
    pub fake_gh_prs: Vec<Value>,
    pub seed_profile_dirs: Vec<String>,
    pub stage_skills: Vec<StageSkillFixture>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct ApiStep {
    pub method: String,
    pub path: String,
    pub body: Option<Value>,
    pub expect_status: u16,
    pub wait_terminal: Option<String>,
    #[serde(default)]
    pub expected_recipients: Vec<String>,
    pub expect_terminal_status: Option<String>,
    pub wait_invocations: Option<usize>,
    pub wait_poll_ms: Option<u64>,
    pub expect_json: BTreeMap<String, Value>,
    pub expect_json_contains: BTreeMap<String, Vec<String>>,
    pub expect_json_not_contains: BTreeMap<String, Vec<String>>,
    pub expect_json_absent: Vec<String>,
    pub expect_response_not_contains: Vec<String>,
    pub expect_array_any: BTreeMap<String, Value>,
    pub expect_array_none: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct WsAssert {
    pub client: String,
    pub event_type: String,
    pub within_ms: u64,
    #[serde(default)]
    pub payload_eq: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct RecordingAssert {
    pub invocation_order: Option<u64>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub account_env_key_prefix: Option<String>,
    pub instructions_contains: Vec<String>,
    pub instructions_not_contains: Vec<String>,
    pub prompt_contains: Vec<String>,
    pub prompt_not_contains: Vec<String>,
    pub resume_token_present: Option<bool>,
    pub sandbox_flags_contains: Vec<String>,
    pub sandbox_flags_not_contains: Vec<String>,
    pub bypass_present: Option<bool>,
    pub bypass_flags_contains: Vec<String>,
    pub bypass_flags_not_contains: Vec<String>,
    pub readable_dirs_contains: Vec<String>,
    pub cwd_contains: Vec<String>,
    pub cwd_not_contains: Vec<String>,
    pub mcp_calls_contains: Vec<String>,
}

impl RecordingAssert {
    pub fn is_empty(&self) -> bool {
        self.invocation_order.is_none()
            && self.provider.is_none()
            && self.model.is_none()
            && self.effort.is_none()
            && self.account_env_key_prefix.is_none()
            && self.instructions_contains.is_empty()
            && self.instructions_not_contains.is_empty()
            && self.prompt_contains.is_empty()
            && self.prompt_not_contains.is_empty()
            && self.resume_token_present.is_none()
            && self.sandbox_flags_contains.is_empty()
            && self.sandbox_flags_not_contains.is_empty()
            && self.bypass_present.is_none()
            && self.bypass_flags_contains.is_empty()
            && self.bypass_flags_not_contains.is_empty()
            && self.readable_dirs_contains.is_empty()
            && self.cwd_contains.is_empty()
            && self.cwd_not_contains.is_empty()
            && self.mcp_calls_contains.is_empty()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct NoInvocationsAssert {
    pub provider: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct AfRecordingAssert {
    pub invocation_order: Option<u64>,
    pub command: Option<String>,
    pub composition: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub argv_contains: Vec<String>,
    pub absent_command: Option<String>,
    pub count: Option<usize>,
}

impl AfRecordingAssert {
    pub fn is_empty(&self) -> bool {
        self.invocation_order.is_none()
            && self.command.is_none()
            && self.composition.is_none()
            && self.provider.is_none()
            && self.model.is_none()
            && self.effort.is_none()
            && self.argv_contains.is_empty()
            && self.absent_command.is_none()
            && self.count.is_none()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct GhRecordingAssert {
    pub invocation_order: Option<u64>,
    pub command: Option<String>,
    pub argv_contains: Vec<String>,
    pub absent_command: Option<String>,
    pub count: Option<usize>,
}

impl GhRecordingAssert {
    pub fn is_empty(&self) -> bool {
        self.invocation_order.is_none()
            && self.command.is_none()
            && self.argv_contains.is_empty()
            && self.absent_command.is_none()
            && self.count.is_none()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct FakeAssert {
    pub recording: Option<RecordingAssert>,
    pub no_invocations: Option<NoInvocationsAssert>,
    pub af_recording: Option<AfRecordingAssert>,
    pub gh_recording: Option<GhRecordingAssert>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct WsAction {
    pub client: String,
    pub action: String,
    pub from_seq: Option<Value>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct TouchGitCommit {
    pub repo: String,
    pub rel_path: String,
    pub content: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct FakeControl {
    pub update_script: Option<Vec<FakeScriptRule>>,
    pub af_board_mode: Option<String>,
    pub af_cost_usd: Option<f64>,
    pub af_cost_unknown: Option<bool>,
    pub gh_issues: Option<Vec<Value>>,
    pub gh_prs: Option<Vec<Value>>,
    pub touch_git_commit: Option<TouchGitCommit>,
    pub touch_repo_file: Option<TouchGitCommit>,
}

impl FakeControl {
    pub fn is_empty(&self) -> bool {
        self.update_script.is_none()
            && self.af_board_mode.is_none()
            && self.af_cost_usd.is_none()
            && self.af_cost_unknown.is_none()
            && self.gh_issues.is_none()
            && self.gh_prs.is_none()
            && self.touch_git_commit.is_none()
            && self.touch_repo_file.is_none()
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct ServerControl {
    pub action: String,
    pub host_mode: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct ProfileAssert {
    pub unchanged: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct DbAssert {
    pub table: String,
    #[serde(rename = "where")]
    pub where_eq: BTreeMap<String, Value>,
    pub min_rows: u64,
    pub max_rows: Option<u64>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct SiteAssert {
    pub blog_post_count: Option<usize>,
    pub editor_draft_count: Option<usize>,
    pub editor_publish_attempts: Option<usize>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct FileAssert {
    pub path: String,
    pub exists: bool,
    pub contains: Vec<String>,
    pub not_contains: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged, deny_unknown_fields)]
pub enum UiStep {
    Cached(crate::ui_core::replay::CachedUiStep),
    Description {
        surface: String,
        action: String,
        args: Option<Value>,
    },
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct StepSpec {
    pub id: String,
    pub tier: StepTier,
    pub actor: String,
    pub intent: String,
    pub api: Option<ApiStep>,
    pub ui: Option<UiStep>,
    pub ws_assert: Vec<WsAssert>,
    pub ws_action: Option<WsAction>,
    pub fake_control: Option<FakeControl>,
    pub server_control: Option<ServerControl>,
    pub profile_assert: Option<ProfileAssert>,
    pub fake_assert: Option<FakeAssert>,
    pub live_assert: Option<Value>,
    pub db_assert: Vec<DbAssert>,
    #[serde(alias = "localSiteAssert")]
    pub site_assert: Option<SiteAssert>,
    pub file_assert: Vec<FileAssert>,
    pub save: BTreeMap<String, String>,
    pub save_ws: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct JourneySpec {
    pub schema_version: u32,
    pub id: String,
    pub title: String,
    pub category: String,
    pub ci_bucket: String,
    pub tiers: Vec<JourneyTier>,
    pub max_live_turns: u32,
    pub fixtures: FixturesSpec,
    pub clients: Vec<String>,
    pub steps: Vec<StepSpec>,
}

pub fn actor_mobile_scope(actor: &str) -> Option<&str> {
    match actor {
        "mobile:standard" => Some("mobile:standard"),
        "mobile:readonly" => Some("mobile:readonly"),
        _ => None,
    }
}

pub fn is_valid_sql_ident(name: &str) -> bool {
    let mut c = name.chars();
    let h = c
        .next()
        .is_some_and(|ch| ch.is_ascii_alphabetic() || ch == '_');
    h && c.all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

fn is_valid_label(n: &str) -> bool {
    !n.is_empty()
        && n.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

pub(crate) fn is_normal_rel_path(rel: &str) -> bool {
    if rel.is_empty() || rel.ends_with('/') || rel.contains('\\') {
        return false;
    }
    let path = Path::new(rel);
    let mut comps = path.components().peekable();
    !path.is_absolute()
        && comps.peek().is_some()
        && comps.all(|c| matches!(c, Component::Normal(_)))
}

fn has_empty_fake_assert_array(raw: &Value) -> Option<(String, String)> {
    let steps = raw.get("steps")?.as_array()?;
    for st in steps {
        let sid = st.get("id").and_then(Value::as_str).unwrap_or("");
        let Some(fa) = st.get("fakeAssert").and_then(Value::as_object) else {
            continue;
        };
        for section in ["recording", "afRecording", "ghRecording"] {
            let Some(obj) = fa.get(section).and_then(Value::as_object) else {
                continue;
            };
            for (k, v) in obj {
                if v.as_array().is_some_and(Vec::is_empty) {
                    return Some((sid.to_string(), format!("{section}.{k}")));
                }
            }
        }
    }
    None
}

fn is_empty_opt_str(v: &Option<String>) -> bool {
    v.as_deref().is_some_and(str::is_empty)
}

fn is_mutating_http_method(method: &str) -> bool {
    matches!(
        method.to_ascii_uppercase().as_str(),
        "POST" | "PUT" | "PATCH" | "DELETE"
    )
}

fn is_room_async_execution_path(base: &str) -> bool {
    let Some(sub) = base
        .strip_prefix("/api/bots")
        .or_else(|| base.strip_prefix("/api"))
    else {
        return false;
    };
    if sub == "/rooms" {
        return true;
    }
    let Some(rest) = sub.strip_prefix("/rooms/") else {
        return false;
    };
    let Some((rid, action)) = rest.split_once('/') else {
        return false;
    };
    !rid.is_empty() && matches!(action, "messages" | "advance" | "chains" | "summary-chain")
}

fn is_session_async_execution_path(base: &str) -> bool {
    if base == "/api/sessions"
        || base == "/api/orchestration/orchestrator/messages"
        || base == "/api/orchestration/home/project-request"
    {
        return true;
    }
    if let Some(rest) = base.strip_prefix("/api/orchestration/home/project-request/")
        && let Some(binding_id) = rest.strip_suffix("/confirm")
        && !binding_id.is_empty()
        && !binding_id.contains('/')
    {
        return true;
    }
    if let Some(rest) = base.strip_prefix("/api/orchestration/projects/")
        && let Some(pid) = rest.strip_suffix("/pm/messages")
        && !pid.is_empty()
        && !pid.contains('/')
    {
        return true;
    }
    let Some(rest) = base.strip_prefix("/api/sessions/") else {
        return false;
    };
    let Some((sid, action)) = rest.split_once('/') else {
        return false;
    };
    if sid.is_empty() {
        return false;
    }
    if matches!(
        action,
        "messages"
            | "steer"
            | "respond"
            | "resume-recovery"
            | "switch-account"
            | "side-chat"
            | "handoff"
            | "review"
    ) {
        return true;
    }
    action
        .strip_prefix("queue/")
        .and_then(|q| q.strip_suffix("/send-now"))
        .is_some_and(|mid| !mid.is_empty() && !mid.contains('/'))
}

pub fn is_async_execution_path(path: &str) -> bool {
    let base = path.split('?').next().unwrap_or(path).trim_end_matches('/');
    is_session_async_execution_path(base)
        || is_room_async_execution_path(base)
        || (base.starts_with("/api/bots/")
            && (base.ends_with("/messages")
                || (base.contains("/routines/") && base.ends_with("/run"))))
        || (base.starts_with("/api/automations/") && base.ends_with("/run"))
        || (base.starts_with("/api/projects/")
            && (base.ends_with("/factory/tick") || base.ends_with("/factory/scout")))
}

pub fn step_leaves_unsettled_async(step: &StepSpec) -> bool {
    step.api.as_ref().is_some_and(|api| {
        api.method.eq_ignore_ascii_case("POST")
            && (200..300).contains(&api.expect_status)
            && api.wait_terminal.is_none()
            && is_async_execution_path(&api.path)
    })
}

pub fn validate_no_invocations_step_pairing(
    step: &StepSpec,
    unsettled_async_step: Option<&str>,
) -> Result<(), String> {
    if let Some(prev) = unsettled_async_step {
        return Err(format!(
            "step '{}' noInvocations cannot follow unsettled async step '{}' without waitTerminal",
            step.id, prev
        ));
    }
    if let Some(api) = &step.api
        && is_mutating_http_method(&api.method)
        && (200..300).contains(&api.expect_status)
        && api.wait_terminal.is_none()
    {
        return Err(format!(
            "step '{}' noInvocations on 2xx {} requires waitTerminal to settle before checking invocations",
            step.id,
            api.method.to_ascii_uppercase()
        ));
    }
    Ok(())
}

pub fn parse_and_validate_journey(raw: &str) -> Result<JourneySpec, String> {
    let raw_val: Value = serde_json::from_str(raw).map_err(|e| format!("invalid JSON: {e}"))?;
    if let Some((sid, field)) = has_empty_fake_assert_array(&raw_val) {
        return Err(format!("step '{sid}' empty array in fakeAssert.{field}"));
    }
    let s: JourneySpec =
        serde_json::from_value(raw_val).map_err(|e| format!("invalid JSON: {e}"))?;
    if s.schema_version != SUPPORTED_SCHEMA_VERSION {
        return Err(format!("unsupported schemaVersion {}", s.schema_version));
    }
    let cat_ok = matches!(
        s.category.as_str(),
        "feature" | "usecase" | "regression" | "smoke"
    );
    let ci_ok = matches!(s.ci_bucket.as_str(), "ci1" | "ci2" | "nightly" | "live");
    if !cat_ok || !ci_ok || !is_valid_label(&s.id) || s.title.trim().is_empty() {
        return Err("invalid journey metadata".into());
    }
    if s.tiers.is_empty() || s.steps.is_empty() {
        return Err("tiers and steps must be non-empty".into());
    }
    if s.max_live_turns > MAX_LIVE_TURNS_LIMIT {
        return Err(format!("maxLiveTurns {}", s.max_live_turns));
    }
    let bad_repo = |r: &GitRepoFixture| {
        !is_valid_label(&r.name)
            || r.initial_files.keys().any(|k| !is_normal_rel_path(k))
            || r.symlinks
                .iter()
                .any(|(k, v)| !is_normal_rel_path(k) || v.trim().is_empty() || v.contains('\0'))
    };
    let mut skill_ids = BTreeSet::new();
    let bad_skill = |sk: &StageSkillFixture| {
        !is_valid_label(&sk.id)
            || !is_normal_rel_path(&sk.source)
            || sk.bot_id.as_deref().is_some_and(|b| !is_valid_label(b))
    };
    if s.fixtures.git_repos.iter().any(bad_repo)
        || s.fixtures.stage_skills.iter().any(bad_skill)
        || s.fixtures
            .stage_skills
            .iter()
            .any(|sk| !skill_ids.insert(sk.id.as_str()))
        || !s
            .fixtures
            .seed_profile_dirs
            .iter()
            .all(|d| is_valid_label(d))
    {
        return Err("invalid gitRepo, stageSkills, or seedProfileDirs fixture".into());
    }
    let provs = &s.fixtures.fake_providers;
    if provs
        .keys()
        .any(|p| !SUPPORTED_PROVIDERS.contains(&p.as_str()))
    {
        return Err("unsupported fake provider".into());
    }
    if let Some(board) = &s.fixtures.fake_af_all_board {
        if !s.fixtures.fake_af {
            return Err("fixtures.fakeAfAllBoard requires fixtures.fakeAf=true".into());
        }
        if !board.is_object() {
            return Err("fixtures.fakeAfAllBoard must be a JSON object".into());
        }
    }
    let clients: BTreeSet<&str> = s.clients.iter().map(String::as_str).collect();
    let mut ids = BTreeSet::new();
    let mut unsettled_async_step: Option<&str> = None;
    for st in &s.steps {
        if st.id.trim().is_empty()
            || st.actor.trim().is_empty()
            || st.intent.trim().is_empty()
            || !ids.insert(st.id.as_str())
        {
            return Err(format!("invalid or duplicate step id '{}'", st.id));
        }
        if let Some(UiStep::Cached(cached)) = &st.ui {
            cached.validate()?;
        }
        if st.tier != StepTier::T1
            && matches!(st.ui, Some(UiStep::Description { .. }))
            && st.api.is_none()
        {
            return Err("descriptive T0 UI steps require an API action".into());
        }
        if st.actor.starts_with("mobile:") && actor_mobile_scope(&st.actor).is_none() {
            return Err(format!(
                "step '{}' unsupported mobile actor '{}'",
                st.id, st.actor
            ));
        }
        if let Some(a) = &st.api {
            let m = a.method.to_ascii_uppercase();
            let ok = matches!(
                m.as_str(),
                "GET" | "POST" | "PUT" | "PATCH" | "DELETE" | "HEAD"
            ) && (a.path.starts_with('/') || a.path.starts_with('$'))
                && a.wait_invocations.is_none_or(|n| n > 0)
                && a.wait_poll_ms.is_none_or(|ms| ms > 0 && ms <= 30_000)
                && a.wait_terminal.as_deref().is_none_or(|w| {
                    matches!(
                        w,
                        "session" | "bot" | "room" | "roomReplies" | "factory" | "botRun"
                    )
                })
                && a.expect_terminal_status.as_deref().is_none_or(|e| {
                    a.wait_terminal.is_some()
                        && !matches!(a.wait_terminal.as_deref(), Some("factory" | "roomReplies"))
                        && !e.trim().is_empty()
                });
            if !ok {
                return Err(format!("step '{}' invalid api spec", st.id));
            }
        }
        if let Some(fa) = &st.fake_assert {
            if (fa.recording.is_none()
                && fa.no_invocations.is_none()
                && fa.af_recording.is_none()
                && fa.gh_recording.is_none())
                || fa.recording.as_ref().is_some_and(RecordingAssert::is_empty)
                || fa
                    .af_recording
                    .as_ref()
                    .is_some_and(AfRecordingAssert::is_empty)
                || fa
                    .gh_recording
                    .as_ref()
                    .is_some_and(GhRecordingAssert::is_empty)
            {
                return Err(format!("step '{}' empty fakeAssert", st.id));
            }
            if let Some(rec) = &fa.recording
                && (rec.invocation_order == Some(0)
                    || is_empty_opt_str(&rec.provider)
                    || is_empty_opt_str(&rec.model)
                    || is_empty_opt_str(&rec.effort))
            {
                return Err(format!("step '{}' invalid fakeAssert.recording", st.id));
            }
            if let Some(af_rec) = &fa.af_recording
                && (af_rec.invocation_order == Some(0)
                    || is_empty_opt_str(&af_rec.command)
                    || is_empty_opt_str(&af_rec.composition)
                    || is_empty_opt_str(&af_rec.provider)
                    || is_empty_opt_str(&af_rec.model)
                    || is_empty_opt_str(&af_rec.effort)
                    || is_empty_opt_str(&af_rec.absent_command))
            {
                return Err(format!("step '{}' invalid fakeAssert.afRecording", st.id));
            }
            if let Some(gh_rec) = &fa.gh_recording
                && (gh_rec.invocation_order == Some(0)
                    || is_empty_opt_str(&gh_rec.command)
                    || is_empty_opt_str(&gh_rec.absent_command))
            {
                return Err(format!("step '{}' invalid fakeAssert.ghRecording", st.id));
            }
            if let Some(ni) = &fa.no_invocations {
                validate_no_invocations_step_pairing(st, unsettled_async_step)?;
                if let Some(prov) = &ni.provider {
                    if !SUPPORTED_PROVIDERS.contains(&prov.as_str()) {
                        return Err(format!(
                            "step '{}' unsupported noInvocations provider '{prov}'",
                            st.id
                        ));
                    }
                    if !provs.is_empty() && !provs.contains_key(prov) {
                        return Err(format!(
                            "step '{}' noInvocations provider '{prov}' is not stubbed in fixtures.fakeProviders",
                            st.id
                        ));
                    }
                } else if !provs.is_empty()
                    && !SUPPORTED_PROVIDERS.iter().all(|p| provs.contains_key(*p))
                {
                    return Err(format!(
                        "step '{}' noInvocations without provider requires all supported providers stubbed in fixtures.fakeProviders",
                        st.id
                    ));
                }
            }
        }
        if let Some(wa) = &st.ws_action
            && (!clients.contains(wa.client.as_str())
                || !matches!(wa.action.as_str(), "disconnect" | "reconnect"))
        {
            return Err(format!("step '{}' invalid wsAction", st.id));
        }
        if let Some(sc) = &st.server_control
            && (sc.action != "restart"
                || sc
                    .host_mode
                    .as_deref()
                    .is_some_and(|m| !matches!(m, "normal" | "boot-hold")))
        {
            return Err(format!("step '{}' invalid serverControl", st.id));
        }
        if let Some(fc) = &st.fake_control {
            if fc.is_empty()
                || fc
                    .af_board_mode
                    .as_deref()
                    .is_some_and(|m| !matches!(m, "empty" | "live" | "done" | "aborted"))
                || fc
                    .af_cost_usd
                    .is_some_and(|usd| !usd.is_finite() || usd < 0.0)
            {
                return Err(format!("step '{}' invalid fakeControl", st.id));
            }
            if let Some(tgc) = &fc.touch_git_commit
                && (!is_valid_label(&tgc.repo) || !is_normal_rel_path(&tgc.rel_path))
            {
                return Err(format!("step '{}' invalid touchGitCommit", st.id));
            }
            if let Some(trf) = &fc.touch_repo_file
                && (!is_valid_label(&trf.repo) || !is_normal_rel_path(&trf.rel_path))
            {
                return Err(format!("step '{}' invalid touchRepoFile", st.id));
            }
        }
        for fa in &st.file_assert {
            if fa.path.trim().is_empty()
                || (!fa.exists && (!fa.contains.is_empty() || !fa.not_contains.is_empty()))
            {
                return Err(format!("step '{}' invalid fileAssert", st.id));
            }
        }
        for w in &st.ws_assert {
            if !clients.contains(w.client.as_str()) || w.event_type.trim().is_empty() {
                return Err(format!("step '{}' invalid wsAssert", st.id));
            }
        }
        let bad_db = |d: &DbAssert| {
            !is_valid_sql_ident(&d.table)
                || !d.where_eq.keys().all(|c| is_valid_sql_ident(c))
                || (d.min_rows == 0 && d.max_rows.is_none())
                || d.max_rows.is_some_and(|m| m < d.min_rows)
        };
        if st.db_assert.iter().any(bad_db) {
            return Err(format!("step '{}' invalid dbAssert", st.id));
        }
        if unsettled_async_step.is_none() && step_leaves_unsettled_async(st) {
            unsettled_async_step = Some(st.id.as_str());
        }
    }
    Ok(s)
}

pub fn validate_schema_document(raw: &str) -> Result<Value, String> {
    let doc: Value = serde_json::from_str(raw).map_err(|e| format!("invalid schema: {e}"))?;
    let req = doc
        .get("required")
        .and_then(Value::as_array)
        .ok_or("missing required")?;
    for k in "schemaVersion id title category ciBucket tiers steps".split(' ') {
        if !req.iter().any(|v| v.as_str() == Some(k)) {
            return Err(format!("schema missing required '{k}'"));
        }
    }
    if doc.get("additionalProperties").and_then(Value::as_bool) != Some(false) {
        return Err("schema must set additionalProperties=false".into());
    }
    let max_t = doc
        .pointer("/properties/maxLiveTurns/maximum")
        .and_then(Value::as_u64);
    if max_t.is_none_or(|m| m > u64::from(MAX_LIVE_TURNS_LIMIT)) {
        return Err("schema maxLiveTurns.maximum must be <= 6".into());
    }
    Ok(doc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn base_doc() -> Value {
        json!({
            "schemaVersion": 1, "id": "S99-valid", "title": "t", "category": "smoke",
            "ciBucket": "ci1", "tiers": ["T0_fake"], "maxLiveTurns": 0,
            "fixtures": { "gitRepos": [{ "name": "main", "initialFiles": { "src/a.txt": "x" } }] },
            "steps": [{ "id": "s1", "tier": "T0", "actor": "a", "intent": "i", "dbAssert": [{ "table": "turns", "minRows": 1 }] }]
        })
    }

    #[test]
    fn rejects_non_label_id_bad_initial_files_and_bad_db_bounds() {
        let chk = |d: Value| parse_and_validate_journey(&d.to_string());
        assert!(chk(base_doc()).is_ok());
        for id in ["", "../escape", "a/b", "bad id", "a.b"] {
            let mut d = base_doc();
            d["id"] = json!(id);
            assert!(chk(d).is_err(), "{id}");
        }
        for p in " . .. ../escape a/../b ./a /etc/passwd dir/ a\\b".split(' ') {
            let mut d = base_doc();
            d["fixtures"]["gitRepos"][0]["initialFiles"] = json!({ p: "x" });
            assert!(chk(d).is_err(), "{p}");
        }
        let db0 = json!({"table": "turns", "minRows": 0});
        let db_inv = json!({"table": "turns", "minRows": 2, "maxRows": 1});
        for db in [db0, db_inv] {
            let mut d = base_doc();
            d["steps"][0]["dbAssert"][0] = db;
            assert!(chk(d).is_err());
        }
        let mut z = base_doc();
        z["steps"][0]["dbAssert"][0] = json!({"table": "turns", "minRows": 0, "maxRows": 0});
        assert!(chk(z).is_ok());
        for wt in ["session", "bot", "room"] {
            let mut d = base_doc();
            d["steps"][0]["api"] = json!({"method": "POST", "path": "/api/test", "expectStatus": 200, "waitTerminal": wt});
            assert!(chk(d).is_ok(), "{wt}");
        }
        let mut bad_wt = base_doc();
        bad_wt["steps"][0]["api"] = json!({"method": "POST", "path": "/api/test", "expectStatus": 200, "waitTerminal": "invalid"});
        assert!(chk(bad_wt).is_err());
        let mut empty_fa = base_doc();
        empty_fa["steps"][0]["fakeAssert"] = json!({});
        assert!(chk(empty_fa).is_err());
        let mut zero_wi = base_doc();
        zero_wi["steps"][0]["api"] = json!({"method": "POST", "path": "/api/test", "expectStatus": 200, "waitInvocations": 0});
        assert!(chk(zero_wi).is_err());
        let mut orphan_ets = base_doc();
        orphan_ets["steps"][0]["api"] = json!({"method": "POST", "path": "/api/test", "expectStatus": 200, "expectTerminalStatus": "failed"});
        assert!(chk(orphan_ets).is_err());
        let mut ok_ets = base_doc();
        ok_ets["steps"][0]["api"] = json!({"method": "POST", "path": "/api/test", "expectStatus": 200, "waitTerminal": "session", "expectTerminalStatus": "failed"});
        assert!(chk(ok_ets).is_ok());
        let mut fac_ets = base_doc();
        fac_ets["steps"][0]["api"] = json!({"method": "POST", "path": "/api/test", "expectStatus": 200, "waitTerminal": "factory", "expectTerminalStatus": "failed"});
        assert!(chk(fac_ets).is_err());
        let mut bad_seed = base_doc();
        bad_seed["fixtures"]["seedProfileDirs"] = json!(["../bad"]);
        assert!(chk(bad_seed).is_err());
        let mut empty_af_rec = base_doc();
        empty_af_rec["steps"][0]["fakeAssert"] = json!({"afRecording": {}});
        assert!(chk(empty_af_rec).is_err());
        let mut empty_gh_rec = base_doc();
        empty_gh_rec["steps"][0]["fakeAssert"] = json!({"ghRecording": {}});
        assert!(chk(empty_gh_rec).is_err());
        let mut empty_fc = base_doc();
        empty_fc["steps"][0]["fakeControl"] = json!({});
        assert!(chk(empty_fc).is_err());
        let mut bad_mode = base_doc();
        bad_mode["steps"][0]["fakeControl"] = json!({"afBoardMode": "bogus"});
        assert!(chk(bad_mode).is_err());
        let mut bad_cost = base_doc();
        bad_cost["steps"][0]["fakeControl"] = json!({"afCostUsd": -0.5});
        assert!(chk(bad_cost).is_err());
        let mut ok_cost = base_doc();
        ok_cost["steps"][0]["fakeControl"] = json!({"afCostUsd": 22.5, "afCostUnknown": false});
        assert!(chk(ok_cost).is_ok());
        let mut ok_bot_run = base_doc();
        ok_bot_run["steps"][0]["api"] = json!({"method": "POST", "path": "/api/bots/b/routines/r/run", "expectStatus": 201, "waitTerminal": "botRun"});
        assert!(chk(ok_bot_run).is_ok());
        let mut bad_skill = base_doc();
        bad_skill["fixtures"]["stageSkills"] = json!([{"id": "s1", "source": "../escape"}]);
        assert!(chk(bad_skill).is_err());
        let mut dup_skill = base_doc();
        dup_skill["fixtures"]["stageSkills"] = json!([
            {"id": "s1", "source": "synthetic-draft-writer-skill"},
            {"id": "s1", "source": "synthetic-draft-writer-skill"}
        ]);
        assert!(chk(dup_skill).is_err());
        let mut bad_file = base_doc();
        bad_file["steps"][0]["fileAssert"] =
            json!([{"path": "/tmp/x", "exists": false, "contains": ["nope"]}]);
        assert!(chk(bad_file).is_err());
    }

    #[test]
    fn validates_no_invocations_bypass_asserts_and_mobile_actors() {
        let chk = |d: Value| parse_and_validate_journey(&d.to_string());

        let mut no_inv_all = base_doc();
        no_inv_all["steps"][0]["fakeAssert"] = json!({"noInvocations": {}});
        assert!(chk(no_inv_all).is_ok());

        let mut no_inv_all_partial = base_doc();
        no_inv_all_partial["fixtures"]["fakeProviders"] = json!({
            "claude": {"mode": "ok"},
            "codex": {"mode": "ok"}
        });
        no_inv_all_partial["steps"][0]["fakeAssert"] = json!({"noInvocations": {}});
        assert!(chk(no_inv_all_partial).is_err());

        let mut no_inv_all_full = base_doc();
        no_inv_all_full["fixtures"]["fakeProviders"] = json!({
            "claude": {"mode": "ok"},
            "codex": {"mode": "ok"},
            "agy": {"mode": "ok"},
            "cursor": {"mode": "ok"}
        });
        no_inv_all_full["steps"][0]["fakeAssert"] = json!({"noInvocations": {}});
        assert!(chk(no_inv_all_full).is_ok());

        let mut no_inv_unstubbed = base_doc();
        no_inv_unstubbed["fixtures"]["fakeProviders"] = json!({"claude": {"mode": "ok"}});
        no_inv_unstubbed["steps"][0]["fakeAssert"] =
            json!({"noInvocations": {"provider": "codex"}});
        assert!(chk(no_inv_unstubbed).is_err());

        for prov in SUPPORTED_PROVIDERS {
            let mut d = base_doc();
            d["fixtures"]["fakeProviders"] = json!({ prov: {"mode": "ok"} });
            d["steps"][0]["fakeAssert"] = json!({"noInvocations": {"provider": prov}});
            assert!(chk(d).is_ok(), "{prov}");
        }

        let mut bad_prov = base_doc();
        bad_prov["steps"][0]["fakeAssert"] = json!({"noInvocations": {"provider": "unknown"}});
        assert!(chk(bad_prov).is_err());

        let mut bad_field = base_doc();
        bad_field["steps"][0]["fakeAssert"] = json!({"noInvocations": {"unknownField": true}});
        assert!(chk(bad_field).is_err());

        let mut empty_rec = base_doc();
        empty_rec["steps"][0]["fakeAssert"] = json!({"recording": {}});
        assert!(chk(empty_rec).is_err());

        let mut empty_arr_only = base_doc();
        empty_arr_only["steps"][0]["fakeAssert"] =
            json!({"recording": {"bypassFlagsContains": []}});
        assert!(chk(empty_arr_only).is_err());

        let mut empty_arr_mixed = base_doc();
        empty_arr_mixed["steps"][0]["fakeAssert"] = json!({
            "recording": {
                "provider": "claude",
                "bypassFlagsContains": []
            }
        });
        assert!(chk(empty_arr_mixed).is_err());

        for bad_fa in [
            json!({"recording": {"invocationOrder": 0}}),
            json!({"recording": {"provider": ""}}),
            json!({"recording": {"model": ""}}),
            json!({"recording": {"effort": ""}}),
            json!({"afRecording": {"invocationOrder": 0}}),
            json!({"afRecording": {"command": ""}}),
            json!({"afRecording": {"composition": ""}}),
            json!({"afRecording": {"provider": ""}}),
            json!({"afRecording": {"model": ""}}),
            json!({"afRecording": {"effort": ""}}),
            json!({"afRecording": {"absentCommand": ""}}),
            json!({"afRecording": {"command": "start", "argvContains": []}}),
            json!({"ghRecording": {"invocationOrder": 0}}),
            json!({"ghRecording": {"command": ""}}),
            json!({"ghRecording": {"absentCommand": ""}}),
            json!({"ghRecording": {"command": "pr list", "argvContains": []}}),
        ] {
            let mut d = base_doc();
            d["steps"][0]["fakeAssert"] = bad_fa.clone();
            assert!(chk(d).is_err(), "{bad_fa}");
        }

        let mut ok_bypass = base_doc();
        ok_bypass["steps"][0]["fakeAssert"] = json!({
            "recording": {
                "bypassPresent": false,
                "bypassFlagsNotContains": ["--dangerously-skip-permissions"]
            }
        });
        assert!(chk(ok_bypass).is_ok());

        for actor in ["mobile:standard", "mobile:readonly", "clientA"] {
            let mut d = base_doc();
            d["steps"][0]["actor"] = json!(actor);
            assert!(chk(d).is_ok(), "{actor}");
        }
        assert_eq!(
            actor_mobile_scope("mobile:standard"),
            Some("mobile:standard")
        );
        assert_eq!(
            actor_mobile_scope("mobile:readonly"),
            Some("mobile:readonly")
        );
        assert_eq!(actor_mobile_scope("clientA"), None);

        let mut bad_mobile = base_doc();
        bad_mobile["steps"][0]["actor"] = json!("mobile:admin");
        assert!(chk(bad_mobile).is_err());

        let schema_path = Path::new(env!("CARGO_MANIFEST_DIR"))
            .ancestors()
            .nth(3)
            .expect("repo root")
            .join("tests/journeys/schema/journey.v1.schema.json");
        let raw_schema = std::fs::read_to_string(&schema_path).expect("read schema");
        let doc = validate_schema_document(&raw_schema).expect("valid schema");

        let mut expected_provs: Vec<&str> = SUPPORTED_PROVIDERS.to_vec();
        expected_provs.sort_unstable();
        let mut ni_provs: Vec<&str> = doc
            .pointer("/$defs/noInvocationsAssert/properties/provider/enum")
            .and_then(Value::as_array)
            .expect("noInvocations provider enum")
            .iter()
            .filter_map(Value::as_str)
            .collect();
        ni_provs.sort_unstable();
        assert_eq!(ni_provs, expected_provs);

        let mut fp_keys: Vec<&str> = doc
            .pointer("/properties/fixtures/properties/fakeProviders/properties")
            .and_then(Value::as_object)
            .expect("fakeProviders properties")
            .keys()
            .map(String::as_str)
            .collect();
        fp_keys.sort_unstable();
        assert_eq!(fp_keys, expected_provs);

        assert_eq!(
            doc.pointer("/properties/steps/items/properties/actor/oneOf/0/enum"),
            Some(&json!(["mobile:standard", "mobile:readonly"]))
        );
        assert_eq!(
            doc.pointer("/properties/steps/items/properties/actor/oneOf/1/not/pattern"),
            Some(&json!("^mobile:"))
        );

        for def in ["recordingAssert", "afRecordingAssert", "ghRecordingAssert"] {
            let props = doc
                .pointer(&format!("/$defs/{def}/properties"))
                .and_then(Value::as_object)
                .expect("def properties");
            assert_eq!(
                props
                    .get("invocationOrder")
                    .and_then(|v| v.get("minimum"))
                    .and_then(Value::as_u64),
                Some(1),
                "{def}.invocationOrder"
            );
            for (k, v) in props {
                if v.get("type").and_then(Value::as_str) == Some("array") {
                    assert_eq!(
                        v.get("minItems").and_then(Value::as_u64),
                        Some(1),
                        "{def}.{k} must require minItems=1"
                    );
                }
            }
        }
        assert!(
            doc.pointer("/$defs/recordingAssert/properties/bypassPresent")
                .is_some()
        );
        assert!(
            doc.pointer("/$defs/recordingAssert/properties/bypassFlagsContains")
                .is_some()
        );
        assert!(
            doc.pointer("/$defs/recordingAssert/properties/bypassFlagsNotContains")
                .is_some()
        );
    }

    #[test]
    fn validates_no_invocations_requires_settled_or_sync_pairing_and_cursor_support() {
        let chk = |d: Value| parse_and_validate_journey(&d.to_string());

        let mut cursor_prov = base_doc();
        cursor_prov["fixtures"]["fakeProviders"] = json!({ "cursor": { "mode": "ok" } });
        cursor_prov["steps"][0]["fakeAssert"] =
            json!({ "noInvocations": { "provider": "cursor" } });
        assert!(
            chk(cursor_prov).is_ok(),
            "cursor provider must be supported"
        );

        let mut missing_cursor = base_doc();
        missing_cursor["fixtures"]["fakeProviders"] = json!({
            "claude": { "mode": "ok" },
            "codex": { "mode": "ok" },
            "agy": { "mode": "ok" }
        });
        missing_cursor["steps"][0]["fakeAssert"] = json!({ "noInvocations": {} });
        assert!(
            chk(missing_cursor).is_err(),
            "noInvocations without provider must require cursor stubbed too"
        );

        let mut racy_same_step = base_doc();
        racy_same_step["steps"][0]["api"] = json!({
            "method": "POST",
            "path": "/api/sessions",
            "expectStatus": 201
        });
        racy_same_step["steps"][0]["fakeAssert"] = json!({ "noInvocations": {} });
        assert!(
            chk(racy_same_step).is_err(),
            "2xx POST without waitTerminal must reject noInvocations"
        );

        let mut racy_cross_step = base_doc();
        racy_cross_step["steps"] = json!([
            {
                "id": "s1",
                "tier": "T0",
                "actor": "clientA",
                "intent": "launch session without waiting",
                "api": { "method": "POST", "path": "/api/sessions", "expectStatus": 201 }
            },
            {
                "id": "s2",
                "tier": "T0",
                "actor": "clientA",
                "intent": "check noInvocations without settling s1",
                "fakeAssert": { "noInvocations": {} }
            }
        ]);
        assert!(
            chk(racy_cross_step).is_err(),
            "noInvocations after unsettled async step must fail"
        );

        let mut settled_same_step = base_doc();
        settled_same_step["steps"][0]["api"] = json!({
            "method": "POST",
            "path": "/api/sessions",
            "expectStatus": 201,
            "waitTerminal": "session"
        });
        settled_same_step["steps"][0]["fakeAssert"] = json!({ "noInvocations": {} });
        assert!(chk(settled_same_step).is_ok());

        let mut denied_same_step = base_doc();
        denied_same_step["steps"][0]["api"] = json!({
            "method": "POST",
            "path": "/api/sessions",
            "expectStatus": 403
        });
        denied_same_step["steps"][0]["fakeAssert"] = json!({ "noInvocations": {} });
        assert!(chk(denied_same_step).is_ok());

        let mut get_same_step = base_doc();
        get_same_step["steps"][0]["api"] = json!({
            "method": "GET",
            "path": "/api/setup/status?refresh=1",
            "expectStatus": 200
        });
        get_same_step["steps"][0]["fakeAssert"] = json!({ "noInvocations": {} });
        assert!(chk(get_same_step).is_ok());
    }

    #[test]
    fn rejects_no_invocations_after_unsettled_bots_rooms_post() {
        let chk = |d: Value| parse_and_validate_journey(&d.to_string());

        let mut unsettled = base_doc();
        unsettled["steps"] = json!([
            {
                "id": "s1",
                "tier": "T0",
                "actor": "clientA",
                "intent": "create bot room without waiting",
                "api": { "method": "POST", "path": "/api/bots/rooms", "expectStatus": 201 }
            },
            {
                "id": "s2",
                "tier": "T0",
                "actor": "clientA",
                "intent": "check noInvocations without settling s1",
                "fakeAssert": { "noInvocations": {} }
            }
        ]);
        let err = chk(unsettled)
            .expect_err("noInvocations after unsettled POST /api/bots/rooms must be rejected");
        assert!(err.contains("unsettled async step 's1'"), "{err}");

        let mut settled = base_doc();
        settled["steps"] = json!([
            {
                "id": "s1",
                "tier": "T0",
                "actor": "clientA",
                "intent": "create bot room and wait terminal",
                "api": {
                    "method": "POST",
                    "path": "/api/bots/rooms",
                    "expectStatus": 201,
                    "waitTerminal": "room"
                }
            },
            {
                "id": "s2",
                "tier": "T0",
                "actor": "clientA",
                "intent": "check noInvocations after settled room",
                "fakeAssert": { "noInvocations": {} }
            }
        ]);
        assert!(chk(settled).is_ok());
    }

    #[test]
    fn rejects_no_invocations_after_unsettled_room_advance_post() {
        let chk = |d: Value| parse_and_validate_journey(&d.to_string());

        for path in ["/api/bots/rooms/r1/advance", "/api/rooms/r1/advance"] {
            let mut unsettled = base_doc();
            unsettled["steps"] = json!([
                {
                    "id": "s1",
                    "tier": "T0",
                    "actor": "clientA",
                    "intent": "advance room without waiting",
                    "api": { "method": "POST", "path": path, "expectStatus": 200 }
                },
                {
                    "id": "s2",
                    "tier": "T0",
                    "actor": "clientA",
                    "intent": "check noInvocations without settling s1",
                    "fakeAssert": { "noInvocations": {} }
                }
            ]);
            let err = chk(unsettled).expect_err(&format!(
                "noInvocations after unsettled POST {path} must be rejected"
            ));
            assert!(err.contains("unsettled async step 's1'"), "{path}: {err}");

            let mut settled = base_doc();
            settled["steps"] = json!([
                {
                    "id": "s1",
                    "tier": "T0",
                    "actor": "clientA",
                    "intent": "advance room and wait terminal",
                    "api": {
                        "method": "POST",
                        "path": path,
                        "expectStatus": 200,
                        "waitTerminal": "room"
                    }
                },
                {
                    "id": "s2",
                    "tier": "T0",
                    "actor": "clientA",
                    "intent": "check noInvocations after settled room advance",
                    "fakeAssert": { "noInvocations": {} }
                }
            ]);
            assert!(chk(settled).is_ok(), "{path}");
        }
    }

    #[test]
    fn rejects_no_invocations_after_unsettled_room_chains_and_summary_chain_post() {
        let chk = |d: Value| parse_and_validate_journey(&d.to_string());

        for path in [
            "/api/bots/rooms/r1/chains",
            "/api/rooms/r1/chains",
            "/api/bots/rooms/r1/summary-chain",
            "/api/rooms/r1/summary-chain",
        ] {
            let mut unsettled = base_doc();
            unsettled["steps"] = json!([
                {
                    "id": "s1",
                    "tier": "T0",
                    "actor": "clientA",
                    "intent": "start new room chain without waiting",
                    "api": { "method": "POST", "path": path, "expectStatus": 200 }
                },
                {
                    "id": "s2",
                    "tier": "T0",
                    "actor": "clientA",
                    "intent": "check noInvocations without settling s1",
                    "fakeAssert": { "noInvocations": {} }
                }
            ]);
            let err = chk(unsettled).expect_err(&format!(
                "noInvocations after unsettled POST {path} must be rejected"
            ));
            assert!(err.contains("unsettled async step 's1'"), "{path}: {err}");

            let mut settled = base_doc();
            settled["steps"] = json!([
                {
                    "id": "s1",
                    "tier": "T0",
                    "actor": "clientA",
                    "intent": "start new room chain and wait terminal",
                    "api": {
                        "method": "POST",
                        "path": path,
                        "expectStatus": 200,
                        "waitTerminal": "room"
                    }
                },
                {
                    "id": "s2",
                    "tier": "T0",
                    "actor": "clientA",
                    "intent": "check noInvocations after settled room chain",
                    "fakeAssert": { "noInvocations": {} }
                }
            ]);
            assert!(chk(settled).is_ok(), "{path}");
        }
    }

    #[test]
    fn rejects_no_invocations_after_unsettled_session_and_orchestration_async_post() {
        let chk = |d: Value| parse_and_validate_journey(&d.to_string());

        for path in [
            "/api/sessions/s1/steer",
            "/api/sessions/s1/respond",
            "/api/sessions/s1/resume-recovery",
            "/api/sessions/s1/switch-account",
            "/api/sessions/s1/side-chat",
            "/api/sessions/s1/handoff",
            "/api/sessions/s1/review",
            "/api/sessions/s1/queue/m1/send-now",
            "/api/orchestration/orchestrator/messages",
            "/api/orchestration/projects/p1/pm/messages",
            "/api/orchestration/home/project-request",
            "/api/orchestration/home/project-request/b1/confirm",
        ] {
            let mut unsettled = base_doc();
            unsettled["steps"] = json!([
                {
                    "id": "s1",
                    "tier": "T0",
                    "actor": "clientA",
                    "intent": "trigger async session turn without waiting",
                    "api": { "method": "POST", "path": path, "expectStatus": 200 }
                },
                {
                    "id": "s2",
                    "tier": "T0",
                    "actor": "clientA",
                    "intent": "check noInvocations without settling s1",
                    "fakeAssert": { "noInvocations": {} }
                }
            ]);
            let err = chk(unsettled).expect_err(&format!(
                "noInvocations after unsettled POST {path} must be rejected"
            ));
            assert!(err.contains("unsettled async step 's1'"), "{path}: {err}");
        }

        for non_async in [
            "/api/sessions/s1/interrupt",
            "/api/sessions/s1/stop",
            "/api/sessions/s1/compact",
            "/api/sessions/s1/queue",
            "/api/rooms/r1/queue",
            "/api/bots/rooms/r1/queue",
            "/api/rooms/r1/archive",
        ] {
            assert!(
                !is_async_execution_path(non_async),
                "non-async control/queue route must not match: {non_async}"
            );
        }
    }

    #[test]
    fn validates_fake_af_all_board_fixture() {
        let chk = |d: Value| parse_and_validate_journey(&d.to_string());

        let mut ok_doc = base_doc();
        ok_doc["fixtures"]["fakeAf"] = json!(true);
        ok_doc["fixtures"]["fakeAfAllBoard"] = json!({"schema": "af-board/1", "projects": []});
        assert!(chk(ok_doc).is_ok());

        let mut missing_flag = base_doc();
        missing_flag["fixtures"]["fakeAfAllBoard"] =
            json!({"schema": "af-board/1", "projects": []});
        assert!(
            chk(missing_flag)
                .expect_err("fakeAfAllBoard without fakeAf must fail")
                .contains("fakeAf=true")
        );

        let mut bad_type = base_doc();
        bad_type["fixtures"]["fakeAf"] = json!(true);
        bad_type["fixtures"]["fakeAfAllBoard"] = json!([]);
        assert!(
            chk(bad_type)
                .expect_err("non-object fakeAfAllBoard must fail")
                .contains("JSON object")
        );
    }
}
