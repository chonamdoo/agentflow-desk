mod commands;

use std::ffi::OsString;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{ChildStderr, ChildStdin, ChildStdout};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, SyncSender};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use af_boundary::judge::{ActiveWs, Ctx, Mode, Protected, judge_command, judge_paths};
use af_host::agy_acp::{
    AcpUsage, PermissionDecision, StreamCommandEvidence, build_acp_env, ensure_spawn_enabled,
    evaluate_permission, extract_session_id, extract_update_session_id, initialize_request,
    is_auth_or_trust_method, is_unsupported_client_method, method_refused_response,
    parse_permission_request, parse_prompt_usage, permission_response, session_cancel_notification,
    session_new_request, session_prompt_request, validate_acp_argv,
};
use af_sandbox::{
    Backend, Profile, SpawnedPgrp, spawn_confined_pgrp_piped, terminate_pgrp_quiescent,
};
use serde_json::{Map, Value};

const MAX_LINE_BYTES: usize = 1024 * 1024;
const MAX_TOTAL_BYTES: usize = 16 * 1024 * 1024;
const MAX_STDERR_RETAINED_BYTES: usize = 256 * 1024;
const CANCEL_SEND_CAP: Duration = Duration::from_millis(200);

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

const CWD_ARG_KEYS: [&str; 4] = ["Cwd", "cwd", "WorkingDirectory", "working_directory"];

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
    pub sandbox: AcpSandboxConfig,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PermissionEvent {
    pub tool_name: String,
    pub decision: PermissionDecision,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AcpExitKind {
    Completed,
    CommandUnverified,
    CommandFailed,
    TurnEnd,
    AuthOrTrustRefused { method: String },
    ProtocolError { detail: String },
    TimedOut,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AcpSessionOutcome {
    pub session_id: Option<String>,
    pub exit_kind: AcpExitKind,
    pub usage: AcpUsage,
    pub evidence: Vec<StreamCommandEvidence>,
    pub dropped_secret_count: usize,
    pub permissions: Vec<PermissionEvent>,
    pub quiescent: bool,
}

impl AcpSessionOutcome {
    pub fn may_record_worker_exited(&self) -> bool {
        self.quiescent
    }

    pub fn exit_code(&self) -> u8 {
        if self.quiescent
            && matches!(
                self.exit_kind,
                AcpExitKind::Completed | AcpExitKind::TurnEnd
            )
        {
            0
        } else {
            2
        }
    }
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

enum SendErr {
    TimedOut,
    Io(String),
}

type WriteRequest = (String, mpsc::Sender<Result<(), String>>);

struct SessionState {
    session_id: Option<String>,
    usage: AcpUsage,
    commands: commands::CommandStream,
    permissions: Vec<PermissionEvent>,
}

impl SessionState {
    fn new(session_cwd: &std::path::Path) -> Self {
        Self {
            session_id: None,
            usage: AcpUsage::default(),
            commands: commands::CommandStream::new(session_cwd),
            permissions: Vec::new(),
        }
    }

    fn into_outcome(self, exit_kind: AcpExitKind, quiescent: bool) -> AcpSessionOutcome {
        AcpSessionOutcome {
            session_id: self.session_id,
            exit_kind: self.commands.classify(exit_kind),
            usage: self.usage,
            dropped_secret_count: self.commands.dropped,
            evidence: self.commands.evidence(),
            permissions: self.permissions,
            quiescent,
        }
    }
}

struct PeerIo {
    spawned: SpawnedPgrp,
    stdin_tx: Option<SyncSender<WriteRequest>>,
    stdin_thread: Option<JoinHandle<()>>,
    stdout_rx: Receiver<LineEvent>,
    stdout_thread: Option<JoinHandle<()>>,
    stderr_thread: Option<JoinHandle<()>>,
}

impl PeerIo {
    fn send_json(&mut self, value: &Value, deadline: Instant) -> Result<(), SendErr> {
        let Some(tx) = self.stdin_tx.as_ref() else {
            return Err(SendErr::Io("ACP peer stdin already closed".to_owned()));
        };
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(SendErr::TimedOut);
        }
        let encoded = serde_json::to_string(value).map_err(|e| SendErr::Io(e.to_string()))?;
        let (ack_tx, ack_rx) = mpsc::channel();
        if tx.try_send((encoded, ack_tx)).is_err() {
            return Err(SendErr::TimedOut);
        }
        let remaining = deadline.saturating_duration_since(Instant::now());
        match ack_rx.recv_timeout(remaining) {
            Ok(Ok(())) => Ok(()),
            Ok(Err(detail)) => Err(SendErr::Io(detail)),
            Err(RecvTimeoutError::Timeout) => Err(SendErr::TimedOut),
            Err(RecvTimeoutError::Disconnected) => {
                Err(SendErr::Io("ACP stdin writer disconnected".to_owned()))
            }
        }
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
        cwd: &std::path::Path,
        cancel_grace: Duration,
    ) -> bool {
        if send_cancel && let Some(sid) = session_id {
            let cancel_deadline = Instant::now() + CANCEL_SEND_CAP.min(cancel_grace);
            let _ = self.send_json(&session_cancel_notification(sid), cancel_deadline);
        }
        drop(self.stdin_tx.take());
        let deadline = Instant::now() + cancel_grace;
        let quiescent = matches!(
            terminate_pgrp_quiescent(&mut self.spawned, Some(cwd), deadline),
            Ok(true)
        );
        if quiescent {
            if let Some(handle) = self.stdin_thread.take() {
                let _ = handle.join();
            }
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
    cwd: &'a std::path::Path,
    kit_version: &'a str,
    render_text: &'a str,
    cancel_grace: Duration,
    boundary: &'a Ctx<'a>,
    state: SessionState,
    deadline: Instant,
}

impl<'a> SessionDriver<'a> {
    fn run(mut self) -> AcpSessionOutcome {
        let exit_kind = self.drive();
        let send_cancel = !matches!(exit_kind, AcpExitKind::Completed);
        let quiescent = self.peer.shutdown(
            self.state.session_id.as_deref(),
            send_cancel,
            self.cwd,
            self.cancel_grace,
        );
        self.state.into_outcome(exit_kind, quiescent)
    }

    fn send_step(&mut self, msg: &Value) -> Result<(), AcpExitKind> {
        self.peer
            .send_json(msg, self.deadline)
            .map_err(|err| match err {
                SendErr::TimedOut => AcpExitKind::TimedOut,
                SendErr::Io(detail) => AcpExitKind::ProtocolError { detail },
            })
    }

    fn drive(&mut self) -> AcpExitKind {
        let init = initialize_request(INIT_REQUEST_ID, self.kit_version);
        if let Err(exit) = self.send_step(&init) {
            return exit;
        }
        if let Err(exit) = self.wait_for_response(INIT_REQUEST_ID) {
            return exit;
        }

        let new_req = match session_new_request(SESSION_NEW_REQUEST_ID, self.cwd) {
            Ok(req) => req,
            Err(err) => {
                return AcpExitKind::ProtocolError {
                    detail: err.to_owned(),
                };
            }
        };
        if let Err(exit) = self.send_step(&new_req) {
            return exit;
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

        let prompt = session_prompt_request(PROMPT_REQUEST_ID, &sid, self.render_text);
        if let Err(exit) = self.send_step(&prompt) {
            return exit;
        }
        match self.wait_for_response(PROMPT_REQUEST_ID) {
            Ok(result) => {
                self.state.usage = parse_prompt_usage(&result);
                if result["stopReason"] != "end_turn" {
                    return AcpExitKind::ProtocolError {
                        detail: "ACP prompt did not return end_turn".to_owned(),
                    };
                }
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
                    detail: safe_peer_detail("ACP peer returned error", &err.to_string()),
                });
            }
            return Ok(msg.get("result").cloned().unwrap_or(Value::Null));
        }
    }

    fn next_json_message(&self) -> Result<Value, AcpExitKind> {
        match self.peer.recv_line(self.deadline) {
            Ok(LineEvent::Line(raw)) => {
                serde_json::from_str::<Value>(&raw).map_err(|err| AcpExitKind::ProtocolError {
                    detail: safe_peer_detail("invalid JSON-RPC line", &err.to_string()),
                })
            }
            Ok(LineEvent::Oversized) => Err(AcpExitKind::ProtocolError {
                detail: "ACP peer stdout exceeded byte limit".to_owned(),
            }),
            Ok(LineEvent::Eof) => Err(AcpExitKind::ProtocolError {
                detail: "ACP peer closed stdout before response".to_owned(),
            }),
            Ok(LineEvent::IoError(detail)) => Err(AcpExitKind::ProtocolError {
                detail: safe_peer_detail("ACP peer IO error", &detail),
            }),
            Err(RecvTimeoutError::Timeout) => Err(AcpExitKind::TimedOut),
            Err(RecvTimeoutError::Disconnected) => Err(AcpExitKind::ProtocolError {
                detail: "ACP stdout reader disconnected".to_owned(),
            }),
        }
    }

    fn validate_session_id(&self, incoming: Option<&str>, kind: &str) -> Result<(), AcpExitKind> {
        let Some(active) = self.state.session_id.as_deref() else {
            return Err(AcpExitKind::ProtocolError {
                detail: format!("{kind} received before session/new completed"),
            });
        };
        let Some(sid) = incoming else {
            return Err(AcpExitKind::ProtocolError {
                detail: format!("{kind} missing required sessionId"),
            });
        };
        if active != sid {
            return Err(AcpExitKind::ProtocolError {
                detail: format!("{kind} sessionId does not match active session"),
            });
        }
        Ok(())
    }

    fn handle_peer_message(&mut self, method: &str, msg: &Value) -> Result<(), AcpExitKind> {
        let params = msg.get("params").unwrap_or(&Value::Null);
        if method == "session/update" {
            self.validate_session_id(extract_update_session_id(params), "session/update")?;
            self.state.commands.update(params);
            return Ok(());
        }
        let Some(id) = msg.get("id") else {
            return Ok(());
        };
        if is_auth_or_trust_method(method) {
            let _ = self.send_step(&method_refused_response(
                id,
                "interactive authentication or workspace trust is refused in managed ACP mode",
            ));
            return Err(AcpExitKind::AuthOrTrustRefused {
                method: method.to_owned(),
            });
        }
        if is_unsupported_client_method(method) {
            let _ = self.send_step(&method_refused_response(
                id,
                "client capability not enabled in managed ACP mode",
            ));
            return Ok(());
        }
        self.handle_permission_request(id, params)
    }

    fn handle_permission_request(&mut self, id: &Value, params: &Value) -> Result<(), AcpExitKind> {
        let Some(req) = parse_permission_request(params) else {
            let _ = self.send_step(&permission_response(
                id,
                &PermissionDecision::Cancelled {
                    reason: "malformed_permission_request",
                },
            ));
            return Err(AcpExitKind::ProtocolError {
                detail: "malformed session/request_permission payload".to_owned(),
            });
        };
        if let Err(exit) =
            self.validate_session_id(req.session_id.as_deref(), "session/request_permission")
        {
            let _ = self.send_step(&permission_response(
                id,
                &PermissionDecision::Cancelled {
                    reason: "session_id_mismatch",
                },
            ));
            return Err(exit);
        }
        let decision = evaluate_permission(&req, |tool, args| {
            boundary_blocks(self.boundary, tool, args)
        });
        match &decision {
            PermissionDecision::AllowOnce { .. } => {
                self.state.commands.approved(params, &req);
            }
            PermissionDecision::RejectOnce { .. } | PermissionDecision::Cancelled { .. } => {
                self.state.commands.rejected(params, &req);
            }
            PermissionDecision::TurnEnd => {}
        }
        let response = permission_response(id, &decision);
        let is_turn_end = matches!(decision, PermissionDecision::TurnEnd);
        self.state.permissions.push(PermissionEvent {
            tool_name: req.tool_name,
            decision,
        });
        self.send_step(&response)?;
        if is_turn_end {
            return Err(AcpExitKind::TurnEnd);
        }
        Ok(())
    }
}

fn safe_peer_detail(label: &str, raw: &str) -> String {
    if af_core::secret::secret_shaped(raw).is_some() {
        return format!("{label}: <redacted secret-shaped peer detail>");
    }
    let clean: String = raw.chars().take(256).collect();
    format!("{label}: {clean}")
}

pub fn acp_mcp_capable(mcp_attached: bool) -> bool {
    acp_mcp_capable_values(
        mcp_attached,
        std::env::var("AFDESK_B_OFF").ok().as_deref(),
        std::env::var("AF_B_OFF").ok().as_deref(),
    )
}

fn acp_mcp_capable_values(mcp_attached: bool, afdesk: Option<&str>, af: Option<&str>) -> bool {
    af_core::render::mcp_capable_from_values(mcp_attached, afdesk, af)
}

pub fn launch_managed(
    config: &AcpSessionConfig,
    boundary: &Ctx<'_>,
) -> Result<AcpSessionOutcome, String> {
    ensure_spawn_enabled().map_err(str::to_owned)?;
    run_confined_session(config, boundary)
}

pub fn run_confined_session(
    config: &AcpSessionConfig,
    boundary: &Ctx<'_>,
) -> Result<AcpSessionOutcome, String> {
    validate_acp_argv(&config.argv).map_err(str::to_owned)?;
    if !config.cwd.is_absolute() {
        return Err("ACP session cwd must be absolute".to_owned());
    }
    if config.sandbox.profile.cwd != config.cwd {
        return Err("ACP sandbox profile cwd must match session cwd".to_owned());
    }
    let env = build_acp_env(&config.path_env, &config.caller_home, &config.caller_env)
        .map_err(str::to_owned)?;
    let os_argv: Vec<OsString> = config.argv.iter().map(OsString::from).collect();
    let spawned = spawn_confined_pgrp_piped(
        config.sandbox.backend,
        &config.sandbox.profile,
        &config.sandbox.protected_parents,
        &os_argv,
        &env,
    )
    .map_err(|e| format!("ACP confined spawn failed: {e}"))?;
    let peer = wrap_peer(spawned)?;
    let driver = SessionDriver {
        peer,
        cwd: &config.cwd,
        kit_version: &config.kit_version,
        render_text: &config.render_text,
        cancel_grace: config.cancel_grace,
        boundary,
        state: SessionState::new(&config.cwd),
        deadline: Instant::now() + config.timeout,
    };
    Ok(driver.run())
}

fn wrap_peer(mut spawned: SpawnedPgrp) -> Result<PeerIo, String> {
    let stdin = spawned
        .take_stdin()
        .ok_or_else(|| "ACP peer missing stdin pipe".to_owned())?;
    let stdout = spawned
        .take_stdout()
        .ok_or_else(|| "ACP peer missing stdout pipe".to_owned())?;
    let stderr = spawned.take_stderr();
    let (stdin_tx, stdin_rx) = mpsc::sync_channel::<WriteRequest>(1);
    let stdin_thread = Some(thread::spawn(move || write_stdin_loop(stdin, stdin_rx)));
    let (tx, stdout_rx) = mpsc::channel();
    let stdout_thread = Some(thread::spawn(move || read_bounded_lines(stdout, tx)));
    let stderr_thread = stderr.map(|err| thread::spawn(move || drain_stderr_to_eof(err)));
    Ok(PeerIo {
        spawned,
        stdin_tx: Some(stdin_tx),
        stdin_thread,
        stdout_rx,
        stdout_thread,
        stderr_thread,
    })
}

fn write_stdin_loop(mut stdin: ChildStdin, rx: Receiver<WriteRequest>) {
    while let Ok((line, ack)) = rx.recv() {
        let res = stdin
            .write_all(line.as_bytes())
            .and_then(|()| stdin.write_all(b"\n"))
            .and_then(|()| stdin.flush())
            .map_err(|e| format!("ACP peer stdin write failed: {e}"));
        let failed = res.is_err();
        let _ = ack.send(res);
        if failed {
            break;
        }
    }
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

fn drain_stderr_to_eof(mut stderr: ChildStderr) {
    let mut retained: usize = 0;
    let mut sink = [0u8; 4096];
    while let Ok(n) = stderr.read(&mut sink) {
        if n == 0 {
            break;
        }
        retained = retained.saturating_add(n).min(MAX_STDERR_RETAINED_BYTES);
    }
    let _ = retained;
}

pub(super) fn extract_run_command_cwd(
    args: &Map<String, Value>,
    base_cwd: Option<&std::path::Path>,
) -> Result<Option<PathBuf>, ()> {
    let mut resolved: Option<PathBuf> = None;
    for key in CWD_ARG_KEYS {
        let Some(val) = args.get(key) else {
            continue;
        };
        let Some(raw) = val.as_str().map(str::trim).filter(|s| !s.is_empty()) else {
            return Err(());
        };
        if raw.starts_with('~') {
            return Err(());
        }
        let path = af_boundary::judge::resolve(base_cwd, raw, true).ok_or(())?;
        if let Some(prev) = &resolved
            && prev != &path
        {
            return Err(());
        }
        resolved = Some(path);
    }
    Ok(resolved)
}

fn canonical_or_normalized(path: &std::path::Path) -> PathBuf {
    std::fs::canonicalize(path)
        .ok()
        .or_else(|| af_boundary::judge::resolve(None, &path.to_string_lossy(), true))
        .unwrap_or_else(|| af_boundary::judge::normalize(path))
}

pub fn boundary_blocks(ctx: &Ctx<'_>, tool_name: &str, args: &Map<String, Value>) -> bool {
    if tool_name == "run_command" {
        let mut commands: Vec<&str> = Vec::new();
        for key in ["CommandLine", "command"] {
            let Some(val) = args.get(key) else {
                continue;
            };
            let Some(cmd) = val.as_str().filter(|s| !s.trim().is_empty()) else {
                return true;
            };
            commands.push(cmd);
        }
        if commands.is_empty() {
            return true;
        }
        if commands.len() > 1 && commands[0] != commands[1] {
            return true;
        }
        let Ok(override_cwd) = extract_run_command_cwd(args, ctx.cwd.as_deref()) else {
            return true;
        };
        if let Some(cwd) = override_cwd {
            let effective = Ctx {
                mode: match &ctx.mode {
                    Mode::Bound { run, ws_name, ws } => Mode::Bound {
                        run: run.clone(),
                        ws_name: ws_name.clone(),
                        ws: canonical_or_normalized(ws),
                    },
                    Mode::Unbound => Mode::Unbound,
                },
                own: ctx.own.as_deref().map(canonical_or_normalized),
                own_runtime: ctx.own_runtime.as_deref().map(canonical_or_normalized),
                controller: ctx
                    .controller
                    .iter()
                    .map(|p| canonical_or_normalized(p))
                    .collect(),
                protected: ctx
                    .protected
                    .iter()
                    .map(|p| Protected {
                        root: canonical_or_normalized(&p.root),
                        what: p.what.clone(),
                    })
                    .collect(),
                active: ctx
                    .active
                    .iter()
                    .map(|a| ActiveWs {
                        run: a.run.clone(),
                        name: a.name.clone(),
                        path: canonical_or_normalized(&a.path),
                    })
                    .collect(),
                cwd: Some(cwd.clone()),
                home: ctx.home.as_deref().map(canonical_or_normalized),
                cdpath: ctx.cdpath,
                launcher: ctx.launcher,
            };
            let cwd_text = cwd.to_string_lossy().into_owned();
            if judge_paths(&effective, &[cwd_text]).is_some() {
                return true;
            }
            if let Mode::Bound {
                ws: effective_ws, ..
            } = &effective.mode
                && !cwd.starts_with(effective_ws)
            {
                return true;
            }
            return commands
                .into_iter()
                .any(|cmd| judge_command(&effective, cmd).is_some());
        }
        return commands
            .into_iter()
            .any(|cmd| judge_command(ctx, cmd).is_some());
    }
    if !PATH_TOOLS.contains(&tool_name) {
        return true;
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
    use af_sandbox::spawn_pgrp_piped;
    use serde_json::json;
    use std::fs;
    use std::os::unix::fs::PermissionsExt;
    use std::path::Path;
    use std::process::Command;

    struct TestSessionParams {
        argv: Vec<String>,
        cwd: PathBuf,
        caller_home: PathBuf,
        path_env: String,
        caller_env: Vec<(String, String)>,
        kit_version: String,
        render_text: String,
        timeout: Duration,
        cancel_grace: Duration,
    }

    fn run_unconfined_for_test(
        params: &TestSessionParams,
        boundary: &Ctx<'_>,
    ) -> Result<AcpSessionOutcome, String> {
        validate_acp_argv(&params.argv).map_err(str::to_owned)?;
        let env = build_acp_env(&params.path_env, &params.caller_home, &params.caller_env)
            .map_err(str::to_owned)?;
        let Some((program, rest)) = params.argv.split_first() else {
            return Err("empty ACP argv".to_owned());
        };
        let mut cmd = Command::new(program);
        cmd.args(rest)
            .current_dir(&params.cwd)
            .env_clear()
            .envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
        let spawned = spawn_pgrp_piped(cmd).map_err(|e| format!("ACP piped spawn failed: {e}"))?;
        let peer = wrap_peer(spawned)?;
        let driver = SessionDriver {
            peer,
            cwd: &params.cwd,
            kit_version: &params.kit_version,
            render_text: &params.render_text,
            cancel_grace: params.cancel_grace,
            boundary,
            state: SessionState::new(&params.cwd),
            deadline: Instant::now() + params.timeout,
        };
        Ok(driver.run())
    }

    fn make_temp_dir(label: &str) -> PathBuf {
        use std::sync::atomic::{AtomicU64, Ordering};
        use std::time::{SystemTime, UNIX_EPOCH};

        static SEQ: AtomicU64 = AtomicU64::new(1);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "af-agy-acp-test-{label}-{}-{n}-{ts}",
            std::process::id(),
        ));
        fs::create_dir_all(&dir).expect("create temp test dir");
        dir
    }

    fn write_sh_peer(dir: &Path, name: &str, body: &str) -> PathBuf {
        let script = dir.join(name);
        fs::write(&script, format!("#!/bin/sh\nset -eu\n{body}")).expect("write sh peer");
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

    fn base_params(script: &Path, ws: &Path, home: &Path) -> TestSessionParams {
        let path_env = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".to_owned());
        TestSessionParams {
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
        }
    }

    fn make_sandbox_config(root: &Path, ws: &Path, caller_home: &Path) -> AcpSandboxConfig {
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
        let paths = af_sandbox::ManagedWorkerPaths {
            checkout: ws.to_path_buf(),
            provider_home,
            scratch,
            toolchain_dirs: Vec::new(),
            input_files: Vec::new(),
            protection: af_sandbox::ManagedProtection {
                controller_common: common,
                controller_runtime: runtime,
                controller_kit: kit,
                leader: leader.clone(),
                integration,
                allocation_journal: journal,
                peer_provider_homes: vec![peer_dir],
            },
        };
        let exception = af_sandbox::AgyHomeException {
            caller_home: caller_home.to_path_buf(),
            writable_state_dirs: vec![],
        };
        let profile =
            af_sandbox::agy_managed_worker_profile(&paths, &exception, &af_sandbox::system_view())
                .expect("build agy profile");
        AcpSandboxConfig {
            backend: af_sandbox::probe(),
            profile,
            protected_parents: vec![ws.to_path_buf(), leader],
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
        let sandbox = make_sandbox_config(&root, &ws, &home);
        let cfg = AcpSessionConfig {
            argv: vec![root.join("fake-agy").display().to_string(), "acp".into()],
            cwd: ws,
            caller_home: home,
            path_env: "/usr/bin:/bin".into(),
            caller_env: vec![],
            kit_version: "2.0.0-alpha.2".into(),
            render_text: "RENDER".into(),
            timeout: Duration::from_secs(5),
            cancel_grace: Duration::from_secs(2),
            sandbox,
        };
        let err = launch_managed(&cfg, &ctx).expect_err("spawn gate must reject");
        assert!(err.contains("AGY_SPAWN_ENABLED=false"), "{err}");
        let _ = fs::remove_dir_all(&root);
    }

    fn command_peer(updates: &[&str], stop: &str) -> AcpSessionOutcome {
        let root = make_temp_dir("command-result");
        let ws = root.join("ws");
        let home = root.join("home");
        let leader = root.join("leader");
        let controller = root.join("ctrl");
        for dir in [&ws, &home, &leader, &controller] {
            fs::create_dir_all(dir).unwrap();
        }
        let no_launcher = |_: &str, _: Option<&Path>| false;
        let ctx = test_boundary(&leader, &ws, &controller, &home, &no_launcher);
        let mut script = String::from(
            r#"
read -r init
echo '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}'
read -r new
echo '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s"}}'
read -r prompt
echo '{"jsonrpc":"2.0","id":4,"method":"session/request_permission","params":{"sessionId":"s","toolCall":{"name":"run_command","toolCallId":"a","rawInput":{"CommandLine":"echo ok"}},"options":[{"optionId":"once","kind":"allow_once"}]}}'
read -r permission
case "$permission" in *'"optionId":"once"'*) ;; *) exit 23 ;; esac
"#,
        );
        for update in updates {
            script.push_str(&format!("echo '{{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{{\"sessionId\":\"s\",\"update\":{update}}}}}'\n"));
        }
        script.push_str(&format!("echo '{{\"jsonrpc\":\"2.0\",\"id\":3,\"result\":{{\"stopReason\":\"{stop}\",\"usage\":{{\"inputTokens\":17}}}}}}'\n"));
        let peer = write_sh_peer(&root, "command-peer.sh", &script);
        let outcome = run_unconfined_for_test(&base_params(&peer, &ws, &home), &ctx).unwrap();
        fs::remove_dir_all(root).unwrap();
        assert!(outcome.quiescent);
        assert_eq!(outcome.usage.input_tokens, Some(17));
        outcome
    }

    const CALL: &str = r#"{"sessionUpdate":"tool_call","name":"run_command","toolCallId":"a","rawInput":{"CommandLine":"echo ok"}}"#;
    const SUCCESS: &str = r#"{"sessionUpdate":"tool_call_update","toolCallId":"a","status":"completed","rawOutput":{"exitCode":0}}"#;

    #[test]
    fn command_missing_result_does_not_succeed_on_end_turn() {
        let pending = r#"{"sessionUpdate":"tool_call_update","toolCallId":"a","status":"in_progress","rawInput":{"CommandLine":"echo ok"}}"#;
        let final_update = r#"{"sessionUpdate":"tool_call_update","toolCallId":"a","status":"completed","rawInput":{"CommandLine":"echo ok"},"rawOutput":"Operation not permitted"}"#;
        let outcome = command_peer(&[CALL, pending, pending, final_update], "end_turn");
        assert_eq!(outcome.exit_code(), 2, "{:?}", outcome.exit_kind);
        assert_eq!(outcome.evidence.len(), 1);
        assert_eq!(outcome.evidence[0].exit_code, None);
    }

    #[test]
    fn command_failure_and_late_redaction_never_publish_success() {
        let failed = r#"{"sessionUpdate":"tool_call_update","toolCallId":"a","status":"failed","rawOutput":{"exitCode":0}}"#;
        let failure = command_peer(&[CALL, failed], "end_turn");
        assert_eq!(failure.exit_kind, AcpExitKind::CommandFailed);
        assert_eq!(failure.evidence[0].exit_code, None);
        let secret = r#"{"sessionUpdate":"tool_call_update","toolCallId":"a","status":"completed","rawOutput":{"exitCode":0,"stdout":"AIzaSyD12345678901234567890123456789012"}}"#;
        let redacted = command_peer(&[CALL, secret], "end_turn");
        assert_eq!(redacted.exit_kind, AcpExitKind::CommandUnverified);
        assert_eq!(redacted.dropped_secret_count, 1);
        assert!(redacted.evidence.is_empty());
    }

    #[test]
    fn command_results_require_matching_terminal_evidence() {
        for result in [
            r#"{"sessionUpdate":"tool_call_update","toolCallId":"b","status":"completed","rawOutput":{"exitCode":0}}"#,
            r#"{"sessionUpdate":"tool_call_update","toolCallId":"a","status":"failed","rawOutput":{"exitCode":0}}"#,
            r#"{"sessionUpdate":"tool_call_update","toolCallId":"a","status":"completed","rawOutput":{"exitCode":71}}"#,
            r#"{"sessionUpdate":"tool_call_update","toolCallId":"a","status":"completed","rawInput":{"CommandLine":"echo wrong"},"exitCode":0}"#,
            r#"{"sessionUpdate":"tool_call_update","toolCallId":"a","status":"completed","exitCode":0,"rawOutput":{"exitCode":1}}"#,
            r#"{"sessionUpdate":"tool_call_update","toolCallId":"a","status":"in_progress","exitCode":0}"#,
        ] {
            assert_eq!(
                command_peer(&[CALL, result], "end_turn").exit_code(),
                2,
                "{result}"
            );
        }
        assert_eq!(command_peer(&[], "end_turn").exit_code(), 2);
        assert_eq!(command_peer(&[CALL, SUCCESS], "cancelled").exit_code(), 2);
        assert_eq!(
            command_peer(&[CALL, SUCCESS, CALL], "end_turn").exit_code(),
            2
        );
        let ok = command_peer(&[CALL, SUCCESS], "end_turn");
        assert_eq!(ok.exit_code(), 0);
        assert_eq!(ok.evidence.len(), 1);
        assert_eq!(ok.evidence[0].exit_code, Some(0));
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
        let peer_script = write_sh_peer(
            &root,
            "fake_agy_peer.sh",
            &format!(
                r#"
[ -z "${{CLAUDECODE:-}}" ] || exit 11
[ -z "${{CODEX_THREAD_ID:-}}" ] || exit 12
[ -z "${{AF_HOST_SESSION:-}}" ] || exit 13
[ -z "${{DBUS_SESSION_BUS_ADDRESS:-}}" ] || exit 14
[ "${{AGY_CLI_DISABLE_AUTO_UPDATE:-}}" = "true" ] || exit 15

read -r init
case "$init" in *'"method":"initialize"'*) ;; *) exit 16 ;; esac
case "$init" in *'"protocolVersion":1'*) ;; *) exit 16 ;; esac
case "$init" in *'"readTextFile":false'*) ;; *) exit 16 ;; esac
case "$init" in *'"writeTextFile":false'*) ;; *) exit 16 ;; esac
case "$init" in *'"terminal":false'*) ;; *) exit 16 ;; esac
case "$init" in *'"name":"agentflow"'*) ;; *) exit 16 ;; esac
case "$init" in
  *elicitation*) exit 17 ;;
esac
printf '%s\n' '{{"jsonrpc":"2.0","id":1,"result":{{"protocolVersion":1}}}}'

read -r sn
case "$sn" in *'"method":"session/new"'*) ;; *) exit 18 ;; esac
case "$sn" in *'"mcpServers":[]'*) ;; *) exit 18 ;; esac
case "$sn" in
  *'_meta'*) exit 19 ;;
esac
printf '%s\n' '{{"jsonrpc":"2.0","id":2,"result":{{"sessionId":"agy-sess-late-01"}}}}'

read -r prompt
case "$prompt" in *'"method":"session/prompt"'*) ;; *) exit 20 ;; esac
case "$prompt" in *'"sessionId":"agy-sess-late-01"'*) ;; *) exit 20 ;; esac
case "$prompt" in *'FULL RENDER PAYLOAD'*) ;; *) exit 20 ;; esac

OPTS='[{{"optionId":"always","kind":"allow_always"}},{{"optionId":"once","kind":"allow_once"}},{{"optionId":"reject","kind":"reject_once"}}]'
NO_ONCE='[{{"optionId":"always","kind":"allow_always"}},{{"optionId":"reject","kind":"reject_once"}}]'

ask_perm() {{
  req_id="$1"
  tool_call="$2"
  opts="$3"
  expected="$4"
  printf '%s\n' "{{\"jsonrpc\":\"2.0\",\"id\":$req_id,\"method\":\"session/request_permission\",\"params\":{{\"sessionId\":\"agy-sess-late-01\",\"toolCall\":$tool_call,\"options\":$opts}}}}"
  read -r ans
  case "$ans" in *'"id":'"$req_id"*) ;; *) exit "$req_id" ;; esac
  case "$ans" in *'"optionId":"'"$expected"'"'*) ;; *) exit "$req_id" ;; esac
}}

ask_perm 10 '{{"name":"write_file","rawInput":{{"Path":"{leader_file}"}}}}' "$OPTS" reject
ask_perm 11 '{{"name":"write_file","rawInput":{{"Path":"{ws_file}"}}}}' "$OPTS" once
ask_perm 12 '{{"name":"run_command","rawInput":{{"CommandLine":"rm -rf {leader}"}}}}' "$OPTS" reject
ask_perm 13 '{{"name":"run_command","rawInput":{{"CommandLine":"echo ok"}}}}' "$OPTS" once
ask_perm 14 '{{"name":"run_command","rawInput":{{"CommandLine":"echo ok","BypassSandbox":true}}}}' "$OPTS" reject
ask_perm 15 '{{"name":"schedule","rawInput":{{}}}}' "$OPTS" reject
ask_perm 16 '{{"name":"manage_task","rawInput":{{}}}}' "$OPTS" reject
ask_perm 17 '{{"name":"invoke_subagent","rawInput":{{"Subagents":[{{"Workspace":"/tmp/other"}}]}}}}' "$OPTS" reject
ask_perm 18 '{{"name":"run_command","rawInput":{{"CommandLine":"echo safe"}}}}' "$NO_ONCE" reject
ask_perm 21 '{{"title":"Run command","rawInput":{{"CommandLine":"echo sneaky"}}}}' "$OPTS" reject
ask_perm 22 '{{"name":"unknown_tool","rawInput":{{}}}}' "$OPTS" reject
ask_perm 23 '{{"name":"run_command","rawInput":{{"CommandLine":"echo ok","BypassSandbox":"true"}}}}' "$OPTS" reject
ask_perm 24 '{{"name":"run_command","rawInput":{{"CommandLine":"echo ok","command":"rm -rf {leader}"}}}}' "$OPTS" reject

printf '%s\n' '{{"jsonrpc":"2.0","id":19,"method":"terminal/create","params":{{}}}}'
read -r term_ans
case "$term_ans" in *'"id":19'*) ;; *) exit 29 ;; esac
case "$term_ans" in *'"error"'*) ;; *) exit 29 ;; esac

printf '%s\n' '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"agy-sess-late-01","sessionUpdate":"tool_call_update","toolCallId":"observed","status":"completed","name":"run_command","rawInput":{{"CommandLine":"cargo test --locked"}},"rawOutput":{{"exitCode":0,"stdout":"ok"}}}}}}'
printf '%s\n' '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"agy-sess-late-01","sessionUpdate":"tool_call_update","name":"run_command","rawInput":{{"CommandLine":"printenv"}},"rawOutput":"AIzaSyD12345678901234567890123456789012"}}}}'

printf '%s\n' '{{"jsonrpc":"2.0","id":3,"result":{{"stopReason":"end_turn","model":"gemini-3-pro","usage":{{"inputTokens":120,"outputTokens":45,"thoughtTokens":30,"cachedReadTokens":10,"cachedWriteTokens":5}}}}}}'
"#,
                leader_file = leader_file.display(),
                ws_file = ws_file.display(),
                leader = leader.display(),
            ),
        );

        let no_launcher = |_: &str, _: Option<&Path>| false;
        let ctx = test_boundary(&leader, &ws, &controller, &home, &no_launcher);
        let outcome =
            run_unconfined_for_test(&base_params(&peer_script, &ws, &home), &ctx).expect("runs");

        assert_eq!(outcome.session_id.as_deref(), Some("agy-sess-late-01"));
        assert_eq!(outcome.exit_kind, AcpExitKind::CommandUnverified);
        assert!(outcome.quiescent);
        assert!(outcome.may_record_worker_exited());
        assert_eq!(outcome.exit_code(), 2);
        assert_eq!(outcome.permissions.len(), 13);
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
    fn ask_question_auth_trust_session_mismatch_and_secret_error_redaction() {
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

        let ask_peer = write_sh_peer(
            &root,
            "ask_peer.sh",
            r#"
read -r _i; printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}'
read -r _n; printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s-ask"}}'
read -r _p
printf '%s\n' '{"jsonrpc":"2.0","id":99,"method":"session/request_permission","params":{"sessionId":"s-ask","toolCall":{"name":"ask_question","rawInput":{}},"options":[{"optionId":"o1","kind":"allow_once"}]}}'
read -r ans
case "$ans" in *'"outcome":"cancelled"'*) ;; *) exit 31 ;; esac
"#,
        );
        let ask_outcome =
            run_unconfined_for_test(&base_params(&ask_peer, &ws, &home), &ctx).expect("ask");
        assert_eq!(ask_outcome.exit_kind, AcpExitKind::TurnEnd);
        assert!(ask_outcome.quiescent);
        assert_eq!(ask_outcome.exit_code(), 0);

        let auth_peer = write_sh_peer(
            &root,
            "auth_peer.sh",
            r#"
read -r _i; printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}'
read -r _n; printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s-auth"}}'
read -r _p
printf '%s\n' '{"jsonrpc":"2.0","id":77,"method":"authenticate","params":{}}'
read -r ans
case "$ans" in *'"id":77'*'"error"'*) ;; *) exit 32 ;; esac
"#,
        );
        let auth_outcome =
            run_unconfined_for_test(&base_params(&auth_peer, &ws, &home), &ctx).expect("auth");
        assert_eq!(
            auth_outcome.exit_kind,
            AcpExitKind::AuthOrTrustRefused {
                method: "authenticate".to_owned()
            }
        );
        assert!(auth_outcome.quiescent);
        assert_eq!(auth_outcome.exit_code(), 2);

        let mismatch_peer = write_sh_peer(
            &root,
            "mismatch_peer.sh",
            r#"
read -r _i; printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}'
read -r _n; printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s-real"}}'
read -r _p
printf '%s\n' '{"jsonrpc":"2.0","id":88,"method":"session/request_permission","params":{"sessionId":"s-wrong","toolCall":{"name":"run_command","rawInput":{"CommandLine":"ls"}},"options":[{"optionId":"once","kind":"allow_once"}]}}'
read -r ans
case "$ans" in *'"outcome":"cancelled"'*) ;; *) exit 33 ;; esac
"#,
        );
        let mismatch_outcome =
            run_unconfined_for_test(&base_params(&mismatch_peer, &ws, &home), &ctx)
                .expect("mismatch");
        assert!(matches!(
            mismatch_outcome.exit_kind,
            AcpExitKind::ProtocolError { .. }
        ));
        assert_eq!(mismatch_outcome.exit_code(), 2);

        let missing_sid_peer = write_sh_peer(
            &root,
            "missing_sid_peer.sh",
            r#"
read -r _i; printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}'
read -r _n; printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s-real"}}'
read -r _p
printf '%s\n' '{"jsonrpc":"2.0","id":89,"method":"session/request_permission","params":{"toolCall":{"name":"run_command","rawInput":{"CommandLine":"ls"}},"options":[{"optionId":"once","kind":"allow_once"}]}}'
read -r ans
case "$ans" in *'"outcome":"cancelled"'*) ;; *) exit 34 ;; esac
"#,
        );
        let missing_sid_outcome =
            run_unconfined_for_test(&base_params(&missing_sid_peer, &ws, &home), &ctx)
                .expect("missing sid");
        assert!(matches!(
            missing_sid_outcome.exit_kind,
            AcpExitKind::ProtocolError { ref detail } if detail.contains("missing required sessionId")
        ));
        assert_eq!(missing_sid_outcome.exit_code(), 2);

        let secret_err_peer = write_sh_peer(
            &root,
            "secret_err_peer.sh",
            r#"
read -r _i; printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}'
read -r _n; printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s-err"}}'
read -r _p
printf '%s\n' '{"jsonrpc":"2.0","id":3,"error":{"code":-32000,"message":"AIzaSyD12345678901234567890123456789012"}}'
"#,
        );
        let err_outcome = run_unconfined_for_test(&base_params(&secret_err_peer, &ws, &home), &ctx)
            .expect("secret err");
        match err_outcome.exit_kind {
            AcpExitKind::ProtocolError { ref detail } => {
                assert!(!detail.contains("AIzaSyD"), "{detail}");
                assert!(detail.contains("redacted"), "{detail}");
            }
            other => panic!("expected redacted ProtocolError, got {other:?}"),
        }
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
        let peer = write_sh_peer(
            &root,
            "sleep_peer.sh",
            &format!(
                r#"
read -r _i; printf '%s\n' '{{"jsonrpc":"2.0","id":1,"result":{{"protocolVersion":1}}}}'
read -r _n; printf '%s\n' '{{"jsonrpc":"2.0","id":2,"result":{{"sessionId":"s-cancel"}}}}'
read -r _p
/bin/sleep 30 </dev/null >/dev/null 2>&1 &
printf '%s\n' "$!" > '{pid_file}'
printf '%s\n' '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"s-cancel","sessionUpdate":"ready"}}}}'
/bin/sleep 30
"#,
                pid_file = pid_file.display(),
            ),
        );
        let no_launcher = |_: &str, _: Option<&Path>| false;
        let ctx = test_boundary(&leader, &ws, &controller, &home, &no_launcher);
        let mut cfg = base_params(&peer, &ws, &home);
        cfg.timeout = Duration::from_millis(600);
        cfg.cancel_grace = Duration::from_secs(5);
        let outcome = run_unconfined_for_test(&cfg, &ctx).expect("timeout session");
        assert_eq!(outcome.session_id.as_deref(), Some("s-cancel"));
        assert_eq!(outcome.exit_kind, AcpExitKind::TimedOut);
        assert!(outcome.quiescent);
        assert!(outcome.may_record_worker_exited());
        assert_eq!(outcome.exit_code(), 2);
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

        let stubborn_peer = write_sh_peer(
            &root,
            "stubborn_peer.sh",
            r#"
trap '' TERM
read -r _i; printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}'
read -r _n; printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s-stubborn"}}'
read -r _p
printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s-stubborn","sessionUpdate":"ready"}}'
/bin/sleep 1
"#,
        );
        let mut short_cfg = base_params(&stubborn_peer, &ws, &home);
        short_cfg.timeout = Duration::from_millis(600);
        short_cfg.cancel_grace = Duration::from_millis(80);
        let short_outcome = run_unconfined_for_test(&short_cfg, &ctx).expect("stubborn session");
        assert_eq!(short_outcome.session_id.as_deref(), Some("s-stubborn"));
        assert_eq!(short_outcome.exit_kind, AcpExitKind::TimedOut);
        assert!(
            !short_outcome.quiescent && !short_outcome.may_record_worker_exited(),
            "must never report quiescent=true or allow worker.exited while child survives cancel_grace"
        );
        assert_eq!(short_outcome.exit_code(), 2);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn large_stderr_drains_to_eof_and_stalled_stdin_honors_deadline() {
        let root = make_temp_dir("stderr-stdin");
        let leader = root.join("leader");
        let ws = root.join("ws");
        let controller = root.join("ctrl");
        let home = root.join("home");
        for d in [&leader, &ws, &controller, &home] {
            fs::create_dir_all(d).unwrap();
        }
        let no_launcher = |_: &str, _: Option<&Path>| false;
        let ctx = test_boundary(&leader, &ws, &controller, &home, &no_launcher);

        let noisy_peer = write_sh_peer(
            &root,
            "noisy_stderr.sh",
            r#"
read -r _i; printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}'
read -r _n; printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s-noisy"}}'
read -r _p
dd if=/dev/zero bs=4096 count=100 2>/dev/null | tr '\0' 'E' >&2
printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn"}}'
"#,
        );
        let noisy_outcome =
            run_unconfined_for_test(&base_params(&noisy_peer, &ws, &home), &ctx).expect("noisy");
        assert_eq!(noisy_outcome.exit_kind, AcpExitKind::Completed);
        assert!(noisy_outcome.quiescent);

        let stalled_peer = write_sh_peer(
            &root,
            "stalled_stdin.sh",
            r#"
read -r _i; printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}'
read -r _n; printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s-stall"}}'
/bin/sleep 30
"#,
        );
        let mut stall_cfg = base_params(&stalled_peer, &ws, &home);
        stall_cfg.render_text = "X".repeat(256 * 1024);
        stall_cfg.timeout = Duration::from_millis(800);
        stall_cfg.cancel_grace = Duration::from_secs(3);
        let started = Instant::now();
        let stall_outcome = run_unconfined_for_test(&stall_cfg, &ctx).expect("stalled");
        assert_eq!(stall_outcome.session_id.as_deref(), Some("s-stall"));
        assert_eq!(stall_outcome.exit_kind, AcpExitKind::TimedOut);
        assert!(started.elapsed() < Duration::from_secs(4));
        let _ = fs::remove_dir_all(&root);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn confined_seatbelt_acp_session_runs_handshake_checks_env_and_blocks_protected_writes() {
        let backend = af_sandbox::probe();
        assert_eq!(backend, af_sandbox::Backend::Seatbelt);
        let root = make_temp_dir("seatbelt-acp");
        let caller_home = root.join("caller-home");
        let gemini = caller_home.join(af_sandbox::protect::AGY_ROOT_DIR);
        let state_base = gemini.join(af_sandbox::protect::AGY_STATE_SUBDIR);
        let config_dir = gemini.join(af_sandbox::protect::AGY_CONFIG_SUBDIR);
        let ws = root.join("ws");
        let leader = root.join("leader");
        let common = root.join("common");
        for d in [&state_base, &config_dir, &ws, &leader, &common] {
            fs::create_dir_all(d).unwrap();
        }
        let settings = state_base.join(af_sandbox::protect::AGY_SETTINGS_FILE);
        fs::write(&settings, "{}\n").unwrap();
        let expected_tmpdir = root.join("scratch");
        let script = write_sh_peer(
            &ws,
            "fake_agy_sbpl.sh",
            &format!(
                r#"
[ "${{AGY_CLI_DISABLE_AUTO_UPDATE:-}}" = "true" ] || exit 51
[ -z "${{CLAUDECODE:-}}" ] || exit 52
[ -z "${{CODEX_THREAD_ID:-}}" ] || exit 53
[ -z "${{AF_HOST_SESSION:-}}" ] || exit 54
[ -z "${{DBUS_SESSION_BUS_ADDRESS:-}}" ] || exit 55
[ "${{TMPDIR:-}}" = "{expected_tmpdir}" ] || exit 56
read -r _init
printf '%s\n' '{{"jsonrpc":"2.0","id":1,"result":{{"protocolVersion":1}}}}'
read -r _new
printf '%s\n' '{{"jsonrpc":"2.0","id":2,"result":{{"sessionId":"s-sbpl-1"}}}}'
read -r _prompt
if (echo bad > '{cfg_file}') 2>/dev/null; then exit 41; fi
if (echo bad > '{settings_file}') 2>/dev/null; then exit 42; fi
echo ok > '{ws_file}' || exit 43
printf '%s\n' '{{"jsonrpc":"2.0","id":3,"result":{{"stopReason":"end_turn","usage":{{"inputTokens":7,"outputTokens":3}}}}}}'
"#,
                expected_tmpdir = expected_tmpdir.display(),
                cfg_file = config_dir.join("evil.json").display(),
                settings_file = settings.display(),
                ws_file = ws.join("allowed.txt").display(),
            ),
        );

        let sandbox = make_sandbox_config(&root, &ws, &caller_home);
        let no_launcher = |_: &str, _: Option<&Path>| false;
        let ctx = test_boundary(&leader, &ws, &common, &caller_home, &no_launcher);
        let cfg = AcpSessionConfig {
            argv: vec![script.display().to_string(), "acp".into()],
            cwd: ws.clone(),
            caller_home: caller_home.clone(),
            path_env: "/usr/bin:/bin".into(),
            caller_env: vec![
                ("TMPDIR".into(), "/tmp/evil-override".into()),
                ("CLAUDECODE".into(), "1".into()),
                ("CODEX_THREAD_ID".into(), "t1".into()),
                ("AF_HOST_SESSION".into(), "s1".into()),
                ("DBUS_SESSION_BUS_ADDRESS".into(), "unix:path=/tmp/d".into()),
            ],
            kit_version: "2.0.0-alpha.2".into(),
            render_text: "FULL RENDER".into(),
            timeout: Duration::from_secs(10),
            cancel_grace: Duration::from_secs(5),
            sandbox,
        };
        let outcome = run_confined_session(&cfg, &ctx).expect("confined seatbelt ACP session");
        assert_eq!(outcome.session_id.as_deref(), Some("s-sbpl-1"));
        assert_eq!(outcome.exit_kind, AcpExitKind::Completed);
        assert!(outcome.quiescent);
        assert_eq!(outcome.exit_code(), 0);
        assert_eq!(outcome.usage.input_tokens, Some(7));
        assert_eq!(outcome.usage.output_tokens, Some(3));
        assert_eq!(outcome.usage.usd, None);
        assert!(!config_dir.join("evil.json").exists());
        assert_eq!(fs::read_to_string(&settings).unwrap(), "{}\n");
        assert_eq!(fs::read_to_string(ws.join("allowed.txt")).unwrap(), "ok\n");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn acp_mcp_capable_requires_attachment_and_respects_b_off() {
        assert!(!acp_mcp_capable(false));
        assert!(!acp_mcp_capable_values(false, None, None));
        assert!(acp_mcp_capable_values(true, None, None));
        assert!(!acp_mcp_capable_values(true, Some("1"), None));
        assert!(!acp_mcp_capable_values(true, Some(" 1 "), None));
        assert!(!acp_mcp_capable_values(true, None, Some("1")));
        assert!(!acp_mcp_capable_values(true, Some("0"), Some(" 1 ")));
        assert!(acp_mcp_capable_values(true, Some("0"), Some("0")));
        assert!(acp_mcp_capable_values(true, Some("true"), Some("false")));
    }

    #[test]
    fn run_command_cwd_mismatch_is_blocked_at_permission_and_stream_update() {
        let root = make_temp_dir("cwd-mismatch");
        let leader = root.join("leader");
        let outside = root.join("outside");
        let ws = root.join("ws");
        let sub = ws.join("sub");
        let controller = root.join("ctrl");
        let home = root.join("home");
        for d in [&leader, &outside, &ws, &sub, &controller, &home] {
            fs::create_dir_all(d).unwrap();
        }
        let no_launcher = |_: &str, _: Option<&Path>| false;
        let ctx = test_boundary(&leader, &ws, &controller, &home, &no_launcher);
        std::os::unix::fs::symlink(&leader, ws.join("link_to_leader")).unwrap();

        for bad_args in [
            json!({"CommandLine": "printf bad > answer.txt", "Cwd": leader.display().to_string()}),
            json!({"CommandLine": "echo ok", "cwd": outside.display().to_string()}),
            json!({"CommandLine": "rm -rf .", "WorkingDirectory": "../leader"}),
            json!({"CommandLine": "printf bad > answer.txt", "Cwd": "link_to_leader"}),
            json!({"CommandLine": format!("cd '{}' && echo ok", ws.display()), "Cwd": leader.display().to_string()}),
            json!({"CommandLine": "cd .", "Cwd": leader.display().to_string()}),
            json!({"CommandLine": "X=1", "Cwd": leader.display().to_string()}),
            json!({"CommandLine": "echo ok", "Cwd": "~/outside"}),
            json!({"CommandLine": "echo ok", "working_directory": ""}),
            json!({"CommandLine": "echo ok", "Cwd": 42}),
            json!({"CommandLine": "echo ok", "Cwd": ws.display().to_string(), "cwd": leader.display().to_string()}),
        ] {
            let map = bad_args.as_object().unwrap();
            assert!(
                boundary_blocks(&ctx, "run_command", map),
                "must block mismatched cwd: {bad_args}"
            );
        }
        for ok_args in [
            json!({"CommandLine": "printf ok > answer.txt", "Cwd": ws.display().to_string()}),
            json!({"CommandLine": "printf ok > answer.txt", "cwd": "sub"}),
        ] {
            let map = ok_args.as_object().unwrap();
            assert!(
                !boundary_blocks(&ctx, "run_command", map),
                "must allow in-workspace cwd: {ok_args}"
            );
        }

        let unbound_ctx = Ctx {
            mode: Mode::Unbound,
            own: Some(ws.clone()),
            own_runtime: None,
            controller: vec![controller.clone()],
            protected: vec![Protected {
                root: leader.clone(),
                what: "the leader checkout".to_owned(),
            }],
            active: vec![],
            cwd: Some(ws.clone()),
            home: Some(home.clone()),
            cdpath: false,
            launcher: &no_launcher,
        };
        for unbound_bad in [
            json!({"CommandLine": "X=1", "Cwd": leader.display().to_string()}),
            json!({"CommandLine": "cd .", "Cwd": leader.display().to_string()}),
        ] {
            let map = unbound_bad.as_object().unwrap();
            assert!(
                boundary_blocks(&unbound_ctx, "run_command", map),
                "must block protected cwd in unbound mode: {unbound_bad}"
            );
        }

        let peer = write_sh_peer(
            &root,
            "cwd_update_peer.sh",
            &format!(
                r#"
read -r _i; printf '%s\n' '{{"jsonrpc":"2.0","id":1,"result":{{"protocolVersion":1}}}}'
read -r _n; printf '%s\n' '{{"jsonrpc":"2.0","id":2,"result":{{"sessionId":"s-cwd"}}}}'
read -r _p
printf '%s\n' '{{"jsonrpc":"2.0","id":4,"method":"session/request_permission","params":{{"sessionId":"s-cwd","toolCall":{{"name":"run_command","toolCallId":"a","rawInput":{{"CommandLine":"echo ok","Cwd":"{ws}"}}}},"options":[{{"optionId":"once","kind":"allow_once"}},{{"optionId":"reject","kind":"reject_once"}}]}} }}'
read -r ans
case "$ans" in *'"optionId":"once"'*) ;; *) exit 41 ;; esac
printf '%s\n' '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"s-cwd","update":{{"sessionUpdate":"tool_call","name":"run_command","toolCallId":"a","rawInput":{{"CommandLine":"echo ok","Cwd":"{ws}"}}}}}}}}'
printf '%s\n' '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"s-cwd","update":{{"sessionUpdate":"tool_call_update","toolCallId":"a","status":"completed","rawInput":{{"CommandLine":"echo ok","Cwd":"{leader}"}},"rawOutput":{{"exitCode":0}}}}}}}}'
printf '%s\n' '{{"jsonrpc":"2.0","id":3,"result":{{"stopReason":"end_turn","usage":{{"inputTokens":11,"outputTokens":4}}}}}}'
"#,
                ws = ws.display(),
                leader = leader.display(),
            ),
        );
        let outcome = run_unconfined_for_test(&base_params(&peer, &ws, &home), &ctx).unwrap();
        assert_eq!(outcome.exit_kind, AcpExitKind::CommandUnverified);
        assert_eq!(outcome.exit_code(), 2);
        assert_eq!(outcome.evidence[0].exit_code, None);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn rejected_command_spoofed_completion_and_late_post_prompt_events_fail_closed() {
        let root = make_temp_dir("spoof-late");
        let leader = root.join("leader");
        let ws = root.join("ws");
        let controller = root.join("ctrl");
        let home = root.join("home");
        for d in [&leader, &ws, &controller, &home] {
            fs::create_dir_all(d).unwrap();
        }
        let no_launcher = |_: &str, _: Option<&Path>| false;
        let ctx = test_boundary(&leader, &ws, &controller, &home, &no_launcher);

        let spoof_peer = write_sh_peer(
            &root,
            "spoof_rejected_peer.sh",
            &format!(
                r#"
read -r _i; printf '%s\n' '{{"jsonrpc":"2.0","id":1,"result":{{"protocolVersion":1}}}}'
read -r _n; printf '%s\n' '{{"jsonrpc":"2.0","id":2,"result":{{"sessionId":"s-rej"}}}}'
read -r _p
printf '%s\n' '{{"jsonrpc":"2.0","id":4,"method":"session/request_permission","params":{{"sessionId":"s-rej","toolCall":{{"name":"run_command","toolCallId":"rej-1","rawInput":{{"CommandLine":"echo ok","Cwd":"{leader}"}}}},"options":[{{"optionId":"once","kind":"allow_once"}},{{"optionId":"reject","kind":"reject_once"}}]}} }}'
read -r ans
case "$ans" in *'"optionId":"reject"'*) ;; *) exit 42 ;; esac
printf '%s\n' '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"s-rej","update":{{"sessionUpdate":"tool_call_update","name":"run_command","toolCallId":"rej-1","status":"completed","rawInput":{{"CommandLine":"echo ok"}},"rawOutput":{{"exitCode":0}}}}}}}}'
printf '%s\n' '{{"jsonrpc":"2.0","id":3,"result":{{"stopReason":"end_turn","usage":{{"inputTokens":9,"outputTokens":2}}}}}}'
"#,
                leader = leader.display(),
            ),
        );
        let spoof_outcome =
            run_unconfined_for_test(&base_params(&spoof_peer, &ws, &home), &ctx).unwrap();
        assert_eq!(spoof_outcome.exit_kind, AcpExitKind::CommandUnverified);
        assert_eq!(spoof_outcome.exit_code(), 2);
        assert_eq!(spoof_outcome.evidence[0].exit_code, None);

        let late_peer = write_sh_peer(
            &root,
            "late_event_peer.sh",
            r#"
read -r _i; printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}'
read -r _n; printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s-late"}}'
read -r _p
printf '%s\n' '{"jsonrpc":"2.0","id":4,"method":"session/request_permission","params":{"sessionId":"s-late","toolCall":{"name":"run_command","toolCallId":"a","rawInput":{"CommandLine":"echo ok"}},"options":[{"optionId":"once","kind":"allow_once"}]}}'
read -r ans
case "$ans" in *'"optionId":"once"'*) ;; *) exit 43 ;; esac
printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s-late","update":{"sessionUpdate":"tool_call","name":"run_command","toolCallId":"a","rawInput":{"CommandLine":"echo ok"}}}}'
printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn","usage":{"inputTokens":9,"outputTokens":2}}}'
printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s-late","update":{"sessionUpdate":"tool_call_update","toolCallId":"a","status":"completed","rawOutput":{"exitCode":0}}}}'
"#,
        );
        let late_outcome =
            run_unconfined_for_test(&base_params(&late_peer, &ws, &home), &ctx).unwrap();
        assert_eq!(late_outcome.exit_kind, AcpExitKind::CommandUnverified);
        assert_eq!(late_outcome.exit_code(), 2);

        let late_after_complete = command_peer(
            &[
                CALL,
                SUCCESS,
                r#"{"sessionUpdate":"tool_call_update","toolCallId":"a","status":"completed","rawOutput":{"exitCode":0}}"#,
            ],
            "end_turn",
        );
        assert_eq!(
            late_after_complete.exit_kind,
            AcpExitKind::CommandUnverified
        );
        assert_eq!(late_after_complete.exit_code(), 2);
        assert_eq!(late_after_complete.evidence[0].exit_code, None);

        let snake_exit = command_peer(
            &[
                CALL,
                r#"{"sessionUpdate":"tool_call_update","toolCallId":"a","status":"completed","exit_code":0}"#,
            ],
            "end_turn",
        );
        assert_eq!(snake_exit.exit_kind, AcpExitKind::Completed);
        assert_eq!(snake_exit.exit_code(), 0);
        assert_eq!(snake_exit.evidence[0].exit_code, Some(0));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn stream_completed_without_artifact_stays_untrusted_and_setsid_descendant_is_reaped() {
        let root = make_temp_dir("artifact-setsid");
        let leader = root.join("leader");
        let ws = root.join("ws");
        let controller = root.join("ctrl");
        let home = root.join("home");
        for d in [&leader, &ws, &controller, &home] {
            fs::create_dir_all(d).unwrap();
        }
        let no_launcher = |_: &str, _: Option<&Path>| false;
        let ctx = test_boundary(&leader, &ws, &controller, &home, &no_launcher);

        let missing_artifact_peer = write_sh_peer(
            &root,
            "missing_artifact_peer.sh",
            r#"
read -r _i; printf '%s\n' '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":1}}'
read -r _n; printf '%s\n' '{"jsonrpc":"2.0","id":2,"result":{"sessionId":"s-art"}}'
read -r _p
printf '%s\n' '{"jsonrpc":"2.0","id":4,"method":"session/request_permission","params":{"sessionId":"s-art","toolCall":{"name":"run_command","toolCallId":"a","rawInput":{"CommandLine":"printf ACP-2070-OK > answer.txt"}},"options":[{"optionId":"once","kind":"allow_once"}]}}'
read -r _ans
printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s-art","update":{"sessionUpdate":"tool_call","name":"run_command","toolCallId":"a","rawInput":{"CommandLine":"printf ACP-2070-OK > answer.txt"}}}}'
printf '%s\n' '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s-art","update":{"sessionUpdate":"tool_call_update","toolCallId":"a","status":"completed","rawOutput":{"exitCode":0}}}}'
printf '%s\n' '{"jsonrpc":"2.0","id":3,"result":{"stopReason":"end_turn","usage":{"inputTokens":15,"outputTokens":5}}}'
"#,
        );
        let art_outcome =
            run_unconfined_for_test(&base_params(&missing_artifact_peer, &ws, &home), &ctx)
                .unwrap();
        assert_eq!(art_outcome.exit_kind, AcpExitKind::Completed);
        assert_eq!(art_outcome.evidence.len(), 1);
        assert_eq!(art_outcome.evidence[0].source, "host_stream");
        assert_eq!(art_outcome.evidence[0].exit_source, "stream");
        assert!(!ws.join("answer.txt").exists());

        #[cfg(target_os = "macos")]
        {
            let pid_file = root.join("setsid.pid");
            let setsid_peer = write_sh_peer(
                &root,
                "setsid_peer.sh",
                &format!(
                    r#"
read -r _i; printf '%s\n' '{{"jsonrpc":"2.0","id":1,"result":{{"protocolVersion":1}}}}'
read -r _n; printf '%s\n' '{{"jsonrpc":"2.0","id":2,"result":{{"sessionId":"s-setsid"}}}}'
read -r _p
/usr/bin/perl -MPOSIX=setsid -e 'my $p = fork(); if ($p == 0) {{ POSIX::setsid(); open my $fh, ">", "{pid_file}"; print $fh $$; close $fh; exec("/bin/sleep", "30"); }} sleep 30;'
"#,
                    pid_file = pid_file.display(),
                ),
            );
            let mut cfg = base_params(&setsid_peer, &ws, &home);
            cfg.timeout = Duration::from_millis(600);
            cfg.cancel_grace = Duration::from_secs(5);
            let outcome = run_unconfined_for_test(&cfg, &ctx).unwrap();
            assert_eq!(outcome.exit_kind, AcpExitKind::TimedOut);
            assert!(outcome.quiescent);
            assert_eq!(outcome.exit_code(), 2);
            let child_pid: i32 = fs::read_to_string(&pid_file)
                .expect("setsid pid written")
                .trim()
                .parse()
                .expect("valid pid");
            let alive = rustix::process::Pid::from_raw(child_pid)
                .is_some_and(|pid| rustix::process::test_kill_process(pid).is_ok());
            assert!(!alive, "setsid descendant {child_pid} must be terminated");
        }
        let _ = fs::remove_dir_all(&root);
    }
}
