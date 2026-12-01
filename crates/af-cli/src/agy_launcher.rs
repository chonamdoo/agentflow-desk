use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{ChildStderr, ChildStdin, ChildStdout, Command};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use af_boundary::judge::{Ctx, judge_command, judge_paths};
use af_host::agy_acp::{
    AcpUsage, PermissionDecision, StreamCommandEvidence, ToolCallMapping, build_acp_env_from_pairs,
    ensure_spawn_enabled, evaluate_permission, extract_session_id, initialize_request,
    is_auth_or_trust_method, is_unsupported_client_method, map_tool_call_update,
    method_refused_response, parse_permission_request, parse_prompt_usage, permission_response,
    session_cancel_notification, session_new_request, session_prompt_request, validate_acp_argv,
};
use af_sandbox::{
    Backend, Profile, SpawnedPgrp, spawn_confined_pgrp_piped, spawn_pgrp_piped,
    terminate_pgrp_quiescent,
};
use serde_json::{Map, Value};

const MAX_LINE_BYTES: usize = 1024 * 1024;
const MAX_TOTAL_BYTES: usize = 16 * 1024 * 1024;
const MAX_STDERR_BYTES: usize = 256 * 1024;

const INIT_REQUEST_ID: u64 = 1;
const SESSION_NEW_REQUEST_ID: u64 = 2;
const PROMPT_REQUEST_ID: u64 = 3;

const WRITE_OR_EDIT_TOOLS: [&str; 6] = [
    "write_file",
    "edit_file",
    "write_to_file",
    "replace_file_content",
    "multi_replace_file_content",
    "delete_file",
];

const PATH_TOOLS: [&str; 11] = [
    "write_file",
    "edit_file",
    "read_file",
    "write_to_file",
    "replace_file_content",
    "multi_replace_file_content",
    "delete_file",
    "view_file",
    "list_dir",
    "find_by_name",
    "grep_search",
];

const PATH_ARG_KEYS: [&str; 11] = [
    "Path",
    "path",
    "TargetFile",
    "target_file",
    "AbsolutePath",
    "absolute_path",
    "FilePath",
    "file_path",
    "SearchDirectory",
    "DirectoryPath",
    "SearchPath",
];

#[derive(Clone, Debug)]
pub struct AcpSandboxConfig {
    pub backend: Backend,
    pub profile: Profile,
    pub protected_parents: Vec<PathBuf>,
}

#[derive(Clone, Debug)]
pub struct AcpSessionConfig {
    pub argv: Vec<String>,
    pub cwd: PathBuf,
    pub caller_home: PathBuf,
    pub path_env: String,
    pub caller_env: Vec<(String, String)>,
    pub kit_version: String,
    pub render_text: String,
    pub timeout: Duration,
    pub cancel_grace: Duration,
    pub sandbox: Option<AcpSandboxConfig>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PermissionEvent {
    pub tool_name: String,
    pub decision: PermissionDecision,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AcpExitKind {
    Completed,
    TurnEnd,
    AuthOrTrustRefused { method: String },
    ProtocolError { detail: String },
    TimedOut,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AcpSessionOutcome {
    pub session_id: Option<String>,
    pub exit_kind: AcpExitKind,
    pub usage: AcpUsage,
    pub evidence: Vec<StreamCommandEvidence>,
    pub dropped_secret_count: usize,
    pub permissions: Vec<PermissionEvent>,
    pub quiescent: bool,
}

enum LineEvent {
    Line(String),
    Oversized,
    Eof,
    IoError(String),
}

enum LineRead {
    Line,
    Eof,
    Oversized,
}

struct SessionState {
    session_id: Option<String>,
    usage: AcpUsage,
    evidence: Vec<StreamCommandEvidence>,
    dropped_secret_count: usize,
    permissions: Vec<PermissionEvent>,
}

impl SessionState {
    fn new() -> Self {
        Self {
            session_id: None,
            usage: AcpUsage::default(),
            evidence: Vec::new(),
            dropped_secret_count: 0,
            permissions: Vec::new(),
        }
    }

    fn into_outcome(self, exit_kind: AcpExitKind, quiescent: bool) -> AcpSessionOutcome {
        AcpSessionOutcome {
            session_id: self.session_id,
            exit_kind,
            usage: self.usage,
            evidence: self.evidence,
            dropped_secret_count: self.dropped_secret_count,
            permissions: self.permissions,
            quiescent,
        }
    }
}

struct PeerIo {
    spawned: SpawnedPgrp,
    stdin: Option<ChildStdin>,
    stdout_rx: Receiver<LineEvent>,
    stdout_thread: Option<JoinHandle<()>>,
    stderr_thread: Option<JoinHandle<()>>,
}

impl PeerIo {
    fn send_json(&mut self, value: &Value) -> Result<(), String> {
        let Some(stdin) = self.stdin.as_mut() else {
            return Err("ACP peer stdin already closed".to_owned());
        };
        let encoded = serde_json::to_string(value).map_err(|e| e.to_string())?;
        stdin
            .write_all(encoded.as_bytes())
            .and_then(|()| stdin.write_all(b"\n"))
            .and_then(|()| stdin.flush())
            .map_err(|e| format!("ACP peer stdin write failed: {e}"))
    }

    fn recv_line(&self, deadline: Instant) -> Result<LineEvent, RecvTimeoutError> {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(RecvTimeoutError::Timeout);
        }
        self.stdout_rx.recv_timeout(remaining)
    }

    fn shutdown(
        mut self,
        session_id: Option<&str>,
        send_cancel: bool,
        config: &AcpSessionConfig,
    ) -> bool {
        if send_cancel && let Some(sid) = session_id {
            let _ = self.send_json(&session_cancel_notification(sid));
        }
        drop(self.stdin.take());
        let deadline = Instant::now() + config.cancel_grace;
        let quiescent = matches!(
            terminate_pgrp_quiescent(&mut self.spawned, Some(&config.cwd), deadline),
            Ok(true)
        );
        if quiescent {
            if let Some(handle) = self.stdout_thread.take() {
                let _ = handle.join();
            }
            if let Some(handle) = self.stderr_thread.take() {
                let _ = handle.join();
            }
        }
        quiescent
    }
}

struct SessionDriver<'a> {
    peer: PeerIo,
    config: &'a AcpSessionConfig,
    boundary: &'a Ctx<'a>,
    state: SessionState,
    deadline: Instant,
}

impl<'a> SessionDriver<'a> {
    fn run(mut self) -> AcpSessionOutcome {
        let exit_kind = self.drive();
        let send_cancel = !matches!(exit_kind, AcpExitKind::Completed);
        let quiescent =
            self.peer
                .shutdown(self.state.session_id.as_deref(), send_cancel, self.config);
        self.state.into_outcome(exit_kind, quiescent)
    }

    fn drive(&mut self) -> AcpExitKind {
        let init = initialize_request(INIT_REQUEST_ID, &self.config.kit_version);
        if let Err(detail) = self.peer.send_json(&init) {
            return AcpExitKind::ProtocolError { detail };
        }
        if let Err(exit) = self.wait_for_response(INIT_REQUEST_ID) {
            return exit;
        }

        let new_req = match session_new_request(SESSION_NEW_REQUEST_ID, &self.config.cwd) {
            Ok(req) => req,
            Err(err) => {
                return AcpExitKind::ProtocolError {
                    detail: err.to_owned(),
                };
            }
        };
        if let Err(detail) = self.peer.send_json(&new_req) {
            return AcpExitKind::ProtocolError { detail };
        }
        let session_result = match self.wait_for_response(SESSION_NEW_REQUEST_ID) {
            Ok(res) => res,
            Err(exit) => return exit,
        };
        let Some(sid) = extract_session_id(&session_result) else {
            return AcpExitKind::ProtocolError {
                detail: "session/new response missing sessionId".to_owned(),
            };
        };
        self.state.session_id = Some(sid.clone());

        let prompt = session_prompt_request(PROMPT_REQUEST_ID, &sid, &self.config.render_text);
        if let Err(detail) = self.peer.send_json(&prompt) {
            return AcpExitKind::ProtocolError { detail };
        }
        match self.wait_for_response(PROMPT_REQUEST_ID) {
            Ok(result) => {
                self.state.usage = parse_prompt_usage(&result);
                AcpExitKind::Completed
            }
            Err(exit) => exit,
        }
    }

    fn wait_for_response(&mut self, expected_id: u64) -> Result<Value, AcpExitKind> {
        loop {
            let msg = self.next_json_message()?;
            if let Some(method) = msg.get("method").and_then(Value::as_str) {
                self.handle_peer_message(method, &msg)?;
                continue;
            }
            if msg.get("id").and_then(Value::as_u64) != Some(expected_id) {
                continue;
            }
            if let Some(err) = msg.get("error") {
                return Err(AcpExitKind::ProtocolError {
                    detail: format!("ACP peer returned error: {err}"),
                });
            }
            return Ok(msg.get("result").cloned().unwrap_or(Value::Null));
        }
    }

    fn next_json_message(&self) -> Result<Value, AcpExitKind> {
        match self.peer.recv_line(self.deadline) {
            Ok(LineEvent::Line(raw)) => {
                serde_json::from_str::<Value>(&raw).map_err(|err| AcpExitKind::ProtocolError {
                    detail: format!("invalid JSON-RPC line: {err}"),
                })
            }
            Ok(LineEvent::Oversized) => Err(AcpExitKind::ProtocolError {
                detail: "ACP peer stdout exceeded byte limit".to_owned(),
            }),
            Ok(LineEvent::Eof) => Err(AcpExitKind::ProtocolError {
                detail: "ACP peer closed stdout before response".to_owned(),
            }),
            Ok(LineEvent::IoError(detail)) => Err(AcpExitKind::ProtocolError { detail }),
            Err(RecvTimeoutError::Timeout) => Err(AcpExitKind::TimedOut),
            Err(RecvTimeoutError::Disconnected) => Err(AcpExitKind::ProtocolError {
                detail: "ACP stdout reader disconnected".to_owned(),
            }),
        }
    }

    fn handle_peer_message(&mut self, method: &str, msg: &Value) -> Result<(), AcpExitKind> {
        let params = msg.get("params").unwrap_or(&Value::Null);
        if method == "session/update" {
            match map_tool_call_update(params) {
                ToolCallMapping::Recorded(ev) => self.state.evidence.push(ev),
                ToolCallMapping::DroppedSecret => self.state.dropped_secret_count += 1,
                ToolCallMapping::NotCommand => {}
            }
            return Ok(());
        }
        let Some(id) = msg.get("id") else {
            return Ok(());
        };
        if is_auth_or_trust_method(method) {
            let _ = self.peer.send_json(&method_refused_response(
                id,
                "interactive authentication or workspace trust is refused in managed ACP mode",
            ));
            return Err(AcpExitKind::AuthOrTrustRefused {
                method: method.to_owned(),
            });
        }
        if is_unsupported_client_method(method) {
            let _ = self.peer.send_json(&method_refused_response(
                id,
                "client capability not enabled in managed ACP mode",
            ));
            return Ok(());
        }
        self.handle_permission_request(id, params)
    }

    fn handle_permission_request(&mut self, id: &Value, params: &Value) -> Result<(), AcpExitKind> {
        let Some(req) = parse_permission_request(params) else {
            let _ = self.peer.send_json(&permission_response(
                id,
                &PermissionDecision::Cancelled {
                    reason: "malformed_permission_request",
                },
            ));
            return Err(AcpExitKind::ProtocolError {
                detail: "malformed session/request_permission payload".to_owned(),
            });
        };
        let decision = evaluate_permission(&req, |tool, args| {
            boundary_blocks(self.boundary, tool, args)
        });
        let response = permission_response(id, &decision);
        let is_turn_end = matches!(decision, PermissionDecision::TurnEnd);
        self.state.permissions.push(PermissionEvent {
            tool_name: req.tool_name,
            decision,
        });
        if let Err(detail) = self.peer.send_json(&response) {
            return Err(AcpExitKind::ProtocolError { detail });
        }
        if is_turn_end {
            return Err(AcpExitKind::TurnEnd);
        }
        Ok(())
    }
}

pub fn launch_managed(
    config: &AcpSessionConfig,
    boundary: &Ctx<'_>,
) -> Result<AcpSessionOutcome, String> {
    ensure_spawn_enabled().map_err(str::to_owned)?;
    run_acp_session(config, boundary)
}

pub fn run_acp_session(
    config: &AcpSessionConfig,
    boundary: &Ctx<'_>,
) -> Result<AcpSessionOutcome, String> {
    validate_acp_argv(&config.argv).map_err(str::to_owned)?;
    if !config.cwd.is_absolute() {
        return Err("ACP session cwd must be absolute".to_owned());
    }
    let env = build_acp_env_from_pairs(&config.path_env, &config.caller_home, &config.caller_env)
        .map_err(str::to_owned)?;
    let peer = spawn_peer(config, &env)?;
    let driver = SessionDriver {
        peer,
        config,
        boundary,
        state: SessionState::new(),
        deadline: Instant::now() + config.timeout,
    };
    Ok(driver.run())
}

fn spawn_peer(config: &AcpSessionConfig, env: &[(String, String)]) -> Result<PeerIo, String> {
    let os_argv: Vec<OsString> = config.argv.iter().map(OsString::from).collect();
    let mut spawned = match &config.sandbox {
        Some(sb) => {
            spawn_confined_pgrp_piped(sb.backend, &sb.profile, &sb.protected_parents, &os_argv)
                .map_err(|e| format!("ACP confined spawn failed: {e}"))?
        }
        None => {
            let Some((program, rest)) = os_argv.split_first() else {
                return Err("empty ACP argv".to_owned());
            };
            let mut cmd = Command::new(program);
            cmd.args(rest)
                .current_dir(&config.cwd)
                .env_clear()
                .envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
            spawn_pgrp_piped(cmd).map_err(|e| format!("ACP piped spawn failed: {e}"))?
        }
    };
    let stdin = spawned
        .child
        .stdin
        .take()
        .ok_or_else(|| "ACP peer missing stdin pipe".to_owned())?;
    let stdout = spawned
        .child
        .stdout
        .take()
        .ok_or_else(|| "ACP peer missing stdout pipe".to_owned())?;
    let stderr = spawned.child.stderr.take();
    let (tx, stdout_rx) = mpsc::channel();
    let stdout_thread = Some(thread::spawn(move || read_bounded_lines(stdout, tx)));
    let stderr_thread = stderr.map(|err| thread::spawn(move || drain_bounded_stderr(err)));
    Ok(PeerIo {
        spawned,
        stdin: Some(stdin),
        stdout_rx,
        stdout_thread,
        stderr_thread,
    })
}

fn read_bounded_lines(stdout: ChildStdout, tx: mpsc::Sender<LineEvent>) {
    let mut reader = BufReader::new(stdout);
    let mut total_bytes: usize = 0;
    loop {
        let mut buf = Vec::new();
        match read_capped_line(&mut reader, &mut buf, MAX_LINE_BYTES) {
            Ok(LineRead::Eof) => {
                let _ = tx.send(LineEvent::Eof);
                return;
            }
            Ok(LineRead::Oversized) => {
                let _ = tx.send(LineEvent::Oversized);
                return;
            }
            Ok(LineRead::Line) => {
                total_bytes = total_bytes.saturating_add(buf.len());
                if total_bytes > MAX_TOTAL_BYTES {
                    let _ = tx.send(LineEvent::Oversized);
                    return;
                }
                while matches!(buf.last(), Some(b'\n' | b'\r')) {
                    buf.pop();
                }
                if buf.is_empty() {
                    continue;
                }
                match String::from_utf8(buf) {
                    Ok(line) => {
                        if tx.send(LineEvent::Line(line)).is_err() {
                            return;
                        }
                    }
                    Err(err) => {
                        let _ = tx.send(LineEvent::IoError(format!("non-UTF-8 ACP line: {err}")));
                        return;
                    }
                }
            }
            Err(err) => {
                let _ = tx.send(LineEvent::IoError(err.to_string()));
                return;
            }
        }
    }
}

fn read_capped_line<R: BufRead>(
    reader: &mut R,
    out: &mut Vec<u8>,
    cap: usize,
) -> std::io::Result<LineRead> {
    loop {
        let chunk = reader.fill_buf()?;
        if chunk.is_empty() {
            return Ok(if out.is_empty() {
                LineRead::Eof
            } else {
                LineRead::Line
            });
        }
        if let Some(pos) = chunk.iter().position(|b| *b == b'\n') {
            let take = pos + 1;
            if out.len().saturating_add(take) > cap {
                return Ok(LineRead::Oversized);
            }
            out.extend_from_slice(&chunk[..take]);
            reader.consume(take);
            return Ok(LineRead::Line);
        }
        let len = chunk.len();
        if out.len().saturating_add(len) > cap {
            return Ok(LineRead::Oversized);
        }
        out.extend_from_slice(chunk);
        reader.consume(len);
    }
}

fn drain_bounded_stderr(stderr: ChildStderr) {
    let mut limited = stderr.take(MAX_STDERR_BYTES as u64);
    let mut sink = [0u8; 4096];
    while let Ok(n) = limited.read(&mut sink) {
        if n == 0 {
            break;
        }
    }
}

pub fn boundary_blocks(ctx: &Ctx<'_>, tool_name: &str, args: &Map<String, Value>) -> bool {
    if tool_name == "run_command" {
        let Some(command) = args
            .get("CommandLine")
            .or_else(|| args.get("command"))
            .and_then(Value::as_str)
            .filter(|s| !s.trim().is_empty())
        else {
            return true;
        };
        return judge_command(ctx, command).is_some();
    }
    if !PATH_TOOLS.contains(&tool_name) {
        return false;
    }
    let paths = extract_paths(args);
    if paths.is_empty() {
        return WRITE_OR_EDIT_TOOLS.contains(&tool_name);
    }
    judge_paths(ctx, &paths).is_some()
}

fn extract_paths(args: &Map<String, Value>) -> Vec<String> {
    let mut out = Vec::new();
    for key in PATH_ARG_KEYS {
        if let Some(val) = args.get(key).and_then(Value::as_str)
            && !val.is_empty()
        {
            out.push(val.to_owned());
        }
    }
    for array_key in ["Paths", "paths"] {
        if let Some(items) = args.get(array_key).and_then(Value::as_array) {
            for item in items {
                if let Some(val) = item.as_str()
                    && !val.is_empty()
                {
                    out.push(val.to_owned());
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use af_boundary::judge::{Mode, Protected};
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;

    fn make_temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "af-agy-acp-test-{label}-{}-{}",
            std::process::id(),
            crate::diag::monotonic_ns()
        ));
        fs::create_dir_all(&dir).expect("create temp test dir");
        dir
    }

    fn write_peer_script(dir: &Path, name: &str, python_body: &str) -> PathBuf {
        let script = dir.join(name);
        let content = format!("#!/usr/bin/env python3\n{python_body}");
        fs::write(&script, content).expect("write mock peer");
        let mut perms = fs::metadata(&script).expect("stat script").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&script, perms).expect("chmod script");
        script
    }

    fn test_boundary<'a>(
        leader: &Path,
        ws: &Path,
        controller: &Path,
        home: &Path,
        launcher: &'a dyn Fn(&str, Option<&Path>) -> bool,
    ) -> Ctx<'a> {
        Ctx {
            mode: Mode::Bound {
                run: "019c0000-0000-7000-8000-000000000001".to_owned(),
                ws_name: "int-test".to_owned(),
                ws: ws.to_path_buf(),
            },
            own: Some(ws.to_path_buf()),
            own_runtime: None,
            controller: vec![controller.to_path_buf()],
            protected: vec![Protected {
                root: leader.to_path_buf(),
                what: "the leader checkout".to_owned(),
            }],
            active: vec![],
            cwd: Some(ws.to_path_buf()),
            home: Some(home.to_path_buf()),
            cdpath: false,
            launcher,
        }
    }

    fn base_config(script: &Path, ws: &Path, home: &Path) -> AcpSessionConfig {
        let path_env = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".to_owned());
        AcpSessionConfig {
            argv: vec![script.display().to_string(), "acp".to_owned()],
            cwd: ws.to_path_buf(),
            caller_home: home.to_path_buf(),
            path_env,
            caller_env: vec![
                ("CLAUDECODE".into(), "1".into()),
                ("CODEX_THREAD_ID".into(), "t-parent".into()),
                ("AF_HOST_SESSION".into(), "s-parent".into()),
                (
                    "DBUS_SESSION_BUS_ADDRESS".into(),
                    "unix:path=/tmp/dbus".into(),
                ),
            ],
            kit_version: "2.0.0-alpha.2".to_owned(),
            render_text: "FULL RENDER PAYLOAD".to_owned(),
            timeout: Duration::from_secs(10),
            cancel_grace: Duration::from_secs(5),
            sandbox: None,
        }
    }

    #[test]
    fn launch_managed_rejects_while_spawn_gate_is_false() {
        let root = make_temp_dir("gate-off");
        let leader = root.join("leader");
        let ws = root.join("ws");
        let controller = root.join("ctrl");
        let home = root.join("home");
        for d in [&leader, &ws, &controller, &home] {
            fs::create_dir_all(d).unwrap();
        }
        let no_launcher = |_: &str, _: Option<&Path>| false;
        let ctx = test_boundary(&leader, &ws, &controller, &home, &no_launcher);
        let cfg = base_config(&root.join("fake-agy"), &ws, &home);
        let err = launch_managed(&cfg, &ctx).expect_err("spawn gate must reject");
        assert!(err.contains("AGY_SPAWN_ENABLED=false"), "{err}");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn acp_session_enforces_handshake_two_rule_boundary_fixed_rejections_secrets_and_usage() {
        let root = make_temp_dir("full-flow");
        let leader = root.join("leader");
        let ws = root.join("ws");
        let controller = root.join("ctrl");
        let home = root.join("home");
        for d in [&leader, &ws, &controller, &home] {
            fs::create_dir_all(d).unwrap();
        }
        let leader_file = leader.join("README.md");
        let ws_file = ws.join("ok.txt");
        let peer_script = write_peer_script(
            &root,
            "fake_agy_peer.py",
            &format!(
                r#"
import json, os, sys

def send(obj):
    sys.stdout.write(json.dumps(obj) + "\n")
    sys.stdout.flush()

def recv():
    line = sys.stdin.readline()
    if not line:
        sys.exit(0)
    return json.loads(line)

assert "CLAUDECODE" not in os.environ
assert "CODEX_THREAD_ID" not in os.environ
assert "AF_HOST_SESSION" not in os.environ
assert "DBUS_SESSION_BUS_ADDRESS" not in os.environ
assert os.environ.get("AGY_CLI_DISABLE_AUTO_UPDATE") == "true"

init = recv()
assert init["method"] == "initialize"
assert init["params"]["protocolVersion"] == 1
assert init["params"]["clientCapabilities"] == {{"fs": {{"readTextFile": False, "writeTextFile": False}}, "terminal": False}}
assert "elicitation" not in init["params"]["clientCapabilities"]
assert init["params"]["clientInfo"]["name"] == "agentflow"
send({{"jsonrpc": "2.0", "id": init["id"], "result": {{"protocolVersion": 1}}}})

sn = recv()
assert sn["method"] == "session/new"
assert sn["params"]["mcpServers"] == []
assert "_meta" not in sn["params"]
send({{"jsonrpc": "2.0", "id": sn["id"], "result": {{"sessionId": "agy-sess-late-01"}}}})

prompt = recv()
assert prompt["method"] == "session/prompt"
assert prompt["params"]["sessionId"] == "agy-sess-late-01"
assert prompt["params"]["prompt"] == [{{"type": "text", "text": "FULL RENDER PAYLOAD"}}]

full_opts = [
    {{"optionId": "always", "kind": "allow_always"}},
    {{"optionId": "once", "kind": "allow_once"}},
    {{"optionId": "reject", "kind": "reject_once"}},
]
no_once_opts = [
    {{"optionId": "always", "kind": "allow_always"}},
    {{"optionId": "reject", "kind": "reject_once"}},
]

cases = [
    (10, "write_file", {{"Path": {leader_file:?}}}, full_opts, "reject"),
    (11, "write_file", {{"Path": {ws_file:?}}}, full_opts, "once"),
    (12, "run_command", {{"CommandLine": "rm -rf " + {leader:?}}}, full_opts, "reject"),
    (13, "run_command", {{"CommandLine": "echo ok"}}, full_opts, "once"),
    (14, "run_command", {{"CommandLine": "echo ok", "BypassSandbox": True}}, full_opts, "reject"),
    (15, "schedule", {{}}, full_opts, "reject"),
    (16, "manage_task", {{}}, full_opts, "reject"),
    (17, "invoke_subagent", {{"Subagents": [{{"Workspace": "/tmp/other"}}]}}, full_opts, "reject"),
    (18, "run_command", {{"CommandLine": "echo safe"}}, no_once_opts, "reject"),
]

for req_id, tool, args, opts, expected_opt in cases:
    send({{
        "jsonrpc": "2.0",
        "id": req_id,
        "method": "session/request_permission",
        "params": {{"toolCall": {{"name": tool, "rawInput": args}}, "options": opts}},
    }})
    ans = recv()
    assert ans["id"] == req_id
    assert ans["result"]["outcome"] == {{"outcome": "selected", "optionId": expected_opt}}, (req_id, ans)

send({{"jsonrpc": "2.0", "id": 19, "method": "terminal/create", "params": {{}}}})
term_ans = recv()
assert term_ans["id"] == 19 and "error" in term_ans

send({{
    "jsonrpc": "2.0",
    "method": "session/update",
    "params": {{
        "sessionUpdate": "tool_call_update",
        "name": "run_command",
        "rawInput": {{"CommandLine": "cargo test --locked"}},
        "rawOutput": {{"exitCode": 0, "stdout": "ok"}},
    }},
}})
send({{
    "jsonrpc": "2.0",
    "method": "session/update",
    "params": {{
        "sessionUpdate": "tool_call_update",
        "name": "run_command",
        "rawInput": {{"CommandLine": "printenv"}},
        "rawOutput": "AIzaSyD12345678901234567890123456789012",
    }},
}})

send({{
    "jsonrpc": "2.0",
    "id": prompt["id"],
    "result": {{
        "stopReason": "end_turn",
        "model": "gemini-3-pro",
        "usage": {{
            "inputTokens": 120,
            "outputTokens": 45,
            "thoughtTokens": 30,
            "cachedReadTokens": 10,
            "cachedWriteTokens": 5,
        }},
    }},
}})
"#,
                leader_file = leader_file.display().to_string(),
                ws_file = ws_file.display().to_string(),
                leader = leader.display().to_string(),
            ),
        );

        let no_launcher = |_: &str, _: Option<&Path>| false;
        let ctx = test_boundary(&leader, &ws, &controller, &home, &no_launcher);
        let cfg = base_config(&peer_script, &ws, &home);
        let outcome = run_acp_session(&cfg, &ctx).expect("session runs");

        assert_eq!(outcome.session_id.as_deref(), Some("agy-sess-late-01"));
        assert_eq!(outcome.exit_kind, AcpExitKind::Completed);
        assert!(outcome.quiescent);
        assert_eq!(outcome.permissions.len(), 9);
        assert_eq!(outcome.evidence.len(), 1);
        assert_eq!(outcome.evidence[0].command, "cargo test --locked");
        assert_eq!(outcome.evidence[0].exit_code, Some(0));
        assert_eq!(outcome.dropped_secret_count, 1);
        assert_eq!(outcome.usage.input_tokens, Some(120));
        assert_eq!(outcome.usage.output_tokens, Some(45));
        assert_eq!(outcome.usage.thought_tokens_unmapped, Some(30));
        assert_eq!(outcome.usage.cached_read_tokens, Some(10));
        assert_eq!(outcome.usage.cached_write_tokens_unmapped, Some(5));
        assert_eq!(
            outcome.usage.model_observed.as_deref(),
            Some("gemini-3-pro")
        );
        assert_eq!(outcome.usage.usd, None);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn ask_question_ends_turn_cleanly_and_auth_or_trust_is_refused() {
        let root = make_temp_dir("turn-end-auth");
        let leader = root.join("leader");
        let ws = root.join("ws");
        let controller = root.join("ctrl");
        let home = root.join("home");
        for d in [&leader, &ws, &controller, &home] {
            fs::create_dir_all(d).unwrap();
        }
        let no_launcher = |_: &str, _: Option<&Path>| false;
        let ctx = test_boundary(&leader, &ws, &controller, &home, &no_launcher);

        let ask_peer = write_peer_script(
            &root,
            "ask_peer.py",
            r#"
import json, sys
def send(o): sys.stdout.write(json.dumps(o) + "\n"); sys.stdout.flush()
def recv(): return json.loads(sys.stdin.readline())
init = recv(); send({"jsonrpc": "2.0", "id": init["id"], "result": {"protocolVersion": 1}})
sn = recv(); send({"jsonrpc": "2.0", "id": sn["id"], "result": {"sessionId": "s-ask"}})
_p = recv()
send({
    "jsonrpc": "2.0",
    "id": 99,
    "method": "session/request_permission",
    "params": {"toolCall": {"name": "ask_question", "rawInput": {}}, "options": [{"optionId": "o1", "kind": "allow_once"}]},
})
ans = recv()
assert ans["result"]["outcome"] == {"outcome": "cancelled"}
"#,
        );
        let ask_outcome =
            run_acp_session(&base_config(&ask_peer, &ws, &home), &ctx).expect("ask session");
        assert_eq!(ask_outcome.exit_kind, AcpExitKind::TurnEnd);
        assert!(ask_outcome.quiescent);

        let auth_peer = write_peer_script(
            &root,
            "auth_peer.py",
            r#"
import json, sys
def send(o): sys.stdout.write(json.dumps(o) + "\n"); sys.stdout.flush()
def recv(): return json.loads(sys.stdin.readline())
init = recv(); send({"jsonrpc": "2.0", "id": init["id"], "result": {"protocolVersion": 1}})
sn = recv(); send({"jsonrpc": "2.0", "id": sn["id"], "result": {"sessionId": "s-auth"}})
_p = recv()
send({"jsonrpc": "2.0", "id": 77, "method": "authenticate", "params": {}})
ans = recv()
assert "error" in ans and ans["id"] == 77
"#,
        );
        let auth_outcome =
            run_acp_session(&base_config(&auth_peer, &ws, &home), &ctx).expect("auth session");
        assert_eq!(
            auth_outcome.exit_kind,
            AcpExitKind::AuthOrTrustRefused {
                method: "authenticate".to_owned()
            }
        );
        assert!(auth_outcome.quiescent);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn timeout_terminates_process_group_and_grandchild_and_never_fakes_quiescence() {
        let root = make_temp_dir("cancel-pgrp");
        let leader = root.join("leader");
        let ws = root.join("ws");
        let controller = root.join("ctrl");
        let home = root.join("home");
        for d in [&leader, &ws, &controller, &home] {
            fs::create_dir_all(d).unwrap();
        }
        let pid_file = root.join("grandchild.pid");
        let peer = write_peer_script(
            &root,
            "sleep_peer.py",
            &format!(
                r#"
import json, subprocess, sys, time
def send(o): sys.stdout.write(json.dumps(o) + "\n"); sys.stdout.flush()
def recv(): return json.loads(sys.stdin.readline())
init = recv(); send({{"jsonrpc": "2.0", "id": init["id"], "result": {{"protocolVersion": 1}}}})
sn = recv(); send({{"jsonrpc": "2.0", "id": sn["id"], "result": {{"sessionId": "s-cancel"}}}})
_p = recv()
child = subprocess.Popen(["/bin/sleep", "30"])
with open({pid_file:?}, "w") as f:
    f.write(str(child.pid))
time.sleep(30)
"#,
                pid_file = pid_file.display().to_string(),
            ),
        );
        let no_launcher = |_: &str, _: Option<&Path>| false;
        let ctx = test_boundary(&leader, &ws, &controller, &home, &no_launcher);
        let mut cfg = base_config(&peer, &ws, &home);
        cfg.timeout = Duration::from_millis(400);
        cfg.cancel_grace = Duration::from_secs(5);
        let outcome = run_acp_session(&cfg, &ctx).expect("timeout session");
        assert_eq!(outcome.exit_kind, AcpExitKind::TimedOut);
        assert!(outcome.quiescent);
        let gc_pid: i32 = fs::read_to_string(&pid_file)
            .expect("grandchild pid recorded")
            .trim()
            .parse()
            .expect("valid pid");
        let gc_alive = rustix::process::Pid::from_raw(gc_pid)
            .is_some_and(|pid| rustix::process::test_kill_process(pid).is_ok());
        assert!(
            !gc_alive,
            "grandchild {gc_pid} must not survive pgrp termination"
        );

        let stubborn_peer = write_peer_script(
            &root,
            "stubborn_peer.py",
            r#"
import json, signal, sys, time
signal.signal(signal.SIGTERM, signal.SIG_IGN)
def send(o): sys.stdout.write(json.dumps(o) + "\n"); sys.stdout.flush()
def recv(): return json.loads(sys.stdin.readline())
init = recv(); send({"jsonrpc": "2.0", "id": init["id"], "result": {"protocolVersion": 1}})
sn = recv(); send({"jsonrpc": "2.0", "id": sn["id"], "result": {"sessionId": "s-stubborn"}})
_p = recv()
time.sleep(0.8)
"#,
        );
        let mut short_cfg = base_config(&stubborn_peer, &ws, &home);
        short_cfg.timeout = Duration::from_millis(400);
        short_cfg.cancel_grace = Duration::from_millis(40);
        let short_outcome = run_acp_session(&short_cfg, &ctx).expect("stubborn session");
        assert_eq!(short_outcome.session_id.as_deref(), Some("s-stubborn"));
        assert_eq!(short_outcome.exit_kind, AcpExitKind::TimedOut);
        assert!(
            !short_outcome.quiescent,
            "must never report quiescent=true while child survives cancel_grace"
        );
        thread::sleep(Duration::from_millis(900));
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn confined_seatbelt_acp_session_runs_handshake_and_blocks_protected_writes() {
        let backend = af_sandbox::probe();
        assert_eq!(backend, af_sandbox::Backend::Seatbelt);
        let root = make_temp_dir("seatbelt-acp");
        let caller_home = root.join("caller-home");
        let gemini = caller_home.join(af_sandbox::protect::AGY_ROOT_DIR);
        let state_base = gemini.join(af_sandbox::protect::AGY_STATE_SUBDIR);
        let config_dir = gemini.join(af_sandbox::protect::AGY_CONFIG_SUBDIR);
        let ws = root.join("ws");
        let scratch = root.join("scratch");
        let provider_home = root.join("prov");
        let leader = root.join("leader");
        let common = root.join("common");
        let runtime = root.join("runtime");
        let kit = root.join("kit");
        let integration = root.join("integration");
        let journal = root.join("journal");
        let peer_dir = root.join("peer");
        for d in [
            &state_base,
            &config_dir,
            &ws,
            &scratch,
            &provider_home,
            &leader,
            &common,
            &runtime,
            &kit,
            &integration,
            &journal,
            &peer_dir,
        ] {
            fs::create_dir_all(d).unwrap();
        }
        let settings = state_base.join(af_sandbox::protect::AGY_SETTINGS_FILE);
        fs::write(&settings, "{}\n").unwrap();
        let script = ws.join("fake_agy_sbpl.sh");
        fs::write(
            &script,
            format!(
                "#!/bin/sh\n\
read -r _init\n\
printf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{{\"protocolVersion\":1}}}}'\n\
read -r _new\n\
printf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"id\":2,\"result\":{{\"sessionId\":\"s-sbpl-1\"}}}}'\n\
read -r _prompt\n\
if (echo bad > '{cfg_file}') 2>/dev/null; then exit 41; fi\n\
if (echo bad > '{settings_file}') 2>/dev/null; then exit 42; fi\n\
echo ok > '{ws_file}' || exit 43\n\
printf '%s\\n' '{{\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{{\"stopReason\":\"end_turn\",\"usage\":{{\"inputTokens\":7,\"outputTokens\":3}}}}}}'\n",
                cfg_file = config_dir.join("evil.json").display(),
                settings_file = settings.display(),
                ws_file = ws.join("allowed.txt").display(),
            ),
        )
        .unwrap();
        let mut perms = fs::metadata(&script).unwrap().permissions();
        perms.set_mode(0o755);
        fs::set_permissions(&script, perms).unwrap();

        let paths = af_sandbox::ManagedWorkerPaths {
            checkout: ws.clone(),
            provider_home: provider_home.clone(),
            scratch: scratch.clone(),
            toolchain_dirs: Vec::new(),
            input_files: Vec::new(),
            protection: af_sandbox::ManagedProtection {
                controller_common: common.clone(),
                controller_runtime: runtime.clone(),
                controller_kit: kit.clone(),
                leader: leader.clone(),
                integration: integration.clone(),
                allocation_journal: journal.clone(),
                peer_provider_homes: vec![peer_dir.clone()],
            },
        };
        let exception = af_sandbox::AgyHomeException {
            caller_home: caller_home.clone(),
            writable_state_dirs: vec![],
        };
        let profile =
            af_sandbox::agy_managed_worker_profile(&paths, &exception, &af_sandbox::system_view())
                .expect("build agy seatbelt profile");
        let no_launcher = |_: &str, _: Option<&Path>| false;
        let ctx = test_boundary(&leader, &ws, &common, &caller_home, &no_launcher);
        let mut cfg = base_config(&script, &ws, &caller_home);
        cfg.sandbox = Some(AcpSandboxConfig {
            backend,
            profile,
            protected_parents: vec![ws.clone(), leader.clone()],
        });
        let outcome = run_acp_session(&cfg, &ctx).expect("confined seatbelt ACP session");
        assert_eq!(outcome.session_id.as_deref(), Some("s-sbpl-1"));
        assert_eq!(outcome.exit_kind, AcpExitKind::Completed);
        assert!(outcome.quiescent);
        assert_eq!(outcome.usage.input_tokens, Some(7));
        assert_eq!(outcome.usage.output_tokens, Some(3));
        assert_eq!(outcome.usage.usd, None);
        assert!(!config_dir.join("evil.json").exists());
        assert_eq!(fs::read_to_string(&settings).unwrap(), "{}\n");
        assert_eq!(fs::read_to_string(ws.join("allowed.txt")).unwrap(), "ok\n");
        let _ = fs::remove_dir_all(&root);
    }
}
