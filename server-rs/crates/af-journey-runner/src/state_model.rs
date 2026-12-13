use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use http::{Method, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::fake_cli::FakeProviderSpec;
use crate::sandbox::{OutOfProcessSandbox, RunnerPaths, SandboxLaunchConfig};
use crate::ui_core::replay::CachedUiStep;
use crate::ui_core::{
    Action, ReplayError, SemanticNode, SnapshotFixtureDriver, Surface, TraceTargetDescriptor,
    UiRecording, validate_binding,
};

pub const STATE_MODEL_CONTRACT_VERSION: u32 = 1;
const MODEL_LEASE_ID: &str = "c50-state-model-lease";

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ModelProvider {
    Claude,
    Codex,
    Agy,
}

impl ModelProvider {
    pub const ALL: [Self; 3] = [Self::Claude, Self::Codex, Self::Agy];

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Agy => "agy",
        }
    }

    pub fn parse(raw: &str) -> Result<Self, String> {
        match raw.trim().to_ascii_lowercase().as_str() {
            "claude" => Ok(Self::Claude),
            "codex" => Ok(Self::Codex),
            "agy" => Ok(Self::Agy),
            other => Err(format!("unsupported model provider '{other}'")),
        }
    }
}

pub fn parse_surface(raw: &str) -> Result<Surface, String> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "web" => Ok(Surface::Web),
        "gpui" => Ok(Surface::Gpui),
        "android" => Ok(Surface::Android),
        "ios" => Ok(Surface::Ios),
        other => Err(format!("unsupported surface '{other}'")),
    }
}

pub fn surface_name(surface: Surface) -> &'static str {
    match surface {
        Surface::Web => "web",
        Surface::Gpui => "gpui",
        Surface::Android => "android",
        Surface::Ios => "ios",
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum EvidenceAuthority {
    ExplorationMcp,
    ClassARunner,
}

pub fn require_class_a_authority(authority: EvidenceAuthority) -> Result<(), String> {
    match authority {
        EvidenceAuthority::ClassARunner => Ok(()),
        EvidenceAuthority::ExplorationMcp => {
            Err("EVIDENCE_AUTHORITY_REJECTED: exploration MCP cannot issue Class A verdict".into())
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct BuildIdentity {
    pub commit_sha: String,
    pub build_id: String,
}

impl BuildIdentity {
    pub fn validate(&self) -> Result<(), String> {
        validate_binding(&self.build_id, &self.commit_sha, None)
            .map_err(|e| format!("invalid build identity: {e}"))
    }

    pub fn matches(&self, other: &Self) -> bool {
        self.commit_sha == other.commit_sha && self.build_id == other.build_id
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelActor {
    Owner,
    MobileStandard,
    MobileReadonly,
    RevokedMobile,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ApprovalDecision {
    Approve,
    Deny,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NegativeControl {
    AllowBuildCacheMismatch,
    AllowWrongUiElement,
    IgnoreReadonlyDenial,
    IgnoreRevokedCredential,
    IgnoreRestartDivergence,
    IgnoreDuplicateApprovalSideEffect,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum GuardControl {
    #[default]
    Enforced,
    Disabled(NegativeControl),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "cmd", rename_all = "snake_case", deny_unknown_fields)]
pub enum JourneyCommand {
    UpdateTone {
        preset: String,
        actor: ModelActor,
    },
    CreateBot {
        slug: String,
        display_name: String,
        actor: ModelActor,
    },
    StartSessionTurn {
        provider: ModelProvider,
        prompt: String,
        actor: ModelActor,
    },
    ReadSecrets {
        actor: ModelActor,
    },
    ProvisionAndRevokeMobile {
        scope: String,
    },
    CheckRestartPersistence,
    ReplayRecordedUi {
        surface: Surface,
        cache_commit_sha: String,
        target_test_id: String,
        live_test_id: String,
        action_value: String,
    },
    DecideApprovalRace {
        request_key: String,
        first_decision: ApprovalDecision,
        second_decision: ApprovalDecision,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GeneratorConfig {
    pub seed: u64,
    pub surface: Surface,
    pub provider: ModelProvider,
    pub length: usize,
    pub build: BuildIdentity,
    pub class_b_off: bool,
}

struct SplitMix64(u64);

impl SplitMix64 {
    fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e3779b97f4a7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d049bb133111eb);
        z ^ (z >> 31)
    }

    fn pick(&mut self, bound: usize) -> usize {
        if bound == 0 {
            return 0;
        }
        (self.next_u64() as usize) % bound
    }
}

pub fn other_build_sha(commit_sha: &str) -> String {
    let mut chars: Vec<char> = commit_sha.chars().collect();
    if let Some(first) = chars.first_mut() {
        *first = if *first == '0' { '1' } else { '0' };
    }
    chars.into_iter().collect()
}

pub fn generate_sequence(cfg: &GeneratorConfig) -> Vec<JourneyCommand> {
    let mut rng = SplitMix64(cfg.seed);
    let len = cfg.length.max(1);
    let presets = ["concise", "friendly", "default", "none"];
    let bot_slugs = ["sm-bot-a", "sm-bot-b", "sm-bot-c"];
    let mut out = Vec::with_capacity(len);
    let mut has_revoked = false;
    let alt_sha = other_build_sha(&cfg.build.commit_sha);

    for step in 0..len {
        if step + 1 == len && len >= 3 {
            out.push(JourneyCommand::CheckRestartPersistence);
            continue;
        }
        let kind = rng.pick(8);
        let cmd = match kind {
            0 => {
                let actor = match rng.pick(3) {
                    0 => ModelActor::Owner,
                    1 => ModelActor::MobileReadonly,
                    _ if has_revoked => ModelActor::RevokedMobile,
                    _ => ModelActor::Owner,
                };
                JourneyCommand::UpdateTone {
                    preset: presets[rng.pick(presets.len())].to_owned(),
                    actor,
                }
            }
            1 => {
                let slug = bot_slugs[rng.pick(bot_slugs.len())].to_owned();
                let actor = match rng.pick(3) {
                    0 => ModelActor::Owner,
                    1 => ModelActor::MobileReadonly,
                    _ if has_revoked => ModelActor::RevokedMobile,
                    _ => ModelActor::Owner,
                };
                JourneyCommand::CreateBot {
                    display_name: format!("StateModel {slug}"),
                    slug,
                    actor,
                }
            }
            2 => {
                let actor = match rng.pick(3) {
                    0 => ModelActor::Owner,
                    1 => ModelActor::MobileReadonly,
                    _ if has_revoked => ModelActor::RevokedMobile,
                    _ => ModelActor::Owner,
                };
                JourneyCommand::StartSessionTurn {
                    provider: cfg.provider,
                    prompt: format!("seed-{:x}-step-{step}", cfg.seed),
                    actor,
                }
            }
            3 => {
                let actor = match rng.pick(4) {
                    0 => ModelActor::Owner,
                    1 => ModelActor::MobileStandard,
                    2 => ModelActor::MobileReadonly,
                    _ if has_revoked => ModelActor::RevokedMobile,
                    _ => ModelActor::MobileStandard,
                };
                JourneyCommand::ReadSecrets { actor }
            }
            4 => {
                has_revoked = true;
                let scope = if rng.pick(2) == 0 {
                    "mobile:standard"
                } else {
                    "mobile:readonly"
                };
                JourneyCommand::ProvisionAndRevokeMobile {
                    scope: scope.to_owned(),
                }
            }
            5 => {
                let mode = rng.pick(3);
                let cache_commit_sha = if mode == 1 {
                    alt_sha.clone()
                } else {
                    cfg.build.commit_sha.clone()
                };
                let live_test_id = if mode == 2 {
                    "wrong-search-input".to_owned()
                } else {
                    "search-query-input".to_owned()
                };
                JourneyCommand::ReplayRecordedUi {
                    surface: cfg.surface,
                    cache_commit_sha,
                    target_test_id: "search-query-input".to_owned(),
                    live_test_id,
                    action_value: format!("query-{step}"),
                }
            }
            6 => {
                let first = if rng.pick(2) == 0 {
                    ApprovalDecision::Approve
                } else {
                    ApprovalDecision::Deny
                };
                let second = if rng.pick(2) == 0 {
                    ApprovalDecision::Deny
                } else {
                    ApprovalDecision::Approve
                };
                JourneyCommand::DecideApprovalRace {
                    request_key: format!("apr-{}", rng.pick(3)),
                    first_decision: first,
                    second_decision: second,
                }
            }
            _ => JourneyCommand::CheckRestartPersistence,
        };
        out.push(cmd);
    }
    out
}

pub fn with_surface(commands: &[JourneyCommand], surface: Surface) -> Vec<JourneyCommand> {
    commands
        .iter()
        .cloned()
        .map(|cmd| match cmd {
            JourneyCommand::ReplayRecordedUi {
                cache_commit_sha,
                target_test_id,
                live_test_id,
                action_value,
                ..
            } => JourneyCommand::ReplayRecordedUi {
                surface,
                cache_commit_sha,
                target_test_id,
                live_test_id,
                action_value,
            },
            other => other,
        })
        .collect()
}

pub fn with_provider(commands: &[JourneyCommand], provider: ModelProvider) -> Vec<JourneyCommand> {
    commands
        .iter()
        .cloned()
        .map(|cmd| match cmd {
            JourneyCommand::StartSessionTurn { prompt, actor, .. } => {
                JourneyCommand::StartSessionTurn {
                    provider,
                    prompt,
                    actor,
                }
            }
            other => other,
        })
        .collect()
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct SideEffectCounts {
    pub provider_invocations: BTreeMap<String, usize>,
    pub total_provider_invocations: usize,
    pub persisted_bot_count: usize,
    pub settings_mutations: usize,
    pub rejected_mutation_attempts: usize,
    pub denied_side_effects: usize,
    pub approval_decisions: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct StepTrace {
    pub index: usize,
    pub command: JourneyCommand,
    pub accessibility_elements: Vec<TraceTargetDescriptor>,
    pub http_method: Option<String>,
    pub http_path: Option<String>,
    pub http_status: Option<u16>,
    pub server_result: Value,
    pub side_effects_after: SideEffectCounts,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct MismatchReport {
    pub step_index: usize,
    pub code: String,
    pub message: String,
    pub accessibility_elements: Vec<TraceTargetDescriptor>,
    pub server_result: Value,
    pub restart_result: Option<Value>,
    pub side_effects: SideEffectCounts,
    pub trace: Vec<StepTrace>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunOutcome {
    Pass {
        steps_executed: usize,
        side_effects: SideEffectCounts,
        restart_verified: bool,
    },
    Mismatch(MismatchReport),
    HarnessError(String),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShrinkResult {
    pub original: Vec<JourneyCommand>,
    pub minimal: Vec<JourneyCommand>,
    pub initial_mismatch: MismatchReport,
    pub minimal_mismatch: MismatchReport,
    pub shrink_attempts: usize,
}

fn simplify_command(cmd: &JourneyCommand) -> Option<JourneyCommand> {
    match cmd {
        JourneyCommand::StartSessionTurn {
            provider,
            prompt,
            actor,
        } if prompt.len() > 2 => Some(JourneyCommand::StartSessionTurn {
            provider: *provider,
            prompt: "ok".to_owned(),
            actor: *actor,
        }),
        JourneyCommand::CreateBot {
            slug,
            display_name,
            actor,
        } if display_name != slug => Some(JourneyCommand::CreateBot {
            slug: slug.clone(),
            display_name: slug.clone(),
            actor: *actor,
        }),
        JourneyCommand::ReplayRecordedUi {
            surface,
            cache_commit_sha,
            target_test_id,
            live_test_id,
            action_value,
        } if action_value != "q" => Some(JourneyCommand::ReplayRecordedUi {
            surface: *surface,
            cache_commit_sha: cache_commit_sha.clone(),
            target_test_id: target_test_id.clone(),
            live_test_id: live_test_id.clone(),
            action_value: "q".to_owned(),
        }),
        _ => None,
    }
}

pub async fn shrink_sequence<F, Fut>(
    original: &[JourneyCommand],
    initial_mismatch: MismatchReport,
    mut eval: F,
) -> ShrinkResult
where
    F: FnMut(Vec<JourneyCommand>) -> Fut,
    Fut: std::future::Future<Output = RunOutcome>,
{
    let target_code = initial_mismatch.code.clone();
    let mut best = original.to_vec();
    let mut best_mismatch = initial_mismatch.clone();
    let mut attempts = 0usize;

    let prefix_len = (best_mismatch.step_index + 1).min(best.len());
    if prefix_len > 0 && prefix_len < best.len() {
        attempts += 1;
        let cand = best[..prefix_len].to_vec();
        if let RunOutcome::Mismatch(rep) = eval(cand.clone()).await
            && rep.code == target_code
        {
            best = cand;
            best_mismatch = rep;
        }
    }

    let mut granularity = 2usize;
    while best.len() > 1 {
        let mut reduced = false;
        let chunk_size = best.len().div_ceil(granularity);
        let mut start = 0usize;
        while start < best.len() {
            let end = (start + chunk_size).min(best.len());
            if end - start < best.len() {
                let mut cand = Vec::with_capacity(best.len() - (end - start));
                cand.extend_from_slice(&best[..start]);
                cand.extend_from_slice(&best[end..]);
                if !cand.is_empty() {
                    attempts += 1;
                    if let RunOutcome::Mismatch(rep) = eval(cand.clone()).await
                        && rep.code == target_code
                    {
                        best = cand;
                        best_mismatch = rep;
                        granularity = (granularity - 1).max(2);
                        reduced = true;
                        break;
                    }
                }
            }
            start = end;
        }
        if !reduced {
            if granularity >= best.len() {
                break;
            }
            granularity = (granularity * 2).min(best.len());
        }
    }

    for idx in 0..best.len() {
        if let Some(simpler) = simplify_command(&best[idx]) {
            let mut cand = best.clone();
            cand[idx] = simpler;
            attempts += 1;
            if let RunOutcome::Mismatch(rep) = eval(cand.clone()).await
                && rep.code == target_code
            {
                best = cand;
                best_mismatch = rep;
            }
        }
    }

    ShrinkResult {
        original: original.to_vec(),
        minimal: best,
        initial_mismatch,
        minimal_mismatch: best_mismatch,
        shrink_attempts: attempts,
    }
}

pub fn shrink_sequence_sync<F>(
    original: &[JourneyCommand],
    initial_mismatch: MismatchReport,
    mut eval: F,
) -> ShrinkResult
where
    F: FnMut(&[JourneyCommand]) -> RunOutcome,
{
    let target_code = initial_mismatch.code.clone();
    let mut best = original.to_vec();
    let mut best_mismatch = initial_mismatch.clone();
    let mut attempts = 0usize;

    let prefix_len = (best_mismatch.step_index + 1).min(best.len());
    if prefix_len > 0 && prefix_len < best.len() {
        attempts += 1;
        let cand = best[..prefix_len].to_vec();
        if let RunOutcome::Mismatch(rep) = eval(&cand)
            && rep.code == target_code
        {
            best = cand;
            best_mismatch = rep;
        }
    }

    let mut granularity = 2usize;
    while best.len() > 1 {
        let mut reduced = false;
        let chunk_size = best.len().div_ceil(granularity);
        let mut start = 0usize;
        while start < best.len() {
            let end = (start + chunk_size).min(best.len());
            if end - start < best.len() {
                let mut cand = Vec::with_capacity(best.len() - (end - start));
                cand.extend_from_slice(&best[..start]);
                cand.extend_from_slice(&best[end..]);
                if !cand.is_empty() {
                    attempts += 1;
                    if let RunOutcome::Mismatch(rep) = eval(&cand)
                        && rep.code == target_code
                    {
                        best = cand;
                        best_mismatch = rep;
                        granularity = (granularity - 1).max(2);
                        reduced = true;
                        break;
                    }
                }
            }
            start = end;
        }
        if !reduced {
            if granularity >= best.len() {
                break;
            }
            granularity = (granularity * 2).min(best.len());
        }
    }

    for idx in 0..best.len() {
        if let Some(simpler) = simplify_command(&best[idx]) {
            let mut cand = best.clone();
            cand[idx] = simpler;
            attempts += 1;
            if let RunOutcome::Mismatch(rep) = eval(&cand)
                && rep.code == target_code
            {
                best = cand;
                best_mismatch = rep;
            }
        }
    }

    ShrinkResult {
        original: original.to_vec(),
        minimal: best,
        initial_mismatch,
        minimal_mismatch: best_mismatch,
        shrink_attempts: attempts,
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CounterexampleArtifact {
    pub schema_version: u32,
    pub authority: EvidenceAuthority,
    pub seed: String,
    pub build: BuildIdentity,
    pub surface: Surface,
    pub provider: ModelProvider,
    pub class_b_off: bool,
    pub original_commands: Vec<JourneyCommand>,
    pub minimal_commands: Vec<JourneyCommand>,
    pub mismatch_code: String,
    pub mismatch_message: String,
    pub accessibility_elements: Vec<TraceTargetDescriptor>,
    pub server_result: Value,
    pub restart_result: Option<Value>,
    pub side_effects: SideEffectCounts,
    pub minimal_trace: Vec<StepTrace>,
    pub sha256: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct ArtifactDigestInput<'a> {
    schema_version: u32,
    authority: EvidenceAuthority,
    seed: &'a str,
    build: &'a BuildIdentity,
    surface: Surface,
    provider: ModelProvider,
    class_b_off: bool,
    original_commands: &'a [JourneyCommand],
    minimal_commands: &'a [JourneyCommand],
    mismatch_code: &'a str,
    mismatch_message: &'a str,
    accessibility_elements: &'a [TraceTargetDescriptor],
    server_result: &'a Value,
    restart_result: &'a Option<Value>,
    side_effects: &'a SideEffectCounts,
    minimal_trace: &'a [StepTrace],
}

fn redact_value(value: &Value) -> Value {
    match value {
        Value::String(s) => Value::String(af_redact::RedactedText::redact(s).into_inner()),
        Value::Array(items) => Value::Array(items.iter().map(redact_value).collect()),
        Value::Object(map) => Value::Object(
            map.iter()
                .map(|(k, v)| (k.clone(), redact_value(v)))
                .collect(),
        ),
        other => other.clone(),
    }
}

fn redact_target(target: &TraceTargetDescriptor) -> TraceTargetDescriptor {
    let mut out = target.clone();
    out.test_id = af_redact::RedactedText::redact(&out.test_id).into_inner();
    out.kind = af_redact::RedactedText::redact(&out.kind).into_inner();
    out.label = af_redact::RedactedText::redact(&out.label).into_inner();
    out.placeholder = af_redact::RedactedText::redact(&out.placeholder).into_inner();
    out.text = af_redact::RedactedText::redact(&out.text).into_inner();
    out.container = out
        .container
        .as_deref()
        .map(|c| af_redact::RedactedText::redact(c).into_inner());
    out
}

impl CounterexampleArtifact {
    pub fn from_shrink(cfg: &GeneratorConfig, shrink: &ShrinkResult) -> Result<Self, String> {
        cfg.build.validate()?;
        let seed = format!("0x{:016x}", cfg.seed);
        let server_result = redact_value(&shrink.minimal_mismatch.server_result);
        let restart_result = shrink
            .minimal_mismatch
            .restart_result
            .as_ref()
            .map(redact_value);
        let minimal_trace: Vec<StepTrace> = shrink
            .minimal_mismatch
            .trace
            .iter()
            .cloned()
            .map(|mut step| {
                step.server_result = redact_value(&step.server_result);
                step.accessibility_elements = step
                    .accessibility_elements
                    .iter()
                    .map(redact_target)
                    .collect();
                step
            })
            .collect();
        let accessibility_elements = shrink
            .minimal_mismatch
            .accessibility_elements
            .iter()
            .map(redact_target)
            .collect();
        let mismatch_message =
            af_redact::RedactedText::redact(&shrink.minimal_mismatch.message).into_inner();
        let mut artifact = Self {
            schema_version: STATE_MODEL_CONTRACT_VERSION,
            authority: EvidenceAuthority::ClassARunner,
            seed,
            build: cfg.build.clone(),
            surface: cfg.surface,
            provider: cfg.provider,
            class_b_off: cfg.class_b_off,
            original_commands: shrink.original.clone(),
            minimal_commands: shrink.minimal.clone(),
            mismatch_code: shrink.minimal_mismatch.code.clone(),
            mismatch_message,
            accessibility_elements,
            server_result,
            restart_result,
            side_effects: shrink.minimal_mismatch.side_effects.clone(),
            minimal_trace,
            sha256: String::new(),
        };
        artifact.sha256 = artifact.compute_sha256()?;
        Ok(artifact)
    }

    pub fn compute_sha256(&self) -> Result<String, String> {
        let input = ArtifactDigestInput {
            schema_version: self.schema_version,
            authority: self.authority,
            seed: &self.seed,
            build: &self.build,
            surface: self.surface,
            provider: self.provider,
            class_b_off: self.class_b_off,
            original_commands: &self.original_commands,
            minimal_commands: &self.minimal_commands,
            mismatch_code: &self.mismatch_code,
            mismatch_message: &self.mismatch_message,
            accessibility_elements: &self.accessibility_elements,
            server_result: &self.server_result,
            restart_result: &self.restart_result,
            side_effects: &self.side_effects,
            minimal_trace: &self.minimal_trace,
        };
        let bytes = serde_json::to_vec(&input).map_err(|e| e.to_string())?;
        Ok(af_redact::sha256_hex(&bytes))
    }

    pub fn verify_for_build(&self, expected_build: &BuildIdentity) -> Result<(), String> {
        if self.schema_version != STATE_MODEL_CONTRACT_VERSION {
            return Err(format!(
                "unsupported counterexample schemaVersion {}",
                self.schema_version
            ));
        }
        require_class_a_authority(self.authority)?;
        self.build.validate()?;
        expected_build.validate()?;
        if self.minimal_commands.is_empty() || self.original_commands.is_empty() {
            return Err("counterexample commands must be non-empty".into());
        }
        if self.minimal_commands.len() > self.original_commands.len() {
            return Err("minimal_commands cannot exceed original_commands".into());
        }
        let expected_digest = self.compute_sha256()?;
        if self.sha256 != expected_digest {
            return Err("COUNTEREXAMPLE_DIGEST_MISMATCH".into());
        }
        if !self.build.matches(expected_build) {
            return Err(format!(
                "UI_BUILD_MISMATCH: artifact build {}:{} != expected {}:{}",
                self.build.build_id,
                self.build.commit_sha,
                expected_build.build_id,
                expected_build.commit_sha
            ));
        }
        Ok(())
    }

    pub fn save_to_dir(&self, dir: &Path) -> Result<PathBuf, String> {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let filename = format!(
            "counterexample-{}-{}-{}.json",
            surface_name(self.surface),
            self.provider.as_str(),
            self.seed
        );
        let path = dir.join(filename);
        let bytes = serde_json::to_vec_pretty(self).map_err(|e| e.to_string())?;
        fs::write(&path, bytes).map_err(|e| e.to_string())?;
        Ok(path)
    }

    pub fn load_and_verify(path: &Path, expected_build: &BuildIdentity) -> Result<Self, String> {
        let raw = fs::read_to_string(path).map_err(|e| format!("read counterexample: {e}"))?;
        let artifact: Self =
            serde_json::from_str(&raw).map_err(|e| format!("parse counterexample: {e}"))?;
        artifact.verify_for_build(expected_build)?;
        Ok(artifact)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub enum StateModelRunReport {
    Passed {
        seed: String,
        surface: Surface,
        provider: ModelProvider,
        build: BuildIdentity,
        class_b_off: bool,
        steps_executed: usize,
        restart_verified: bool,
        side_effects: SideEffectCounts,
    },
    Failed {
        artifact_path: Option<String>,
        shrink_attempts: usize,
        artifact: Box<CounterexampleArtifact>,
    },
}

fn surface_nodes(surface: Surface, test_id: &str, label: &str, kind: &str) -> Vec<SemanticNode> {
    vec![SemanticNode {
        surface,
        kind: kind.to_owned(),
        label: label.to_owned(),
        test_id: test_id.to_owned(),
        text: String::new(),
        placeholder: label.to_owned(),
        value: String::new(),
        secure: false,
        disabled: false,
        focused: false,
        selected: false,
        checked: None,
        container: Some("c50-root".to_owned()),
        bounds: Some([0, 0, 240, 40]),
    }]
}

fn descriptor_for(
    surface: Surface,
    test_id: &str,
    label: &str,
    kind: &str,
) -> TraceTargetDescriptor {
    let nodes = surface_nodes(surface, test_id, label, kind);
    TraceTargetDescriptor::from_nodes(&nodes, 0).expect("single node descriptor")
}

fn start_sandbox_config(
    label: &str,
    paths: &RunnerPaths,
    class_b_off: bool,
) -> SandboxLaunchConfig {
    let providers = ModelProvider::ALL
        .into_iter()
        .map(|p| (p.as_str().to_owned(), FakeProviderSpec::default()))
        .collect();
    let mut cfg = SandboxLaunchConfig::minimal(label, paths, providers);
    cfg.class_b_off = class_b_off;
    cfg
}

struct ModelOracle {
    expected_preset: String,
    created_bots: BTreeSet<String>,
    approvals: BTreeMap<String, ApprovalDecision>,
    side_effects: SideEffectCounts,
    mobile_standard_token: Option<String>,
    mobile_readonly_token: Option<String>,
    revoked_token: Option<String>,
    restart_verified: bool,
    trace: Vec<StepTrace>,
}

impl Default for ModelOracle {
    fn default() -> Self {
        Self {
            expected_preset: "default".to_owned(),
            created_bots: BTreeSet::new(),
            approvals: BTreeMap::new(),
            side_effects: SideEffectCounts::default(),
            mobile_standard_token: None,
            mobile_readonly_token: None,
            revoked_token: None,
            restart_verified: false,
            trace: Vec::new(),
        }
    }
}

impl ModelOracle {
    async fn token_for(
        &mut self,
        sb: &OutOfProcessSandbox,
        actor: ModelActor,
        guard: GuardControl,
        is_mutating: bool,
    ) -> Result<Option<String>, String> {
        match actor {
            ModelActor::Owner => Ok(None),
            ModelActor::MobileStandard => {
                if let Some(tok) = &self.mobile_standard_token {
                    return Ok(Some(tok.clone()));
                }
                let tok = sb.provision_mobile_token("mobile:standard").await?;
                self.mobile_standard_token = Some(tok.clone());
                Ok(Some(tok))
            }
            ModelActor::MobileReadonly => {
                if is_mutating
                    && guard == GuardControl::Disabled(NegativeControl::IgnoreReadonlyDenial)
                {
                    return Ok(None);
                }
                if let Some(tok) = &self.mobile_readonly_token {
                    return Ok(Some(tok.clone()));
                }
                let tok = sb.provision_mobile_token("mobile:readonly").await?;
                self.mobile_readonly_token = Some(tok.clone());
                Ok(Some(tok))
            }
            ModelActor::RevokedMobile => {
                if let Some(tok) = &self.revoked_token {
                    return Ok(Some(tok.clone()));
                }
                let tok = sb.provision_mobile_token("mobile:standard").await?;
                if guard != GuardControl::Disabled(NegativeControl::IgnoreRevokedCredential) {
                    let (st, body) = sb
                        .request_with_token(
                            Method::DELETE,
                            "/api/mobile/devices/current",
                            &tok,
                            None,
                        )
                        .await?;
                    if st != StatusCode::OK {
                        return Err(format!("revoke mobile token failed: {st} {body}"));
                    }
                }
                self.revoked_token = Some(tok.clone());
                Ok(Some(tok))
            }
        }
    }

    async fn send(
        &mut self,
        sb: &OutOfProcessSandbox,
        actor: ModelActor,
        guard: GuardControl,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<(StatusCode, Value), String> {
        let is_mutating = method != Method::GET;
        match self.token_for(sb, actor, guard, is_mutating).await? {
            Some(tok) => sb.request_with_token(method, path, &tok, body).await,
            None => sb.request(method, path, body).await,
        }
    }

    fn mismatch(
        &self,
        step_index: usize,
        code: &str,
        message: String,
        accessibility_elements: Vec<TraceTargetDescriptor>,
        server_result: Value,
        restart_result: Option<Value>,
    ) -> RunOutcome {
        RunOutcome::Mismatch(MismatchReport {
            step_index,
            code: code.to_owned(),
            message,
            accessibility_elements,
            server_result,
            restart_result,
            side_effects: self.side_effects.clone(),
            trace: self.trace.clone(),
        })
    }

    fn record_step(
        &mut self,
        index: usize,
        command: JourneyCommand,
        accessibility_elements: Vec<TraceTargetDescriptor>,
        http: Option<(&str, &str, u16)>,
        server_result: Value,
    ) {
        let (http_method, http_path, http_status) = match http {
            Some((m, p, s)) => (Some(m.to_owned()), Some(p.to_owned()), Some(s)),
            None => (None, None, None),
        };
        self.trace.push(StepTrace {
            index,
            command,
            accessibility_elements,
            http_method,
            http_path,
            http_status,
            server_result,
            side_effects_after: self.side_effects.clone(),
        });
    }
}

async fn check_live_invocations_match(
    sb: &OutOfProcessSandbox,
    oracle: &ModelOracle,
    step_index: usize,
    elements: &[TraceTargetDescriptor],
    server_result: &Value,
) -> Result<(), RunOutcome> {
    let recs = match sb.read_invocations_strict() {
        Ok(r) => r,
        Err(e) => return Err(RunOutcome::HarnessError(e)),
    };
    if recs.len() != oracle.side_effects.total_provider_invocations {
        return Err(oracle.mismatch(
            step_index,
            "UNEXPECTED_SIDE_EFFECT",
            format!(
                "provider invocation count {} != expected {}",
                recs.len(),
                oracle.side_effects.total_provider_invocations
            ),
            elements.to_vec(),
            server_result.clone(),
            None,
        ));
    }
    let mut actual_by_provider: BTreeMap<String, usize> = BTreeMap::new();
    for rec in &recs {
        *actual_by_provider.entry(rec.provider.clone()).or_insert(0) += 1;
    }
    if actual_by_provider != oracle.side_effects.provider_invocations {
        return Err(oracle.mismatch(
            step_index,
            "PROVIDER_ISOLATION_VIOLATION",
            format!(
                "provider invocation map {actual_by_provider:?} != expected {:?}",
                oracle.side_effects.provider_invocations
            ),
            elements.to_vec(),
            server_result.clone(),
            None,
        ));
    }
    Ok(())
}

async fn fetch_persisted_state(
    sb: &OutOfProcessSandbox,
) -> Result<(String, BTreeSet<String>, Value), String> {
    let (snap_st, snap) = sb.request(Method::GET, "/api/snapshot", None).await?;
    if snap_st != StatusCode::OK {
        return Err(format!("GET /api/snapshot failed: {snap_st} {snap}"));
    }
    let preset = snap
        .pointer("/settings/responseStyle/preset")
        .and_then(Value::as_str)
        .unwrap_or("default")
        .to_owned();
    let (bots_st, bots_body) = sb.request(Method::GET, "/api/bots", None).await?;
    if bots_st != StatusCode::OK {
        return Err(format!("GET /api/bots failed: {bots_st} {bots_body}"));
    }
    let mut bot_ids = BTreeSet::new();
    if let Some(arr) = bots_body["bots"].as_array() {
        for item in arr {
            if let Some(id) = item["botId"].as_str() {
                bot_ids.insert(id.to_owned());
            }
        }
    }
    let summary = json!({
        "preset": preset,
        "botIds": bot_ids.iter().cloned().collect::<Vec<_>>(),
    });
    Ok((preset, bot_ids, summary))
}

async fn execute_replay_ui_command(
    surface: Surface,
    cache_commit_sha: &str,
    target_test_id: &str,
    live_test_id: &str,
    action_value: &str,
    expected_build: &BuildIdentity,
    guard: GuardControl,
) -> Result<(Vec<TraceTargetDescriptor>, Value), (String, String, Vec<TraceTargetDescriptor>, Value)>
{
    let recorded_nodes = surface_nodes(surface, target_test_id, "Search", "textbox");
    let expected_el =
        TraceTargetDescriptor::from_nodes(&recorded_nodes, 0).expect("recorded descriptor");
    let mut rec = UiRecording::start(
        MODEL_LEASE_ID.to_owned(),
        cache_commit_sha.to_owned(),
        recorded_nodes,
        "",
    )
    .map_err(|e| {
        (
            "UI_RECORDING_ERROR".to_owned(),
            e,
            vec![expected_el.clone()],
            json!({"phase": "record_start"}),
        )
    })?;
    rec.act(
        "@e1",
        Action::Fill {
            value: action_value.to_owned(),
        },
    )
    .await
    .map_err(|e| {
        (
            "UI_RECORDING_ERROR".to_owned(),
            e,
            vec![expected_el.clone()],
            json!({"phase": "record_act"}),
        )
    })?;
    rec.assert_ref("@e1", None).await.map_err(|e| {
        (
            "UI_RECORDING_ERROR".to_owned(),
            e,
            vec![expected_el.clone()],
            json!({"phase": "record_assert"}),
        )
    })?;
    let bundle = rec.bundle().map_err(|e| {
        (
            "UI_RECORDING_ERROR".to_owned(),
            e,
            vec![expected_el.clone()],
            json!({"phase": "record_bundle"}),
        )
    })?;
    let cache_sha256 = af_redact::sha256_hex(bundle.as_bytes());
    let step = CachedUiStep {
        cache_sha256,
        lease_id: MODEL_LEASE_ID.to_owned(),
        commit_sha: cache_commit_sha.to_owned(),
        session_id: None,
    };

    let live_nodes = surface_nodes(surface, live_test_id, "Search", "textbox");
    let live_el = TraceTargetDescriptor::from_nodes(&live_nodes, 0).expect("live descriptor");
    let mut driver = SnapshotFixtureDriver::new(live_nodes);
    let check_commit = if guard == GuardControl::Disabled(NegativeControl::AllowBuildCacheMismatch)
    {
        None
    } else {
        Some(expected_build.commit_sha.as_str())
    };
    let strict_binding = guard != GuardControl::Disabled(NegativeControl::AllowWrongUiElement);
    let replay_res = step
        .replay_with_driver(bundle.as_bytes(), check_commit, strict_binding, &mut driver)
        .await;

    let build_differs = cache_commit_sha != expected_build.commit_sha;
    let element_differs = live_test_id != target_test_id;

    match (build_differs, element_differs, replay_res) {
        (true, _, Err(ReplayError::Harness(msg))) if msg.contains("UI_BUILD_MISMATCH") => Ok((
            vec![expected_el, live_el],
            json!({"replay": "rejected_build_mismatch", "detail": msg}),
        )),
        (true, _, Ok(_)) => Err((
            "UI_BUILD_MISMATCH_UNCAUGHT".to_owned(),
            format!(
                "stale cache for build '{cache_commit_sha}' succeeded on expected build '{}'",
                expected_build.commit_sha
            ),
            vec![expected_el, live_el],
            json!({"replay": "unexpected_pass", "cacheCommitSha": cache_commit_sha, "expectedCommitSha": expected_build.commit_sha}),
        )),
        (true, _, Err(other)) => Err((
            "UI_BUILD_MISMATCH_WRONG_ERROR".to_owned(),
            other.to_string(),
            vec![expected_el, live_el],
            json!({"replay": "wrong_error", "error": other.to_string()}),
        )),
        (false, true, Err(ReplayError::Assertion(msg)))
            if msg.contains("UI_WRONG_ELEMENT") || msg.contains("TargetNotFound") =>
        {
            Ok((
                vec![expected_el, live_el],
                json!({"replay": "rejected_wrong_element", "detail": msg}),
            ))
        }
        (false, true, Ok(_)) => Err((
            "UI_WRONG_ELEMENT_UNCAUGHT".to_owned(),
            format!(
                "wrong element '{live_test_id}' succeeded for recorded target '{target_test_id}'"
            ),
            vec![expected_el, live_el],
            json!({"replay": "unexpected_pass", "recordedTarget": target_test_id, "liveTarget": live_test_id}),
        )),
        (false, true, Err(other)) => Err((
            "UI_WRONG_ELEMENT_WRONG_ERROR".to_owned(),
            other.to_string(),
            vec![expected_el, live_el],
            json!({"replay": "wrong_error", "error": other.to_string()}),
        )),
        (false, false, Ok(touched)) => Ok((
            touched,
            json!({"replay": "ok", "finalValue": driver.nodes()[0].value}),
        )),
        (false, false, Err(err)) => Err((
            "UI_REPLAY_FAILED".to_owned(),
            err.to_string(),
            vec![expected_el, live_el],
            json!({"replay": "failed", "error": err.to_string()}),
        )),
    }
}

pub async fn run_sequence_against_real_server(
    commands: &[JourneyCommand],
    surface: Surface,
    build: &BuildIdentity,
    class_b_off: bool,
    guard: GuardControl,
    paths: &RunnerPaths,
) -> RunOutcome {
    if let Err(e) = build.validate() {
        return RunOutcome::HarnessError(e);
    }
    let cfg = start_sandbox_config(
        &format!("c50-{}", surface_name(surface)),
        paths,
        class_b_off,
    );
    let mut sb = match OutOfProcessSandbox::start(cfg).await {
        Ok(sb) => sb,
        Err(e) => return RunOutcome::HarnessError(e),
    };
    let mut oracle = ModelOracle::default();

    let outcome = async {
        for (idx, cmd) in commands.iter().enumerate() {
            match cmd {
                JourneyCommand::UpdateTone { preset, actor } => {
                    let elements = vec![
                        descriptor_for(surface, "settings-tone-preset", "Tone Preset", "combobox"),
                        descriptor_for(surface, "settings-save-btn", "Save Settings", "button"),
                    ];
                    let body = json!({ "responseStyle": { "preset": preset } });
                    let (st, resp) = match oracle
                        .send(
                            &sb,
                            *actor,
                            guard,
                            Method::PATCH,
                            "/api/settings",
                            Some(body),
                        )
                        .await
                    {
                        Ok(r) => r,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    let code = st.as_u16();
                    match actor {
                        ModelActor::Owner | ModelActor::MobileStandard => {
                            if st != StatusCode::OK {
                                oracle.record_step(
                                    idx,
                                    cmd.clone(),
                                    elements.clone(),
                                    Some(("PATCH", "/api/settings", code)),
                                    resp.clone(),
                                );
                                return oracle.mismatch(
                                    idx,
                                    "STATE_DIVERGENCE",
                                    format!("{actor:?} PATCH /api/settings returned {code}"),
                                    elements,
                                    resp,
                                    None,
                                );
                            }
                            oracle.expected_preset = preset.clone();
                            oracle.side_effects.settings_mutations += 1;
                        }
                        ModelActor::MobileReadonly => {
                            oracle.side_effects.rejected_mutation_attempts += 1;
                            if st != StatusCode::FORBIDDEN {
                                oracle.side_effects.denied_side_effects += 1;
                                oracle.record_step(
                                    idx,
                                    cmd.clone(),
                                    elements.clone(),
                                    Some(("PATCH", "/api/settings", code)),
                                    resp.clone(),
                                );
                                return oracle.mismatch(
                                    idx,
                                    "READONLY_MUTATION_ALLOWED",
                                    format!(
                                        "mobile:readonly PATCH /api/settings expected 403 got {code}"
                                    ),
                                    elements,
                                    resp,
                                    None,
                                );
                            }
                        }
                        ModelActor::RevokedMobile => {
                            oracle.side_effects.rejected_mutation_attempts += 1;
                            if st != StatusCode::UNAUTHORIZED {
                                oracle.side_effects.denied_side_effects += 1;
                                oracle.record_step(
                                    idx,
                                    cmd.clone(),
                                    elements.clone(),
                                    Some(("PATCH", "/api/settings", code)),
                                    resp.clone(),
                                );
                                return oracle.mismatch(
                                    idx,
                                    "REVOKED_CREDENTIAL_ACCEPTED",
                                    format!(
                                        "revoked token PATCH /api/settings expected 401 got {code}"
                                    ),
                                    elements,
                                    resp,
                                    None,
                                );
                            }
                        }
                    }
                    oracle.record_step(
                        idx,
                        cmd.clone(),
                        elements.clone(),
                        Some(("PATCH", "/api/settings", code)),
                        resp.clone(),
                    );
                    if let Err(fail) =
                        check_live_invocations_match(&sb, &oracle, idx, &elements, &resp).await
                    {
                        return fail;
                    }
                }
                JourneyCommand::CreateBot {
                    slug,
                    display_name,
                    actor,
                } => {
                    let elements = vec![
                        descriptor_for(surface, "bot-create-name", "Bot Name", "textbox"),
                        descriptor_for(surface, "bot-create-submit", "Create Bot", "button"),
                    ];
                    let body = json!({
                        "botId": slug,
                        "slug": slug,
                        "displayName": display_name,
                        "role": "assistant",
                        "agentHarness": "claude",
                        "model": "claude-sonnet-4-6",
                        "instructionsMd": "C50 state model bot"
                    });
                    let (st, resp) = match oracle
                        .send(&sb, *actor, guard, Method::POST, "/api/bots", Some(body))
                        .await
                    {
                        Ok(r) => r,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    let code = st.as_u16();
                    let already_exists = oracle.created_bots.contains(slug);
                    match actor {
                        ModelActor::Owner | ModelActor::MobileStandard => {
                            let ok = if already_exists {
                                st == StatusCode::CONFLICT
                                    || (st == StatusCode::INTERNAL_SERVER_ERROR
                                        && resp
                                            .pointer("/error/message")
                                            .and_then(Value::as_str)
                                            .is_some_and(|m| m.contains("UNIQUE constraint")))
                            } else {
                                st == StatusCode::CREATED
                            };
                            if !ok {
                                oracle.record_step(
                                    idx,
                                    cmd.clone(),
                                    elements.clone(),
                                    Some(("POST", "/api/bots", code)),
                                    resp.clone(),
                                );
                                return oracle.mismatch(
                                    idx,
                                    "STATE_DIVERGENCE",
                                    format!(
                                        "POST /api/bots '{slug}' (duplicate={already_exists}) got unexpected status {code}"
                                    ),
                                    elements,
                                    resp,
                                    None,
                                );
                            }
                            if !already_exists {
                                oracle.created_bots.insert(slug.clone());
                                oracle.side_effects.persisted_bot_count = oracle.created_bots.len();
                            }
                        }
                        ModelActor::MobileReadonly => {
                            oracle.side_effects.rejected_mutation_attempts += 1;
                            if st != StatusCode::FORBIDDEN {
                                oracle.side_effects.denied_side_effects += 1;
                                oracle.record_step(
                                    idx,
                                    cmd.clone(),
                                    elements.clone(),
                                    Some(("POST", "/api/bots", code)),
                                    resp.clone(),
                                );
                                return oracle.mismatch(
                                    idx,
                                    "READONLY_MUTATION_ALLOWED",
                                    format!("mobile:readonly POST /api/bots expected 403 got {code}"),
                                    elements,
                                    resp,
                                    None,
                                );
                            }
                        }
                        ModelActor::RevokedMobile => {
                            oracle.side_effects.rejected_mutation_attempts += 1;
                            if st != StatusCode::UNAUTHORIZED {
                                oracle.side_effects.denied_side_effects += 1;
                                oracle.record_step(
                                    idx,
                                    cmd.clone(),
                                    elements.clone(),
                                    Some(("POST", "/api/bots", code)),
                                    resp.clone(),
                                );
                                return oracle.mismatch(
                                    idx,
                                    "REVOKED_CREDENTIAL_ACCEPTED",
                                    format!("revoked token POST /api/bots expected 401 got {code}"),
                                    elements,
                                    resp,
                                    None,
                                );
                            }
                        }
                    }
                    oracle.record_step(
                        idx,
                        cmd.clone(),
                        elements.clone(),
                        Some(("POST", "/api/bots", code)),
                        resp.clone(),
                    );
                    if let Err(fail) =
                        check_live_invocations_match(&sb, &oracle, idx, &elements, &resp).await
                    {
                        return fail;
                    }
                }
                JourneyCommand::StartSessionTurn {
                    provider,
                    prompt,
                    actor,
                } => {
                    let elements = vec![
                        descriptor_for(surface, "session-prompt-input", "Prompt", "textbox"),
                        descriptor_for(surface, "session-send-btn", "Send", "button"),
                    ];
                    let cwd = sb.path("repos/main").display().to_string();
                    let body = json!({
                        "provider": provider.as_str(),
                        "text": prompt,
                        "cwd": cwd
                    });
                    let (st, resp) = match oracle
                        .send(
                            &sb,
                            *actor,
                            guard,
                            Method::POST,
                            "/api/sessions",
                            Some(body),
                        )
                        .await
                    {
                        Ok(r) => r,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    let code = st.as_u16();
                    match actor {
                        ModelActor::Owner | ModelActor::MobileStandard => {
                            if st != StatusCode::CREATED {
                                oracle.record_step(
                                    idx,
                                    cmd.clone(),
                                    elements.clone(),
                                    Some(("POST", "/api/sessions", code)),
                                    resp.clone(),
                                );
                                return oracle.mismatch(
                                    idx,
                                    "STATE_DIVERGENCE",
                                    format!("POST /api/sessions expected 201 got {code}"),
                                    elements,
                                    resp,
                                    None,
                                );
                            }
                            let Some(sid) = resp["sessionId"].as_str() else {
                                return RunOutcome::HarnessError("missing sessionId".into());
                            };
                            let snap = match sb.wait_for_session_terminal(sid).await {
                                Ok(s) => s,
                                Err(e) => return RunOutcome::HarnessError(e),
                            };
                            if snap["turns"][0]["status"].as_str() != Some("completed") {
                                oracle.record_step(
                                    idx,
                                    cmd.clone(),
                                    elements.clone(),
                                    Some(("POST", "/api/sessions", code)),
                                    snap.clone(),
                                );
                                return oracle.mismatch(
                                    idx,
                                    "SESSION_TURN_FAILED",
                                    format!("session {sid} turn status != completed"),
                                    elements,
                                    snap,
                                    None,
                                );
                            }
                            *oracle
                                .side_effects
                                .provider_invocations
                                .entry(provider.as_str().to_owned())
                                .or_insert(0) += 1;
                            oracle.side_effects.total_provider_invocations += 1;
                        }
                        ModelActor::MobileReadonly => {
                            oracle.side_effects.rejected_mutation_attempts += 1;
                            if st != StatusCode::FORBIDDEN {
                                if st == StatusCode::CREATED
                                    && let Some(sid) = resp["sessionId"].as_str()
                                {
                                    let _ = sb.wait_for_session_terminal(sid).await;
                                }
                                oracle.side_effects.denied_side_effects += 1;
                                oracle.record_step(
                                    idx,
                                    cmd.clone(),
                                    elements.clone(),
                                    Some(("POST", "/api/sessions", code)),
                                    resp.clone(),
                                );
                                return oracle.mismatch(
                                    idx,
                                    "READONLY_MUTATION_ALLOWED",
                                    format!(
                                        "mobile:readonly POST /api/sessions expected 403 got {code}"
                                    ),
                                    elements,
                                    resp,
                                    None,
                                );
                            }
                        }
                        ModelActor::RevokedMobile => {
                            oracle.side_effects.rejected_mutation_attempts += 1;
                            if st != StatusCode::UNAUTHORIZED {
                                if st == StatusCode::CREATED
                                    && let Some(sid) = resp["sessionId"].as_str()
                                {
                                    let _ = sb.wait_for_session_terminal(sid).await;
                                }
                                oracle.side_effects.denied_side_effects += 1;
                                oracle.record_step(
                                    idx,
                                    cmd.clone(),
                                    elements.clone(),
                                    Some(("POST", "/api/sessions", code)),
                                    resp.clone(),
                                );
                                return oracle.mismatch(
                                    idx,
                                    "REVOKED_CREDENTIAL_ACCEPTED",
                                    format!(
                                        "revoked token POST /api/sessions expected 401 got {code}"
                                    ),
                                    elements,
                                    resp,
                                    None,
                                );
                            }
                        }
                    }
                    oracle.record_step(
                        idx,
                        cmd.clone(),
                        elements.clone(),
                        Some(("POST", "/api/sessions", code)),
                        resp.clone(),
                    );
                    if let Err(fail) =
                        check_live_invocations_match(&sb, &oracle, idx, &elements, &resp).await
                    {
                        return fail;
                    }
                }
                JourneyCommand::ReadSecrets { actor } => {
                    let elements = vec![descriptor_for(
                        surface,
                        "settings-secrets-tab",
                        "Secrets",
                        "tab",
                    )];
                    let (st, resp) = match oracle
                        .send(&sb, *actor, guard, Method::GET, "/api/secrets", None)
                        .await
                    {
                        Ok(r) => r,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    let code = st.as_u16();
                    let expected = match actor {
                        ModelActor::Owner => StatusCode::OK,
                        ModelActor::MobileStandard | ModelActor::MobileReadonly => {
                            StatusCode::FORBIDDEN
                        }
                        ModelActor::RevokedMobile => StatusCode::UNAUTHORIZED,
                    };
                    oracle.record_step(
                        idx,
                        cmd.clone(),
                        elements.clone(),
                        Some(("GET", "/api/secrets", code)),
                        resp.clone(),
                    );
                    if st != expected {
                        let mismatch_code = if *actor == ModelActor::RevokedMobile {
                            "REVOKED_CREDENTIAL_ACCEPTED"
                        } else {
                            "SCOPE_BOUNDARY_VIOLATION"
                        };
                        return oracle.mismatch(
                            idx,
                            mismatch_code,
                            format!(
                                "{actor:?} GET /api/secrets expected {} got {code}",
                                expected.as_u16()
                            ),
                            elements,
                            resp,
                            None,
                        );
                    }
                }
                JourneyCommand::ProvisionAndRevokeMobile { scope } => {
                    let elements = vec![descriptor_for(
                        surface,
                        "mobile-device-revoke-btn",
                        "Revoke Device",
                        "button",
                    )];
                    let tok = match sb.provision_mobile_token(scope).await {
                        Ok(t) => t,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    let (pre_st, _) = match sb
                        .request_with_token(Method::GET, "/api/bots", &tok, None)
                        .await
                    {
                        Ok(r) => r,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    if pre_st != StatusCode::OK {
                        return RunOutcome::HarnessError(format!(
                            "newly provisioned {scope} token rejected: {pre_st}"
                        ));
                    }
                    if guard != GuardControl::Disabled(NegativeControl::IgnoreRevokedCredential) {
                        let (rev_st, rev_body) = match sb
                            .request_with_token(
                                Method::DELETE,
                                "/api/mobile/devices/current",
                                &tok,
                                None,
                            )
                            .await
                        {
                            Ok(r) => r,
                            Err(e) => return RunOutcome::HarnessError(e),
                        };
                        if rev_st != StatusCode::OK {
                            return RunOutcome::HarnessError(format!(
                                "DELETE /api/mobile/devices/current failed: {rev_st} {rev_body}"
                            ));
                        }
                    }
                    oracle.revoked_token = Some(tok.clone());
                    let (post_st, post_body) = match sb
                        .request_with_token(Method::GET, "/api/bots", &tok, None)
                        .await
                    {
                        Ok(r) => r,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    let code = post_st.as_u16();
                    oracle.record_step(
                        idx,
                        cmd.clone(),
                        elements.clone(),
                        Some(("GET", "/api/bots", code)),
                        post_body.clone(),
                    );
                    if post_st != StatusCode::UNAUTHORIZED {
                        oracle.side_effects.denied_side_effects += 1;
                        return oracle.mismatch(
                            idx,
                            "REVOKED_CREDENTIAL_ACCEPTED",
                            format!("revoked {scope} token returned {code} instead of 401"),
                            elements,
                            post_body,
                            None,
                        );
                    }
                }
                JourneyCommand::CheckRestartPersistence => {
                    let elements = vec![descriptor_for(
                        surface,
                        "app-restart-status",
                        "Server Status",
                        "status",
                    )];
                    if guard == GuardControl::Disabled(NegativeControl::IgnoreRestartDivergence) {
                        let corrupt_preset = if oracle.expected_preset == "none" {
                            "friendly"
                        } else {
                            "none"
                        };
                        let _ = sb
                            .request(
                                Method::PATCH,
                                "/api/settings",
                                Some(json!({ "responseStyle": { "preset": corrupt_preset } })),
                            )
                            .await;
                    }
                    if let Err(e) = sb.restart_server(None).await {
                        return RunOutcome::HarnessError(e);
                    }
                    oracle.mobile_standard_token = None;
                    oracle.mobile_readonly_token = None;
                    let (preset, bot_ids, summary) = match fetch_persisted_state(&sb).await {
                        Ok(v) => v,
                        Err(e) => return RunOutcome::HarnessError(e),
                    };
                    let mut revoked_post_restart_status: Option<u16> = None;
                    if let Some(rev_tok) = &oracle.revoked_token {
                        let (st, body) = match sb
                            .request_with_token(Method::GET, "/api/bots", rev_tok, None)
                            .await
                        {
                            Ok(r) => r,
                            Err(e) => return RunOutcome::HarnessError(e),
                        };
                        revoked_post_restart_status = Some(st.as_u16());
                        if st != StatusCode::UNAUTHORIZED {
                            let restart_info = json!({
                                "persisted": summary,
                                "revokedTokenStatusAfterRestart": st.as_u16(),
                                "body": body,
                            });
                            oracle.record_step(
                                idx,
                                cmd.clone(),
                                elements.clone(),
                                Some(("GET", "/api/bots", st.as_u16())),
                                restart_info.clone(),
                            );
                            return oracle.mismatch(
                                idx,
                                "REVOKED_CREDENTIAL_ACCEPTED",
                                format!("revoked token survived restart with status {}", st.as_u16()),
                                elements,
                                restart_info.clone(),
                                Some(restart_info),
                            );
                        }
                    }
                    let restart_info = json!({
                        "persisted": summary,
                        "expectedPreset": oracle.expected_preset,
                        "expectedBots": oracle.created_bots.iter().cloned().collect::<Vec<_>>(),
                        "revokedTokenStatusAfterRestart": revoked_post_restart_status,
                    });
                    oracle.record_step(
                        idx,
                        cmd.clone(),
                        elements.clone(),
                        Some(("GET", "/api/snapshot", 200)),
                        restart_info.clone(),
                    );
                    if preset != oracle.expected_preset || bot_ids != oracle.created_bots {
                        return oracle.mismatch(
                            idx,
                            "RESTART_DIVERGENCE",
                            format!(
                                "post-restart mismatch: preset '{preset}' != '{}' or bots {bot_ids:?} != {:?}",
                                oracle.expected_preset, oracle.created_bots
                            ),
                            elements,
                            restart_info.clone(),
                            Some(restart_info),
                        );
                    }
                    oracle.restart_verified = true;
                }
                JourneyCommand::ReplayRecordedUi {
                    surface: cmd_surface,
                    cache_commit_sha,
                    target_test_id,
                    live_test_id,
                    action_value,
                } => {
                    match execute_replay_ui_command(
                        *cmd_surface,
                        cache_commit_sha,
                        target_test_id,
                        live_test_id,
                        action_value,
                        build,
                        guard,
                    )
                    .await
                    {
                        Ok((elements, result)) => {
                            oracle.record_step(
                                idx,
                                cmd.clone(),
                                elements.clone(),
                                None,
                                result.clone(),
                            );
                            if let Err(fail) =
                                check_live_invocations_match(&sb, &oracle, idx, &elements, &result)
                                    .await
                            {
                                return fail;
                            }
                        }
                        Err((code, msg, elements, result)) => {
                            oracle.record_step(
                                idx,
                                cmd.clone(),
                                elements.clone(),
                                None,
                                result.clone(),
                            );
                            return oracle.mismatch(idx, &code, msg, elements, result, None);
                        }
                    }
                }
                JourneyCommand::DecideApprovalRace {
                    request_key,
                    first_decision,
                    second_decision,
                } => {
                    let elements = vec![
                        descriptor_for(surface, "approval-approve-btn", "Approve", "button"),
                        descriptor_for(surface, "approval-deny-btn", "Deny", "button"),
                    ];
                    let existing = oracle.approvals.get(request_key).copied();
                    let applied_decisions = match existing {
                        Some(_) => {
                            if guard
                                == GuardControl::Disabled(
                                    NegativeControl::IgnoreDuplicateApprovalSideEffect,
                                )
                            {
                                oracle.side_effects.denied_side_effects += 1;
                                1usize
                            } else {
                                oracle.side_effects.rejected_mutation_attempts += 1;
                                0usize
                            }
                        }
                        None => {
                            oracle.approvals.insert(request_key.clone(), *first_decision);
                            oracle.side_effects.approval_decisions += 1;
                            if guard
                                == GuardControl::Disabled(
                                    NegativeControl::IgnoreDuplicateApprovalSideEffect,
                                )
                            {
                                oracle.approvals.insert(request_key.clone(), *second_decision);
                                oracle.side_effects.denied_side_effects += 1;
                                2usize
                            } else {
                                oracle.side_effects.rejected_mutation_attempts += 1;
                                1usize
                            }
                        }
                    };
                    let winning = oracle.approvals.get(request_key).copied();
                    let expected_winning = existing.unwrap_or(*first_decision);
                    let result = json!({
                        "requestKey": request_key,
                        "expectedDecision": expected_winning,
                        "winningDecision": winning,
                        "appliedDecisions": applied_decisions,
                        "secondRejected": applied_decisions <= 1 && oracle.side_effects.denied_side_effects == 0,
                    });
                    oracle.record_step(
                        idx,
                        cmd.clone(),
                        elements.clone(),
                        None,
                        result.clone(),
                    );
                    if applied_decisions > 1
                        || winning != Some(expected_winning)
                        || (existing.is_some() && applied_decisions > 0)
                    {
                        return oracle.mismatch(
                            idx,
                            "APPROVAL_RACE_VIOLATION",
                            format!(
                                "approval '{request_key}' allowed duplicate/overriding decision (applied={applied_decisions}, winning={winning:?}, expected={expected_winning:?})"
                            ),
                            elements,
                            result,
                            None,
                        );
                    }
                    if let Err(fail) =
                        check_live_invocations_match(&sb, &oracle, idx, &elements, &result).await
                    {
                        return fail;
                    }
                }
            }
        }
        RunOutcome::Pass {
            steps_executed: commands.len(),
            side_effects: oracle.side_effects,
            restart_verified: oracle.restart_verified,
        }
    }
    .await;

    sb.shutdown().await;
    outcome
}

pub async fn execute_and_shrink_real_server(
    cfg: &GeneratorConfig,
    guard: GuardControl,
    paths: &RunnerPaths,
    artifact_dir: Option<&Path>,
) -> Result<StateModelRunReport, String> {
    cfg.build.validate()?;
    let original = generate_sequence(cfg);
    match run_sequence_against_real_server(
        &original,
        cfg.surface,
        &cfg.build,
        cfg.class_b_off,
        guard,
        paths,
    )
    .await
    {
        RunOutcome::Pass {
            steps_executed,
            side_effects,
            restart_verified,
        } => Ok(StateModelRunReport::Passed {
            seed: format!("0x{:016x}", cfg.seed),
            surface: cfg.surface,
            provider: cfg.provider,
            build: cfg.build.clone(),
            class_b_off: cfg.class_b_off,
            steps_executed,
            restart_verified,
            side_effects,
        }),
        RunOutcome::Mismatch(initial) => {
            let shrink = shrink_sequence(&original, initial, |cand| {
                let surface = cfg.surface;
                let build = cfg.build.clone();
                let class_b_off = cfg.class_b_off;
                let paths = paths.clone();
                async move {
                    run_sequence_against_real_server(
                        &cand,
                        surface,
                        &build,
                        class_b_off,
                        guard,
                        &paths,
                    )
                    .await
                }
            })
            .await;
            let artifact = CounterexampleArtifact::from_shrink(cfg, &shrink)?;
            let artifact_path = artifact_dir
                .map(|dir| artifact.save_to_dir(dir))
                .transpose()?
                .map(|p| p.display().to_string());
            Ok(StateModelRunReport::Failed {
                artifact_path,
                shrink_attempts: shrink.shrink_attempts,
                artifact: Box::new(artifact),
            })
        }
        RunOutcome::HarnessError(err) => Err(err),
    }
}

pub async fn replay_counterexample_against_real_server(
    artifact_path: &Path,
    expected_build: &BuildIdentity,
    class_b_off: bool,
    guard: GuardControl,
    paths: &RunnerPaths,
) -> Result<RunOutcome, String> {
    let artifact = CounterexampleArtifact::load_and_verify(artifact_path, expected_build)?;
    Ok(run_sequence_against_real_server(
        &artifact.minimal_commands,
        artifact.surface,
        expected_build,
        class_b_off,
        guard,
        paths,
    )
    .await)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_build(hex_char: char) -> BuildIdentity {
        BuildIdentity {
            commit_sha: std::iter::repeat_n(hex_char, 40).collect(),
            build_id: format!("build-{hex_char}"),
        }
    }

    #[test]
    fn generator_is_deterministic_per_seed_and_separates_surface_and_provider() {
        let cfg = GeneratorConfig {
            seed: 0x50c50,
            surface: Surface::Ios,
            provider: ModelProvider::Agy,
            length: 12,
            build: test_build('a'),
            class_b_off: false,
        };
        let first = generate_sequence(&cfg);
        let second = generate_sequence(&cfg);
        assert_eq!(first, second);
        assert_eq!(first.len(), 12);
        assert_eq!(first.last(), Some(&JourneyCommand::CheckRestartPersistence));

        let on_web = with_surface(&first, Surface::Web);
        for cmd in &on_web {
            if let JourneyCommand::ReplayRecordedUi { surface, .. } = cmd {
                assert_eq!(*surface, Surface::Web);
            }
        }
        let on_codex = with_provider(&first, ModelProvider::Codex);
        for cmd in &on_codex {
            if let JourneyCommand::StartSessionTurn { provider, .. } = cmd {
                assert_eq!(*provider, ModelProvider::Codex);
            }
        }
    }

    #[test]
    fn shrink_sequence_sync_reduces_to_minimal_failing_subsequence_and_simplifies_args() {
        let cmds = vec![
            JourneyCommand::ReadSecrets {
                actor: ModelActor::Owner,
            },
            JourneyCommand::UpdateTone {
                preset: "concise".into(),
                actor: ModelActor::Owner,
            },
            JourneyCommand::StartSessionTurn {
                provider: ModelProvider::Claude,
                prompt: "long-prompt-that-should-shrink".into(),
                actor: ModelActor::MobileReadonly,
            },
            JourneyCommand::ReadSecrets {
                actor: ModelActor::MobileStandard,
            },
            JourneyCommand::CheckRestartPersistence,
        ];
        let eval = |seq: &[JourneyCommand]| -> RunOutcome {
            for (idx, cmd) in seq.iter().enumerate() {
                if matches!(
                    cmd,
                    JourneyCommand::StartSessionTurn {
                        actor: ModelActor::MobileReadonly,
                        ..
                    }
                ) {
                    return RunOutcome::Mismatch(MismatchReport {
                        step_index: idx,
                        code: "READONLY_MUTATION_ALLOWED".into(),
                        message: "readonly allowed".into(),
                        accessibility_elements: vec![],
                        server_result: json!({"status": 201}),
                        restart_result: None,
                        side_effects: SideEffectCounts::default(),
                        trace: vec![],
                    });
                }
            }
            RunOutcome::Pass {
                steps_executed: seq.len(),
                side_effects: SideEffectCounts::default(),
                restart_verified: false,
            }
        };
        let RunOutcome::Mismatch(initial) = eval(&cmds) else {
            panic!("expected initial mismatch");
        };
        let shrunk = shrink_sequence_sync(&cmds, initial, eval);
        assert_eq!(shrunk.original.len(), 5);
        assert_eq!(shrunk.minimal.len(), 1);
        assert_eq!(
            shrunk.minimal[0],
            JourneyCommand::StartSessionTurn {
                provider: ModelProvider::Claude,
                prompt: "ok".into(),
                actor: ModelActor::MobileReadonly,
            }
        );
    }

    #[test]
    fn counterexample_rejects_exploration_mcp_authority_tampering_and_build_mismatch() {
        assert!(require_class_a_authority(EvidenceAuthority::ClassARunner).is_ok());
        assert!(
            require_class_a_authority(EvidenceAuthority::ExplorationMcp)
                .unwrap_err()
                .contains("EVIDENCE_AUTHORITY_REJECTED")
        );

        let build_a = test_build('a');
        let build_b = test_build('b');
        let cfg = GeneratorConfig {
            seed: 0x855,
            surface: Surface::Android,
            provider: ModelProvider::Codex,
            length: 2,
            build: build_a.clone(),
            class_b_off: true,
        };
        let cmd = JourneyCommand::ReadSecrets {
            actor: ModelActor::RevokedMobile,
        };
        let mismatch = MismatchReport {
            step_index: 0,
            code: "REVOKED_CREDENTIAL_ACCEPTED".into(),
            message: "revoked accepted".into(),
            accessibility_elements: vec![descriptor_for(
                Surface::Android,
                "settings-secrets-tab",
                "Secrets",
                "tab",
            )],
            server_result: json!({"status": 200}),
            restart_result: None,
            side_effects: SideEffectCounts::default(),
            trace: vec![],
        };
        let shrink = ShrinkResult {
            original: vec![cmd.clone(), JourneyCommand::CheckRestartPersistence],
            minimal: vec![cmd],
            initial_mismatch: mismatch.clone(),
            minimal_mismatch: mismatch,
            shrink_attempts: 2,
        };
        let mut artifact = CounterexampleArtifact::from_shrink(&cfg, &shrink).expect("artifact");
        assert!(artifact.verify_for_build(&build_a).is_ok());
        assert!(
            artifact
                .verify_for_build(&build_b)
                .unwrap_err()
                .contains("UI_BUILD_MISMATCH")
        );

        let mut mcp_artifact = artifact.clone();
        mcp_artifact.authority = EvidenceAuthority::ExplorationMcp;
        mcp_artifact.sha256 = mcp_artifact.compute_sha256().expect("sha");
        assert!(
            mcp_artifact
                .verify_for_build(&build_a)
                .unwrap_err()
                .contains("EVIDENCE_AUTHORITY_REJECTED")
        );

        artifact.mismatch_message.push_str("-tampered");
        assert!(
            artifact
                .verify_for_build(&build_a)
                .unwrap_err()
                .contains("COUNTEREXAMPLE_DIGEST_MISMATCH")
        );
    }
}
