mod codex_app;
pub use codex_app::Steer;
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::future::Future;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::Arc;
use std::time::Duration;

use futures_util::stream::{FuturesUnordered, StreamExt};
use serde_json::Value;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::process::Command;
use tokio::sync::oneshot;

use crate::agent_instructions::{
    ACTIVE_INSTRUCTIONS_SECTION_HEADER, AUTO_SKILLS_REMINDER_HEADER, AUTO_SKILLS_SECTION_HEADER,
    RESPONSE_STYLE_SECTION_HEADER, TOKEN_SAVER_SECTION_HEADER,
};
use crate::agy_account::resolve_user_home_dir;
use crate::agy_acp::{AcpTurnRequest, run_acp_turn_with_activity};
use crate::cli_output::{
    MAX_CLI_STDERR_BYTES, MAX_CLI_STDOUT_BYTES, MIN_PROGRESS_HEARTBEAT_INTERVAL,
    classify_cli_turn_error, codex_startup_timeout_duration, collect_rate_limits_from_value,
    extract_claude_or_agy_tool_events, inactivity_timeout_duration,
};
use crate::cli_turn_types::{
    CliProgressSignal, CliTurnError, CliUsageSnapshot, FileEvidenceSink, ParsedCliOutput,
    ProviderCliOutput, TeamResults, TurnReply, UsageSnapshotSink, pgid_reap_grace_duration,
    turn_timeout_duration,
};
#[cfg(all(unix, any(test, feature = "test-support")))]
pub use crate::process_group::is_process_group_alive;
pub use crate::process_group::is_safe_child_pgid;
#[cfg(unix)]
pub use crate::process_group::reap_process_group_async;
pub use crate::process_group::{
    ProcessGroupGuard, reap_child_process_group, reap_held_process_group,
};
#[cfg(unix)]
pub use crate::process_group::{signal_process, signal_process_group};
use crate::providers::agy::process_agy_auth_records;
use crate::providers::agy_usage_probe::AgyProvenanceUsageCache;
use crate::providers::claude::{
    CLAUDE_SESSION_NOT_FOUND_SIGNATURES, claude_answer_text, ingest_claude_value,
    is_claude_leftover_team_notice, is_claude_terminal_record,
    matches_claude_session_not_found_signature, missing_resume_class_b, parse_claude_output,
};
use crate::providers::claude_team_stdin::{ClaudeTeamStdinHold, IDLE_TEAM_ANSWER_FLUSH_DELAY};
use crate::providers::codex::{
    CODEX_SESSION_NOT_FOUND_SIGNATURES, archive_codex_thread, codex_assistant_message_text,
    codex_object_has_assistant_message, ingest_codex_value, is_codex_archived_thread_error,
    matches_codex_session_not_found_signature, parse_codex_output, unarchive_codex_thread,
};
use crate::providers::live_progress::{
    LiveProgressParser, NormalizedProgressEvent, NormalizedTodoEntry,
};
use crate::providers::login_dirs::{LoginDenyRun, LoginDirGuard, LoginDirs};
use crate::providers::tool_calls::named_tool_approval_kind;
use crate::providers::{
    AccountEnvSpec, AccountRuntimeEnv, ApiKeyEnv, ProcessSpec, ProviderError, ProviderSession,
    StartupTimeout, StdioControlSpec, StreamDialect, SupportedProvider, TurnExecutionEvidence,
    TurnExecutionEvidenceSink, TurnTransport,
};
use crate::runtime_state::ExecEnvState;
use crate::setup_status::{ProbeRules, probe_executable};
pub use crate::turn_files::FileEvidence;

const POST_EXIT_PIPE_DRAIN_GRACE: Duration = Duration::from_millis(100);
const PIPE_READ_CHUNK_BYTES: usize = 8_192;
pub const MAX_USAGE_LINE_BYTES: usize = 16 * 1024 * 1024;
pub const MAX_USAGE_MULTILINE_BYTES: usize = 2 * 1024 * 1024;

pub trait JsonStreamIngestor: Send {
    fn observe_file_record(&mut self, files: &mut FileEvidence, val: &Value);
    fn observe_evidence_record(&mut self, _evidence: &mut TurnExecutionEvidence, _val: &Value) {}
    fn ingest_value(&mut self, val: &Value, snapshot: &mut CliUsageSnapshot);
    fn captures_claude_terminal(&self) -> bool {
        false
    }
    fn observe_stream_terminal(&self, _val: &Value, _terminal: &mut StreamTerminal) {}
}

struct OfficialStreamIngestor {
    dialect: StreamDialect,
    claude_saw_result: bool,
    codex_saw_turn_completed: bool,
}

impl OfficialStreamIngestor {
    pub fn new(dialect: StreamDialect) -> Self {
        Self {
            dialect,
            claude_saw_result: false,
            codex_saw_turn_completed: false,
        }
    }
}

impl JsonStreamIngestor for OfficialStreamIngestor {
    fn observe_file_record(&mut self, files: &mut FileEvidence, val: &Value) {
        match self.dialect {
            StreamDialect::CodexJsonl => files.codex(val),
            StreamDialect::ClaudeStreamJson => files.cli_message(val),
        }
    }

    fn observe_evidence_record(&mut self, evidence: &mut TurnExecutionEvidence, val: &Value) {
        observe_stream_value_evidence(self.dialect, val, evidence);
    }

    fn ingest_value(&mut self, val: &Value, snapshot: &mut CliUsageSnapshot) {
        match self.dialect {
            StreamDialect::ClaudeStreamJson => {
                ingest_claude_value(val, snapshot, &mut self.claude_saw_result);
            }
            StreamDialect::CodexJsonl => {
                ingest_codex_value(val, snapshot, &mut self.codex_saw_turn_completed);
            }
        }
    }

    fn captures_claude_terminal(&self) -> bool {
        matches!(self.dialect, StreamDialect::ClaudeStreamJson)
    }

    fn observe_stream_terminal(&self, val: &Value, terminal: &mut StreamTerminal) {
        if !matches!(self.dialect, StreamDialect::CodexJsonl) {
            return;
        }
        if is_fatal_cli_error_record(val) {
            terminal.record_fatal_error(val);
        } else if let Some(text) = codex_assistant_message_text(val) {
            terminal.record_text(&text);
            terminal.transient_error = None;
        } else if json_object_has_error_signal(val) {
            if !terminal.saw_text {
                terminal.record_transient_error(val);
            }
        } else if val.get("type").and_then(Value::as_str) == Some("turn.completed") {
            terminal.completed = true;
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct StreamTerminal {
    pub text: Option<String>,
    pub(crate) fatal_error: Option<String>,
    pub transient_error: Option<String>,
    pub(crate) saw_text: bool,
    pub completed: bool,
    pub saw_json_record: bool,
    pub(crate) unanswered_steer: bool,
}

impl StreamTerminal {
    pub fn record_text(&mut self, text: &str) {
        self.text = Some(cap_stream_terminal_text(text, MAX_CLI_STDOUT_BYTES));
        self.saw_text = true;
        self.completed = false;
    }

    pub fn record_fatal_error(&mut self, record: &Value) {
        if self.fatal_error.is_none() {
            self.fatal_error = Some(cap_stream_terminal_text(
                &record.to_string(),
                MAX_CLI_STDERR_BYTES,
            ));
        }
    }

    pub fn record_transient_error(&mut self, record: &Value) {
        self.transient_error = Some(cap_stream_terminal_text(
            &record.to_string(),
            MAX_CLI_STDERR_BYTES,
        ));
    }

    pub fn error_record(&self) -> Option<&str> {
        self.fatal_error
            .as_deref()
            .or(self.transient_error.as_deref())
    }

    fn lose_record(&mut self) {
        if !self.completed {
            self.text = None;
        }
    }
}

pub(crate) fn is_fatal_cli_error_record(val: &Value) -> bool {
    val.get("is_error").and_then(Value::as_bool) == Some(true)
        || val.get("type").and_then(Value::as_str) == Some("turn.failed")
}

fn cap_stream_terminal_text(text: &str, cap: usize) -> String {
    finalize_capped_stream_bytes(text.as_bytes(), cap, text.len() > cap, "stdout")
}

pub type ActivityLabelSink = Arc<std::sync::Mutex<Option<String>>>;

pub type LaunchGateFuture<'a> = std::pin::Pin<
    Box<dyn std::future::Future<Output = Result<tokio::process::Child, CliTurnError>> + Send + 'a>,
>;

pub type LaunchGate<'a> = dyn Fn(Command) -> LaunchGateFuture<'a> + Send + Sync + 'a;

pub struct TurnHandles<'a> {
    pub provider_label: &'a str,
    pub disabled_providers: &'a [String],
    pub heartbeat_interval: Duration,
    pub usage_sink: Option<UsageSnapshotSink>,
    pub file_sink: Option<FileEvidenceSink>,
    pub activity_sink: Option<ActivityLabelSink>,
    pub launch_gate: Option<&'a LaunchGate<'a>>,
    pub cancel_rx: Option<oneshot::Receiver<()>>,
}

pub const AFDESK_TEST_ENV_VAR: &str = "AFDESK_TEST";
pub const AFDESK_ISOLATED_BIN_DIR_ENV_VAR: &str = "AFDESK_ISOLATED_BIN_DIR";
const ISOLATED_PASSTHROUGH_KEYS: &str = "HOME AFDESK_DATA_DIR XDG_CONFIG_HOME XDG_CACHE_HOME XDG_DATA_HOME NO_PROXY no_proxy HTTP_PROXY HTTPS_PROXY ALL_PROXY http_proxy https_proxy all_proxy TMPDIR LANG LC_ALL";

const PARENT_SESSION_ENV_KEYS: [&str; 8] = [
    "CLAUDECODE",
    "CLAUDE_CODE_ENTRYPOINT",
    "CLAUDE_PID",
    "CLAUDE_EFFORT",
    "CLAUDE_CODE_SESSION_ID",
    "CLAUDE_CODE_MESSAGING_SOCKET",
    "CLAUDE_CODE_MESSAGING_TOKEN",
    "CODEX_THREAD_ID",
];

pub(crate) fn strip_parent_session_env(cmd: &mut Command) {
    for key in PARENT_SESSION_ENV_KEYS {
        cmd.env_remove(key);
    }
}

fn is_isolated_passthrough_env_key(key: &str) -> bool {
    ISOLATED_PASSTHROUGH_KEYS
        .split_ascii_whitespace()
        .any(|k| k == key)
}

pub(crate) fn resolve_isolated_bin_dir(
    test_flag: Option<&str>,
    raw_dir: Option<&str>,
) -> Option<PathBuf> {
    if test_flag.map(str::trim) != Some("1") {
        return None;
    }
    raw_dir
        .map(str::trim)
        .filter(|dir| !dir.is_empty())
        .map(PathBuf::from)
}

pub(crate) fn apply_isolated_env_clear(cmd: &mut Command) {
    cmd.env_clear();
    for (k, v) in std::env::vars() {
        if is_isolated_passthrough_env_key(&k) {
            cmd.env(k, v);
        }
    }
}

pub fn isolated_bin_dir_from_env() -> Option<PathBuf> {
    resolve_isolated_bin_dir(
        std::env::var(AFDESK_TEST_ENV_VAR).ok().as_deref(),
        std::env::var(AFDESK_ISOLATED_BIN_DIR_ENV_VAR)
            .ok()
            .as_deref(),
    )
}

#[cfg(any(test, feature = "test-support"))]
#[derive(Debug, Clone)]
pub struct TestProviderExecEnv {
    pub bin_dir: PathBuf,
    pub home_dir: PathBuf,
    pub child_env: BTreeMap<String, String>,
    pub stripped_env_prefixes: Vec<String>,
}

#[cfg(any(test, feature = "test-support"))]
pub fn test_provider_home_dir(state: &ExecEnvState) -> Option<PathBuf> {
    state
        .test_provider_exec_env
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
        .map(|exec_env| exec_env.home_dir.clone())
}

#[cfg(not(any(test, feature = "test-support")))]
pub fn test_provider_home_dir(_state: &ExecEnvState) -> Option<PathBuf> {
    None
}

pub fn resolve_agy_home_and_env_with_isolated_home(
    isolated_home: Option<&Path>,
    data_dir: &Path,
) -> (PathBuf, Option<String>) {
    if let Some(home) = isolated_home {
        return (home.to_path_buf(), None);
    }
    let env_agy_home = if isolated_bin_dir_from_env().is_some() {
        None
    } else {
        std::env::var("AGY_HOME").ok()
    };
    (resolve_user_home_dir(data_dir), env_agy_home)
}

pub fn resolve_provider_agy_home_and_env(
    state: &ExecEnvState,
    data_dir: &Path,
) -> (PathBuf, Option<String>) {
    let isolated_home = test_provider_home_dir(state);
    resolve_agy_home_and_env_with_isolated_home(isolated_home.as_deref(), data_dir)
}

/// Resolved provider binary, enriched `PATH`, and working directory for spawning a turn.
#[derive(Debug, Clone)]
pub struct ProviderCli {
    pub binary: PathBuf,
    pub path: String,
    pub cwd: PathBuf,
    pub sandbox_host: crate::providers::agy_sandbox_profile::AgyPmSandboxHostContext,
    pub clear_inherited_env: bool,
    pub project_ci_env: bool,
    pub strip_ci_env: bool,
    #[cfg(any(test, feature = "test-support"))]
    pub test_exec_env: Option<TestProviderExecEnv>,
}

pub const UNLOCATED_PROJECT_FOLDER_MESSAGE: &str =
    "이 프로젝트 폴더의 실제 위치를 확인할 수 없어요. 보통 경로로 프로젝트를 다시 추가해 주세요.";
pub const UNLOCATED_SESSION_FOLDER_MESSAGE: &str =
    "이 세션 폴더의 실제 위치를 확인할 수 없어요. 보통 경로로 폴더를 다시 골라 주세요.";

pub fn require_working_folder(folder: &Path) -> Result<(), CliTurnError> {
    if folder.is_absolute() && folder.is_dir() {
        return Ok(());
    }
    Err(CliTurnError::new(
        "invalid_session_cwd",
        UNLOCATED_SESSION_FOLDER_MESSAGE,
    ))
}

impl ProviderCli {
    pub fn resolve(
        state: &ExecEnvState,
        provider: SupportedProvider,
        data_dir: &Path,
        cwd: &Path,
    ) -> Result<Self, CliTurnError> {
        let desc = provider.descriptor();
        Self::resolve_named(state, desc.id, desc.binary_name, data_dir, cwd)
    }

    pub fn resolve_for_project(
        state: &ExecEnvState,
        provider: SupportedProvider,
        data_dir: &Path,
        cwd: &Path,
        project_id: Option<&str>,
    ) -> Result<Self, CliTurnError> {
        let desc = provider.descriptor();
        let has_test_override = state
            .test_provider_bin
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .is_some();
        #[cfg(any(test, feature = "test-support"))]
        let has_test_override = has_test_override
            || state
                .test_provider_exec_env
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .is_some();
        if !has_test_override {
            let home_dir = resolve_user_home_dir(data_dir);
            let runtime = super::runtime_settings::resolve_runtime_launch(
                data_dir, &home_dir, provider, project_id,
            )
            .map_err(|err| CliTurnError::new("runtime_settings_invalid", err))?;
            if let Some(cmd_override) = runtime.and_then(|rt| rt.command) {
                return Self::resolve_named(state, desc.id, &cmd_override, data_dir, cwd);
            }
        }
        Self::resolve_named(state, desc.id, desc.binary_name, data_dir, cwd)
    }

    pub fn resolve_named(
        state: &ExecEnvState,
        provider_label: &str,
        bin_name: &str,
        data_dir: &Path,
        cwd: &Path,
    ) -> Result<Self, CliTurnError> {
        require_working_folder(cwd)?;
        #[cfg(any(test, feature = "test-support"))]
        let test_exec_env = state
            .test_provider_exec_env
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .clone();
        #[cfg(any(test, feature = "test-support"))]
        let home_dir = test_exec_env
            .as_ref()
            .map(|e| e.home_dir.clone())
            .unwrap_or_else(|| resolve_user_home_dir(data_dir));
        #[cfg(not(any(test, feature = "test-support")))]
        let home_dir = resolve_user_home_dir(data_dir);
        let env_path = std::env::var("PATH").ok();
        let binary = resolve_test_or_system_binary(state, bin_name, &home_dir, env_path.as_deref())
            .ok_or_else(|| {
                CliTurnError::new(
                    "binary_not_found",
                    format!(
                        "Provider CLI '{provider_label}' was not found in PATH or standard installation paths"
                    ),
                )
            })?;
        #[cfg(any(test, feature = "test-support"))]
        let path = test_exec_env
            .as_ref()
            .map(|e| e.bin_dir.display().to_string())
            .or_else(|| isolated_bin_dir_from_env().map(|d| d.display().to_string()))
            .unwrap_or_else(|| build_enriched_path(Some(&home_dir), env_path.as_deref()));
        #[cfg(not(any(test, feature = "test-support")))]
        let path = isolated_bin_dir_from_env()
            .map(|d| d.display().to_string())
            .unwrap_or_else(|| build_enriched_path(Some(&home_dir), env_path.as_deref()));
        let mut sandbox_host = state.sandbox_host();
        if sandbox_host.data_dir.is_none() {
            sandbox_host.data_dir = Some(data_dir.to_path_buf());
        }
        #[cfg(any(test, feature = "test-support"))]
        let clear_inherited_env = test_exec_env.is_some() || isolated_bin_dir_from_env().is_some();
        #[cfg(not(any(test, feature = "test-support")))]
        let clear_inherited_env = isolated_bin_dir_from_env().is_some();
        Ok(Self {
            binary,
            path,
            cwd: cwd.to_path_buf(),
            sandbox_host,
            clear_inherited_env,
            project_ci_env: false,
            strip_ci_env: false,
            #[cfg(any(test, feature = "test-support"))]
            test_exec_env,
        })
    }

    fn guarded_program(&self, spec: &ProcessSpec) -> Result<(Command, bool), String> {
        let mut args = spec.args.clone();
        let mut wrapper = None;
        if let Some(data_dir) = self.sandbox_host.data_dir.as_deref()
            && spec.login_guard != LoginDirGuard::Unguarded
        {
            let dirs = LoginDirs::for_turn(data_dir, &spec.env);
            #[cfg(any(test, feature = "test-support"))]
            let test_env_with_tmpdir = self.test_exec_env.as_ref().and_then(|exec_env| {
                exec_env.child_env.get("TMPDIR").map(|tmpdir| {
                    let mut merged = spec.env.clone();
                    merged
                        .entry("TMPDIR".to_string())
                        .or_insert_with(|| tmpdir.clone());
                    merged
                })
            });
            #[cfg(any(test, feature = "test-support"))]
            let run_env = test_env_with_tmpdir.as_ref().unwrap_or(&spec.env);
            #[cfg(not(any(test, feature = "test-support")))]
            let run_env = &spec.env;
            let run = LoginDenyRun {
                dirs: &dirs,
                settings_at: spec.settings_at,
                env: run_env,
                env_remove: &spec.env_remove,
                inherits_env: !self.clear_inherited_env,
                cwd: &self.cwd,
                write_boundary: spec.write_boundary,
            };
            let rule = match spec.login_guard {
                LoginDirGuard::Cli(provider) => Some(provider.descriptor().login_dir_rule),
                LoginDirGuard::Wrapper | LoginDirGuard::Unguarded => None,
            };
            if !rule.is_some_and(|rule| rule.closes(&mut args, &run)) {
                let write_dirs = rule.map_or_else(Vec::new, |rule| rule.write_dirs(&run));
                wrapper =
                    dirs.wrapper_command_for_boundary(&write_dirs, spec.write_boundary, &self.cwd)?;
            }
        }
        let wrapped = wrapper.is_some();
        let mut cmd = match wrapper {
            Some((program, wrapper_args)) => {
                let mut cmd = Command::new(program);
                cmd.args(wrapper_args).arg(&self.binary);
                cmd
            }
            None => Command::new(&self.binary),
        };
        cmd.args(args);
        Ok((cmd, wrapped))
    }

    pub fn without_ci_env(mut self) -> Self {
        self.project_ci_env = false;
        self.strip_ci_env = true;
        self
    }

    pub async fn with_project_ci_env(
        mut self,
        db: &Arc<af_desk_db::DeskDb>,
        project_id: Option<&str>,
    ) -> Self {
        if self.strip_ci_env {
            self.project_ci_env = false;
            return self;
        }
        if let Some(id) = project_id.map(str::to_string) {
            let db = Arc::clone(db);
            self.project_ci_env = tokio::task::spawn_blocking(move || {
                db.get_project(&id)
                    .is_ok_and(|project| project.agent_ci_env)
            })
            .await
            .unwrap_or(false);
        }
        self
    }

    pub(crate) fn command_from_spec(&self, spec: &ProcessSpec) -> Command {
        self.command_from_spec_with_wrapper(spec).0
    }

    pub(crate) fn command_from_spec_with_wrapper(&self, spec: &ProcessSpec) -> (Command, bool) {
        self.checked_command_from_spec_with_wrapper(spec)
            .unwrap_or_else(|err| panic!("write boundary rejected: {err}"))
    }

    pub(crate) fn checked_command_from_spec_with_wrapper(
        &self,
        spec: &ProcessSpec,
    ) -> Result<(Command, bool), String> {
        let (mut cmd, wrapped) = self.guarded_program(spec)?;
        #[cfg(any(test, feature = "test-support"))]
        let strip_prefixes: &[String] = match self.test_exec_env.as_ref() {
            Some(exec_env) => {
                cmd.env_clear().envs(&exec_env.child_env);
                exec_env.stripped_env_prefixes.as_slice()
            }
            None => &[],
        };
        #[cfg(not(any(test, feature = "test-support")))]
        let strip_prefixes: &[String] = &[];
        #[cfg(any(test, feature = "test-support"))]
        let used_test_exec_env = self.test_exec_env.is_some();
        #[cfg(not(any(test, feature = "test-support")))]
        let used_test_exec_env = false;
        if !used_test_exec_env && isolated_bin_dir_from_env().is_some() {
            apply_isolated_env_clear(&mut cmd);
        }
        cmd.env("PATH", &self.path);
        strip_parent_session_env(&mut cmd);
        for key in &spec.env_remove {
            cmd.env_remove(key);
        }
        crate::publish_credential::strip_publish_credential_env(&mut cmd);
        for (key, value) in &spec.env {
            if af_vault::is_scrubbed_vault_env_key(key) {
                continue;
            }
            let upper = key.to_ascii_uppercase();
            if !strip_prefixes.iter().any(|p| upper.starts_with(p)) {
                cmd.env(key, value);
            }
        }
        crate::vault::scrub_child_command_env(&mut cmd);
        if self.strip_ci_env {
            cmd.env_remove("CI");
        } else if self.project_ci_env
            && !cmd
                .as_std()
                .get_envs()
                .any(|(key, value)| key == "CI" && value.is_some())
        {
            let inherited = (!self.clear_inherited_env)
                .then(|| std::env::var_os("CI"))
                .flatten();
            cmd.env("CI", inherited.unwrap_or_else(|| "true".into()));
        }
        cmd.stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .kill_on_drop(true);
        #[cfg(unix)]
        {
            cmd.process_group(0);
        }
        cmd.current_dir(&self.cwd);
        Ok((cmd, wrapped))
    }
}

pub async fn run_turn<F>(
    cli: &ProviderCli,
    transport: &TurnTransport,
    handles: TurnHandles<'_>,
    on_progress: F,
) -> Result<ProviderCliOutput, CliTurnError>
where
    F: FnMut(CliProgressSignal),
{
    run_turn_with_evidence(cli, transport, handles, None, on_progress).await
}

pub async fn run_turn_with_evidence<F>(
    cli: &ProviderCli,
    transport: &TurnTransport,
    handles: TurnHandles<'_>,
    evidence_sink: Option<TurnExecutionEvidenceSink>,
    on_progress: F,
) -> Result<ProviderCliOutput, CliTurnError>
where
    F: FnMut(CliProgressSignal),
{
    run_turn_with_evidence_and_approval(cli, transport, handles, evidence_sink, None, on_progress)
        .await
}

#[derive(Clone)]
pub struct LiveProgressStreamConfig {
    pub tx: tokio::sync::mpsc::UnboundedSender<NormalizedProgressEvent>,
    pub initial_todos: Vec<NormalizedTodoEntry>,
}

pub type AnswerSink = Arc<std::sync::Mutex<Option<String>>>;

pub type CliProcessTrackFuture<T> = std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send>>;

pub trait TrackedCliProcessGuard: Send {
    fn clear_if_gone(self: Box<Self>) -> CliProcessTrackFuture<bool>;
}

pub trait CliProcessRecorder: Send + Sync {
    fn record_spawned(
        &self,
        child_pid: u32,
    ) -> CliProcessTrackFuture<Result<Box<dyn TrackedCliProcessGuard>, CliTurnError>>;

    fn keep_unfinished_answer(&self, _answer: String) -> CliProcessTrackFuture<()> {
        Box::pin(std::future::ready(()))
    }

    fn begin_stop(&self) -> CliProcessTrackFuture<()> {
        Box::pin(std::future::ready(()))
    }
}

#[derive(Clone)]
pub struct CliProcessTracker {
    recorder: Arc<dyn CliProcessRecorder>,
    clear_flag: Option<Arc<std::sync::atomic::AtomicBool>>,
    deliveries: Option<Arc<std::sync::Mutex<Option<crate::turn_control_wire::DeliveryReceiver>>>>,
    last_answer: AnswerSink,
    steering: Arc<std::sync::Mutex<Option<tokio::sync::mpsc::Receiver<Steer>>>>,
}

impl CliProcessTracker {
    pub fn new(recorder: Arc<dyn CliProcessRecorder>) -> Self {
        Self {
            recorder,
            clear_flag: None,
            deliveries: None,
            last_answer: AnswerSink::default(),
            steering: Default::default(),
        }
    }

    pub(crate) fn with_clear_flag(&self, flag: Arc<std::sync::atomic::AtomicBool>) -> Self {
        Self {
            recorder: Arc::clone(&self.recorder),
            clear_flag: Some(flag),
            deliveries: self.deliveries.clone(),
            last_answer: Arc::clone(&self.last_answer),
            steering: self.steering.clone(),
        }
    }

    pub fn steering_channel(&self) -> tokio::sync::mpsc::Sender<Steer> {
        let (tx, rx) = tokio::sync::mpsc::channel(1);
        *self.steering.lock().unwrap_or_else(|err| err.into_inner()) = Some(rx);
        tx
    }

    pub fn bind_deliveries(&mut self, rx: crate::turn_control_wire::DeliveryReceiver) {
        self.deliveries = Some(Arc::new(std::sync::Mutex::new(Some(rx))));
    }

    pub(crate) fn take_deliveries(&self) -> Option<crate::turn_control_wire::DeliveryReceiver> {
        self.deliveries.as_ref()?.lock().ok()?.take()
    }

    pub fn shared_answer_sink(&self) -> AnswerSink {
        Arc::clone(&self.last_answer)
    }

    pub(crate) async fn keep_unfinished_answer(&self, answer: String) {
        self.recorder.keep_unfinished_answer(answer).await;
    }

    pub async fn begin_stop(&self) {
        self.recorder.begin_stop().await;
    }

    pub async fn record_spawned(
        &self,
        child_pid: Option<u32>,
    ) -> Result<TrackedCliProcess, CliTurnError> {
        let Some(pid) = child_pid else {
            if let Some(flag) = &self.clear_flag {
                flag.store(false, std::sync::atomic::Ordering::Release);
            }
            return Err(CliTurnError::new(
                "cli_tracking_failed",
                "Spawned CLI process has no PID.",
            ));
        };
        let flag = self.clear_flag.clone();
        match self.recorder.record_spawned(pid).await {
            Ok(guard) => Ok(TrackedCliProcess {
                guard,
                clear_flag: flag,
            }),
            Err(err) => {
                if let Some(flag) = &flag {
                    flag.store(false, std::sync::atomic::Ordering::Release);
                }
                Err(err)
            }
        }
    }
}

pub struct TrackedCliProcess {
    guard: Box<dyn TrackedCliProcessGuard>,
    clear_flag: Option<Arc<std::sync::atomic::AtomicBool>>,
}

impl TrackedCliProcess {
    pub async fn clear_if_gone(self) -> bool {
        let cleared = self.guard.clear_if_gone().await;
        if let Some(flag) = self.clear_flag {
            flag.store(cleared, std::sync::atomic::Ordering::Release);
        }
        cleared
    }
}

pub(crate) async fn record_spawned_cli_process(
    tracker: Option<&CliProcessTracker>,
    child_pid: Option<u32>,
) -> Result<Option<TrackedCliProcess>, CliTurnError> {
    let Some(tracker) = tracker else {
        return Ok(None);
    };
    tracker.record_spawned(child_pid).await.map(Some)
}

pub(crate) async fn begin_cli_stop(tracker: Option<&CliProcessTracker>) {
    if let Some(tracker) = tracker {
        tracker.begin_stop().await;
    }
}

pub(crate) async fn clear_spawned_cli_process_if_gone(tracked: Option<TrackedCliProcess>) -> bool {
    match tracked {
        Some(proc) => proc.clear_if_gone().await,
        None => true,
    }
}

pub(crate) struct OneShotControlOptions<'a> {
    pub(crate) evidence_sink: Option<TurnExecutionEvidenceSink>,
    pub(crate) interactive_control: Option<&'a StdioControlSpec>,
    pub(crate) tool_approval: Option<crate::tool_approvals::TurnToolApprovalContext>,
    pub(crate) live_progress: Option<LiveProgressStreamConfig>,
    pub subagent_control: Option<crate::turn_control_wire::SubagentControlReceiver>,
    pub cli_process_tracker: Option<CliProcessTracker>,
}

fn extract_codex_resume_token<'a>(
    args: &'a [String],
    control: Option<&'a StdioControlSpec>,
) -> Option<&'a str> {
    if let Some(plan) = control.and_then(|c| c.app_server.as_ref()) {
        return plan.thread["threadId"].as_str();
    }
    let exec_pos = args.iter().position(|a| a == "exec")?;
    if args.get(exec_pos + 1).map(String::as_str) != Some("resume") {
        return None;
    }
    args.get(exec_pos + 2)
        .map(String::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty() && !s.starts_with('-'))
}

pub(crate) async fn run_turn_with_evidence_and_approval<F>(
    cli: &ProviderCli,
    transport: &TurnTransport,
    handles: TurnHandles<'_>,
    evidence_sink: Option<TurnExecutionEvidenceSink>,
    tool_approval: Option<crate::tool_approvals::TurnToolApprovalContext>,
    on_progress: F,
) -> Result<ProviderCliOutput, CliTurnError>
where
    F: FnMut(CliProgressSignal),
{
    run_turn_with_live_progress(
        cli,
        transport,
        handles,
        evidence_sink,
        tool_approval,
        None,
        on_progress,
    )
    .await
}

pub struct TurnExecutionControl {
    pub evidence_sink: Option<TurnExecutionEvidenceSink>,
    pub tool_approval: Option<crate::tool_approvals::TurnToolApprovalContext>,
    pub live_progress: Option<LiveProgressStreamConfig>,
    pub subagent_control: Option<crate::turn_control_wire::SubagentControlReceiver>,
    pub chat_id: Option<String>,
    pub cli_process_tracker: Option<CliProcessTracker>,
    pub expected_session_identity: Option<crate::agy_account::AgyAccountIdentity>,
}

pub(crate) async fn run_turn_with_live_progress<F>(
    cli: &ProviderCli,
    transport: &TurnTransport,
    handles: TurnHandles<'_>,
    evidence_sink: Option<TurnExecutionEvidenceSink>,
    tool_approval: Option<crate::tool_approvals::TurnToolApprovalContext>,
    live_progress: Option<LiveProgressStreamConfig>,
    on_progress: F,
) -> Result<ProviderCliOutput, CliTurnError>
where
    F: FnMut(CliProgressSignal),
{
    run_turn_with_live_progress_and_control(
        cli,
        transport,
        handles,
        TurnExecutionControl {
            evidence_sink,
            tool_approval,
            live_progress,
            subagent_control: None,
            chat_id: None,
            cli_process_tracker: None,
            expected_session_identity: None,
        },
        on_progress,
    )
    .await
}

pub async fn run_turn_with_live_progress_and_control<F>(
    cli: &ProviderCli,
    transport: &TurnTransport,
    handles: TurnHandles<'_>,
    exec_control: TurnExecutionControl,
    on_progress: F,
) -> Result<ProviderCliOutput, CliTurnError>
where
    F: FnMut(CliProgressSignal),
{
    run_turn_with_auth_records(
        cli,
        transport,
        handles,
        exec_control,
        process_agy_auth_records(),
        on_progress,
    )
    .await
}

#[derive(Clone, Copy)]
pub enum TurnPromptPayload<'a> {
    Framed,
    VerbatimTeamCommand(&'a str),
}

impl TurnPromptPayload<'_> {
    pub fn classify(provider: super::SupportedProvider, text: &str) -> TurnPromptPayload<'_> {
        if provider.descriptor().team.is_command(text) {
            TurnPromptPayload::VerbatimTeamCommand(text)
        } else {
            TurnPromptPayload::Framed
        }
    }

    pub fn for_launch<'a>(&'a self, effective: &'a str) -> &'a str {
        match self {
            Self::Framed => effective,
            Self::VerbatimTeamCommand(raw) => raw,
        }
    }
}

pub struct SessionTurnInput<'a> {
    pub prompt: TurnPromptPayload<'a>,
    pub command_handoff: Option<&'a str>,
    pub team_turn_dir: Option<std::path::PathBuf>,
}

pub async fn run_session_turn<F>(
    cli: &ProviderCli,
    transport: &TurnTransport,
    handles: TurnHandles<'_>,
    exec_control: TurnExecutionControl,
    input: SessionTurnInput<'_>,
    on_progress: F,
) -> Result<ProviderCliOutput, CliTurnError>
where
    F: FnMut(CliProgressSignal),
{
    run_with_input(
        cli,
        transport,
        handles,
        exec_control,
        process_agy_auth_records(),
        Some(input),
        on_progress,
    )
    .await
}

pub async fn run_turn_with_auth_records<F>(
    cli: &ProviderCli,
    transport: &TurnTransport,
    handles: TurnHandles<'_>,
    exec_control: TurnExecutionControl,
    auth_records: &AgyProvenanceUsageCache,
    on_progress: F,
) -> Result<ProviderCliOutput, CliTurnError>
where
    F: FnMut(CliProgressSignal),
{
    run_with_input(
        cli,
        transport,
        handles,
        exec_control,
        auth_records,
        None,
        on_progress,
    )
    .await
}

async fn run_with_input<F>(
    cli: &ProviderCli,
    transport: &TurnTransport,
    handles: TurnHandles<'_>,
    exec_control: TurnExecutionControl,
    auth_records: &AgyProvenanceUsageCache,
    input: Option<SessionTurnInput<'_>>,
    mut on_progress: F,
) -> Result<ProviderCliOutput, CliTurnError>
where
    F: FnMut(CliProgressSignal),
{
    let TurnExecutionControl {
        evidence_sink,
        tool_approval,
        live_progress,
        subagent_control,
        chat_id,
        cli_process_tracker,
        expected_session_identity,
    } = exec_control;
    match transport {
        TurnTransport::OneShotCli {
            spawn,
            dialect,
            startup_timeout,
            interactive_control,
        } => {
            let provider_label = handles.provider_label;
            let disabled_providers = handles.disabled_providers;
            let heartbeat_interval = handles.heartbeat_interval;
            let retry_usage = handles.usage_sink.clone();
            let retry_file = handles.file_sink.clone();
            let retry_activity = handles.activity_sink.clone();
            let launch_gate = handles.launch_gate;
            let retry_evidence = evidence_sink.clone();
            let retry_approval = tool_approval.clone();
            let retry_live_progress = live_progress.clone();
            let retry_cli_process_tracker = cli_process_tracker.clone();
            let first_cleared = Arc::new(std::sync::atomic::AtomicBool::new(true));
            let first_tracker = cli_process_tracker
                .as_ref()
                .map(|tracker| tracker.with_clear_flag(Arc::clone(&first_cleared)));
            let first = run_one_shot_with_evidence_and_approval(
                cli,
                spawn,
                *dialect,
                *startup_timeout,
                handles,
                OneShotControlOptions {
                    evidence_sink: evidence_sink.clone(),
                    interactive_control: interactive_control.as_ref(),
                    tool_approval,
                    live_progress,
                    subagent_control,
                    cli_process_tracker: first_tracker,
                },
                &mut on_progress,
            )
            .await;
            let zero_side_effects = evidence_sink.as_ref().is_none_or(|sink| {
                sink.lock()
                    .ok()
                    .is_some_and(|ev| ev.tool_use_count == 0 && ev.output_text_bytes == 0)
            });
            if let Err(ref err) = first
                && first_cleared.load(std::sync::atomic::Ordering::Acquire)
                && *dialect == StreamDialect::CodexJsonl
                && zero_side_effects
                && let Some(resume_tok) =
                    extract_codex_resume_token(&spawn.args, interactive_control.as_ref())
                && is_codex_archived_thread_error(&err.message)
            {
                let runtime_env = AccountRuntimeEnv {
                    env: spawn.env.clone(),
                    env_remove: spawn.env_remove.clone(),
                };
                if unarchive_codex_thread(cli, &runtime_env, resume_tok)
                    .await
                    .is_ok()
                {
                    let retry_handles = TurnHandles {
                        provider_label,
                        disabled_providers,
                        heartbeat_interval,
                        usage_sink: retry_usage,
                        file_sink: retry_file,
                        activity_sink: retry_activity,
                        launch_gate,
                        cancel_rx: None,
                    };
                    let retried = run_one_shot_with_evidence_and_approval(
                        cli,
                        spawn,
                        *dialect,
                        *startup_timeout,
                        retry_handles,
                        OneShotControlOptions {
                            evidence_sink: retry_evidence,
                            interactive_control: interactive_control.as_ref(),
                            tool_approval: retry_approval,
                            live_progress: retry_live_progress,
                            subagent_control: None,
                            cli_process_tracker: retry_cli_process_tracker,
                        },
                        &mut on_progress,
                    )
                    .await;
                    let _ = archive_codex_thread(cli, &runtime_env, resume_tok).await;
                    return retried;
                }
            }
            first
        }
        TurnTransport::AcpSession { spawn, plan } => {
            let (cmd, _wrapped) =
                cli.checked_command_from_spec_with_wrapper(spawn)
                    .map_err(|msg| {
                        CliTurnError::new(crate::providers::CAPABILITY_UNAVAILABLE_CODE, msg)
                    })?;
            Box::pin(run_acp_turn_with_activity(
                cmd,
                AcpTurnRequest {
                    plan,
                    cwd: &cli.cwd,
                    heartbeat_interval: handles.heartbeat_interval,
                    usage_sink: handles.usage_sink,
                    file_sink: handles.file_sink,
                    evidence_sink,
                    cancel_rx: handles.cancel_rx,
                    launch_gate: handles.launch_gate,
                    tool_approval,
                    live_progress,
                    sandbox_host: Some(&cli.sandbox_host),
                    clear_inherited_env: cli.clear_inherited_env,
                    auth_records,
                    chat_id,
                    cli_process_tracker,
                    expected_session_identity,
                    disabled_providers: handles.disabled_providers,
                },
                handles.activity_sink,
                input,
                subagent_control,
                on_progress,
            ))
            .await
        }
    }
}

pub struct OneShotProcessOutput {
    pub status: std::process::ExitStatus,
    pub stdout: String,
    pub stdout_truncated: bool,
    pub stderr_bytes: Vec<u8>,
    pub usage: Option<CliUsageSnapshot>,
    pub(crate) claude_terminal: Option<Value>,
    pub stream_terminal: StreamTerminal,
    pub streamed_files: Option<bool>,
    pub team_results: TeamResults,
}

pub async fn execute_managed_one_shot<F>(
    cli: &ProviderCli,
    spawn: &ProcessSpec,
    startup_timeout_policy: StartupTimeout,
    handles: TurnHandles<'_>,
    tracker: StreamingUsageTracker,
    on_progress: F,
) -> Result<OneShotProcessOutput, CliTurnError>
where
    F: FnMut(CliProgressSignal),
{
    execute_managed_one_shot_with_evidence(
        cli,
        spawn,
        startup_timeout_policy,
        handles,
        tracker,
        None,
        on_progress,
    )
    .await
}

pub async fn execute_managed_one_shot_with_tracker<F>(
    cli: &ProviderCli,
    spawn: &ProcessSpec,
    startup_timeout_policy: StartupTimeout,
    handles: TurnHandles<'_>,
    tracker: StreamingUsageTracker,
    cli_process_tracker: Option<CliProcessTracker>,
    on_progress: F,
) -> Result<OneShotProcessOutput, CliTurnError>
where
    F: FnMut(CliProgressSignal),
{
    execute_managed_one_shot_with_evidence_and_approval(
        cli,
        spawn,
        startup_timeout_policy,
        handles,
        tracker,
        OneShotControlOptions {
            evidence_sink: None,
            interactive_control: None,
            tool_approval: None,
            live_progress: None,
            subagent_control: None,
            cli_process_tracker,
        },
        on_progress,
    )
    .await
}

pub(crate) async fn execute_managed_one_shot_with_evidence<F>(
    cli: &ProviderCli,
    spawn: &ProcessSpec,
    startup_timeout_policy: StartupTimeout,
    handles: TurnHandles<'_>,
    tracker: StreamingUsageTracker,
    evidence_sink: Option<TurnExecutionEvidenceSink>,
    on_progress: F,
) -> Result<OneShotProcessOutput, CliTurnError>
where
    F: FnMut(CliProgressSignal),
{
    execute_managed_one_shot_with_evidence_and_approval(
        cli,
        spawn,
        startup_timeout_policy,
        handles,
        tracker,
        OneShotControlOptions {
            evidence_sink,
            interactive_control: None,
            tool_approval: None,
            live_progress: None,
            subagent_control: None,
            cli_process_tracker: None,
        },
        on_progress,
    )
    .await
}

pub(crate) fn sandbox_exec_spawn_failure(
    binary: &Path,
    status_code: Option<i32>,
    stdout: &str,
    stderr_bytes: &[u8],
) -> Option<CliTurnError> {
    if status_code != Some(71) || !stdout.is_empty() {
        return None;
    }
    let stderr_text = String::from_utf8_lossy(stderr_bytes);
    let trimmed = stderr_text
        .strip_suffix("\r\n")
        .or_else(|| stderr_text.strip_suffix('\n'))
        .unwrap_or(&stderr_text);
    let prefix = format!("sandbox-exec: execvp() of '{}' failed: ", binary.display());
    let reason = trimmed.strip_prefix(&prefix)?;
    if reason.is_empty() || reason.contains(['\n', '\r']) {
        return None;
    }
    Some(CliTurnError::new(
        "cli_spawn_failed",
        format!("Failed to start {}: {reason}", binary.display()),
    ))
}

pub(crate) async fn execute_managed_one_shot_with_evidence_and_approval<F>(
    cli: &ProviderCli,
    spawn: &ProcessSpec,
    startup_timeout_policy: StartupTimeout,
    handles: TurnHandles<'_>,
    mut tracker: StreamingUsageTracker,
    mut control: OneShotControlOptions<'_>,
    on_progress: F,
) -> Result<OneShotProcessOutput, CliTurnError>
where
    F: FnMut(CliProgressSignal),
{
    let evidence_sink = control.evidence_sink.take();
    let live_progress_tx = control.live_progress.take().map(|cfg| cfg.tx);
    let cli_process_tracker = control.cli_process_tracker.clone();
    let (mut cmd, wrapped_by_sandbox) = cli
        .checked_command_from_spec_with_wrapper(spawn)
        .map_err(|msg| CliTurnError::new(crate::providers::CAPABILITY_UNAVAILABLE_CODE, msg))?;
    if let Some(context) = &mut control.tool_approval {
        context.execution_cwd = cmd
            .as_std()
            .get_current_dir()
            .map(Path::to_path_buf)
            .or_else(|| std::env::current_dir().ok())
            .and_then(|path| std::path::absolute(path).ok());
    }
    let spawn_failed = |err: std::io::Error| {
        CliTurnError::new(
            "cli_spawn_failed",
            format!("Failed to start {}: {err}", cli.binary.display()),
        )
    };
    if control.interactive_control.is_some() {
        cmd.stdin(Stdio::piped());
    }
    let mut input_writer = tokio::task::JoinSet::new();
    if let Some(input) = spawn.input.clone() {
        let (mut sender, receiver) = tokio::net::unix::pipe::pipe().map_err(spawn_failed)?;
        cmd.stdin(receiver.into_blocking_fd().map_err(spawn_failed)?);
        input_writer.spawn(async move { sender.write_all(input.as_bytes()).await });
    }
    let mut child = match handles.launch_gate {
        Some(launch) => launch(cmd).await?,
        None => {
            let spawned = cmd.spawn();
            drop(cmd);
            spawned.map_err(spawn_failed)?
        }
    };
    if let Some(sink) = &evidence_sink {
        let mut guard = sink.lock().unwrap_or_else(|err| err.into_inner());
        guard.prompt_dispatched = true;
    }
    let child_pgid = child.id();
    let reap_grace = pgid_reap_grace_duration();
    let mut pgid_guard = ProcessGroupGuard::new(child_pgid, reap_grace);
    let tracked_process =
        match record_spawned_cli_process(cli_process_tracker.as_ref(), child_pgid).await {
            Ok(tracked) => tracked,
            Err(err) => {
                let wait_limit = reap_grace + Duration::from_secs(1);
                tokio::join!(reap_child_process_group(child_pgid, reap_grace), async {
                    #[cfg(not(unix))]
                    let _ = child.start_kill();
                    let _ = tokio::time::timeout(wait_limit, child.wait()).await;
                });
                pgid_guard.disarm();
                return Err(err);
            }
        };
    let timeout = turn_timeout_duration();
    let inactivity_timeout = inactivity_timeout_duration().min(timeout);
    let startup_timeout = match startup_timeout_policy {
        StartupTimeout::Standard => None,
        StartupTimeout::CodexAppServer => Some(codex_startup_timeout_duration()),
    };
    let usage_sink = handles
        .usage_sink
        .unwrap_or_else(|| Arc::new(std::sync::Mutex::new(None)));
    tracker.set_usage_sink(Some(Arc::clone(&usage_sink)));
    let answer_sink = cli_process_tracker
        .as_ref()
        .map(CliProcessTracker::shared_answer_sink)
        .unwrap_or_default();
    tracker.answer_sink = Some(Arc::clone(&answer_sink));
    tracker.file_sink = handles.file_sink.clone();
    tracker.activity_sink = handles.activity_sink.clone();
    tracker.evidence_sink = evidence_sink;
    tracker.live_progress_tx = live_progress_tx;
    let collected = tokio::time::timeout(
        timeout,
        Box::pin(collect_child_output_with_limits_and_control(
            &mut child,
            ChildCollectConfig {
                child_pgid,
                reap_grace,
                stdout_cap: MAX_CLI_STDOUT_BYTES,
                stderr_cap: MAX_CLI_STDERR_BYTES,
                heartbeat_interval: handles.heartbeat_interval,
                startup_timeout,
                inactivity_timeout: Some(inactivity_timeout),
                idle_team_timeout: Some(idle_team_answer_flush_delay()),
            },
            tracker,
            control,
            handles.cancel_rx,
            on_progress,
        )),
    )
    .await;

    let CollectedChildOutput {
        status,
        stdout,
        stdout_truncated,
        stderr: stderr_bytes,
        usage,
        claude_terminal,
        stream_terminal,
        team_results,
    } = match collected {
        Ok(Ok(ChildCollectOutcome::Completed(output))) => {
            pgid_guard.disarm();
            let _ = clear_spawned_cli_process_if_gone(tracked_process).await;
            output
        }
        Ok(Ok(ChildCollectOutcome::Cancelled {
            usage,
            answer_flushed,
        })) => {
            #[cfg(not(unix))]
            let _ = child.start_kill();
            let wait_limit = reap_grace + Duration::from_secs(1);
            let _ = tokio::time::timeout(wait_limit, child.wait()).await;
            pgid_guard.disarm();
            let _ = clear_spawned_cli_process_if_gone(tracked_process).await;
            if !answer_flushed {
                keep_unfinished_answer(cli_process_tracker.as_ref(), &answer_sink).await;
            }
            let mut cli_err = CliTurnError::new("turn_cancelled", "Turn was cancelled");
            cli_err.usage = usage
                .or_else(|| usage_sink.lock().ok().and_then(|g| g.clone()))
                .map(|usage| Box::new(usage.cut_off()));
            return Err(cli_err);
        }
        Ok(Err(err)) => {
            begin_cli_stop(cli_process_tracker.as_ref()).await;
            let wait_limit = reap_grace + Duration::from_secs(1);
            tokio::join!(reap_child_process_group(child_pgid, reap_grace), async {
                let _ = tokio::time::timeout(wait_limit, child.wait()).await;
            });
            pgid_guard.disarm();
            let _ = clear_spawned_cli_process_if_gone(tracked_process).await;
            let mut cli_err =
                if err.kind() == ErrorKind::TimedOut && err.to_string() == "cli_startup_timeout" {
                    CliTurnError::new(
                        "cli_startup_timeout",
                        "Codex CLI startup timed out before emitting output",
                    )
                } else if err.kind() == ErrorKind::TimedOut
                    && err.to_string() == "cli_inactivity_timeout"
                {
                    keep_unfinished_answer(cli_process_tracker.as_ref(), &answer_sink).await;
                    CliTurnError::new(
                        "turn_timeout",
                        format!(
                            "Turn timed out after {}s of inactivity",
                            inactivity_timeout.as_secs()
                        ),
                    )
                } else {
                    CliTurnError::new(
                        "cli_wait_failed",
                        format!("Failed waiting on provider CLI: {err}"),
                    )
                };
            cli_err.usage = usage_sink
                .lock()
                .ok()
                .and_then(|g| g.clone())
                .map(|usage| Box::new(usage.cut_off()));
            return Err(cli_err);
        }
        Err(_) => {
            begin_cli_stop(cli_process_tracker.as_ref()).await;
            let wait_limit = reap_grace + Duration::from_secs(1);
            tokio::join!(reap_child_process_group(child_pgid, reap_grace), async {
                let _ = tokio::time::timeout(wait_limit, child.wait()).await;
            });
            pgid_guard.disarm();
            let _ = clear_spawned_cli_process_if_gone(tracked_process).await;
            keep_unfinished_answer(cli_process_tracker.as_ref(), &answer_sink).await;
            let mut cli_err = CliTurnError::new(
                "turn_timeout",
                format!("Turn timed out after {}s", timeout.as_secs()),
            );
            cli_err.usage = usage_sink
                .lock()
                .ok()
                .and_then(|g| g.clone())
                .map(|usage| Box::new(usage.cut_off()));
            return Err(cli_err);
        }
    };

    if wrapped_by_sandbox
        && let Some(err) =
            sandbox_exec_spawn_failure(&cli.binary, status.code(), &stdout, &stderr_bytes)
    {
        return Err(err);
    }

    let streamed_files = handles
        .file_sink
        .as_ref()
        .map(|s| s.lock().expect("file evidence").has_records());

    Ok(OneShotProcessOutput {
        status,
        stdout,
        stdout_truncated,
        stderr_bytes,
        usage,
        claude_terminal,
        stream_terminal,
        streamed_files,
        team_results,
    })
}

pub(crate) fn idle_team_answer_flush_delay() -> Duration {
    std::env::var("AFDESK_IDLE_TEAM_FLUSH_MS")
        .ok()
        .and_then(|raw| raw.trim().parse::<u64>().ok())
        .filter(|&ms| ms > 0)
        .map(Duration::from_millis)
        .map(|d| d.min(IDLE_TEAM_ANSWER_FLUSH_DELAY))
        .unwrap_or(IDLE_TEAM_ANSWER_FLUSH_DELAY)
}

async fn keep_unfinished_answer(tracker: Option<&CliProcessTracker>, answer_sink: &AnswerSink) {
    let answer = answer_sink.lock().ok().and_then(|mut guard| guard.take());
    if let Some(tracker) = tracker
        && let Some(answer) = answer
    {
        tracker.keep_unfinished_answer(answer).await;
    }
}

async fn flush_unfinished_answer(
    tracker: Option<&CliProcessTracker>,
    answer_sink: &AnswerSink,
    last_flushed: &mut Option<String>,
) {
    let answer = answer_sink.lock().ok().and_then(|guard| guard.clone());
    if let Some(answer) = answer
        && last_flushed.as_deref() != Some(answer.as_str())
    {
        *last_flushed = Some(answer.clone());
        if let Some(tracker) = tracker {
            tracker.keep_unfinished_answer(answer).await;
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
pub async fn run_one_shot<F>(
    cli: &ProviderCli,
    spawn: &ProcessSpec,
    dialect: StreamDialect,
    startup_timeout_policy: StartupTimeout,
    handles: TurnHandles<'_>,
    on_progress: F,
) -> Result<ProviderCliOutput, CliTurnError>
where
    F: FnMut(CliProgressSignal),
{
    run_one_shot_with_evidence(
        cli,
        spawn,
        dialect,
        startup_timeout_policy,
        handles,
        None,
        on_progress,
    )
    .await
}

#[cfg(any(test, feature = "test-support"))]
pub(crate) async fn run_one_shot_with_evidence<F>(
    cli: &ProviderCli,
    spawn: &ProcessSpec,
    dialect: StreamDialect,
    startup_timeout_policy: StartupTimeout,
    handles: TurnHandles<'_>,
    evidence_sink: Option<TurnExecutionEvidenceSink>,
    on_progress: F,
) -> Result<ProviderCliOutput, CliTurnError>
where
    F: FnMut(CliProgressSignal),
{
    run_one_shot_with_evidence_and_approval(
        cli,
        spawn,
        dialect,
        startup_timeout_policy,
        handles,
        OneShotControlOptions {
            evidence_sink,
            interactive_control: None,
            tool_approval: None,
            live_progress: None,
            subagent_control: None,
            cli_process_tracker: None,
        },
        on_progress,
    )
    .await
}

pub(crate) async fn run_one_shot_with_evidence_and_approval<F>(
    cli: &ProviderCli,
    spawn: &ProcessSpec,
    dialect: StreamDialect,
    startup_timeout_policy: StartupTimeout,
    handles: TurnHandles<'_>,
    control: OneShotControlOptions<'_>,
    on_progress: F,
) -> Result<ProviderCliOutput, CliTurnError>
where
    F: FnMut(CliProgressSignal),
{
    let provider_label = handles.provider_label;
    let disabled_providers = handles.disabled_providers;
    let evidence_sink = control.evidence_sink.clone();
    let app_server = control
        .interactive_control
        .and_then(|c| c.app_server.as_ref())
        .is_some();
    let resume_requested = (app_server
        && extract_codex_resume_token(&spawn.args, control.interactive_control).is_some())
        || evidence_sink.as_ref().is_some_and(|sink| {
            sink.lock()
                .unwrap_or_else(|e| e.into_inner())
                .resume_requested
        });
    let initial_todos = control
        .live_progress
        .as_ref()
        .map(|cfg| cfg.initial_todos.clone())
        .unwrap_or_default();
    let tracker = StreamingUsageTracker::new_with_initial_todos(dialect, None, initial_todos);
    let OneShotProcessOutput {
        status,
        stdout,
        stdout_truncated: truncated,
        stderr_bytes,
        usage: streamed_usage,
        claude_terminal,
        stream_terminal,
        streamed_files,
        team_results,
    } = execute_managed_one_shot_with_evidence_and_approval(
        cli,
        spawn,
        startup_timeout_policy,
        handles,
        tracker,
        control,
        on_progress,
    )
    .await?;

    let usage = streamed_usage.or_else(|| extract_usage_for_dialect(dialect, &stdout));
    if let Some(sink) = &evidence_sink {
        let mut guard = sink.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(snapshot) = usage.as_ref() {
            guard.absorb_usage(snapshot);
        }
        if truncated {
            guard.unknown_tool_or_block_count = guard.unknown_tool_or_block_count.saturating_add(1);
        }
    }
    match dialect {
        StreamDialect::ClaudeStreamJson => {
            if status.success()
                && !claude_terminal
                    .as_ref()
                    .is_some_and(json_object_has_error_signal)
            {
                if let Some(terminal) = claude_terminal.as_ref() {
                    let parsed = parse_claude_output(&stdout, Some(terminal));
                    let reply = TurnReply::blank_when(parsed.text.trim().is_empty());
                    return Ok(ProviderCliOutput {
                        parsed,
                        reply,
                        usage,
                        routing_call: None,
                        observed_account_identity: None,
                        team_results,
                    });
                }
                let provider_name = SupportedProvider::from_id(provider_label)
                    .map_or(provider_label, |provider| {
                        provider.descriptor().display_name
                    });
                let mut err = CliTurnError::new(
                    "cli_missing_result",
                    format!("{provider_name} did not return a final answer."),
                );
                err.usage = usage.map(Box::new);
                return Err(err);
            }
            let safe_result = claude_terminal.map(|v| v.to_string()).unwrap_or_default();
            let stderr_text = String::from_utf8_lossy(&stderr_bytes);
            let base = classify_cli_turn_error(
                provider_label,
                &safe_result,
                &stderr_text,
                status.code(),
                disabled_providers,
            );
            let mut err = classify_one_shot_session_not_found(
                SupportedProvider::Claude,
                base,
                &safe_result,
                &stderr_text,
                resume_requested,
                CLAUDE_SESSION_NOT_FOUND_SIGNATURES,
            );
            err = missing_resume_class_b::annotate_if_matched(
                provider_label,
                err,
                &spawn.args,
                &stderr_text,
                resume_requested,
                crate::mcp_schema_compat::is_class_b_disabled(),
            );
            err.usage = usage.map(Box::new);
            Err(err)
        }
        StreamDialect::CodexJsonl => {
            let failed = if truncated {
                stream_terminal.error_record().is_some()
            } else {
                is_cli_error_output_for_dialect(dialect, &stdout)
            };
            if status.success() && !failed && (!app_server || stream_terminal.completed) {
                if stream_terminal.unanswered_steer {
                    let mut err = CliTurnError::new(
                        "steer_unanswered",
                        "Turn ended without a response to the additional input",
                    );
                    err.usage = usage.map(Box::new);
                    return Err(err);
                }
                let mut parsed =
                    parse_captured_output_for_dialect(dialect, &stdout, truncated, streamed_files);
                if truncated && stream_terminal.saw_json_record {
                    parsed.text = stream_terminal.text.unwrap_or_default();
                }
                let reply = TurnReply::blank_when(
                    parsed.text == stdout.trim() && !parse_json_objects_rev(&stdout).is_empty(),
                );
                return Ok(ProviderCliOutput {
                    parsed,
                    reply,
                    usage,
                    routing_call: None,
                    observed_account_identity: None,
                    team_results,
                });
            }
            let error_output = match stream_terminal.error_record() {
                Some(record) if truncated || app_server => record,
                None if app_server && status.success() && stderr_bytes.is_empty() => {
                    "app-server closed before turn completion"
                }
                None if app_server => "",
                _ => stdout.as_str(),
            };
            let stderr_text = String::from_utf8_lossy(&stderr_bytes);
            let base = classify_cli_turn_error(
                provider_label,
                error_output,
                &stderr_text,
                status.code(),
                disabled_providers,
            );
            let mut err = classify_one_shot_session_not_found(
                SupportedProvider::Codex,
                base,
                error_output,
                &stderr_text,
                resume_requested,
                CODEX_SESSION_NOT_FOUND_SIGNATURES,
            );
            err.usage = usage.map(Box::new);
            Err(err)
        }
    }
}

pub fn classify_one_shot_session_not_found_code(
    provider: SupportedProvider,
    base_code: &'static str,
    stdout: &str,
    stderr: &str,
    resume_requested: bool,
    signatures: &[&str],
) -> Option<ProviderError> {
    if !resume_requested || !matches!(base_code, "cli_error" | "cli_exit_nonzero") {
        return None;
    }
    let matched = match provider.stream_dialect() {
        Some(StreamDialect::ClaudeStreamJson) => {
            matches_claude_session_not_found_signature(stdout, stderr, signatures)
        }
        Some(StreamDialect::CodexJsonl) => {
            matches_codex_session_not_found_signature(stdout, stderr, signatures)
        }
        None => false,
    };
    matched.then(|| ProviderError::SessionNotFound {
        provider: provider.id(),
        detail: "matched provider session-not-found signature".to_string(),
    })
}

pub(crate) fn classify_one_shot_session_not_found(
    provider: SupportedProvider,
    base_error: CliTurnError,
    stdout: &str,
    stderr: &str,
    resume_requested: bool,
    signatures: &[&str],
) -> CliTurnError {
    if let Some(provider_err) = classify_one_shot_session_not_found_code(
        provider,
        base_error.code,
        stdout,
        stderr,
        resume_requested,
        signatures,
    ) {
        let mut next = CliTurnError::new("session_not_found", provider_err.to_string());
        next.usage = base_error.usage;
        return next;
    }
    base_error
}

pub fn observe_stream_value_evidence(
    dialect: StreamDialect,
    val: &Value,
    evidence: &mut TurnExecutionEvidence,
) {
    match dialect {
        StreamDialect::ClaudeStreamJson => observe_claude_value_evidence(val, evidence),
        StreamDialect::CodexJsonl => observe_codex_value_evidence(val, evidence),
    }
}

fn observe_claude_content_blocks(blocks: &[Value], evidence: &mut TurnExecutionEvidence) {
    for block in blocks {
        let Some(obj) = block.as_object() else {
            evidence.unknown_tool_or_block_count =
                evidence.unknown_tool_or_block_count.saturating_add(1);
            continue;
        };
        match obj.get("type").and_then(Value::as_str) {
            Some("text") => {
                if let Some(text) = obj.get("text").and_then(Value::as_str) {
                    evidence.output_text_bytes =
                        evidence.output_text_bytes.saturating_add(text.len() as u64);
                }
            }
            Some("thinking") => {
                if let Some(text) = obj
                    .get("thinking")
                    .or_else(|| obj.get("text"))
                    .and_then(Value::as_str)
                {
                    evidence.output_text_bytes =
                        evidence.output_text_bytes.saturating_add(text.len() as u64);
                }
            }
            Some("redacted_thinking") => {}
            Some(
                "tool_use" | "server_tool_use" | "mcp_tool_use" | "tool_result" | "mcp_tool_result",
            ) => {
                evidence.tool_use_count = evidence.tool_use_count.saturating_add(1);
            }
            Some(_) | None => {
                evidence.unknown_tool_or_block_count =
                    evidence.unknown_tool_or_block_count.saturating_add(1);
            }
        }
    }
}

fn observe_claude_stream_event_evidence(event: &Value, evidence: &mut TurnExecutionEvidence) {
    let Some(obj) = event.as_object() else {
        return;
    };
    match obj.get("type").and_then(Value::as_str) {
        Some("content_block_start") => {
            let Some(cb) = obj.get("content_block").and_then(Value::as_object) else {
                evidence.unknown_tool_or_block_count =
                    evidence.unknown_tool_or_block_count.saturating_add(1);
                return;
            };
            match cb.get("type").and_then(Value::as_str) {
                Some("text" | "thinking" | "redacted_thinking") => {}
                Some(
                    "tool_use" | "server_tool_use" | "mcp_tool_use" | "tool_result"
                    | "mcp_tool_result",
                ) => {
                    evidence.tool_use_count = evidence.tool_use_count.saturating_add(1);
                }
                Some(_) | None => {
                    evidence.unknown_tool_or_block_count =
                        evidence.unknown_tool_or_block_count.saturating_add(1);
                }
            }
        }
        Some("content_block_delta") => {
            if let Some(delta) = obj.get("delta").and_then(Value::as_object) {
                match delta.get("type").and_then(Value::as_str) {
                    Some(
                        "text_delta" | "thinking_delta" | "signature_delta" | "citations_delta",
                    ) => {}
                    Some("input_json_delta") => {
                        evidence.tool_use_count = evidence.tool_use_count.saturating_add(1);
                    }
                    Some(_) | None => {
                        evidence.unknown_tool_or_block_count =
                            evidence.unknown_tool_or_block_count.saturating_add(1);
                    }
                }
            }
        }
        Some(_) | None => {}
    }
}

fn observe_claude_value_evidence(val: &Value, evidence: &mut TurnExecutionEvidence) {
    if let Some(items) = val.as_array() {
        for item in items {
            observe_claude_value_evidence(item, evidence);
        }
        return;
    }
    let Some(obj) = val.as_object() else {
        return;
    };
    evidence.claude_permission.observe(val);
    if obj.get("type").and_then(Value::as_str) == Some("system")
        && obj.get("subtype").and_then(Value::as_str) == Some("init")
    {
        evidence.provider_session = ProviderSession::named(obj.get("session_id"));
    }
    if obj.get("type").and_then(Value::as_str) == Some("stream_event") {
        if let Some(inner) = obj.get("event") {
            observe_claude_stream_event_evidence(inner, evidence);
        }
        return;
    }
    if let Some(blocks) = obj
        .get("message")
        .and_then(|m| m.get("content"))
        .and_then(Value::as_array)
    {
        observe_claude_content_blocks(blocks, evidence);
    }
    if matches!(
        obj.get("type").and_then(Value::as_str),
        Some("assistant" | "user")
    ) && let Some(blocks) = obj.get("content").and_then(Value::as_array)
    {
        observe_claude_content_blocks(blocks, evidence);
    }
    match obj.get("type").and_then(Value::as_str) {
        Some("content_block_start") => {
            if let Some(cb) = obj.get("content_block") {
                observe_claude_content_blocks(std::slice::from_ref(cb), evidence);
            }
        }
        Some("content_block_delta") => {
            if let Some(delta) = obj.get("delta").and_then(Value::as_object) {
                match delta.get("type").and_then(Value::as_str) {
                    Some("text_delta") => {
                        if let Some(text) = delta.get("text").and_then(Value::as_str) {
                            evidence.output_text_bytes =
                                evidence.output_text_bytes.saturating_add(text.len() as u64);
                        }
                    }
                    Some("thinking_delta") => {
                        if let Some(text) = delta.get("thinking").and_then(Value::as_str) {
                            evidence.output_text_bytes =
                                evidence.output_text_bytes.saturating_add(text.len() as u64);
                        }
                    }
                    Some("signature_delta" | "citations_delta") => {}
                    Some("input_json_delta") => {
                        evidence.tool_use_count = evidence.tool_use_count.saturating_add(1);
                    }
                    Some(_) | None => {
                        evidence.unknown_tool_or_block_count =
                            evidence.unknown_tool_or_block_count.saturating_add(1);
                    }
                }
            }
        }
        Some("result") if !json_object_has_error_signal(val) => {
            for key in ["result", "response", "text"] {
                if let Some(text) = obj.get(key).and_then(Value::as_str)
                    && !text.is_empty()
                {
                    evidence.output_text_bytes =
                        evidence.output_text_bytes.saturating_add(text.len() as u64);
                    break;
                }
            }
        }
        Some(_) | None => {}
    }
}

fn observe_codex_value_evidence(val: &Value, evidence: &mut TurnExecutionEvidence) {
    if let Some(items) = val.as_array() {
        for item in items {
            observe_codex_value_evidence(item, evidence);
        }
        return;
    }
    let Some(obj) = val.as_object() else {
        return;
    };
    if obj.get("type").and_then(Value::as_str) == Some("thread.started") {
        evidence.provider_session = ProviderSession::named(obj.get("thread_id"));
    }
    if let Some(item) = obj.get("item") {
        if item.is_object() {
            match item.get("type").and_then(Value::as_str) {
                Some("agent_message" | "assistant_message" | "reasoning") => {
                    if let Some(txt) = extract_codex_item_text(item) {
                        evidence.output_text_bytes =
                            evidence.output_text_bytes.saturating_add(txt.len() as u64);
                    }
                }
                Some("todo_list" | "plan") => {
                    if let Some(txt) = extract_codex_item_text(item) {
                        evidence.output_text_bytes =
                            evidence.output_text_bytes.saturating_add(txt.len() as u64);
                    }
                    if let Some(items) = item.get("items").and_then(Value::as_array) {
                        for entry in items {
                            if let Some(txt) = non_empty_trimmed(entry.get("text")) {
                                evidence.output_text_bytes =
                                    evidence.output_text_bytes.saturating_add(txt.len() as u64);
                            }
                        }
                    }
                }
                Some(
                    "command_execution"
                    | "file_change"
                    | "web_search"
                    | "mcp_tool_call"
                    | "tool_call"
                    | "function_call"
                    | "custom_tool_call"
                    | "collab_agent_tool_call"
                    | "collabAgentToolCall"
                    | "collab_tool_call"
                    | "sub_agent_activity"
                    | "subagent"
                    | "sub_agent",
                ) => {
                    evidence.tool_use_count = evidence.tool_use_count.saturating_add(1);
                }
                Some("error") => {}
                Some(_) | None => {
                    evidence.unknown_tool_or_block_count =
                        evidence.unknown_tool_or_block_count.saturating_add(1);
                }
            }
        } else {
            evidence.unknown_tool_or_block_count =
                evidence.unknown_tool_or_block_count.saturating_add(1);
        }
    }
    if !json_object_has_error_signal(val) {
        if let Some(txt) = obj.get("last_agent_message").and_then(Value::as_str) {
            evidence.output_text_bytes =
                evidence.output_text_bytes.saturating_add(txt.len() as u64);
        } else if let Some(txt) = obj
            .get("msg")
            .and_then(|m| m.get("last_agent_message"))
            .and_then(Value::as_str)
        {
            evidence.output_text_bytes =
                evidence.output_text_bytes.saturating_add(txt.len() as u64);
        } else if let Some(txt) = obj.get("result").and_then(Value::as_str) {
            evidence.output_text_bytes =
                evidence.output_text_bytes.saturating_add(txt.len() as u64);
        }
    }
}

/// Frames a user prompt with optional `[Role & Workspace Context]` and handoff context sections.
pub fn frame_prompt(
    prompt: &str,
    role_prompt: Option<&str>,
    handoff_context: Option<&str>,
) -> String {
    let mut formatted = String::new();
    if let Some(role_prompt) = role_prompt {
        formatted.push_str("[Role & Workspace Context]\n");
        formatted.push_str(role_prompt);
        formatted.push_str("\n\n");
    }
    if let Some(handoff_context) = handoff_context {
        formatted.push_str(handoff_context);
        formatted.push_str("\n\n");
    }
    if !formatted.is_empty() && !is_host_framed_prompt(prompt) {
        formatted.push_str("[User Message]\n");
    }
    formatted.push_str(prompt);
    formatted
}

const HOST_TURN_SECTION_HEADERS: [&str; 6] = [
    "[Turn Context]",
    ACTIVE_INSTRUCTIONS_SECTION_HEADER,
    RESPONSE_STYLE_SECTION_HEADER,
    TOKEN_SAVER_SECTION_HEADER,
    AUTO_SKILLS_SECTION_HEADER,
    AUTO_SKILLS_REMINDER_HEADER,
];

const HOST_PREFIXES_WITH_USER_MESSAGE: [&str; 6] = [
    "Product skill catalog (metadata-only MCP; ",
    "Product skill catalog unavailable (reason=",
    "Project approved skills unavailable (reason=",
    "[Open Work Items]\n",
    "[Active AI Plan] (rev=",
    "[Slash Command: /",
];

fn is_host_framed_prompt(prompt: &str) -> bool {
    starts_with_host_turn_section(prompt)
        || (HOST_PREFIXES_WITH_USER_MESSAGE
            .iter()
            .any(|prefix| prompt.starts_with(prefix))
            && prompt.contains("\n\n[User Message]\n"))
}

fn starts_with_host_turn_section(prompt: &str) -> bool {
    HOST_TURN_SECTION_HEADERS.iter().any(|header| {
        prompt
            .strip_prefix(header)
            .is_some_and(|rest| rest.starts_with('\n'))
    })
}

pub fn is_safe_effort_token(s: &str) -> bool {
    !s.is_empty()
        && s.len() <= 32
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

pub fn is_safe_service_tier_token(s: &str) -> bool {
    let mut bytes = s.bytes();
    let Some(first) = bytes.next() else {
        return false;
    };
    (first.is_ascii_lowercase() || first.is_ascii_digit())
        && s.len() <= 32
        && !matches!(s, "standard" | "default")
        && bytes.all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
}

pub fn normalize_service_tier_id(raw: &str) -> Option<String> {
    let trimmed = raw.trim().to_ascii_lowercase();
    if trimmed.is_empty() || matches!(trimmed.as_str(), "standard" | "default") {
        return None;
    }
    let normalized = if trimmed == "priority" {
        "fast".to_string()
    } else {
        trimmed
    };
    is_safe_service_tier_token(&normalized).then_some(normalized)
}

pub fn resolve_account_env_for_spec(
    spec: AccountEnvSpec,
    data_dir: &Path,
    profile_dir: Option<&str>,
) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    let Some(raw) = profile_dir.map(str::trim).filter(|s| !s.is_empty()) else {
        return env;
    };
    let p = PathBuf::from(raw);
    let resolved = if p.is_absolute() { p } else { data_dir.join(p) };
    env.insert(
        spec.profile_dir.env_var_name().to_string(),
        resolved.display().to_string(),
    );
    for &(key, value) in spec.isolated_extra_env {
        if !key.is_empty() {
            env.insert(key.to_string(), value.to_string());
        }
    }
    env
}

pub fn bind_api_key_env_for_spec(
    env: &mut BTreeMap<String, String>,
    env_remove: &mut Vec<String>,
    spec: ApiKeyEnv,
    api_key: &str,
    endpoint_url: Option<&str>,
) {
    let clean_endpoint = endpoint_url.map(str::trim).filter(|s| !s.is_empty());
    env.insert(spec.api_key_var.to_string(), api_key.to_string());
    for var in spec.always_clear_vars {
        env_remove.push((*var).to_string());
    }
    match (spec.base_url_var, clean_endpoint) {
        (Some(var), Some(ep)) => {
            env.insert(var.to_string(), ep.to_string());
        }
        (_, None) => {
            for var in spec.clear_vars_without_endpoint {
                env_remove.push((*var).to_string());
            }
        }
        (None, Some(_)) => {}
    }
}

fn parse_node_version_tuple(name: &str) -> (u64, u64, u64) {
    let trimmed = name.trim().strip_prefix('v').unwrap_or(name.trim());
    let mut parts = trimmed.split('.');
    let major = parts
        .next()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    let minor = parts
        .next()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(0);
    let patch = parts
        .next()
        .and_then(|s| {
            let digits: String = s.chars().take_while(|c| c.is_ascii_digit()).collect();
            digits.parse::<u64>().ok()
        })
        .unwrap_or(0);
    (major, minor, patch)
}

fn newest_nvm_node_bin(home_dir: &Path) -> Option<PathBuf> {
    let node_root = home_dir.join(".nvm").join("versions").join("node");
    let entries = fs::read_dir(&node_root).ok()?;
    let mut candidates: Vec<((u64, u64, u64), PathBuf)> = Vec::new();
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_dir() {
            continue;
        }
        let bin_dir = path.join("bin");
        if !bin_dir.is_dir() {
            continue;
        }
        let name = entry.file_name();
        let ver = parse_node_version_tuple(&name.to_string_lossy());
        candidates.push((ver, bin_dir));
    }
    candidates.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    candidates.into_iter().next().map(|(_, dir)| dir)
}

/// Builds an enriched `PATH` including standard Homebrew, local, nvm node, npm-global, and cargo bin directories.
pub fn build_enriched_path(home_dir: Option<&Path>, env_path: Option<&str>) -> String {
    build_enriched_path_with_system_dirs(
        home_dir,
        env_path,
        &[Path::new("/opt/homebrew/bin"), Path::new("/usr/local/bin")],
    )
}

/// Builds an enriched `PATH` using explicit system fallback directories for deterministic discovery tests.
pub fn build_enriched_path_with_system_dirs(
    home_dir: Option<&Path>,
    env_path: Option<&str>,
    system_dirs: &[&Path],
) -> String {
    let mut ordered: Vec<PathBuf> = Vec::new();
    let mut seen: HashSet<PathBuf> = HashSet::new();
    let mut push_unique = |dir: PathBuf| {
        if !dir.as_os_str().is_empty() && seen.insert(dir.clone()) {
            ordered.push(dir);
        }
    };

    if let Some(raw_path) = env_path {
        for dir in std::env::split_paths(raw_path) {
            push_unique(dir);
        }
    }
    if let Some(home) = home_dir {
        push_unique(home.join(".local").join("bin"));
    }
    for sys_dir in system_dirs {
        push_unique((*sys_dir).to_path_buf());
    }
    if let Some(home) = home_dir {
        if let Some(nvm_bin) = newest_nvm_node_bin(home) {
            push_unique(nvm_bin);
        }
        push_unique(home.join(".npm-global").join("bin"));
        push_unique(home.join(".cargo").join("bin"));
    }

    match std::env::join_paths(&ordered) {
        Ok(joined) => joined.to_string_lossy().into_owned(),
        Err(_) => ordered
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(":"),
    }
}

pub(crate) fn resolve_binary_for_name(
    bin_name: &str,
    home_dir: Option<&Path>,
    env_path: Option<&str>,
    system_dirs: &[&Path],
) -> Option<PathBuf> {
    let candidate = Path::new(bin_name);
    if candidate.is_absolute() {
        let parent = candidate.parent()?;
        let name = candidate.file_name()?.to_str()?;
        return probe_executable(name, [parent.to_path_buf()], ProbeRules::HOST).executable;
    }
    let enriched = build_enriched_path_with_system_dirs(home_dir, env_path, system_dirs);
    probe_executable(bin_name, std::env::split_paths(&enriched), ProbeRules::HOST).executable
}

fn resolve_in_exclusive_dir(dir: &Path, bin_name: &str) -> Option<PathBuf> {
    probe_executable(bin_name, [dir.to_path_buf()], ProbeRules::HOST).executable
}

pub fn resolve_test_or_system_binary(
    state: &ExecEnvState,
    bin_name: &str,
    home_dir: &Path,
    env_path: Option<&str>,
) -> Option<PathBuf> {
    if let Some(path) = state
        .test_provider_bin
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
    {
        return Some(path.clone());
    }
    #[cfg(any(test, feature = "test-support"))]
    if let Some(exec_env) = state
        .test_provider_exec_env
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
        .as_ref()
    {
        return resolve_in_exclusive_dir(&exec_env.bin_dir, bin_name);
    }
    if let Some(isolated_dir) = isolated_bin_dir_from_env() {
        return resolve_in_exclusive_dir(&isolated_dir, bin_name);
    }
    if let Ok(override_bin) = std::env::var("AFDESK_TEST_PROVIDER_BIN") {
        let trimmed = override_bin.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    resolve_binary_for_name(
        bin_name,
        Some(home_dir),
        env_path,
        &[Path::new("/opt/homebrew/bin"), Path::new("/usr/local/bin")],
    )
}

/// Probes an installed `SupportedProvider` CLI binary in enriched `PATH` directories without reading `AFDESK_TEST_PROVIDER_BIN`.
pub fn probe_installed_provider_binary(
    provider: SupportedProvider,
    home_dir: Option<&Path>,
    env_path: Option<&str>,
) -> Option<PathBuf> {
    if let Some(isolated_dir) = isolated_bin_dir_from_env() {
        return resolve_in_exclusive_dir(&isolated_dir, provider.descriptor().binary_name);
    }
    resolve_binary_for_name(
        provider.descriptor().binary_name,
        home_dir,
        env_path,
        &[Path::new("/opt/homebrew/bin"), Path::new("/usr/local/bin")],
    )
}

/// Resolves a `SupportedProvider` CLI binary using `AFDESK_TEST_PROVIDER_BIN` first, then the enriched `PATH` directories.
#[cfg(any(test, feature = "test-support"))]
pub fn resolve_provider_binary(
    provider: SupportedProvider,
    home_dir: Option<&Path>,
    env_path: Option<&str>,
) -> Option<PathBuf> {
    resolve_provider_binary_with_system_dirs(
        provider,
        home_dir,
        env_path,
        &[Path::new("/opt/homebrew/bin"), Path::new("/usr/local/bin")],
    )
}

/// Resolves a `SupportedProvider` CLI binary using `AFDESK_TEST_PROVIDER_BIN` first, then `PATH` and explicit system directories.
#[cfg(any(test, feature = "test-support"))]
pub fn resolve_provider_binary_with_system_dirs(
    provider: SupportedProvider,
    home_dir: Option<&Path>,
    env_path: Option<&str>,
    system_dirs: &[&Path],
) -> Option<PathBuf> {
    if let Some(isolated_dir) = isolated_bin_dir_from_env() {
        return resolve_in_exclusive_dir(&isolated_dir, provider.descriptor().binary_name);
    }
    if let Ok(override_bin) = std::env::var("AFDESK_TEST_PROVIDER_BIN") {
        let trimmed = override_bin.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    resolve_binary_for_name(
        provider.descriptor().binary_name,
        home_dir,
        env_path,
        system_dirs,
    )
}

pub fn non_empty_trimmed(val: Option<&Value>) -> Option<String> {
    val.and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
}

pub fn json_i64(obj: &Value, keys: &[&str]) -> Option<i64> {
    for key in keys {
        if let Some(v) = obj.get(*key) {
            if let Some(i) = v.as_i64() {
                return Some(i);
            }
            if let Some(u) = v.as_u64() {
                return i64::try_from(u).ok();
            }
            if let Some(f) = v.as_f64()
                && f.is_finite()
            {
                return Some(f.round() as i64);
            }
        }
    }
    None
}

pub fn json_f64(obj: &Value, keys: &[&str]) -> Option<f64> {
    for key in keys {
        if let Some(v) = obj.get(*key)
            && let Some(f) = v.as_f64()
            && f.is_finite()
        {
            return Some(f);
        }
    }
    None
}

pub fn parse_single_json_payload(stdout: &str) -> Option<Value> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Ok(val) = serde_json::from_str::<Value>(trimmed)
        && val.is_object()
    {
        return Some(val);
    }
    for line in trimmed.lines().rev() {
        let candidate = line.trim();
        if candidate.is_empty() {
            continue;
        }
        if let Ok(val) = serde_json::from_str::<Value>(candidate)
            && val.is_object()
        {
            return Some(val);
        }
    }
    None
}

pub fn parse_captured_json_output(
    stdout: &str,
    truncated: bool,
    streamed_files: Option<bool>,
) -> ParsedCliOutput {
    let trimmed = stdout.trim();
    let mut evidence = streamed_files.is_none().then(FileEvidence::default);
    let values = parse_json_values_fwd(stdout);
    let mut tool_events = Vec::new();
    for val in &values {
        if let Some(e) = &mut evidence {
            e.cli_message(val);
        }
        extract_claude_or_agy_tool_events(val, &mut tool_events, 0);
    }
    let fallback_text = if streamed_files
        .unwrap_or_else(|| evidence.as_ref().is_some_and(FileEvidence::has_records))
        || (truncated && trimmed.starts_with(['{', '[']))
    {
        String::new()
    } else {
        trimmed.to_owned()
    };
    if let Some(val) = parse_single_json_payload(stdout)
        .or_else(|| values.iter().rev().find(|v| v.is_object()).cloned())
    {
        let resume_token = non_empty_trimmed(val.get("conversation_id"))
            .or_else(|| non_empty_trimmed(val.get("session_id")));
        let text = val
            .get("result")
            .and_then(Value::as_str)
            .map(|s| s.trim().to_string())
            .or_else(|| non_empty_trimmed(val.get("response")))
            .or_else(|| non_empty_trimmed(val.get("text")))
            .unwrap_or(fallback_text);
        return ParsedCliOutput {
            text,
            resume_token,
            tool_events,
        };
    }
    ParsedCliOutput {
        text: fallback_text,
        resume_token: None,
        tool_events,
    }
}

pub(crate) fn extract_codex_item_text(item: &Value) -> Option<String> {
    if let Some(text) = non_empty_trimmed(item.get("text")) {
        return Some(text);
    }
    let arr = item.get("content").and_then(Value::as_array)?;
    let mut parts = Vec::new();
    for entry in arr {
        if let Some(txt) = non_empty_trimmed(entry.get("text")) {
            parts.push(txt);
        }
    }
    if parts.is_empty() {
        None
    } else {
        Some(parts.join("\n"))
    }
}

pub fn parse_json_values_fwd(stdout: &str) -> Vec<Value> {
    let trimmed = stdout.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if let Ok(val) = serde_json::from_str::<Value>(trimmed) {
        return match val {
            Value::Array(items) => items,
            Value::Null
            | Value::Bool(_)
            | Value::Number(_)
            | Value::String(_)
            | Value::Object(_) => vec![val],
        };
    }
    trimmed
        .lines()
        .filter_map(|line| {
            let candidate = line.trim();
            (!candidate.is_empty())
                .then(|| serde_json::from_str::<Value>(candidate).ok())
                .flatten()
        })
        .collect()
}

pub fn parse_json_objects_rev(raw: &str) -> Vec<Value> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if let Ok(val) = serde_json::from_str::<Value>(trimmed)
        && val.is_object()
    {
        return vec![val];
    }
    let mut objects = Vec::new();
    for line in trimmed.lines().rev() {
        let candidate = line.trim();
        if candidate.is_empty() {
            continue;
        }
        if let Ok(val) = serde_json::from_str::<Value>(candidate)
            && val.is_object()
        {
            objects.push(val);
        }
    }
    objects
}

pub(crate) fn json_object_has_error_signal(val: &Value) -> bool {
    val.get("is_error").and_then(Value::as_bool) == Some(true)
        || matches!(
            val.get("type").and_then(Value::as_str),
            Some("error" | "turn.failed")
        )
        || (val["type"] == "result"
            && (val["subtype"]
                .as_str()
                .is_some_and(|s| s.starts_with("error_"))
                || matches!(val["status"].as_str(), Some("failed" | "error"))))
        || val.get("error").is_some_and(|v| !v.is_null())
        || val.get("api_error").is_some_and(|v| !v.is_null())
        || val.get("api_error_type").is_some_and(|v| !v.is_null())
        || val
            .get("api_error_status")
            .and_then(Value::as_i64)
            .is_some_and(|s| s >= 400)
        || val
            .get("status")
            .and_then(Value::as_i64)
            .is_some_and(|s| s >= 400)
}

pub(crate) fn is_cli_error_output_for_dialect(dialect: StreamDialect, stdout: &str) -> bool {
    let objects = parse_json_objects_rev(stdout);
    if objects.is_empty() {
        return false;
    }
    if objects.iter().any(is_fatal_cli_error_record) {
        return true;
    }
    if matches!(dialect, StreamDialect::CodexJsonl) {
        let has_message = objects.iter().any(codex_object_has_assistant_message);
        return !has_message && objects.iter().any(json_object_has_error_signal);
    }
    let primary = &objects[0];
    if matches!(primary.get("type").and_then(Value::as_str), Some("error"))
        || primary
            .get("api_error_status")
            .and_then(Value::as_i64)
            .is_some_and(|s| s >= 400)
        || primary
            .get("status")
            .and_then(Value::as_i64)
            .is_some_and(|s| s >= 400)
    {
        return true;
    }
    primary.get("error").is_some_and(|v| !v.is_null())
        && non_empty_trimmed(primary.get("result")).is_none()
        && non_empty_trimmed(primary.get("response")).is_none()
        && non_empty_trimmed(primary.get("text")).is_none()
}

pub fn parse_captured_output_for_dialect(
    dialect: StreamDialect,
    stdout: &str,
    truncated: bool,
    streamed_files: Option<bool>,
) -> ParsedCliOutput {
    match dialect {
        StreamDialect::ClaudeStreamJson => {
            let mut tracker = StreamingUsageTracker::new(dialect, None);
            tracker.feed_bytes(stdout.as_bytes());
            tracker.flush_remaining();
            parse_claude_output(stdout, tracker.claude_terminal.as_ref())
        }
        StreamDialect::CodexJsonl => parse_codex_output(stdout, truncated, streamed_files),
    }
}

#[derive(Default)]
struct JsonNestingScanner {
    depth: usize,
    in_string: bool,
    escaped: bool,
}

impl JsonNestingScanner {
    fn reset(&mut self) {
        self.depth = 0;
        self.in_string = false;
        self.escaped = false;
    }

    fn scan(&mut self, bytes: &[u8]) {
        for &b in bytes {
            if self.in_string {
                if self.escaped {
                    self.escaped = false;
                } else if b == b'\\' {
                    self.escaped = true;
                } else if b == b'"' {
                    self.in_string = false;
                }
                continue;
            }
            match b {
                b'"' => self.in_string = true,
                b'{' | b'[' => self.depth += 1,
                b'}' | b']' => self.depth = self.depth.saturating_sub(1),
                _ => {}
            }
        }
    }
}

#[derive(Clone, Copy, Default)]
enum StreamFrame {
    #[default]
    Between,
    PlainText,
    Json {
        multiline: bool,
        discarded: bool,
    },
}

pub struct StreamingUsageTracker {
    ingestor: Box<dyn JsonStreamIngestor>,
    snapshot: CliUsageSnapshot,
    frame: StreamFrame,
    record: Vec<u8>,
    nesting: JsonNestingScanner,
    pub claude_terminal: Option<Value>,
    pub stream_terminal: StreamTerminal,
    sink: Option<UsageSnapshotSink>,
    pub(super) answer_sink: Option<AnswerSink>,
    pub file_sink: Option<FileEvidenceSink>,
    pub(crate) activity_sink: Option<ActivityLabelSink>,
    pub(crate) evidence_sink: Option<TurnExecutionEvidenceSink>,
    pub(crate) live_progress_tx:
        Option<tokio::sync::mpsc::UnboundedSender<NormalizedProgressEvent>>,
    live_progress_parser: Option<LiveProgressParser>,
    last_activity_label: Option<String>,
    activity_dirty: bool,
}

impl StreamingUsageTracker {
    pub fn new(dialect: StreamDialect, sink: Option<UsageSnapshotSink>) -> Self {
        Self::new_with_initial_todos(dialect, sink, Vec::new())
    }

    pub(crate) fn new_with_initial_todos(
        dialect: StreamDialect,
        sink: Option<UsageSnapshotSink>,
        initial_todos: Vec<NormalizedTodoEntry>,
    ) -> Self {
        let mut tracker = Self::with_ingestor(Box::new(OfficialStreamIngestor::new(dialect)), sink);
        tracker.live_progress_parser = Some(LiveProgressParser::new_with_initial_todos(
            dialect,
            initial_todos,
        ));
        tracker
    }

    pub fn with_ingestor(
        ingestor: Box<dyn JsonStreamIngestor>,
        sink: Option<UsageSnapshotSink>,
    ) -> Self {
        Self {
            ingestor,
            snapshot: CliUsageSnapshot::default(),
            frame: StreamFrame::Between,
            record: Vec::new(),
            nesting: JsonNestingScanner::default(),
            claude_terminal: None,
            stream_terminal: StreamTerminal::default(),
            sink,
            answer_sink: None,
            file_sink: None,
            activity_sink: None,
            evidence_sink: None,
            live_progress_tx: None,
            live_progress_parser: None,
            last_activity_label: None,
            activity_dirty: false,
        }
    }

    pub(crate) fn take_activity_changed(&mut self) -> bool {
        std::mem::replace(&mut self.activity_dirty, false)
    }

    pub(crate) fn set_usage_sink(&mut self, sink: Option<UsageSnapshotSink>) {
        self.sink = sink;
    }

    pub fn feed_bytes(&mut self, chunk: &[u8]) {
        for line in chunk.split_inclusive(|&byte| byte == b'\n') {
            self.feed_line_piece(line);
        }
    }

    fn feed_line_piece(&mut self, mut line: &[u8]) {
        let newline = line.ends_with(b"\n");
        let (multiline, mut discarded) = match self.frame {
            StreamFrame::Between => {
                line = line.trim_ascii_start();
                let Some(first) = line.first() else {
                    return;
                };
                if !matches!(first, b'{' | b'[') {
                    if !newline {
                        self.frame = StreamFrame::PlainText;
                    }
                    return;
                }
                if newline
                    && line.len() - 1 <= MAX_USAGE_LINE_BYTES
                    && let Ok(value) = serde_json::from_slice::<Value>(line)
                {
                    self.ingest_complete_json(value);
                    return;
                }
                (false, false)
            }
            StreamFrame::PlainText => {
                if newline {
                    self.frame = StreamFrame::Between;
                }
                return;
            }
            StreamFrame::Json {
                multiline,
                discarded,
            } => (multiline, discarded),
        };

        let piece = line.strip_suffix(b"\n").unwrap_or(line);
        self.nesting.scan(line);
        let open = self.nesting.depth != 0 || self.nesting.in_string;
        if open && !multiline && !discarded && self.impossible_opening_line(line, newline) {
            if newline && self.nesting.in_string {
                self.stream_terminal.lose_record();
            }
            self.record.clear();
            self.nesting.reset();
            self.frame = if newline {
                StreamFrame::Between
            } else {
                StreamFrame::PlainText
            };
            return;
        }
        let continues = newline && open;
        let multiline = multiline || continues;
        let cap = if multiline {
            MAX_USAGE_MULTILINE_BYTES
        } else {
            MAX_USAGE_LINE_BYTES
        };
        if !discarded {
            if self
                .record
                .len()
                .saturating_add(piece.len())
                .saturating_add(usize::from(continues))
                > cap
            {
                self.mark_file_stream_truncated();
                self.stream_terminal.lose_record();
                self.record.clear();
                discarded = true;
            } else {
                self.record.extend_from_slice(piece);
                if continues {
                    self.record.push(b'\n');
                }
            }
        }
        self.frame = StreamFrame::Json {
            multiline,
            discarded,
        };
        if newline && !continues {
            self.flush_remaining();
        }
    }

    fn impossible_opening_line(&self, line: &[u8], newline: bool) -> bool {
        let available = MAX_USAGE_LINE_BYTES - self.record.len();
        if !newline && line.len() <= available {
            return false;
        }
        let prefix = &line[..line.len().min(available)];
        let parsed = if self.record.is_empty() {
            serde_json::from_slice::<serde::de::IgnoredAny>(prefix)
        } else {
            let parts = std::io::Read::chain(self.record.as_slice(), prefix);
            serde_json::from_reader::<_, serde::de::IgnoredAny>(parts)
        };
        let full_line = newline && prefix.len() == line.len();
        let prefix_len = self.record.len() + prefix.len();
        parsed.is_err_and(|error| !error.is_eof() && (full_line || error.column() < prefix_len))
    }

    fn looks_like_multiline_json_start(trimmed: &[u8]) -> bool {
        trimmed.starts_with(b"{")
            || trimmed == b"["
            || trimmed.starts_with(b"[{")
            || trimmed.starts_with(b"[\"")
            || trimmed.starts_with(b"[[")
    }

    fn ingest_complete_json(&mut self, value: Value) {
        self.observe_file_record(&value);
        self.observe_evidence_record(&value);
        self.observe_activity_record(&value);
        self.observe_live_progress_record(&value);
        self.ingest_parsed_json(&value);
        self.sync_evidence_usage();
        self.observe_stream_terminal(&value);
        if self.ingestor.captures_claude_terminal() {
            let terminal = match value {
                Value::Array(items) => items.into_iter().rev().find(is_claude_terminal_record),
                Value::Object(_)
                | Value::Null
                | Value::Bool(_)
                | Value::Number(_)
                | Value::String(_) => is_claude_terminal_record(&value).then_some(value),
            };
            if let Some(result) = terminal
                && !self
                    .claude_terminal
                    .as_ref()
                    .is_some_and(json_object_has_error_signal)
                && (json_object_has_error_signal(&result)
                    || !is_claude_leftover_team_notice(&result))
            {
                if let Some(sink) = &self.answer_sink
                    && let Some(answer) = claude_answer_text(&result)
                    && let Ok(mut guard) = sink.lock()
                {
                    *guard = Some(answer);
                }
                self.claude_terminal = Some(result);
            }
        }
    }

    fn observe_stream_terminal(&mut self, value: &Value) {
        self.stream_terminal.saw_json_record = true;
        match value {
            Value::Array(items) => {
                for item in items.iter().filter(|item| item.is_object()) {
                    self.ingestor
                        .observe_stream_terminal(item, &mut self.stream_terminal);
                }
            }
            Value::Object(_) => self
                .ingestor
                .observe_stream_terminal(value, &mut self.stream_terminal),
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
        }
    }

    pub(crate) fn abandon_stdout_drain(&mut self) {
        self.mark_file_stream_truncated();
        self.stream_terminal.lose_record();
    }

    fn observe_activity_record(&mut self, value: &Value) {
        if self.activity_sink.is_none() {
            return;
        }
        let Some(label) = extract_live_tool_activity_label(value) else {
            return;
        };
        if self.last_activity_label.as_deref() == Some(label.as_str()) {
            return;
        }
        self.last_activity_label = Some(label.clone());
        self.activity_dirty = true;
        if let Some(sink) = &self.activity_sink
            && let Ok(mut guard) = sink.lock()
        {
            *guard = Some(label);
        }
    }

    fn observe_live_progress_record(&mut self, value: &Value) {
        let Some(tx) = self.live_progress_tx.as_ref() else {
            return;
        };
        let Some(parser) = self.live_progress_parser.as_mut() else {
            return;
        };
        for event in parser.observe_value(value) {
            let _ = tx.send(event);
        }
    }

    fn observe_evidence_record(&mut self, value: &Value) {
        if let Some(sink) = &self.evidence_sink {
            let mut evidence = sink.lock().unwrap_or_else(|err| err.into_inner());
            self.ingestor.observe_evidence_record(&mut evidence, value);
        }
    }

    fn sync_evidence_usage(&self) {
        if let Some(sink) = &self.evidence_sink {
            let mut evidence = sink.lock().unwrap_or_else(|err| err.into_inner());
            evidence.absorb_usage(&self.snapshot);
        }
    }

    pub(crate) fn mark_file_stream_truncated(&self) {
        if let Some(sink) = &self.file_sink {
            sink.lock().expect("file evidence").mark_truncated();
        }
        if let Some(sink) = &self.evidence_sink {
            let mut evidence = sink.lock().unwrap_or_else(|err| err.into_inner());
            evidence.unknown_tool_or_block_count =
                evidence.unknown_tool_or_block_count.saturating_add(1);
        }
    }

    fn observe_file_record(&mut self, val: &Value) {
        if let Some(sink) = &self.file_sink {
            let mut files = sink.lock().expect("file evidence");
            if val.is_object() {
                self.ingestor.observe_file_record(&mut files, val);
            } else if val.as_array().is_some_and(|entries| !entries.is_empty()) {
                files.mark_truncated();
            }
        }
    }

    fn try_parse_json_candidate(bytes: &[u8]) -> Option<Value> {
        if let Ok(val) = serde_json::from_slice::<Value>(bytes) {
            return Some(val);
        }
        bytes
            .strip_suffix(b",")
            .map(|s| s.trim_ascii())
            .filter(|s| !s.is_empty())
            .and_then(|s| serde_json::from_slice::<Value>(s).ok())
    }

    fn line_brace_delta(bytes: &[u8]) -> isize {
        let mut delta: isize = 0;
        let mut in_string = false;
        let mut escaped = false;
        for &b in bytes {
            if in_string {
                if escaped {
                    escaped = false;
                } else if b == b'\\' {
                    escaped = true;
                } else if b == b'"' {
                    in_string = false;
                }
                continue;
            }
            match b {
                b'"' => in_string = true,
                b'{' | b'[' => delta += 1,
                b'}' | b']' => delta -= 1,
                _ => {}
            }
        }
        delta
    }

    fn replay_multiline_subblocks(&mut self, buf: &[u8]) {
        let lines: Vec<&[u8]> = buf
            .split(|&b| b == b'\n')
            .map(|line| line.trim_ascii())
            .collect();
        if lines.len() <= 1 {
            return;
        }
        let line_deltas: Vec<isize> = lines
            .iter()
            .map(|line| Self::line_brace_delta(line))
            .collect();
        let mut sub_buf: Vec<u8> = Vec::new();
        let mut parsed_chronological: Vec<Value> = Vec::new();
        let mut end = lines.len();
        let mut recovery_budget = MAX_USAGE_MULTILINE_BYTES * 2;

        while end > 1 {
            let trimmed = lines[end - 1];
            if trimmed.is_empty() {
                end -= 1;
                continue;
            }
            if let Some(val) = Self::try_parse_json_candidate(trimmed) {
                parsed_chronological.push(val);
                end -= 1;
                continue;
            }
            if line_deltas[end - 1] < 0 && recovery_budget > 0 {
                let mut balance = line_deltas[end - 1];
                let mut start = end - 1;
                let mut total_bytes = trimmed.len();
                let mut matched_val: Option<Value> = None;
                while start > 1 && total_bytes <= MAX_USAGE_MULTILINE_BYTES && recovery_budget > 0 {
                    start -= 1;
                    let candidate_line = lines[start];
                    recovery_budget = recovery_budget.saturating_sub(candidate_line.len() + 1);
                    if candidate_line.is_empty() {
                        continue;
                    }
                    total_bytes += 1 + candidate_line.len();
                    balance += line_deltas[start];
                    if balance == 0 && Self::looks_like_multiline_json_start(candidate_line) {
                        sub_buf.clear();
                        for part in &lines[start..end] {
                            if part.is_empty() {
                                continue;
                            }
                            if !sub_buf.is_empty() {
                                sub_buf.push(b'\n');
                            }
                            sub_buf.extend_from_slice(part);
                        }
                        if let Some(val) = Self::try_parse_json_candidate(&sub_buf) {
                            matched_val = Some(val);
                        }
                        break;
                    }
                    if balance > 0 {
                        break;
                    }
                }
                if let Some(val) = matched_val {
                    parsed_chronological.push(val);
                    end = start;
                    continue;
                }
            }
            end -= 1;
        }

        for val in parsed_chronological.into_iter().rev() {
            self.ingest_parsed_json(&val);
        }
    }

    fn ingest_parsed_json(&mut self, val: &Value) {
        match val {
            Value::Object(_) => self.ingest_value(val),
            Value::Array(items) => {
                for item in items.iter().filter(|item| item.is_object()) {
                    self.ingest_value(item);
                }
            }
            Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
        }
    }

    fn ingest_value(&mut self, val: &Value) {
        collect_rate_limits_from_value(val, &mut self.snapshot.rate_limits);
        self.ingestor.ingest_value(val, &mut self.snapshot);
        self.sync_sink();
    }

    pub fn flush_remaining(&mut self) {
        let frame = std::mem::take(&mut self.frame);
        let open_record = self.nesting.depth != 0 || self.nesting.in_string;
        self.nesting.reset();
        if let StreamFrame::Json {
            discarded: false, ..
        } = frame
        {
            match serde_json::from_slice::<Value>(&self.record) {
                Ok(value) => {
                    self.ingest_complete_json(value);
                }
                Err(_) => {
                    self.mark_file_stream_truncated();
                    if open_record {
                        self.stream_terminal.lose_record();
                    }
                    let buf = std::mem::take(&mut self.record);
                    self.replay_multiline_subblocks(&buf);
                    self.record = buf;
                }
            }
        }
        self.record.clear();
    }

    fn sync_sink(&self) {
        if let Some(sink) = &self.sink
            && (self.snapshot.has_usage()
                || !self.snapshot.rate_limits.is_empty()
                || self.snapshot.compact_boundary_seen())
            && let Ok(mut guard) = sink.lock()
        {
            *guard = Some(self.snapshot.clone());
        }
    }

    pub fn finish(mut self) -> Option<CliUsageSnapshot> {
        self.flush_remaining();
        (self.snapshot.has_usage()
            || !self.snapshot.rate_limits.is_empty()
            || self.snapshot.compact_boundary_seen())
        .then(|| self.snapshot.clone())
    }
}

impl Drop for StreamingUsageTracker {
    fn drop(&mut self) {
        if !matches!(self.frame, StreamFrame::Between) {
            self.mark_file_stream_truncated();
        }
        self.flush_remaining();
    }
}

pub fn extract_usage_for_dialect(dialect: StreamDialect, stdout: &str) -> Option<CliUsageSnapshot> {
    if stdout.trim().is_empty() {
        return None;
    }
    let mut tracker = StreamingUsageTracker::new(dialect, None);
    tracker.feed_bytes(stdout.as_bytes());
    tracker.finish()
}

fn trim_incomplete_utf8_tail(bytes: &[u8]) -> &[u8] {
    let start = bytes.len().saturating_sub(4);
    let tail = &bytes[start..];
    let mut idx = tail.len();
    while idx > 0 {
        let byte = tail[idx - 1];
        if byte < 0x80 {
            return bytes;
        }
        if (byte & 0b1100_0000) == 0b1100_0000 {
            let expected_len = if (byte & 0b1110_0000) == 0b1100_0000 {
                2
            } else if (byte & 0b1111_0000) == 0b1110_0000 {
                3
            } else if (byte & 0b1111_1000) == 0b1111_0000 {
                4
            } else {
                return bytes;
            };
            let actual_len = tail.len() - (idx - 1);
            if actual_len < expected_len {
                return &bytes[..start + idx - 1];
            }
            return bytes;
        }
        idx -= 1;
    }
    bytes
}

fn floor_char_boundary(s: &str, max_bytes: usize) -> usize {
    if max_bytes >= s.len() {
        return s.len();
    }
    let mut boundary = max_bytes;
    while boundary > 0 && !s.is_char_boundary(boundary) {
        boundary -= 1;
    }
    boundary
}

/// Converts a bounded pipe buffer into valid UTF-8, appending a truncation marker when capped.
pub fn finalize_capped_stream_bytes(
    bytes: &[u8],
    cap: usize,
    truncated: bool,
    stream_name: &str,
) -> String {
    if !truncated {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    let marker = format!("\n[{stream_name} truncated at {cap} bytes]");
    if cap <= marker.len() {
        let end = floor_char_boundary(&marker, cap);
        return marker[..end].to_string();
    }
    let prefix_budget = cap - marker.len();
    let prefix_raw = &bytes[..bytes.len().min(prefix_budget)];
    let clean_prefix = trim_incomplete_utf8_tail(prefix_raw);
    let mut text = String::from_utf8_lossy(clean_prefix).into_owned();
    if text.len() > prefix_budget {
        let end = floor_char_boundary(&text, prefix_budget);
        text.truncate(end);
    }
    text.push_str(&marker);
    text
}

pub(crate) fn append_capped_chunk(
    kept: &mut Vec<u8>,
    truncated: &mut bool,
    cap: usize,
    chunk: &[u8],
) {
    if kept.len() < cap {
        let take = (cap - kept.len()).min(chunk.len());
        kept.extend_from_slice(&chunk[..take]);
        if take < chunk.len() {
            *truncated = true;
        }
    } else if !chunk.is_empty() {
        *truncated = true;
    }
}

#[derive(serde::Deserialize)]
struct ClaudeEventTypeProbe {
    #[serde(rename = "type")]
    event_type: Option<String>,
}

fn is_claude_stream_event_line(line: &[u8]) -> bool {
    let trimmed = line.trim_ascii();
    if !trimmed.starts_with(b"{") || !trimmed.ends_with(b"}") {
        return false;
    }
    if !trimmed
        .windows(b"stream_event".len())
        .any(|window| window == b"stream_event")
    {
        return false;
    }
    serde_json::from_slice::<ClaudeEventTypeProbe>(trimmed)
        .ok()
        .is_some_and(|probe| probe.event_type.as_deref() == Some("stream_event"))
}

struct StdoutRetainer {
    kept: Vec<u8>,
    truncated: bool,
    cap: usize,
    pending_limit: usize,
    skip_claude_stream_events: bool,
    pending_line: Vec<u8>,
    overflowing_line: bool,
}

impl StdoutRetainer {
    pub fn new(cap: usize, skip_claude_stream_events: bool) -> Self {
        Self {
            kept: Vec::new(),
            truncated: false,
            cap,
            pending_limit: cap.max(PIPE_READ_CHUNK_BYTES),
            skip_claude_stream_events,
            pending_line: Vec::new(),
            overflowing_line: false,
        }
    }

    fn push(&mut self, chunk: &[u8]) {
        if !self.skip_claude_stream_events {
            append_capped_chunk(&mut self.kept, &mut self.truncated, self.cap, chunk);
            return;
        }
        for piece in chunk.split_inclusive(|&byte| byte == b'\n') {
            let ends_newline = piece.ends_with(b"\n");
            if self.overflowing_line {
                append_capped_chunk(&mut self.kept, &mut self.truncated, self.cap, piece);
                if ends_newline {
                    self.overflowing_line = false;
                }
                continue;
            }
            if self.pending_line.is_empty() && ends_newline {
                if !is_claude_stream_event_line(piece) {
                    append_capped_chunk(&mut self.kept, &mut self.truncated, self.cap, piece);
                }
                continue;
            }
            if self.pending_line.len().saturating_add(piece.len()) > self.pending_limit {
                if !self.pending_line.is_empty() {
                    append_capped_chunk(
                        &mut self.kept,
                        &mut self.truncated,
                        self.cap,
                        &self.pending_line,
                    );
                    self.pending_line.clear();
                }
                append_capped_chunk(&mut self.kept, &mut self.truncated, self.cap, piece);
                if !ends_newline {
                    self.overflowing_line = true;
                }
                continue;
            }
            self.pending_line.extend_from_slice(piece);
            if ends_newline {
                if !is_claude_stream_event_line(&self.pending_line) {
                    append_capped_chunk(
                        &mut self.kept,
                        &mut self.truncated,
                        self.cap,
                        &self.pending_line,
                    );
                }
                self.pending_line.clear();
            }
        }
    }

    pub fn finish(mut self) -> (Vec<u8>, bool) {
        if !self.pending_line.is_empty() && !is_claude_stream_event_line(&self.pending_line) {
            append_capped_chunk(
                &mut self.kept,
                &mut self.truncated,
                self.cap,
                &self.pending_line,
            );
        }
        (self.kept, self.truncated)
    }
}

async fn read_opt_pipe<R>(pipe: &mut Option<R>, buf: &mut [u8]) -> std::io::Result<usize>
where
    R: tokio::io::AsyncRead + Unpin,
{
    match pipe.as_mut() {
        Some(reader) => reader.read(buf).await,
        None => std::future::pending().await,
    }
}

async fn sleep_until_opt(deadline: Option<tokio::time::Instant>) {
    match deadline {
        Some(at) => tokio::time::sleep_until(at).await,
        None => std::future::pending().await,
    }
}

pub struct ChildCollectConfig {
    pub child_pgid: Option<u32>,
    pub reap_grace: Duration,
    pub stdout_cap: usize,
    pub stderr_cap: usize,
    pub heartbeat_interval: Duration,
    pub startup_timeout: Option<Duration>,
    pub inactivity_timeout: Option<Duration>,
    pub idle_team_timeout: Option<Duration>,
}

pub struct CollectedChildOutput {
    pub status: std::process::ExitStatus,
    pub stdout: String,
    pub stdout_truncated: bool,
    pub stderr: Vec<u8>,
    pub usage: Option<CliUsageSnapshot>,
    pub claude_terminal: Option<Value>,
    pub stream_terminal: StreamTerminal,
    pub team_results: TeamResults,
}

pub(crate) enum ChildCollectOutcome {
    Completed(CollectedChildOutput),
    Cancelled {
        usage: Option<CliUsageSnapshot>,
        answer_flushed: bool,
    },
}

async fn wait_cancel_opt_mut(cancel_rx: &mut Option<oneshot::Receiver<()>>) {
    match cancel_rx {
        Some(rx) => {
            let _ = rx.await;
        }
        None => std::future::pending().await,
    }
}

fn signal_child_cancel(child_pid: Option<u32>, child_pgid: Option<u32>, signal: &str) -> bool {
    #[cfg(unix)]
    {
        if let Some(pgid) = child_pgid
            && signal_process_group(pgid, signal)
        {
            return true;
        }
        if let Some(pid) = child_pid {
            return signal_process(pid, signal);
        }
        false
    }
    #[cfg(not(unix))]
    {
        let _ = (child_pid, child_pgid, signal);
        false
    }
}

async fn write_stdin_line_checked(
    stdin: &mut Option<tokio::process::ChildStdin>,
    line: &str,
) -> bool {
    let Some(writer) = stdin.as_mut() else {
        return false;
    };
    let mut payload = Vec::with_capacity(line.len() + 1);
    payload.extend_from_slice(line.as_bytes());
    payload.push(b'\n');
    if let Err(err) = writer.write_all(&payload).await {
        if err.kind() == ErrorKind::BrokenPipe {
            *stdin = None;
        }
        return false;
    }
    if let Err(err) = writer.flush().await {
        if err.kind() == ErrorKind::BrokenPipe {
            *stdin = None;
        }
        return false;
    }
    true
}

async fn write_stdin_line_best_effort(stdin: &mut Option<tokio::process::ChildStdin>, line: &str) {
    let _ = write_stdin_line_checked(stdin, line).await;
}

struct StdinAliveGuard {
    flag: Option<Arc<std::sync::atomic::AtomicBool>>,
}

impl StdinAliveGuard {
    pub fn new(flag: Option<Arc<std::sync::atomic::AtomicBool>>, alive: bool) -> Self {
        if let Some(f) = &flag {
            f.store(alive, std::sync::atomic::Ordering::Release);
        }
        Self { flag }
    }

    fn mark_dead(&self) {
        if let Some(f) = &self.flag {
            f.store(false, std::sync::atomic::Ordering::Release);
        }
    }
}

impl Drop for StdinAliveGuard {
    fn drop(&mut self) {
        self.mark_dead();
    }
}

async fn recv_stop_cmd_opt(
    rx: &mut Option<tokio::sync::mpsc::Receiver<crate::turn_control_wire::StopTaskCommand>>,
) -> Option<crate::turn_control_wire::StopTaskCommand> {
    match rx.as_mut() {
        Some(receiver) => receiver.recv().await,
        None => std::future::pending().await,
    }
}

type PendingControlApprovalFut = Pin<
    Box<dyn Future<Output = (String, Value, crate::tool_approvals::ToolApprovalVerdict)> + Send>,
>;

#[cfg(any(test, feature = "test-support"))]
pub async fn collect_child_output_with_limits<F>(
    child: &mut tokio::process::Child,
    cfg: ChildCollectConfig,
    tracker: StreamingUsageTracker,
    on_progress: F,
) -> Result<CollectedChildOutput, std::io::Error>
where
    F: FnMut(CliProgressSignal),
{
    match collect_child_output_with_limits_and_control(
        child,
        cfg,
        tracker,
        OneShotControlOptions {
            evidence_sink: None,
            interactive_control: None,
            tool_approval: None,
            live_progress: None,
            subagent_control: None,
            cli_process_tracker: None,
        },
        None,
        on_progress,
    )
    .await?
    {
        ChildCollectOutcome::Completed(output) => Ok(output),
        ChildCollectOutcome::Cancelled { .. } => Err(std::io::Error::new(
            ErrorKind::Interrupted,
            "turn_cancelled",
        )),
    }
}

pub(crate) async fn collect_child_output_with_limits_and_control<F>(
    child: &mut tokio::process::Child,
    cfg: ChildCollectConfig,
    mut tracker: StreamingUsageTracker,
    control: OneShotControlOptions<'_>,
    mut cancel_rx: Option<oneshot::Receiver<()>>,
    mut on_progress: F,
) -> Result<ChildCollectOutcome, std::io::Error>
where
    F: FnMut(CliProgressSignal),
{
    let ChildCollectConfig {
        child_pgid,
        reap_grace,
        stdout_cap,
        stderr_cap,
        heartbeat_interval,
        startup_timeout,
        inactivity_timeout,
        idle_team_timeout,
    } = cfg;
    let effective_idle_team_flush_delay = idle_team_timeout.unwrap_or(IDLE_TEAM_ANSWER_FLUSH_DELAY);
    let cancel_answer_tracker = control.cli_process_tracker.clone();
    let cancel_answer_sink = tracker.answer_sink.clone();
    let mut last_flushed_answer: Option<String> = None;
    #[cfg(not(unix))]
    let _ = (child_pgid, reap_grace);

    let mut child_stdin = if control.interactive_control.is_some() {
        child.stdin.take()
    } else {
        None
    };
    let (mut stop_cmd_rx, stop_stdin_alive) = match control.subagent_control {
        Some(ctrl) => (Some(ctrl.cmd_rx), Some(ctrl.stdin_alive)),
        None => (None, None),
    };
    let mut app = None;
    if let Some(spec) = control.interactive_control
        && let Some(plan) = &spec.app_server
    {
        let steering = control
            .cli_process_tracker
            .as_ref()
            .and_then(|t| t.steering.lock().ok()?.take());
        app = Some(codex_app::Connection::new(
            plan,
            &spec.initial_user_message,
            child_stdin
                .take()
                .ok_or_else(|| std::io::Error::from(ErrorKind::BrokenPipe))?,
            steering,
        )?);
    } else if let Some(spec) = control.interactive_control {
        write_stdin_line_best_effort(&mut child_stdin, &spec.initial_user_message).await;
    }
    let stdin_alive_guard = StdinAliveGuard::new(stop_stdin_alive, child_stdin.is_some());
    let mut pending_stop_requests: std::collections::HashMap<
        String,
        (
            oneshot::Sender<crate::turn_control_wire::StopTaskWireOutcome>,
            tokio::time::Instant,
        ),
    > = std::collections::HashMap::new();
    let tool_approval = control.tool_approval;
    let mut control_line_buf: Vec<u8> = Vec::new();
    let mut pending_approvals: FuturesUnordered<PendingControlApprovalFut> =
        FuturesUnordered::new();
    let mut deliveries = control
        .cli_process_tracker
        .as_ref()
        .and_then(CliProcessTracker::take_deliveries);
    let mut team_stdin_hold = ClaudeTeamStdinHold::default();
    let reads_team = tracker.ingestor.captures_claude_terminal();

    let mut stdout_reader = child.stdout.take();
    let mut stderr_reader = child.stderr.take();
    let effective_interval = heartbeat_interval.max(MIN_PROGRESS_HEARTBEAT_INTERVAL);
    let stdout_throttle = (effective_interval / 2).max(MIN_PROGRESS_HEARTBEAT_INTERVAL);

    let mut stdout_retainer =
        StdoutRetainer::new(stdout_cap, tracker.ingestor.captures_claude_terminal());
    let mut stderr_kept = Vec::new();
    let mut stderr_truncated = false;
    let mut stdout_chunk = [0u8; PIPE_READ_CHUNK_BYTES];
    let mut stderr_chunk = [0u8; PIPE_READ_CHUNK_BYTES];

    let mut heartbeat = tokio::time::interval(effective_interval);
    heartbeat.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    heartbeat.tick().await;
    let mut last_progress = tokio::time::Instant::now();
    let mut saw_output = false;
    let mut startup_deadline = startup_timeout.map(|d| tokio::time::Instant::now() + d);
    let mut inactivity_deadline = inactivity_timeout.map(|d| tokio::time::Instant::now() + d);
    let mut idle_team_deadline: Option<tokio::time::Instant> = None;

    let child_pid = child.id();
    let mut wait_fut = std::pin::pin!(child.wait());
    let mut exit_status: Option<std::process::ExitStatus> = None;
    let mut post_exit_deadline: Option<tokio::time::Instant> = None;
    let mut reaped_after_exit = false;
    let mut cancelled = false;
    let mut cancel_kill_deadline: Option<tokio::time::Instant> = None;
    let mut cancel_sigkill_sent = false;
    let mut interrupt_deadline = None;

    while exit_status.is_none()
        || stdout_reader.is_some()
        || (!cancelled && stderr_reader.is_some())
    {
        let next_stop_deadline = pending_stop_requests.values().map(|(_, d)| *d).min();
        let now = tokio::time::Instant::now();
        let only_team_holds_stdin = child_stdin.is_some()
            && tracker.claude_terminal.is_some()
            && pending_approvals.is_empty()
            && pending_stop_requests.is_empty();
        if team_stdin_hold.failed() || (only_team_holds_stdin && team_stdin_hold.is_released(now)) {
            deliveries = None;
            child_stdin = None;
            stdin_alive_guard.mark_dead();
        }
        let only_idle_teams_with_answer = tracker.claude_terminal.is_some()
            && team_stdin_hold.has_only_idle_teams()
            && pending_approvals.is_empty()
            && pending_stop_requests.is_empty()
            && exit_status.is_none()
            && !cancelled;
        let current_answer_differs = only_idle_teams_with_answer
            && tracker
                .answer_sink
                .as_ref()
                .and_then(|s| s.lock().ok().and_then(|g| g.clone()))
                .is_some_and(|ans| last_flushed_answer.as_deref() != Some(ans.as_str()));
        if current_answer_differs {
            if idle_team_deadline.is_none() {
                idle_team_deadline =
                    Some(tokio::time::Instant::now() + effective_idle_team_flush_delay);
            }
        } else {
            idle_team_deadline = None;
        }
        let stdin_release_at = team_stdin_hold
            .release_at()
            .filter(|_| only_team_holds_stdin && child_stdin.is_some());
        tokio::select! {
            biased;
            _ = wait_cancel_opt_mut(&mut cancel_rx), if !cancelled && cancel_rx.is_some() => {
                cancelled = true;
                team_stdin_hold.clear_deliveries();
                deliveries = None;
                if let Some(app) = &mut app {
                    app.stop();
                    interrupt_deadline =
                        Some(tokio::time::Instant::now() + Duration::from_millis(250));
                }
                cancel_rx = None;
                child_stdin = None;
                stdin_alive_guard.mark_dead();
                if let Some(rx) = stop_cmd_rx.as_mut() {
                    rx.close();
                }
                pending_stop_requests.clear();
                startup_deadline = None;
                inactivity_deadline = None;
                idle_team_deadline = None;
                if let Some(sink) = cancel_answer_sink.as_ref() {
                    flush_unfinished_answer(
                        cancel_answer_tracker.as_ref(),
                        sink,
                        &mut last_flushed_answer,
                    )
                    .await;
                }
                if !pending_approvals.is_empty() {
                    pending_approvals.clear();
                }
                if let Some(ctx) = &tool_approval {
                    ctx.expire_all_pending_for_turn("turn_cancelled").await;
                }
                if exit_status.is_none() && app.is_none() {
                    if signal_child_cancel(child_pid, child_pgid, "TERM") {
                        cancel_kill_deadline = Some(tokio::time::Instant::now() + reap_grace);
                    } else {
                        #[cfg(unix)]
                        {
                            cancel_kill_deadline =
                                Some(tokio::time::Instant::now() + POST_EXIT_PIPE_DRAIN_GRACE);
                        }
                        #[cfg(not(unix))]
                        break;
                    }
                }
            }
            _ = sleep_until_opt(interrupt_deadline), if interrupt_deadline.is_some() && exit_status.is_none() => {
                interrupt_deadline=None;
                signal_child_cancel(child_pid,child_pgid,"TERM");
                cancel_kill_deadline=Some(tokio::time::Instant::now()+reap_grace);
            }
            sent = codex_app::Connection::drive(&mut app), if app.is_some() && !cancelled && exit_status.is_none() => {
                if sent {
                    inactivity_deadline = inactivity_timeout.map(|d| tokio::time::Instant::now() + d);
                }
            }
            res = &mut wait_fut, if exit_status.is_none() => {
                match res {
                    Ok(status) => {
                        exit_status = Some(status);
                        child_stdin = None;
                        stdin_alive_guard.mark_dead();
                        if let Some(rx) = stop_cmd_rx.as_mut() {
                            rx.close();
                        }
                        startup_deadline = None;
                        inactivity_deadline = None;
                        idle_team_deadline = None;
                        cancel_kill_deadline = None;
                        post_exit_deadline = Some(tokio::time::Instant::now() + POST_EXIT_PIPE_DRAIN_GRACE);
                    }
                    Err(err) if cancelled => {
                        let _ = err;
                        break;
                    }
                    Err(err) => return Err(err),
                }
            }
            Some(cmd) = recv_stop_cmd_opt(&mut stop_cmd_rx), if stop_cmd_rx.is_some() && !cancelled => {
                let now = tokio::time::Instant::now();
                pending_stop_requests.retain(|_, (tx, deadline)| !tx.is_closed() && *deadline > now);
                if child_stdin.is_none() || exit_status.is_some() {
                    stdin_alive_guard.mark_dead();
                    let _ = cmd.reply_tx.send(crate::turn_control_wire::StopTaskWireOutcome::Disconnected);
                } else {
                    let request_line = crate::turn_control_wire::build_claude_stop_task_request(
                        &cmd.request_id,
                        &cmd.task_id,
                    );
                    if write_stdin_line_checked(&mut child_stdin, &request_line).await {
                        pending_stop_requests.insert(
                            cmd.request_id,
                            (cmd.reply_tx, now + cmd.response_timeout),
                        );
                        if exit_status.is_none() {
                            inactivity_deadline = inactivity_timeout.map(|d| tokio::time::Instant::now() + d);
                        }
                    } else {
                        child_stdin = None;
                        stdin_alive_guard.mark_dead();
                        let _ = cmd.reply_tx.send(crate::turn_control_wire::StopTaskWireOutcome::Disconnected);
                    }
                }
            }
            _ = sleep_until_opt(next_stop_deadline), if next_stop_deadline.is_some() && !cancelled => {
                let now = tokio::time::Instant::now();
                pending_stop_requests.retain(|_, (tx, deadline)| !tx.is_closed() && *deadline > now);
            }
            Some((req_id, tool_input, verdict)) = pending_approvals.next(), if !pending_approvals.is_empty() && !cancelled => {
                let response_line = crate::tool_approvals::build_claude_control_response(
                    &req_id,
                    &tool_input,
                    &verdict,
                );
                if !write_stdin_line_checked(&mut child_stdin, &response_line).await && child_stdin.is_none() {
                    stdin_alive_guard.mark_dead();
                }
                if exit_status.is_none() {
                    inactivity_deadline = inactivity_timeout.map(|d| tokio::time::Instant::now() + d);
                }
                let now = tokio::time::Instant::now();
                pending_stop_requests.retain(|_, (tx, deadline)| !tx.is_closed() && *deadline > now);
            }
            Some(mut request) = crate::turn_control_wire::receive_delivery(&mut deliveries), if deliveries.is_some() => {
                if child_stdin.is_none() || cancelled || exit_status.is_some() || !pending_approvals.is_empty() {
                    continue;
                }
                let line = serde_json::json!({"type":"user","uuid":request.id,
                    "message":{"role":"user","content":request.text}}).to_string();
                if request.begin_write() {
                    match tokio::time::timeout_at(request.deadline, write_stdin_line_checked(&mut child_stdin,&line)).await {
                        Ok(true) => { team_stdin_hold.await_replay(request); }
                        _ => { child_stdin = None; stdin_alive_guard.mark_dead(); }
                    }
                }
            }
            res = read_opt_pipe(&mut stdout_reader, &mut stdout_chunk), if stdout_reader.is_some() => {
                match res {
                    Ok(0) => {
                        stdout_reader = None;
                        pending_stop_requests.clear();
                    }
                    Ok(n) => {
                        let bytes = &stdout_chunk[..n];
                        if let Some(connection)=&mut app {
                            connection.feed(bytes,tool_approval.as_ref(),&mut tracker,&mut stdout_retainer);
                            if connection.done && connection.waiting() {
                                connection.clear_approvals();
                                if let Some(ctx)=&tool_approval {
                                    ctx.expire_all_pending_for_turn("turn_ended").await;
                                }
                            }
                        } else {
                            tracker.feed_bytes(bytes);
                            stdout_retainer.push(bytes);
                        }
                        if reads_team
                            || child_stdin.is_some()
                            || !pending_stop_requests.is_empty()
                            || tracker.ingestor.captures_claude_terminal()
                        {
                            control_line_buf.extend_from_slice(bytes);
                            if control_line_buf.len() > MAX_USAGE_LINE_BYTES {
                                control_line_buf.clear();
                            }
                            while let Some(nl_pos) = control_line_buf.iter().position(|&b| b == b'\n') {
                                let line_bytes: Vec<u8> = control_line_buf.drain(..=nl_pos).collect();
                                if let Ok(val) = serde_json::from_slice::<Value>(&line_bytes) {
                                    team_stdin_hold.observe(&val, tokio::time::Instant::now());
                                    if let Some((resp_req_id, outcome)) =
                                        crate::turn_control_wire::parse_claude_control_response(&val)
                                        && let Some((reply_tx, _)) = pending_stop_requests.remove(resp_req_id)
                                    {
                                        let _ = reply_tx.send(outcome);
                                    } else if child_stdin.is_some()
                                        && let Some(req) =
                                            crate::tool_approvals::parse_claude_can_use_tool_request(&val)
                                    {
                                        if req.tool_name
                                            == crate::tool_approvals::CLAUDE_ASK_USER_QUESTION_TOOL
                                        {
                                            if let Some(ctx) = tool_approval.clone() {
                                                let req_id = req.request_id;
                                                let tool_input = req.tool_input;
                                                pending_approvals.push(Box::pin(async move {
                                                    let (updated_input, verdict) = ctx
                                                        .request_user_question(
                                                            &req_id,
                                                            &tool_input,
                                                            None,
                                                            None,
                                                        )
                                                        .await;
                                                    (req_id, updated_input, verdict)
                                                }));
                                            } else {
                                                let deny = crate::tool_approvals::build_claude_control_response(
                                                    &req.request_id,
                                                    &Value::Null,
                                                    &crate::tool_approvals::ToolApprovalVerdict::Deny {
                                                        message: "Interactive user questions are not enabled for this session"
                                                            .to_string(),
                                                    },
                                                );
                                                if !write_stdin_line_checked(&mut child_stdin, &deny)
                                                    .await
                                                    && child_stdin.is_none()
                                                {
                                                    stdin_alive_guard.mark_dead();
                                                }
                                            }
                                        } else if let Some(ctx) = tool_approval.clone() {
                                            let req_id = req.request_id;
                                            let tool_name = req.tool_name;
                                            let tool_input = req.tool_input;
                                            pending_approvals.push(Box::pin(async move {
                                                let verdict = ctx
                                                    .request_approval(
                                                        crate::tool_approvals::LiveToolApprovalInput {
                                                            request_id: &req_id,
                                                            tool_name: &tool_name,
                                                            acp_kind: Some(named_tool_approval_kind(
                                                                &tool_name,
                                                                &tool_input,
                                                            )),
                                                            tool_input: &tool_input,
                                                            security_warning: None,
                                                            origin: crate::tool_approvals::ToolApprovalOrigin::Standard,
                                                        },
                                                        None,
                                                    )
                                                    .await;
                                                (req_id, tool_input, verdict)
                                            }));
                                        } else {
                                            let deny = crate::tool_approvals::build_claude_control_response(
                                                &req.request_id,
                                                &req.tool_input,
                                                &crate::tool_approvals::ToolApprovalVerdict::Deny {
                                                    message: "No tool approval broker configured"
                                                        .to_string(),
                                                },
                                            );
                                            if !write_stdin_line_checked(&mut child_stdin, &deny).await
                                                && child_stdin.is_none()
                                            {
                                                stdin_alive_guard.mark_dead();
                                            }
                                        }
                                    }
                                }
                            }
                            let now = tokio::time::Instant::now();
                            pending_stop_requests.retain(|_, (tx, deadline)| !tx.is_closed() && *deadline > now);
                        }
                        let is_first_output = !saw_output;
                        saw_output = true;
                        startup_deadline = None;
                        if exit_status.is_none() && !cancelled {
                            inactivity_deadline = inactivity_timeout.map(|d| tokio::time::Instant::now() + d);
                        }
                        if exit_status.is_some() {
                            post_exit_deadline = Some(tokio::time::Instant::now() + POST_EXIT_PIPE_DRAIN_GRACE);
                        } else if !cancelled
                            && (is_first_output
                                || tracker.take_activity_changed()
                                || last_progress.elapsed() >= stdout_throttle)
                        {
                            on_progress(CliProgressSignal {
                                heartbeat: false,
                                has_output: true,
                            });
                            last_progress = tokio::time::Instant::now();
                        }
                    }
                    Err(err) if cancelled => {
                        let _ = err;
                        stdout_reader = None;
                    }
                    Err(err) => return Err(err),
                }
            }
            res = read_opt_pipe(&mut stderr_reader, &mut stderr_chunk), if stderr_reader.is_some() => {
                match res {
                    Ok(0) => stderr_reader = None,
                    Ok(n) => {
                        append_capped_chunk(
                            &mut stderr_kept,
                            &mut stderr_truncated,
                            stderr_cap,
                            &stderr_chunk[..n],
                        );
                        if exit_status.is_none() && !cancelled {
                            inactivity_deadline = inactivity_timeout.map(|d| tokio::time::Instant::now() + d);
                        }
                        if exit_status.is_some() {
                            post_exit_deadline = Some(tokio::time::Instant::now() + POST_EXIT_PIPE_DRAIN_GRACE);
                        }
                    }
                    Err(err) if cancelled => {
                        let _ = err;
                        stderr_reader = None;
                    }
                    Err(err) => return Err(err),
                }
            }
            _ = sleep_until_opt(stdin_release_at), if stdin_release_at.is_some() => {}
            _ = heartbeat.tick(), if exit_status.is_none() && !cancelled => {
                on_progress(CliProgressSignal {
                    heartbeat: true,
                    has_output: saw_output,
                });
                last_progress = tokio::time::Instant::now();
            }
            _ = sleep_until_opt(startup_deadline), if startup_deadline.is_some() && !saw_output && exit_status.is_none() && !cancelled => {
                return Err(std::io::Error::new(ErrorKind::TimedOut, "cli_startup_timeout"));
            }
            _ = sleep_until_opt(inactivity_deadline), if inactivity_deadline.is_some() && exit_status.is_none() && pending_approvals.is_empty() && !app.as_ref().is_some_and(|a| a.waiting()) && !cancelled => {
                return Err(std::io::Error::new(ErrorKind::TimedOut, "cli_inactivity_timeout"));
            }
            _ = sleep_until_opt(idle_team_deadline), if idle_team_deadline.is_some() && exit_status.is_none() && pending_approvals.is_empty() && pending_stop_requests.is_empty() && !cancelled => {
                idle_team_deadline = None;
                if let Some(sink) = cancel_answer_sink.as_ref() {
                    flush_unfinished_answer(
                        cancel_answer_tracker.as_ref(),
                        sink,
                        &mut last_flushed_answer,
                    )
                    .await;
                }
            }
            _ = sleep_until_opt(cancel_kill_deadline), if cancel_kill_deadline.is_some() && exit_status.is_none() => {
                if !cancel_sigkill_sent {
                    cancel_sigkill_sent = true;
                    let _ = signal_child_cancel(child_pid, child_pgid, "KILL");
                    cancel_kill_deadline = Some(tokio::time::Instant::now() + POST_EXIT_PIPE_DRAIN_GRACE);
                } else {
                    break;
                }
            }
            _ = sleep_until_opt(post_exit_deadline), if post_exit_deadline.is_some() && (stdout_reader.is_some() || stderr_reader.is_some()) => {
                if !reaped_after_exit {
                    reaped_after_exit = true;
                    #[cfg(unix)]
                    if let Some(pgid) = child_pgid {
                        reap_process_group_async(pgid, reap_grace).await;
                    }
                    post_exit_deadline = Some(tokio::time::Instant::now() + POST_EXIT_PIPE_DRAIN_GRACE);
                } else {
                    if stdout_reader.is_some() {
                        tracker.abandon_stdout_drain();
                    }
                    stdout_reader = None;
                    stderr_reader = None;
                    post_exit_deadline = None;
                }
            }
        }
    }

    #[cfg(unix)]
    if !reaped_after_exit && let Some(pgid) = child_pgid {
        if cancelled && cancel_sigkill_sent {
            let _ = signal_process_group(pgid, "KILL");
        } else {
            reap_process_group_async(pgid, reap_grace).await;
        }
    }

    if !pending_approvals.is_empty() || app.as_ref().is_some_and(|a| a.waiting()) {
        drop(pending_approvals);
        if let Some(ctx) = &tool_approval {
            ctx.expire_all_pending_for_turn("process_exited").await;
        }
    }

    tracker.flush_remaining();
    if cancelled {
        let usage = tracker.finish();
        let latest_answer = cancel_answer_sink
            .as_ref()
            .and_then(|s| s.lock().ok().and_then(|g| g.clone()));
        let answer_flushed = match latest_answer.as_deref() {
            Some(latest) => last_flushed_answer.as_deref() == Some(latest),
            None => true,
        };
        return Ok(ChildCollectOutcome::Cancelled {
            usage,
            answer_flushed,
        });
    }
    if let Ok(record) = serde_json::from_slice::<Value>(&control_line_buf) {
        team_stdin_hold.observe(&record, tokio::time::Instant::now());
    }
    let claude_terminal = tracker.claude_terminal.take();
    let stream_terminal = std::mem::take(&mut tracker.stream_terminal);
    let usage = tracker.finish();
    let (stdout_kept, stdout_truncated) = stdout_retainer.finish();
    let stdout_text =
        finalize_capped_stream_bytes(&stdout_kept, stdout_cap, stdout_truncated, "stdout");
    let stderr_bytes =
        finalize_capped_stream_bytes(&stderr_kept, stderr_cap, stderr_truncated, "stderr")
            .into_bytes();
    Ok(ChildCollectOutcome::Completed(CollectedChildOutput {
        status: exit_status.expect("child process exited before collection finished"),
        stdout: stdout_text,
        stdout_truncated,
        stderr: stderr_bytes,
        usage,
        claude_terminal,
        stream_terminal,
        team_results: team_stdin_hold.team_results(),
    }))
}

fn is_image_path(path: &str) -> bool {
    let lower = path.to_ascii_lowercase();
    lower.ends_with(".jpg")
        || lower.ends_with(".jpeg")
        || lower.ends_with(".png")
        || lower.ends_with(".webp")
        || lower.ends_with(".gif")
        || lower.ends_with(".heic")
        || lower.ends_with(".heif")
}

fn format_tool_activity_label(tool_name: &str, input: Option<&Value>) -> Option<String> {
    let lower = tool_name.trim().to_ascii_lowercase();
    let path_str = input
        .and_then(|v| {
            v.get("file_path")
                .or_else(|| v.get("path"))
                .or_else(|| v.get("filePath"))
        })
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty());
    match lower.as_str() {
        "read" | "read_file" | "view_file" => {
            if let Some(p) = path_str {
                if is_image_path(p) {
                    return Some("이미지 확인 중…".to_string());
                }
                if let Some(name) = Path::new(p).file_name().and_then(|n| n.to_str())
                    && !name.is_empty()
                {
                    return Some(format!("{name} 읽는 중…"));
                }
            }
            Some("파일 읽는 중…".to_string())
        }
        "websearch" | "web_search" | "webfetch" | "web_fetch" => Some("웹 검색 중…".to_string()),
        "grep" | "glob" | "search" | "find_by_name" | "grep_search" => {
            Some("코드 검색 중…".to_string())
        }
        "edit" | "write" | "multiedit" | "notebookedit" | "write_file" | "edit_file" => {
            if let Some(p) = path_str
                && let Some(name) = Path::new(p).file_name().and_then(|n| n.to_str())
                && !name.is_empty()
            {
                return Some(format!("{name} 수정 중…"));
            }
            Some("코드 수정 중…".to_string())
        }
        "bash" | "shell" | "run_command" => Some("명령 실행 중…".to_string()),
        "agent" | "task" => Some("하위 작업 실행 중…".to_string()),
        _ => None,
    }
}

fn codex_item_activity_label(item: &serde_json::Map<String, Value>) -> Option<String> {
    match item.get("type").and_then(Value::as_str) {
        Some("command_execution") => Some("명령 실행 중…".to_string()),
        Some("file_change") => {
            let first_path = item
                .get("changes")
                .and_then(Value::as_array)
                .and_then(|arr| arr.first())
                .and_then(|c| c.get("path"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            if let Some(p) = first_path
                && let Some(name) = Path::new(p).file_name().and_then(|n| n.to_str())
                && !name.is_empty()
            {
                return Some(format!("{name} 수정 중…"));
            }
            Some("코드 수정 중…".to_string())
        }
        Some("web_search") => Some("웹 검색 중…".to_string()),
        Some("mcp_tool_call") => {
            let tool = item
                .get("tool")
                .or_else(|| item.get("name"))
                .or_else(|| item.get("toolName"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let args = item.get("arguments").or_else(|| item.get("input"));
            if let Some(name) = tool {
                if let Some(mapped) = format_tool_activity_label(name, args) {
                    return Some(mapped);
                }
                return Some(format!("{name} 실행 중…"));
            }
            Some("MCP 도구 실행 중…".to_string())
        }
        Some("tool_call" | "function_call" | "custom_tool_call") => {
            let name = item
                .get("name")
                .or_else(|| item.get("tool"))
                .or_else(|| item.get("toolName"))
                .or_else(|| item.get("function").and_then(|f| f.get("name")))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty());
            let args = item
                .get("arguments")
                .or_else(|| item.get("input"))
                .or_else(|| item.get("function").and_then(|f| f.get("arguments")));
            if let Some(name) = name {
                if let Some(mapped) = format_tool_activity_label(name, args) {
                    return Some(mapped);
                }
                return Some(format!("{name} 실행 중…"));
            }
            Some("도구 실행 중…".to_string())
        }
        Some("reasoning") => Some("생각 중…".to_string()),
        Some("todo_list") => Some("할 일 정리 중…".to_string()),
        Some("plan") => Some("계획 정리 중…".to_string()),
        Some(
            "collab_agent_tool_call"
            | "collabAgentToolCall"
            | "collab_tool_call"
            | "subagent"
            | "sub_agent",
        ) => Some("하위 작업 실행 중…".to_string()),
        Some("agent_message" | "assistant_message") => Some("답변 작성 중…".to_string()),
        _ => None,
    }
}

pub fn extract_live_tool_activity_label(value: &Value) -> Option<String> {
    if let Some(arr) = value.as_array() {
        return arr.iter().rev().find_map(extract_live_tool_activity_label);
    }
    let obj = value.as_object()?;
    if let Some(content) = obj
        .get("message")
        .and_then(|m| m.get("content"))
        .and_then(Value::as_array)
    {
        for block in content.iter().rev() {
            if block.get("type").and_then(Value::as_str) == Some("tool_use")
                && let Some(name) = block.get("name").and_then(Value::as_str)
                && let Some(label) = format_tool_activity_label(name, block.get("input"))
            {
                return Some(label);
            }
        }
    }
    if let Some(item) = obj.get("item").and_then(Value::as_object)
        && let Some(label) = codex_item_activity_label(item)
    {
        return Some(label);
    }
    None
}

#[cfg(test)]
mod evidence_tests {
    use super::*;

    #[test]
    fn streaming_tracker_records_evidence_independent_of_activity_sink() {
        let sink: TurnExecutionEvidenceSink =
            Arc::new(std::sync::Mutex::new(TurnExecutionEvidence::for_turn(true)));
        let mut tracker = StreamingUsageTracker::new(StreamDialect::ClaudeStreamJson, None);
        tracker.evidence_sink = Some(Arc::clone(&sink));
        assert!(tracker.activity_sink.is_none());

        let line = concat!(
            r#"{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"mcp__custom_unknown","input":{}}]}}"#,
            "\n",
            r#"{"type":"result","is_error":true,"usage":{"input_tokens":0,"output_tokens":0,"cache_read_input_tokens":42}}"#,
            "\n"
        );
        tracker.feed_bytes(line.as_bytes());
        tracker.flush_remaining();

        let ev = sink.lock().expect("evidence lock").clone();
        assert_eq!(ev.tool_use_count, 1);
        assert_eq!(ev.usage.cache_read_tokens, 42);
        assert!(!ev.is_side_effect_free());
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn claude_partial_stream_events_emit_non_heartbeat_progress_record_evidence_and_avoid_stdout_truncation()
     {
        use std::os::unix::fs::PermissionsExt;

        let dir =
            std::env::temp_dir().join(format!("af-claude-partial-stream-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let bin = dir.join("fake-claude");
        let script = r#"#!/bin/sh
printf '%s\n' '{"type":"system","subtype":"init","session_id":"sess-dd-1"}'
sleep 0.03
pad=$(printf '%256s' '' | tr ' ' 'x')
i=0
while [ "$i" -lt 3600 ]; do
  printf '{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"%s"}}}\n' "$pad"
  if [ "$i" -eq 1200 ] || [ "$i" -eq 2400 ]; then
    sleep 0.03
  fi
  i=$((i + 1))
done
printf '%s\n' '{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"redacted_thinking","data":"abc"}}}'
printf '%s\n' '{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"sig-abc"}}}'
printf '%s\n' '{"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"citations_delta","citation":{}}}}'
printf '%s\n' '{"type":"stream_event","event":{"type":"content_block_delta","index":1,"delta":{"type":"text_delta","text":"<rewritten_prompt>deep</rewritten_prompt>"}}}'
printf '%s\n' '{"type":"assistant","message":{"content":[{"type":"tool_use","id":"t1","name":"WebSearch","input":{"query":"rust"}}]}}'
printf '%s\n' '{"type":"result","subtype":"success","is_error":false,"result":"<rewritten_prompt>deep</rewritten_prompt>","session_id":"sess-dd-1","usage":{"input_tokens":100,"output_tokens":50}}'
"#;
        std::fs::write(&bin, script).expect("write fake claude");
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755))
            .expect("chmod fake claude");

        let cli = ProviderCli {
            binary: bin,
            path: std::env::var("PATH").unwrap_or_default(),
            cwd: dir.clone(),
            sandbox_host: crate::providers::agy_sandbox_profile::AgyPmSandboxHostContext::default(),
            clear_inherited_env: false,
            project_ci_env: false,
            strip_ci_env: false,
            test_exec_env: None,
        };
        let spawn = ProcessSpec {
            input: None,
            args: Vec::new(),
            env: BTreeMap::new(),
            env_remove: Vec::new(),
            login_guard: Default::default(),
            settings_at: None,
            write_boundary: Default::default(),
        };
        let evidence_sink: TurnExecutionEvidenceSink = Arc::new(std::sync::Mutex::new(
            TurnExecutionEvidence::for_turn(false),
        ));
        let mut signals = Vec::new();
        let output = run_one_shot_with_evidence(
            &cli,
            &spawn,
            StreamDialect::ClaudeStreamJson,
            StartupTimeout::Standard,
            TurnHandles {
                provider_label: "claude",
                disabled_providers: &[],
                heartbeat_interval: Duration::from_millis(40),
                usage_sink: None,
                file_sink: None,
                activity_sink: None,
                launch_gate: None,
                cancel_rx: None,
            },
            Some(Arc::clone(&evidence_sink)),
            |sig| signals.push(sig),
        )
        .await
        .expect("fake claude turn succeeds");

        let _ = std::fs::remove_dir_all(&dir);

        let non_heartbeat_outputs = signals
            .iter()
            .filter(|sig| !sig.heartbeat && sig.has_output)
            .count();
        assert!(
            non_heartbeat_outputs >= 2,
            "expected repeated non-heartbeat progress during partial streaming, got {signals:?}"
        );
        assert_eq!(
            output.parsed.text,
            "<rewritten_prompt>deep</rewritten_prompt>"
        );
        assert!(
            output
                .parsed
                .tool_events
                .iter()
                .any(|ev| ev["name"] == "WebSearch"),
            "tool_events after >1 MiB of stream_event deltas must not be lost to stdout truncation: {:?}",
            output.parsed.tool_events
        );
        let ev = evidence_sink.lock().expect("evidence lock").clone();
        assert_eq!(
            ev.output_text_bytes,
            "<rewritten_prompt>deep</rewritten_prompt>".len() as u64,
            "stream_event deltas must not double-count output_text_bytes alongside completed result"
        );
        assert_eq!(
            ev.unknown_tool_or_block_count, 0,
            "stream_event volume, redacted_thinking, citations_delta, and signature_delta must not falsely mark unknown blocks or stdout truncation: {ev:?}"
        );
    }

    #[test]
    fn claude_stream_event_thinking_and_text_deltas_keep_turn_side_effect_free_before_error() {
        let sink: TurnExecutionEvidenceSink = Arc::new(std::sync::Mutex::new(
            TurnExecutionEvidence::for_turn(false),
        ));
        let mut tracker = StreamingUsageTracker::new(StreamDialect::ClaudeStreamJson, None);
        tracker.evidence_sink = Some(Arc::clone(&sink));

        let pre_error_stream = concat!(
            r#"{"type":"system","subtype":"init","session_id":"sess-err-1"}"#,
            "\n",
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"thinking","thinking":""}}}"#,
            "\n",
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"thinking_delta","thinking":"deep internal reasoning"}}}"#,
            "\n",
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"signature_delta","signature":"sig-1"}}}"#,
            "\n",
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":1,"content_block":{"type":"redacted_thinking","data":"opaque"}}}"#,
            "\n",
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":2,"content_block":{"type":"text","text":""}}}"#,
            "\n",
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":2,"delta":{"type":"text_delta","text":"partial draft"}}}"#,
            "\n",
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":2,"delta":{"type":"citations_delta","citation":{}}}}"#,
            "\n",
            r#"{"type":"result","subtype":"error_during_execution","is_error":true,"result":"overloaded"}"#,
            "\n"
        );
        tracker.feed_bytes(pre_error_stream.as_bytes());
        tracker.flush_remaining();

        let ev = sink.lock().expect("evidence lock").clone();
        assert_eq!(ev.output_text_bytes, 0);
        assert_eq!(ev.tool_use_count, 0);
        assert_eq!(ev.unknown_tool_or_block_count, 0);
        assert!(ev.is_side_effect_free());

        let tool_sink: TurnExecutionEvidenceSink = Arc::new(std::sync::Mutex::new(
            TurnExecutionEvidence::for_turn(false),
        ));
        let mut tool_tracker = StreamingUsageTracker::new(StreamDialect::ClaudeStreamJson, None);
        tool_tracker.evidence_sink = Some(Arc::clone(&tool_sink));
        let tool_stream = concat!(
            r#"{"type":"stream_event","event":{"type":"content_block_start","index":0,"content_block":{"type":"tool_use","id":"t1","name":"Bash","input":{}}}}"#,
            "\n",
            r#"{"type":"stream_event","event":{"type":"content_block_delta","index":0,"delta":{"type":"input_json_delta","partial_json":"{\"command\":\"ls\"}"}}}"#,
            "\n"
        );
        tool_tracker.feed_bytes(tool_stream.as_bytes());
        tool_tracker.flush_remaining();

        let tool_ev = tool_sink.lock().expect("evidence lock").clone();
        assert_eq!(tool_ev.tool_use_count, 2);
        assert_eq!(tool_ev.unknown_tool_or_block_count, 0);
        assert!(!tool_ev.is_side_effect_free());
    }

    #[test]
    fn codex_jsonl_item_started_reasoning_mcp_todo_and_plan_emit_activity_without_unknown_blocks() {
        let activity_sink: ActivityLabelSink = Arc::new(std::sync::Mutex::new(None));
        let evidence_sink: TurnExecutionEvidenceSink = Arc::new(std::sync::Mutex::new(
            TurnExecutionEvidence::for_turn(false),
        ));
        let mut tracker = StreamingUsageTracker::new(StreamDialect::CodexJsonl, None);
        tracker.activity_sink = Some(Arc::clone(&activity_sink));
        tracker.evidence_sink = Some(Arc::clone(&evidence_sink));

        let events = [
            (
                r#"{"type":"item.started","item":{"id":"r1","type":"reasoning","text":""}}"#,
                "생각 중…",
            ),
            (
                r#"{"type":"item.updated","item":{"id":"t1","type":"todo_list","items":[{"text":"Inspect repo","completed":false}]}}"#,
                "할 일 정리 중…",
            ),
            (
                r#"{"type":"item.started","item":{"id":"p1","type":"plan","text":"Step 1"}}"#,
                "계획 정리 중…",
            ),
            (
                r#"{"type":"item.started","item":{"id":"m1","type":"mcp_tool_call","server":"docs","tool":"search_docs","arguments":{"query":"codex"}}}"#,
                "search_docs 실행 중…",
            ),
            (
                r#"{"type":"item.completed","item":{"id":"f1","type":"file_change","changes":[{"path":"src/thread_pane.rs","kind":"update"}]}}"#,
                "thread_pane.rs 수정 중…",
            ),
        ];

        for (line, expected) in events {
            tracker.feed_bytes(format!("{line}\n").as_bytes());
            assert!(
                tracker.take_activity_changed(),
                "expected activity change for {line}"
            );
            assert_eq!(
                activity_sink.lock().expect("activity").as_deref(),
                Some(expected)
            );
        }
        tracker.flush_remaining();

        let ev = evidence_sink.lock().expect("evidence").clone();
        assert_eq!(ev.unknown_tool_or_block_count, 0);
        assert_eq!(ev.tool_use_count, 2);
        assert!(ev.output_text_bytes > 0);
    }

    #[test]
    fn codex_non_fatal_error_item_stays_side_effect_free_while_unknown_item_blocks() {
        let mut warning_ev = TurnExecutionEvidence::for_turn(false);
        let warning_val: Value = serde_json::from_str(
            r#"{"type":"item.completed","item":{"id":"e1","type":"error","message":"Falling back from WebSockets to HTTPS transport"}}"#,
        )
        .expect("warning json");
        observe_codex_value_evidence(&warning_val, &mut warning_ev);
        assert_eq!(warning_ev.unknown_tool_or_block_count, 0);
        assert_eq!(warning_ev.tool_use_count, 0);
        assert_eq!(warning_ev.output_text_bytes, 0);
        assert!(warning_ev.is_side_effect_free());

        let mut unknown_ev = TurnExecutionEvidence::for_turn(false);
        let unknown_val: Value = serde_json::from_str(
            r#"{"type":"item.completed","item":{"id":"u1","type":"future_tool_call"}}"#,
        )
        .expect("unknown json");
        observe_codex_value_evidence(&unknown_val, &mut unknown_ev);
        assert_eq!(unknown_ev.unknown_tool_or_block_count, 1);
        assert!(!unknown_ev.is_side_effect_free());
    }

    #[test]
    fn claude_stdout_stream_event_filter_preserves_non_stream_lines_across_split_chunks_and_bounds_huge_lines()
     {
        let mut retainer = StdoutRetainer::new(512, true);
        let stream_a = r#"  {"type":"stream_event","event":{"type":"ping"}}  "#;
        let stream_b = r#"{"event":{"type":"content_block_delta"},"type":"stream_event"}"#;
        let keep_a = r#"{"type":"system","subtype":"init"}"#;
        let keep_literal =
            r#"{"type":"result","result":"literal {\"type\":\"stream_event\"} text"}"#;
        let payload =
            format!("{keep_a}\r\n{stream_a}\r\n{stream_b}\nplain line\n  {keep_literal}  \r\n");
        for chunk in payload.as_bytes().chunks(11) {
            retainer.push(chunk);
        }
        let (kept, truncated) = retainer.finish();
        assert!(!truncated);
        let text = String::from_utf8(kept).expect("utf8");
        assert_eq!(
            text,
            format!("{keep_a}\r\nplain line\n  {keep_literal}  \r\n")
        );

        let mut bounded = StdoutRetainer::new(64, true);
        let huge = vec![b'a'; PIPE_READ_CHUNK_BYTES + 256];
        bounded.push(&huge);
        bounded.push(b"\n");
        let (kept_huge, truncated_huge) = bounded.finish();
        assert!(truncated_huge);
        assert_eq!(kept_huge.len(), 64);
    }
}

#[cfg(all(test, unix))]
mod stream_terminal_tests {
    use std::os::unix::fs::PermissionsExt;

    use super::*;

    const PAST_STDOUT_CAP: &str = r#"pad=$(printf '%01024d' 0)
i=0
while [ "$i" -lt 1100 ]; do
  printf '{"type":"item.completed","item":{"id":"pad-%s","type":"command_execution","command":"echo %s"}}\n' "$i" "$pad"
  i=$((i + 1))
done
"#;

    async fn run_fake_codex(body: &str) -> Result<ProviderCliOutput, CliTurnError> {
        let dir = std::env::temp_dir().join(format!("af-codex-terminal-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let bin = dir.join("fake-codex");
        std::fs::write(&bin, format!("#!/bin/sh\n{body}")).expect("write fake codex");
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755))
            .expect("chmod fake codex");
        let cli = ProviderCli {
            binary: bin,
            path: std::env::var("PATH").unwrap_or_default(),
            cwd: dir.clone(),
            sandbox_host: crate::providers::agy_sandbox_profile::AgyPmSandboxHostContext::default(),
            clear_inherited_env: false,
            project_ci_env: false,
            strip_ci_env: false,
            test_exec_env: None,
        };
        let spawn = ProcessSpec {
            input: None,
            args: Vec::new(),
            env: BTreeMap::new(),
            env_remove: Vec::new(),
            login_guard: Default::default(),
            settings_at: None,
            write_boundary: Default::default(),
        };
        let output = run_one_shot(
            &cli,
            &spawn,
            StreamDialect::CodexJsonl,
            StartupTimeout::Standard,
            TurnHandles {
                provider_label: "codex",
                disabled_providers: &[],
                heartbeat_interval: Duration::from_millis(200),
                usage_sink: None,
                file_sink: None,
                activity_sink: None,
                launch_gate: None,
                cancel_rx: None,
            },
            |_| {},
        )
        .await;
        let _ = std::fs::remove_dir_all(&dir);
        output
    }

    #[tokio::test]
    async fn codex_truncated_stream_keeps_last_assistant_message_across_tool_items() {
        let body = format!(
            r#"printf '%s\n' '{{"type":"thread.started","thread_id":"t-last"}}'
printf '%s\n' '{{"type":"item.completed","item":{{"id":"m1","type":"agent_message","text":"first"}}}}'
{PAST_STDOUT_CAP}printf '%s\n' '{{"type":"item.completed","item":{{"id":"m2","type":"agent_message","text":"second"}}}}'
printf '%s\n' '{{"type":"item.completed","item":{{"id":"c1","type":"command_execution","command":"ls"}}}}'
printf '%s\n' '{{"type":"item.completed","item":{{"id":"m3","type":"agent_message","text":"final answer"}}}}'
printf '%s\n' '{{"type":"item.completed","item":{{"id":"c2","type":"command_execution","command":"pwd"}}}}'
printf '%s\n' '{{"type":"turn.completed","usage":{{"input_tokens":10,"output_tokens":5}}}}'
"#
        );
        let output = run_fake_codex(&body).await.expect("turn succeeds");
        assert_eq!(output.parsed.text, "final answer");
        assert_eq!(output.parsed.resume_token.as_deref(), Some("t-last"));
        assert_eq!(output.reply, TurnReply::Answered);
    }

    #[tokio::test]
    async fn codex_turn_failed_after_stdout_cap_fails_even_on_exit_zero() {
        let body = format!(
            r#"printf '%s\n' '{{"type":"thread.started","thread_id":"t-failed"}}'
{PAST_STDOUT_CAP}printf '%s\n' '{{"type":"item.completed","item":{{"id":"m1","type":"agent_message","text":"partial"}}}}'
printf '%s\n' '{{"type":"turn.failed","error":{{"message":"stream disconnected"}}}}'
"#
        );
        let Err(err) = run_fake_codex(&body).await else {
            panic!("turn.failed after the cap must fail the turn");
        };
        assert_ne!(err.code, "empty_cli_response");
    }

    #[tokio::test]
    async fn codex_is_error_result_after_stdout_cap_fails_even_on_exit_zero() {
        let body = format!(
            r#"printf '%s\n' '{{"type":"thread.started","thread_id":"t-is-error"}}'
{PAST_STDOUT_CAP}printf '%s\n' '{{"type":"item.completed","item":{{"id":"m1","type":"agent_message","text":"partial"}}}}'
printf '%s\n' '{{"type":"result","is_error":true,"result":"usage limit reached"}}'
"#
        );
        let Err(err) = run_fake_codex(&body).await else {
            panic!("an is_error result after the cap must fail the turn");
        };
        assert_ne!(err.code, "empty_cli_response");
    }

    #[tokio::test]
    async fn codex_dropped_final_message_after_cap_does_not_fall_back_to_stale_message() {
        let body = format!(
            r#"printf '%s\n' '{{"type":"thread.started","thread_id":"t-dropped"}}'
printf '%s\n' '{{"type":"item.completed","item":{{"id":"m1","type":"agent_message","text":"intermediate"}}}}'
{PAST_STDOUT_CAP}printf '%s\n' '{{"type":"item.completed","item":{{"id":"m2","type":"agent_message","text":"final'
"#
        );
        let output = run_fake_codex(&body)
            .await
            .expect("exit zero without error");
        assert_eq!(output.parsed.text, "");
    }

    #[tokio::test]
    async fn codex_final_message_over_stdout_cap_is_capped_on_a_utf8_boundary() {
        let body = r#"printf '%s\n' '{"type":"thread.started","thread_id":"t-big"}'
head=$(printf '%1048539s' '' | tr ' ' 'x')
tail=$(printf '%100s' '' | tr ' ' 'x')
printf '{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"%s한%s"}}\n' "$head" "$tail"
printf '%s\n' '{"type":"turn.completed","usage":{"input_tokens":10,"output_tokens":5}}'
"#;
        let output = run_fake_codex(body).await.expect("turn succeeds");
        let text = output.parsed.text;
        assert!(text.len() <= MAX_CLI_STDOUT_BYTES, "{}", text.len());
        assert_eq!(
            text,
            format!(
                "{}\n[stdout truncated at 1048576 bytes]",
                "x".repeat(1_048_539)
            )
        );
    }

    #[tokio::test]
    async fn codex_transient_error_in_prefix_keeps_final_message_after_cap() {
        let body = format!(
            r#"printf '%s\n' '{{"type":"thread.started","thread_id":"t-transient"}}'
printf '%s\n' '{{"type":"error","message":"reconnecting"}}'
{PAST_STDOUT_CAP}printf '%s\n' '{{"type":"item.completed","item":{{"id":"m1","type":"agent_message","text":"recovered answer"}}}}'
printf '%s\n' '{{"type":"turn.completed","usage":{{"input_tokens":10,"output_tokens":5}}}}'
"#
        );
        let output = run_fake_codex(&body).await.expect("turn succeeds");
        assert_eq!(output.parsed.text, "recovered answer");
    }

    fn codex_stream_terminal(stream: &str) -> StreamingUsageTracker {
        let mut tracker = StreamingUsageTracker::new(StreamDialect::CodexJsonl, None);
        tracker.feed_bytes(stream.as_bytes());
        tracker.flush_remaining();
        tracker
    }

    const INTERMEDIATE: &str = r#"{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"intermediate"}}"#;
    const FINAL: &str =
        r#"{"type":"item.completed","item":{"id":"m2","type":"agent_message","text":"final"}}"#;
    const TURN_COMPLETED: &str =
        r#"{"type":"turn.completed","usage":{"input_tokens":10,"output_tokens":5}}"#;

    #[test]
    fn codex_eof_partial_record_without_newline_drops_the_final_text() {
        let tracker = codex_stream_terminal(&format!(
            "{INTERMEDIATE}\n{}",
            r#"{"type":"item.completed","item":{"id":"m2","type":"agent_message","text":"final"}"#
        ));
        assert_eq!(tracker.stream_terminal.text, None);
    }

    #[test]
    fn codex_oversized_multiline_record_drops_the_final_text() {
        let big = "x".repeat(MAX_USAGE_MULTILINE_BYTES + 1024);
        let tracker = codex_stream_terminal(&format!(
            "{INTERMEDIATE}\n{{\"type\":\"item.completed\",\n\"item\":{{\"id\":\"m2\",\"type\":\"agent_message\",\"text\":\"{big}\"}}}}\n{TURN_COMPLETED}\n"
        ));
        assert_eq!(tracker.stream_terminal.text, None);
        assert!(tracker.stream_terminal.completed);
    }

    #[test]
    fn codex_log_lines_do_not_drop_the_final_text() {
        let tracker = codex_stream_terminal(&format!(
            "{FINAL}\n[warn] telemetry flush skipped\n{{not json}}\n"
        ));
        assert_eq!(tracker.stream_terminal.text.as_deref(), Some("final"));
    }

    #[test]
    fn codex_drop_after_turn_completed_keeps_the_final_text() {
        let mut tracker = codex_stream_terminal(&format!("{FINAL}\n{TURN_COMPLETED}\n"));
        tracker.abandon_stdout_drain();
        assert_eq!(tracker.stream_terminal.text.as_deref(), Some("final"));

        tracker.feed_bytes(br#"{"type":"item.completed","item":{"type":"#);
        tracker.flush_remaining();
        assert_eq!(tracker.stream_terminal.text.as_deref(), Some("final"));
    }

    #[test]
    fn codex_drain_abandoned_before_turn_completed_drops_the_final_text() {
        let mut tracker = codex_stream_terminal(&format!("{FINAL}\n"));
        tracker.abandon_stdout_drain();
        assert_eq!(tracker.stream_terminal.text, None);
    }

    #[test]
    fn codex_transient_error_after_final_message_then_turn_completed_succeeds() {
        let tracker = codex_stream_terminal(&format!(
            "{FINAL}\n{}\n{TURN_COMPLETED}\n",
            r#"{"type":"error","message":"reconnecting"}"#
        ));
        assert_eq!(tracker.stream_terminal.error_record(), None);
        assert_eq!(tracker.stream_terminal.text.as_deref(), Some("final"));
    }

    #[test]
    fn codex_transient_error_without_any_message_fails() {
        let tracker = codex_stream_terminal(&format!(
            "{}\n{TURN_COMPLETED}\n",
            r#"{"type":"error","message":"reconnecting"}"#
        ));
        assert!(tracker.stream_terminal.error_record().is_some());
    }

    #[test]
    fn codex_fatal_errors_stay_failed_after_later_text() {
        for fatal in [
            r#"{"type":"result","is_error":true,"result":"usage limit reached"}"#,
            r#"{"type":"turn.failed","error":{"message":"stream disconnected"}}"#,
        ] {
            let tracker = codex_stream_terminal(&format!("{fatal}\n{FINAL}\n{TURN_COMPLETED}\n"));
            assert!(tracker.stream_terminal.error_record().is_some(), "{fatal}");
        }
    }

    #[tokio::test]
    async fn codex_plain_text_over_stdout_cap_keeps_its_text() {
        let body = r#"line=$(printf '%1000s' '' | tr ' ' 'p')
i=0
while [ "$i" -lt 1200 ]; do
  printf 'plain %s\n' "$line"
  i=$((i + 1))
done
"#;
        let output = run_fake_codex(body).await.expect("turn succeeds");
        assert!(output.parsed.text.starts_with("plain ppp"));
        assert!(
            output
                .parsed
                .text
                .ends_with("[stdout truncated at 1048576 bytes]")
        );
    }

    #[tokio::test]
    async fn codex_banner_before_jsonl_past_cap_keeps_the_final_message() {
        let body = format!(
            r#"printf '%s\n' 'Reading prompt from stdin...'
printf '%s\n' '{{"type":"thread.started","thread_id":"t-banner"}}'
printf '%s\n' '{{"type":"item.completed","item":{{"id":"m1","type":"agent_message","text":"early"}}}}'
{PAST_STDOUT_CAP}printf '%s\n' '{{"type":"item.completed","item":{{"id":"m2","type":"agent_message","text":"final answer"}}}}'
printf '%s\n' '{{"type":"turn.completed","usage":{{"input_tokens":10,"output_tokens":5}}}}'
"#
        );
        let output = run_fake_codex(&body).await.expect("turn succeeds");
        assert_eq!(output.parsed.text, "final answer");
    }

    #[test]
    fn test_provider_exec_env_fails_closed_without_system_fallback() {
        let dir =
            std::env::temp_dir().join(format!("af-drivers-exec-env-{}", uuid::Uuid::new_v4()));
        let other_dir = dir.join("other-path");
        std::fs::create_dir_all(&other_dir).expect("dirs");
        let (stub, non_exec, outside) =
            (dir.join("claude"), dir.join("agy"), other_dir.join("codex"));
        for p in [&stub, &non_exec, &outside] {
            std::fs::write(p, "#!/bin/sh\nexit 0\n").expect("write");
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            for p in [&stub, &outside] {
                std::fs::set_permissions(p, std::fs::Permissions::from_mode(0o755)).expect("chmod");
            }
            std::fs::set_permissions(&non_exec, std::fs::Permissions::from_mode(0o644))
                .expect("chmod");
        }
        let env = crate::runtime_state::ExecEnvState::default();
        *env.test_provider_exec_env.lock().expect("lock") = Some(TestProviderExecEnv {
            bin_dir: dir.clone(),
            home_dir: dir.clone(),
            child_env: BTreeMap::new(),
            stripped_env_prefixes: Vec::new(),
        });
        let probe_path = format!("{}:/bin:/usr/bin", other_dir.display());
        assert_eq!(
            resolve_test_or_system_binary(&env, "claude", &dir, Some(&probe_path)),
            Some(stub)
        );
        for missing in ["codex", "sh", "agy"] {
            assert_eq!(
                resolve_test_or_system_binary(&env, missing, &dir, Some(&probe_path)),
                None
            );
        }
        let (resolved_home, env_agy_home) = resolve_provider_agy_home_and_env(&env, &other_dir);
        assert_eq!(resolved_home, dir);
        assert_eq!(env_agy_home, None);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn test_provider_exec_env_clears_parent_env_and_strips_forbidden_spec_env() {
        assert!(
            std::env::var_os("CARGO_MANIFEST_DIR").is_some()
                && std::env::var_os("CARGO_PKG_NAME").is_some(),
            "cargo test must expose parent CARGO_* env vars for env_clear proof"
        );
        let dir =
            std::env::temp_dir().join(format!("af-drivers-spec-env-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("dir");
        let script = dir.join("dump-env");
        std::fs::write(&script, "#!/bin/sh\nenv | sed -n 's/=.*//p'\n").expect("script");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755))
                .expect("chmod");
        }
        let mut child_env = BTreeMap::new();
        child_env.insert("HOME".to_string(), dir.display().to_string());
        child_env.insert(
            af_vault::AFDESK_VAULT_KEY_ENV.to_string(),
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_string(),
        );
        let cli = ProviderCli {
            binary: script,
            path: "/bin:/usr/bin".to_string(),
            cwd: dir.clone(),
            sandbox_host: crate::providers::agy_sandbox_profile::AgyPmSandboxHostContext::default(),
            clear_inherited_env: true,
            project_ci_env: false,
            strip_ci_env: false,
            test_exec_env: Some(TestProviderExecEnv {
                bin_dir: dir.clone(),
                home_dir: dir.clone(),
                child_env,
                stripped_env_prefixes: vec![
                    "ANTHROPIC_".to_string(),
                    "CLAUDE_".to_string(),
                    "CODEX_".to_string(),
                    "AGY_".to_string(),
                ],
            }),
        };
        let mut spec_env = BTreeMap::new();
        spec_env.insert("ANTHROPIC_API_KEY".to_string(), "blocked".to_string());
        spec_env.insert(
            "CLAUDE_CONFIG_DIR".to_string(),
            "/blocked/claude".to_string(),
        );
        spec_env.insert("CODEX_HOME".to_string(), "/blocked/codex".to_string());
        spec_env.insert("AGY_HOME".to_string(), "/blocked/agy".to_string());
        spec_env.insert(
            af_vault::AFDESK_VAULT_KEY_ENV.to_string(),
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef".to_string(),
        );
        spec_env.insert("AFDESK_TEST_ALLOWED".to_string(), "1".to_string());
        let spec = ProcessSpec {
            input: None,
            args: Vec::new(),
            env: spec_env,
            env_remove: Vec::new(),
            login_guard: Default::default(),
            settings_at: None,
            write_boundary: Default::default(),
        };
        let out = cli.command_from_spec(&spec).output().await.expect("run");
        assert!(out.status.success());
        let names: Vec<String> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
        assert!(names.iter().any(|k| k == "AFDESK_TEST_ALLOWED"));
        for forbidden in [
            "ANTHROPIC_API_KEY",
            "CLAUDE_CONFIG_DIR",
            "CODEX_HOME",
            "AGY_HOME",
            "AFDESK_VAULT_KEY",
            "CARGO_MANIFEST_DIR",
            "CARGO_PKG_NAME",
        ] {
            assert!(
                !names.iter().any(|k| k == forbidden),
                "child env must not contain {forbidden}: {names:?}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_isolated_bin_dir_requires_test_flag_and_non_empty_dir() {
        assert_eq!(resolve_isolated_bin_dir(None, Some("/tmp/bin")), None);
        assert_eq!(resolve_isolated_bin_dir(Some("0"), Some("/tmp/bin")), None);
        assert_eq!(resolve_isolated_bin_dir(Some("1"), None), None);
        assert_eq!(resolve_isolated_bin_dir(Some("1"), Some("   ")), None);
        let got = resolve_isolated_bin_dir(Some("1"), Some("/tmp/isolated-bin"));
        assert_eq!(got, Some(PathBuf::from("/tmp/isolated-bin")));
    }

    #[test]
    fn isolated_mode_suppresses_host_agy_home_and_enforces_binary_isolation() {
        if std::env::var_os("AFDESK_DRIVERS_ISOLATION_CHILD").is_none() {
            let root =
                std::env::temp_dir().join(format!("af-drivers-iso-{}", uuid::Uuid::new_v4()));
            let iso_bin = root.join("iso-bin");
            std::fs::create_dir_all(&iso_bin).expect("iso_bin");
            let exe = std::env::current_exe().expect("current_exe");
            let out = std::process::Command::new(exe)
                .args([
                    "--exact",
                    "providers::drivers::stream_terminal_tests::isolated_mode_suppresses_host_agy_home_and_enforces_binary_isolation",
                    "--nocapture",
                ])
                .env("AFDESK_DRIVERS_ISOLATION_CHILD", "1")
                .env(AFDESK_TEST_ENV_VAR, "1")
                .env(AFDESK_ISOLATED_BIN_DIR_ENV_VAR, &iso_bin)
                .env("AGY_HOME", "/host/forbidden/agy")
                .env("AFDESK_TEST_PROVIDER_BIN", "/host/forbidden/claude")
                .output()
                .expect("spawn child test");
            let _ = std::fs::remove_dir_all(&root);
            assert!(
                out.status.success(),
                "child failed:\nstdout: {}\nstderr: {}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
            return;
        }

        let iso_bin = PathBuf::from(
            std::env::var(AFDESK_ISOLATED_BIN_DIR_ENV_VAR).expect("isolated bin dir"),
        );
        let root = iso_bin.parent().expect("root");
        let data_dir = root.join("data");
        let home_dir = root.join("home");
        let decoy_local = home_dir.join(".local/bin");
        let decoy_sys = root.join("sys-bin");
        let decoy_path = root.join("path-bin");
        for d in [&data_dir, &decoy_local, &decoy_sys, &decoy_path] {
            std::fs::create_dir_all(d).expect("mkdir");
        }
        for d in [&decoy_local, &decoy_sys, &decoy_path] {
            let p = d.join("claude");
            std::fs::write(&p, "#!/bin/sh\necho decoy\n").expect("decoy");
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755))
                    .expect("chmod");
            }
        }

        let (_, direct_env_agy) = resolve_agy_home_and_env_with_isolated_home(None, &data_dir);
        assert_eq!(direct_env_agy, None);
        let env = crate::runtime_state::ExecEnvState::default();
        let (_, provider_env_agy) = resolve_provider_agy_home_and_env(&env, &data_dir);
        assert_eq!(provider_env_agy, None);

        let path_str = decoy_path.display().to_string();
        assert_eq!(
            resolve_provider_binary_with_system_dirs(
                SupportedProvider::Claude,
                Some(&home_dir),
                Some(&path_str),
                &[decoy_sys.as_path()],
            ),
            None
        );

        let allowed = iso_bin.join("claude");
        std::fs::write(&allowed, "#!/bin/sh\necho ok\n").expect("allowed");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&allowed, std::fs::Permissions::from_mode(0o755))
                .expect("chmod");
        }
        assert_eq!(
            resolve_provider_binary_with_system_dirs(
                SupportedProvider::Claude,
                Some(&home_dir),
                Some(&path_str),
                &[decoy_sys.as_path()],
            ),
            Some(allowed)
        );
    }

    #[test]
    fn extracts_codex_resume_token_from_spawn_args() {
        let with_search = vec![
            "--search".to_string(),
            "exec".to_string(),
            "resume".to_string(),
            "th-hidden-1".to_string(),
            "--json".to_string(),
        ];
        assert_eq!(
            super::extract_codex_resume_token(&with_search, None),
            Some("th-hidden-1")
        );
        let fresh = vec!["exec".to_string(), "--json".to_string()];
        assert_eq!(super::extract_codex_resume_token(&fresh, None), None);
    }

    #[test]
    fn frame_prompt_does_not_duplicate_user_message_for_active_instructions_prefix() {
        let effective_prompt = format!(
            "{}\n{}\n\nPROJECT_RULE_1\n\n[User Message]\ncontinue task",
            crate::agent_instructions::ACTIVE_INSTRUCTIONS_SECTION_HEADER,
            crate::agent_instructions::ACTIVE_INSTRUCTIONS_SUPERSEDES_LINE,
        );
        let framed = super::frame_prompt(
            &effective_prompt,
            Some("Role instructions"),
            Some("[Previous Conversation Handoff]\nsummary"),
        );
        assert_eq!(
            framed.matches("[User Message]").count(),
            1,
            "frame_prompt must emit [User Message] exactly once: {framed}"
        );
        assert!(
            framed.ends_with("[User Message]\ncontinue task"),
            "{framed}"
        );

        let cleared_prompt = format!(
            "{}\n{}\n\n[User Message]\ncontinue cleared",
            crate::agent_instructions::ACTIVE_INSTRUCTIONS_SECTION_HEADER,
            crate::agent_instructions::ACTIVE_INSTRUCTIONS_CLEARED_LINE,
        );
        let framed_cleared = super::frame_prompt(
            &cleared_prompt,
            Some("Role instructions"),
            Some("[Previous Conversation Handoff]\nsummary"),
        );
        assert_eq!(
            framed_cleared.matches("[User Message]").count(),
            1,
            "frame_prompt must emit [User Message] exactly once for cleared instructions: {framed_cleared}"
        );
        assert!(
            framed_cleared.ends_with("[User Message]\ncontinue cleared"),
            "{framed_cleared}"
        );

        for host_prompt in [
            "[Turn Context]\nattachment only",
            "[Open Work Items]\n- item\n\n[User Message]\ncontinue",
            "[Active AI Plan] (rev=7)\n- step\n\n[User Message]\ncontinue",
            "[Slash Command: /check]\n\nRun it\n\n[User Message]\ncontinue",
        ] {
            assert_eq!(
                super::frame_prompt(host_prompt, Some("Role instructions"), None),
                format!("[Role & Workspace Context]\nRole instructions\n\n{host_prompt}")
            );
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn project_ci_env_keeps_the_server_value_for_a_provider_it_never_saw() {
        const PROBE: &str = "AF_PROJECT_CI_ENV_PROBE";
        const NAME: &str = "providers::drivers::stream_terminal_tests::project_ci_env_keeps_the_server_value_for_a_provider_it_never_saw";
        if std::env::var_os(PROBE).is_none() {
            for server_ci in [Some("owner-value"), None] {
                let mut child =
                    std::process::Command::new(std::env::current_exe().expect("test binary"));
                child
                    .args(["--exact", NAME])
                    .env(PROBE, "1")
                    .env_remove("CI");
                if let Some(value) = server_ci {
                    child.env("CI", value);
                }
                let out = child.output().expect("respawn test binary");
                let stdout = String::from_utf8_lossy(&out.stdout);
                assert!(
                    out.status.success() && stdout.contains("1 passed"),
                    "server CI {server_ci:?}: {stdout}"
                );
            }
            return;
        }
        let dir = std::env::temp_dir().join(format!("af-project-ci-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let script = dir.join("brand-new-llm");
        std::fs::write(&script, "#!/bin/sh\nprintf '%s' \"${CI-__UNSET__}\"\n").expect("script");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let server_ci = std::env::var("CI").ok();
        let mut cli = test_cli_for_script(script, dir.clone());
        for (project_on, expected) in [
            (
                true,
                server_ci.clone().unwrap_or_else(|| "true".to_string()),
            ),
            (false, server_ci.unwrap_or_else(|| "__UNSET__".to_string())),
        ] {
            cli.project_ci_env = project_on;
            let out = cli
                .command_from_spec(&empty_process_spec())
                .output()
                .await
                .expect("run");
            assert_eq!(
                String::from_utf8_lossy(&out.stdout),
                expected,
                "project setting {project_on}"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn strip_ci_env_removes_project_inherited_and_spec_ci() {
        const PROBE: &str = "AF_STRIP_CI_ENV_PROBE";
        const NAME: &str = "providers::drivers::stream_terminal_tests::strip_ci_env_removes_project_inherited_and_spec_ci";
        if std::env::var_os(PROBE).is_none() {
            let mut child =
                std::process::Command::new(std::env::current_exe().expect("test binary"));
            child
                .args(["--exact", NAME])
                .env(PROBE, "1")
                .env("CI", "true");
            let out = child.output().expect("respawn test binary");
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(
                out.status.success() && stdout.contains("1 passed"),
                "{stdout}"
            );
            return;
        }
        let dir = std::env::temp_dir().join(format!("af-strip-ci-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let script = dir.join("llm-ci-probe");
        std::fs::write(&script, "#!/bin/sh\nprintf '%s' \"${CI-__UNSET__}\"\n").expect("script");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let mut cli = test_cli_for_script(script, dir.clone());
        cli.project_ci_env = true;
        let stripped = cli.without_ci_env();
        let mut spec = empty_process_spec();
        spec.env.insert("CI".to_string(), "true".to_string());
        let out = stripped
            .command_from_spec(&spec)
            .output()
            .await
            .expect("run");
        assert_eq!(String::from_utf8_lossy(&out.stdout), "__UNSET__");
        assert!(!stripped.project_ci_env);
        assert!(stripped.strip_ci_env);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn parent_session_env_is_stripped_without_dropping_config_or_explicit_spec_env() {
        const PROBE: &str = "AF_PARENT_SESSION_ENV_PROBE";
        const NAME: &str = "providers::drivers::stream_terminal_tests::parent_session_env_is_stripped_without_dropping_config_or_explicit_spec_env";
        const STRIPPED: [&str; 8] = [
            "CLAUDECODE",
            "CLAUDE_CODE_ENTRYPOINT",
            "CLAUDE_PID",
            "CLAUDE_EFFORT",
            "CLAUDE_CODE_SESSION_ID",
            "CLAUDE_CODE_MESSAGING_SOCKET",
            "CLAUDE_CODE_MESSAGING_TOKEN",
            "CODEX_THREAD_ID",
        ];
        if std::env::var_os(PROBE).is_none() {
            let mut child =
                std::process::Command::new(std::env::current_exe().expect("test binary"));
            child
                .args(["--exact", NAME])
                .env_remove(AFDESK_TEST_ENV_VAR)
                .env_remove(AFDESK_ISOLATED_BIN_DIR_ENV_VAR)
                .env(PROBE, "1")
                .env("CLAUDE_CONFIG_DIR", "/tmp/af-keep-config")
                .env("ANTHROPIC_BASE_URL", "https://example.invalid");
            for key in STRIPPED {
                child.env(key, format!("leaked-{key}"));
            }
            let out = child.output().expect("respawn test binary");
            let stdout = String::from_utf8_lossy(&out.stdout);
            assert!(
                out.status.success() && stdout.contains("1 passed"),
                "{stdout}"
            );
            return;
        }
        let dir = std::env::temp_dir().join(format!("af-parent-env-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let script = dir.join("env-probe");
        let mut body = String::from("#!/bin/sh\n");
        for key in STRIPPED
            .into_iter()
            .chain(["CLAUDE_CONFIG_DIR", "ANTHROPIC_BASE_URL"])
        {
            body.push_str(&format!(
                "printf '%s=%s\\n' \"{key}\" \"${{{key}-__UNSET__}}\"\n"
            ));
        }
        std::fs::write(&script, body).expect("script");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let cli = test_cli_for_script(script, dir.clone());
        let out = cli
            .command_from_spec(&empty_process_spec())
            .output()
            .await
            .expect("run");
        let stdout = String::from_utf8_lossy(&out.stdout);
        for key in STRIPPED {
            assert!(
                stdout.contains(&format!("{key}=__UNSET__\n")),
                "{key} leaked: {stdout}"
            );
        }
        assert!(
            stdout.contains("CLAUDE_CONFIG_DIR=/tmp/af-keep-config\n"),
            "{stdout}"
        );
        assert!(
            stdout.contains("ANTHROPIC_BASE_URL=https://example.invalid\n"),
            "{stdout}"
        );
        let mut explicit = empty_process_spec();
        explicit.env.insert(
            "CLAUDE_CODE_SESSION_ID".to_string(),
            "explicit-sid".to_string(),
        );
        explicit.env.insert(
            "CLAUDE_CONFIG_DIR".to_string(),
            "/tmp/af-explicit-config".to_string(),
        );
        let out = cli
            .command_from_spec(&explicit)
            .output()
            .await
            .expect("run");
        let stdout = String::from_utf8_lossy(&out.stdout);
        assert!(
            stdout.contains("CLAUDE_CODE_SESSION_ID=explicit-sid\n"),
            "{stdout}"
        );
        assert!(
            stdout.contains("CLAUDE_CONFIG_DIR=/tmp/af-explicit-config\n"),
            "{stdout}"
        );
        assert!(stdout.contains("CLAUDECODE=__UNSET__\n"), "{stdout}");
        let mut discovery_cmd = tokio::process::Command::new(&cli.binary);
        let discovery_env = crate::model_discovery::ChildDiscoveryEnv {
            path: cli.path.clone(),
            home: dir.clone(),
            user: None,
            extra: BTreeMap::new(),
            remove: Vec::new(),
            subscription_only: false,
            clear_env: false,
        };
        crate::model_discovery::apply_child_discovery_env(&mut discovery_cmd, &discovery_env);
        let out = discovery_cmd.output().await.expect("run discovery probe");
        let stdout = String::from_utf8_lossy(&out.stdout);
        for key in STRIPPED {
            assert!(
                stdout.contains(&format!("{key}=__UNSET__\n")),
                "apply_child_discovery_env leaked {key}: {stdout}"
            );
        }
        assert!(
            stdout.contains("CLAUDE_CONFIG_DIR=/tmp/af-keep-config\n"),
            "{stdout}"
        );
        assert!(
            stdout.contains("ANTHROPIC_BASE_URL=https://example.invalid\n"),
            "{stdout}"
        );
        let probe_env = crate::setup_status::SetupProbeEnv::for_isolated_path(
            dir.clone(),
            dir.clone(),
            Duration::from_secs(2),
        );
        let run = crate::setup_status::run_cli_command(&cli.binary, &[], &probe_env).await;
        assert_eq!(run.code, Some(0), "stderr: {}", run.stderr);
        for key in STRIPPED {
            assert!(
                run.stdout.contains(&format!("{key}=__UNSET__\n")),
                "run_cli_command leaked {key}: {}",
                run.stdout
            );
        }
        assert!(
            run.stdout
                .contains("CLAUDE_CONFIG_DIR=/tmp/af-keep-config\n"),
            "{}",
            run.stdout
        );
        assert!(
            run.stdout.contains("ANTHROPIC_BASE_URL=__UNSET__\n"),
            "{}",
            run.stdout
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    fn test_cli_for_script(script: PathBuf, cwd: PathBuf) -> ProviderCli {
        ProviderCli {
            binary: script,
            path: std::env::var("PATH").unwrap_or_default(),
            cwd,
            sandbox_host: crate::providers::agy_sandbox_profile::AgyPmSandboxHostContext::default(),
            clear_inherited_env: false,
            project_ci_env: false,
            strip_ci_env: false,
            test_exec_env: None,
        }
    }

    #[cfg(unix)]
    fn empty_process_spec() -> ProcessSpec {
        ProcessSpec {
            input: None,
            args: Vec::new(),
            env: BTreeMap::new(),
            env_remove: Vec::new(),
            login_guard: Default::default(),
            settings_at: None,
            write_boundary: Default::default(),
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn no_provider_cli_runs_without_its_working_folder() {
        let state = crate::runtime_state::ExecEnvState::default();
        let data_dir = std::env::temp_dir();
        let missing = data_dir.join(format!("af-no-folder-{}", uuid::Uuid::new_v4()));
        for label in SupportedProvider::ALL
            .into_iter()
            .map(SupportedProvider::id)
            .chain([crate::providers::test_descriptors::LOCAL_DESCRIPTOR.id])
        {
            for folder in [missing.as_path(), Path::new("./")] {
                let refused = ProviderCli::resolve_named(&state, label, label, &data_dir, folder)
                    .err()
                    .unwrap_or_else(|| panic!("{label}: resolved"));
                assert_eq!(refused.code, "invalid_session_cwd", "{label}");
            }
        }
        let cli = test_cli_for_script(PathBuf::from("/usr/bin/true"), missing);
        assert!(
            cli.command_from_spec(&empty_process_spec())
                .status()
                .await
                .is_err()
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn one_shot_cancel_drains_sigterm_usage_and_updates_sink() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("af-cancel-usage-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let ready = dir.join("ready");
        let script = dir.join("fake-claude.sh");
        let body = format!(
            "#!/bin/sh\ntrap 'printf \"%s\\n\" '\\''{{\"type\":\"result\",\"subtype\":\"success\",\"usage\":{{\"input_tokens\":7777,\"output_tokens\":33}}}}'\\''; exit 0' TERM\nprintf '%s\\n' '{{\"type\":\"system\",\"subtype\":\"init\",\"model\":\"claude-sonnet-4-6\"}}'\ntouch \"{}\"\nwhile true; do sleep 1; done\n",
            ready.display()
        );
        std::fs::write(&script, body).expect("write script");
        let mut perms = std::fs::metadata(&script).expect("meta").permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&script, perms).expect("chmod");

        let cli = test_cli_for_script(script, dir.clone());
        let spec = empty_process_spec();
        let usage_sink = Arc::new(std::sync::Mutex::new(None));
        let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel::<()>();
        let ready_poll = ready.clone();
        let cancel_task = tokio::spawn(async move {
            for _ in 0..200 {
                if ready_poll.exists() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            let _ = cancel_tx.send(());
        });

        let res = run_one_shot_with_evidence_and_approval(
            &cli,
            &spec,
            StreamDialect::ClaudeStreamJson,
            StartupTimeout::Standard,
            TurnHandles {
                provider_label: "claude",
                disabled_providers: &[],
                heartbeat_interval: Duration::from_secs(5),
                usage_sink: Some(Arc::clone(&usage_sink)),
                file_sink: None,
                activity_sink: None,
                launch_gate: None,
                cancel_rx: Some(cancel_rx),
            },
            OneShotControlOptions {
                evidence_sink: None,
                interactive_control: None,
                tool_approval: None,
                live_progress: None,
                subagent_control: None,
                cli_process_tracker: None,
            },
            |_| {},
        )
        .await;
        let _ = cancel_task.await;
        let _ = std::fs::remove_dir_all(&dir);

        let Err(err) = res else {
            panic!("cancelled turn must return error");
        };
        assert_eq!(err.code, "turn_cancelled");
        let err_usage = err
            .usage
            .as_deref()
            .expect("error must carry drained usage");
        assert_eq!(err_usage.input_tokens, 7777);
        assert_eq!(err_usage.output_tokens, 33);
        assert!(err_usage.usage_observed);
        let sink_usage = usage_sink
            .lock()
            .expect("lock sink")
            .clone()
            .expect("sink must carry drained usage");
        assert_eq!(sink_usage.input_tokens, 7777);
        assert_eq!(sink_usage.output_tokens, 33);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn one_shot_cancel_after_leader_answer_keeps_unfinished_answer() {
        use std::os::unix::fs::PermissionsExt;

        struct CaptureAnswerRecorder {
            kept: Arc<std::sync::Mutex<Vec<String>>>,
        }
        struct NoopGuard;
        impl TrackedCliProcessGuard for NoopGuard {
            fn clear_if_gone(self: Box<Self>) -> CliProcessTrackFuture<bool> {
                Box::pin(async { true })
            }
        }
        impl CliProcessRecorder for CaptureAnswerRecorder {
            fn record_spawned(
                &self,
                _child_pid: u32,
            ) -> CliProcessTrackFuture<Result<Box<dyn TrackedCliProcessGuard>, CliTurnError>>
            {
                Box::pin(async { Ok(Box::new(NoopGuard) as Box<dyn TrackedCliProcessGuard>) })
            }
            fn keep_unfinished_answer(&self, answer: String) -> CliProcessTrackFuture<()> {
                let kept = Arc::clone(&self.kept);
                Box::pin(async move {
                    kept.lock().expect("lock kept").push(answer);
                })
            }
        }

        let dir = std::env::temp_dir().join(format!("af-cancel-ans-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let ready = dir.join("ready");
        let script = dir.join("fake-claude-ans.sh");
        let body = format!(
            "#!/bin/sh\ntrap 'exit 0' TERM\nprintf '%s\\n' '{{\"type\":\"system\",\"subtype\":\"init\"}}'\nprintf '%s\\n' '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"preserved leader answer\"}}'\ntouch \"{}\"\nwhile true; do sleep 1; done\n",
            ready.display()
        );
        std::fs::write(&script, body).expect("write script");
        let mut perms = std::fs::metadata(&script).expect("meta").permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&script, perms).expect("chmod");

        let cli = test_cli_for_script(script, dir.clone());
        let spec = empty_process_spec();
        let kept = Arc::new(std::sync::Mutex::new(Vec::new()));
        let tracker = CliProcessTracker::new(Arc::new(CaptureAnswerRecorder {
            kept: Arc::clone(&kept),
        }));
        let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel::<()>();
        let ready_poll = ready.clone();
        let cancel_task = tokio::spawn(async move {
            for _ in 0..200 {
                if ready_poll.exists() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            let _ = cancel_tx.send(());
        });

        let res = run_one_shot_with_evidence_and_approval(
            &cli,
            &spec,
            StreamDialect::ClaudeStreamJson,
            StartupTimeout::Standard,
            TurnHandles {
                provider_label: "claude",
                disabled_providers: &[],
                heartbeat_interval: Duration::from_secs(5),
                usage_sink: None,
                file_sink: None,
                activity_sink: None,
                launch_gate: None,
                cancel_rx: Some(cancel_rx),
            },
            OneShotControlOptions {
                evidence_sink: None,
                interactive_control: None,
                tool_approval: None,
                live_progress: None,
                subagent_control: None,
                cli_process_tracker: Some(tracker),
            },
            |_| {},
        )
        .await;
        let _ = cancel_task.await;
        let _ = std::fs::remove_dir_all(&dir);

        let Err(err) = res else {
            panic!("cancelled turn must return error");
        };
        assert_eq!(err.code, "turn_cancelled");
        assert_eq!(
            kept.lock().expect("lock kept").as_slice(),
            &["preserved leader answer".to_string()],
            "last successful leader answer must be kept on cancel"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn one_shot_cancel_without_emitted_usage_leaves_usage_none() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("af-cancel-silent-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let ready = dir.join("ready");
        let script = dir.join("fake-claude-silent.sh");
        let body = format!(
            "#!/bin/sh\ntrap 'exit 0' TERM\ntouch \"{}\"\nwhile true; do sleep 1; done\n",
            ready.display()
        );
        std::fs::write(&script, body).expect("write script");
        let mut perms = std::fs::metadata(&script).expect("meta").permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&script, perms).expect("chmod");

        let cli = test_cli_for_script(script, dir.clone());
        let spec = empty_process_spec();
        let usage_sink = Arc::new(std::sync::Mutex::new(None));
        let (cancel_tx, cancel_rx) = tokio::sync::oneshot::channel::<()>();
        let ready_poll = ready.clone();
        let cancel_task = tokio::spawn(async move {
            for _ in 0..200 {
                if ready_poll.exists() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
            let _ = cancel_tx.send(());
        });

        let res = run_one_shot_with_evidence_and_approval(
            &cli,
            &spec,
            StreamDialect::ClaudeStreamJson,
            StartupTimeout::Standard,
            TurnHandles {
                provider_label: "claude",
                disabled_providers: &[],
                heartbeat_interval: Duration::from_secs(5),
                usage_sink: Some(Arc::clone(&usage_sink)),
                file_sink: None,
                activity_sink: None,
                launch_gate: None,
                cancel_rx: Some(cancel_rx),
            },
            OneShotControlOptions {
                evidence_sink: None,
                interactive_control: None,
                tool_approval: None,
                live_progress: None,
                subagent_control: None,
                cli_process_tracker: None,
            },
            |_| {},
        )
        .await;
        let _ = cancel_task.await;
        let _ = std::fs::remove_dir_all(&dir);

        let Err(err) = res else {
            panic!("cancelled silent turn must return error");
        };
        assert_eq!(err.code, "turn_cancelled");
        assert!(
            err.usage.is_none(),
            "silent cancel must not fabricate usage"
        );
        assert!(
            usage_sink.lock().expect("lock sink").is_none(),
            "sink must stay None when no usage was emitted"
        );
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn one_shot_killed_after_claude_assistant_usage_preserves_usage() {
        use std::os::unix::fs::PermissionsExt;

        let dir = std::env::temp_dir().join(format!("af-kill-usage-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let script = dir.join("fake-claude-kill.sh");
        let body = "#!/bin/sh\nprintf '%s\\n' '{\"type\":\"assistant\",\"message\":{\"id\":\"m-kill\",\"model\":\"claude-sonnet-4-6\",\"usage\":{\"input_tokens\":4400,\"output_tokens\":20}}}'\nexit 137\n";
        std::fs::write(&script, body).expect("write script");
        let mut perms = std::fs::metadata(&script).expect("meta").permissions();
        perms.set_mode(0o755);
        std::fs::set_permissions(&script, perms).expect("chmod");

        let cli = test_cli_for_script(script, dir.clone());
        let spec = empty_process_spec();
        let usage_sink = Arc::new(std::sync::Mutex::new(None));
        let res = run_one_shot_with_evidence_and_approval(
            &cli,
            &spec,
            StreamDialect::ClaudeStreamJson,
            StartupTimeout::Standard,
            TurnHandles {
                provider_label: "claude",
                disabled_providers: &[],
                heartbeat_interval: Duration::from_secs(5),
                usage_sink: Some(Arc::clone(&usage_sink)),
                file_sink: None,
                activity_sink: None,
                launch_gate: None,
                cancel_rx: None,
            },
            OneShotControlOptions {
                evidence_sink: None,
                interactive_control: None,
                tool_approval: None,
                live_progress: None,
                subagent_control: None,
                cli_process_tracker: None,
            },
            |_| {},
        )
        .await;
        let _ = std::fs::remove_dir_all(&dir);

        let Err(err) = res else {
            panic!("non-zero exit must return error");
        };
        let err_usage = err
            .usage
            .as_deref()
            .expect("error must preserve assistant usage");
        assert_eq!(err_usage.input_tokens, 4400);
        assert_eq!(err_usage.output_tokens, 20);
        assert!(err_usage.usage_observed);
        let sink_usage = usage_sink
            .lock()
            .expect("lock sink")
            .clone()
            .expect("sink must preserve assistant usage");
        assert_eq!(sink_usage.input_tokens, 4400);
        assert_eq!(sink_usage.output_tokens, 20);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_missing_final_answer_names_the_provider_that_ran() {
        let dir = std::env::temp_dir();
        let res = run_one_shot_with_evidence(
            &test_cli_for_script(PathBuf::from("/usr/bin/true"), dir),
            &empty_process_spec(),
            StreamDialect::ClaudeStreamJson,
            StartupTimeout::Standard,
            TurnHandles {
                provider_label: SupportedProvider::Grok.id(),
                disabled_providers: &[],
                heartbeat_interval: Duration::from_secs(5),
                usage_sink: None,
                file_sink: None,
                activity_sink: None,
                launch_gate: None,
                cancel_rx: None,
            },
            None,
            |_| {},
        )
        .await;
        let Err(err) = res else {
            panic!("a silent run has no answer");
        };
        assert_eq!(err.code, "cli_missing_result");
        assert!(err.message.starts_with("Grok"), "{}", err.message);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn first_output_bypasses_stdout_throttle_window() {
        use std::os::unix::fs::PermissionsExt;

        let dir =
            std::env::temp_dir().join(format!("af-first-output-bypass-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("temp dir");
        let bin = dir.join("fake-fast-output");
        let script = r#"#!/bin/sh
sleep 0.02
printf '%s\n' '{"type":"thread.started","thread_id":"th-fast-1"}'
sleep 0.25
printf '%s\n' '{"type":"turn.completed","usage":{"input_tokens":10,"output_tokens":5}}'
"#;
        std::fs::write(&bin, script).expect("write fake cli");
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755))
            .expect("chmod fake cli");

        let cli = test_cli_for_script(bin, dir.clone());
        let spec = empty_process_spec();
        let started = std::time::Instant::now();
        let mut first_output_at: Option<std::time::Duration> = None;
        let mut signals = Vec::new();
        let res = run_one_shot_with_evidence_and_approval(
            &cli,
            &spec,
            StreamDialect::CodexJsonl,
            StartupTimeout::Standard,
            TurnHandles {
                provider_label: "codex",
                disabled_providers: &[],
                heartbeat_interval: Duration::from_secs(5),
                usage_sink: None,
                file_sink: None,
                activity_sink: None,
                launch_gate: None,
                cancel_rx: None,
            },
            OneShotControlOptions {
                evidence_sink: None,
                interactive_control: None,
                tool_approval: None,
                live_progress: None,
                subagent_control: None,
                cli_process_tracker: None,
            },
            |signal| {
                signals.push(signal);
                if signal.has_output && first_output_at.is_none() {
                    first_output_at = Some(started.elapsed());
                }
            },
        )
        .await;
        let _ = std::fs::remove_dir_all(&dir);

        if let Err(err) = res {
            panic!("unexpected error: {} ({})", err.code, err.message);
        }
        assert!(signals.iter().any(|s| s.has_output && !s.heartbeat));
        let first_elapsed = first_output_at.expect("first output signal must fire");
        assert!(
            first_elapsed < Duration::from_millis(500),
            "expected immediate first output inside throttle window, got {first_elapsed:?}"
        );
    }

    #[test]
    fn resolve_account_env_for_spec_applies_custom_profile_dir_and_isolated_extra_env() {
        let data_dir = Path::new("/tmp/af-resolve-env");
        let agy_env = resolve_account_env_for_spec(
            SupportedProvider::Agy.descriptor().account_env,
            data_dir,
            Some("profiles/agy-1"),
        );
        assert_eq!(
            agy_env.get("AGY_HOME").map(String::as_str),
            Some("/tmp/af-resolve-env/profiles/agy-1")
        );
        assert_eq!(
            agy_env
                .get(crate::agy_account::AGY_CLI_FORCE_FILE_TOKEN_STORAGE_ENV)
                .map(String::as_str),
            Some("1")
        );

        let claude_env = resolve_account_env_for_spec(
            SupportedProvider::Claude.descriptor().account_env,
            data_dir,
            Some("profiles/claude-1"),
        );
        assert_eq!(
            claude_env.get("CLAUDE_CONFIG_DIR").map(String::as_str),
            Some("/tmp/af-resolve-env/profiles/claude-1")
        );
        assert!(!claude_env.contains_key(crate::agy_account::AGY_CLI_FORCE_FILE_TOKEN_STORAGE_ENV));

        let custom_spec = AccountEnvSpec {
            catalog_env_prefixes: &["FOURTH_"],
            profile_dir: crate::providers::ProfileDirEnv::Custom("FOURTH_CLI_HOME"),
            isolated_extra_env: &[("FOURTH_CLI_FILE_TOKENS", "1")],
            subscription_env_removals: &[],
            isolated_only_subscription_removals: &[],
            subscription_guard: crate::providers::SubscriptionGuard::Off,
            api_key: ApiKeyEnv {
                api_key_var: "FOURTH_API_KEY",
                base_url_var: None,
                clear_vars_without_endpoint: &[],
                always_clear_vars: &[],
            },
        };
        let custom_env =
            resolve_account_env_for_spec(custom_spec, data_dir, Some("/var/profiles/fourth-2"));
        assert_eq!(
            custom_env.get("FOURTH_CLI_HOME").map(String::as_str),
            Some("/var/profiles/fourth-2")
        );
        assert_eq!(
            custom_env.get("FOURTH_CLI_FILE_TOKENS").map(String::as_str),
            Some("1")
        );
        assert!(resolve_account_env_for_spec(custom_spec, data_dir, None).is_empty());
    }

    #[test]
    fn service_tier_token_rejects_leading_dash_and_allows_safe_ids() {
        assert!(!is_safe_service_tier_token(""));
        assert!(!is_safe_service_tier_token("-fast"));
        assert!(!is_safe_service_tier_token("--help"));
        assert!(!is_safe_service_tier_token("_fast"));
        assert!(!is_safe_service_tier_token("standard"));
        assert!(!is_safe_service_tier_token("default"));
        assert!(is_safe_service_tier_token("fast"));
        assert!(is_safe_service_tier_token("ultra_fast-2"));
        assert!(is_safe_service_tier_token("1x"));
        assert_eq!(normalize_service_tier_id("--help"), None);
        assert_eq!(
            normalize_service_tier_id("priority").as_deref(),
            Some("fast")
        );
    }
}
