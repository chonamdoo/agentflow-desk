//! `HostEvent` — the only host → core entry (design §2, R12 r1 K4 §3.3).
//!
//! `normalize(host, raw)` turns one hook payload into a closed event:
//! 1. exit code only from integer payload keys (`exit_source: payload`) or
//!    the first line `Exit code N` of Claude `PostToolUseFailure.error`
//!    (`failure_error`); bool, string, float and absence are `null` (#196).
//!    A Claude success report is `host_reported_success: true` with
//!    `exit_code: null` — never exit 0 (R12 K5, #326).
//! 2. the command key priority is fixed: `command > cmd > script >
//!    shell_command` (#319).
//! 3. tool names match the adapter's names exactly (ASCII case-folded, as
//!    v1 hooks did); an unknown name is `tool.class: other` plus a
//!    structure-only `unrecognized_payload`, never a block (#195).
//! 4. attribution: [`attribute`] downgrades a declared host that the
//!    registration does not confirm to `host: unknown` (diagnostic only).
//! 5. and 6. live in [`crate::decision`].
//! 7. host payloads of one scenario agree on `(event class, tool.class,
//!    command, paths)`; the other fields are per-host columns.
//! 8. `output_lines` keeps only the known-prefix lines of the tool output
//!    (at most [`MAX_OUTPUT_LINES`]); no other payload text survives (only
//!    `raw_digest` and the host-reported `transcript_path` string, §8.2).
//!
//! Input hygiene (§5 rule (vi)): unpaired surrogate escapes become U+FFFD
//! before parsing; a payload over [`MAX_PAYLOAD_BYTES`] is `too_large`.

use af_core::record::ExitSource;
use serde::Serialize;
use serde_json::{Map, Value};

use crate::input::{self, MAX_OUTPUT_LINES, MAX_PAYLOAD_BYTES};
use crate::{Host, UNKNOWN_HOST, sha256_hex};

/// The `HostEvent` schema version (R12 r1 §3.3).
pub const HOST_EVENT_SCHEMA: u64 = 2;

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum EventKind {
    PreTool,
    PostTool,
    PostToolFailure,
    Stop,
    SessionStart,
    PreCompact,
    PromptSubmit,
    SubagentStart,
    Unknown,
}

impl EventKind {
    /// The rule-7 equivalence class: success and failure post events agree.
    pub fn class(self) -> &'static str {
        match self {
            Self::PreTool => "pre_tool",
            Self::PostTool | Self::PostToolFailure => "post_tool_or_failure",
            Self::Stop => "stop",
            Self::SessionStart => "session_start",
            Self::PreCompact => "pre_compact",
            Self::PromptSubmit => "prompt_submit",
            Self::SubagentStart => "subagent_start",
            Self::Unknown => "unknown",
        }
    }

    pub fn snake(self) -> &'static str {
        match self {
            Self::PreTool => "pre_tool",
            Self::PostTool => "post_tool",
            Self::PostToolFailure => "post_tool_failure",
            Self::Stop => "stop",
            Self::SessionStart => "session_start",
            Self::PreCompact => "pre_compact",
            Self::PromptSubmit => "prompt_submit",
            Self::SubagentStart => "subagent_start",
            Self::Unknown => "unknown",
        }
    }
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ToolClass {
    Command,
    Write,
    Edit,
    Read,
    Other,
    None,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Tool {
    pub class: ToolClass,
    pub name_raw: Option<String>,
}

/// The lifecycle output prefixes hooks consume (rule 8).
pub const OUTPUT_PREFIXES: [&str; 4] = [
    "status_json",
    "next_command",
    "continue_receipt",
    "binding_takeover",
];

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct OutputLine {
    pub prefix: &'static str,
    pub text: String,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Mismatch {
    pub declared: Host,
    pub registered: Option<Host>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Attribution {
    pub mismatch: Mismatch,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum UnrecognizedReason {
    InvalidJson,
    NotAnObject,
    UnknownEvent,
    UnknownTool,
    TooLarge,
}

/// One top-level payload key: its name only when allow-listed (§12 — key
/// names outside the allow-list may themselves carry content).
#[derive(Serialize, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct KeyShape {
    pub name: Option<&'static str>,
    #[serde(rename = "type")]
    pub kind: &'static str,
    pub size: u64,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct Unrecognized {
    pub reason: UnrecognizedReason,
    pub keys: Vec<KeyShape>,
}

#[derive(Serialize, Clone, Debug, PartialEq, Eq)]
pub struct HostEvent {
    pub schema: u64,
    pub host: String,
    pub host_version: Option<String>,
    pub event: EventKind,
    pub tool: Tool,
    pub tool_use_id: Option<String>,
    pub command: Option<String>,
    pub cwd: Option<String>,
    pub paths: Vec<String>,
    pub exit_code: Option<i64>,
    pub exit_source: ExitSource,
    pub host_reported_success: Option<bool>,
    pub output_lines: Vec<OutputLine>,
    pub session_id: Option<String>,
    pub agent_id: Option<String>,
    pub permission_mode: Option<String>,
    /// The host-reported transcript path, as a string only: the input of
    /// `collect_usage`; its content is never read or copied here (§8.2).
    pub transcript_path: Option<String>,
    /// Claude `SessionStart.source`, closed to
    /// `startup|resume|clear|compact|fork` (`null` otherwise) — routing for
    /// `session-render` only (§33.10·§33.11).
    pub session_source: Option<String>,
    /// Claude `PreCompact.trigger`, closed to `manual|auto` — routing for
    /// `session-compacting` only (§33.11).
    pub compact_trigger: Option<String>,
    pub attribution: Option<Attribution>,
    pub unrecognized_payload: Option<Unrecognized>,
    pub raw_digest: String,
}

/// Command key priority (rule 2, #319).
pub const COMMAND_KEYS: [&str; 4] = ["command", "cmd", "script", "shell_command"];
/// Integer exit-code keys (rule 1, #196).
pub const EXIT_CODE_KEYS: [&str; 4] = ["exit_code", "exitCode", "returncode", "return_code"];
/// Where an exit-code key may sit, in order: the payload, then its result
/// containers. A fixed list, not a recursive search, so the answer never
/// depends on key order.
const EXIT_CODE_CONTAINERS: [&str; 5] = [
    "tool_response",
    "tool_result",
    "response",
    "result",
    "details",
];
pub const PATH_KEYS: [&str; 3] = ["file_path", "notebook_path", "path"];

/// An adapter's payload vocabulary (R12 r1 §3.6: host constants live here).
pub struct Vocabulary {
    pub event_keys: &'static [&'static str],
    pub events: &'static [(&'static str, EventKind)],
    pub tool_keys: &'static [&'static str],
    pub input_keys: &'static [&'static str],
    pub cwd_keys: &'static [&'static str],
    pub output_keys: &'static [&'static [&'static str]],
    pub command_tools: &'static [&'static str],
    pub write_tools: &'static [&'static str],
    pub edit_tools: &'static [&'static str],
    pub read_tools: &'static [&'static str],
    /// Session fields (`session_id`, `agent_id`, `permission_mode`,
    /// `tool_use_id`) are read from the payload.
    pub session_fields: bool,
    /// The object holding the tool's name, arguments and id; `None` = they
    /// sit at the top level.
    pub tool_call: Option<&'static str>,
    pub tool_use_id_key: &'static str,
    pub session_key: &'static str,
    pub transcript_key: &'static str,
    pub command_keys: &'static [&'static str],
    pub path_keys: &'static [&'static str],
    /// `agent_id`, `permission_mode`, `SessionStart.source` and
    /// `PreCompact.trigger` are read (hosts of the Claude payload shape).
    pub session_extras: bool,
}

const CLAUDE_EVENTS: &[(&str, EventKind)] = &[
    ("PreToolUse", EventKind::PreTool),
    ("PostToolUse", EventKind::PostTool),
    ("PostToolUseFailure", EventKind::PostToolFailure),
    ("Stop", EventKind::Stop),
    ("SessionStart", EventKind::SessionStart),
    ("PreCompact", EventKind::PreCompact),
    ("UserPromptSubmit", EventKind::PromptSubmit),
    ("SubagentStart", EventKind::SubagentStart),
];

const GENERIC_EVENTS: &[(&str, EventKind)] = &[
    ("pre_tool", EventKind::PreTool),
    ("post_tool", EventKind::PostTool),
    ("post_tool_failure", EventKind::PostToolFailure),
    ("stop", EventKind::Stop),
    ("session_start", EventKind::SessionStart),
    ("pre_compact", EventKind::PreCompact),
    ("prompt_submit", EventKind::PromptSubmit),
    ("subagent_start", EventKind::SubagentStart),
];

pub const CLAUDE: Vocabulary = Vocabulary {
    event_keys: &["hook_event_name"],
    events: CLAUDE_EVENTS,
    tool_keys: &["tool_name"],
    input_keys: &["tool_input"],
    cwd_keys: &["cwd"],
    output_keys: &[&["tool_response", "stdout"]],
    command_tools: &["Bash"],
    write_tools: &["Write"],
    edit_tools: &["Edit", "MultiEdit", "NotebookEdit"],
    read_tools: &["Read"],
    session_fields: true,
    tool_call: None,
    tool_use_id_key: "tool_use_id",
    session_key: "session_id",
    transcript_key: "transcript_path",
    command_keys: &COMMAND_KEYS,
    path_keys: &PATH_KEYS,
    session_extras: true,
};

/// The generic adapter reads the host-neutral payload shape (no hooks are
/// registered for generic; this is the shape scripts and conformance
/// fixtures use). Its command names are the union v1 hooks matched (#195).
pub const GENERIC: Vocabulary = Vocabulary {
    event_keys: &["event"],
    events: GENERIC_EVENTS,
    tool_keys: &["tool_name", "toolName", "tool"],
    input_keys: &["tool_input", "input", "parameters"],
    cwd_keys: &["cwd", "workspace", "project_root"],
    output_keys: &[&["tool_response", "stdout"], &["stdout"], &["output"]],
    command_tools: &[
        "bash",
        "shell",
        "run_terminal_cmd",
        "execute_command",
        "local_shell",
        "terminal",
    ],
    write_tools: &["write", "write_file", "create_file"],
    edit_tools: &["edit", "edit_file", "multiedit", "multi_edit"],
    read_tools: &["read", "read_file"],
    session_fields: false,
    tool_call: None,
    tool_use_id_key: "tool_use_id",
    session_key: "session_id",
    transcript_key: "transcript_path",
    command_keys: &COMMAND_KEYS,
    path_keys: &PATH_KEYS,
    session_extras: false,
};

/// Codex CLI hook events (measured 0.165.0, design §32.x
/// `feat/1b-codex-omp-adapters`): PostToolUse fires on failures too and
/// there is no PostToolUseFailure; PostCompact, SessionEnd, SubagentStop,
/// PermissionRequest, Pre/PostModelRequest and Interrupt are not mapped.
const CODEX_EVENTS: &[(&str, EventKind)] = &[
    ("PreToolUse", EventKind::PreTool),
    ("PostToolUse", EventKind::PostTool),
    ("Stop", EventKind::Stop),
    ("SessionStart", EventKind::SessionStart),
    ("PreCompact", EventKind::PreCompact),
    ("UserPromptSubmit", EventKind::PromptSubmit),
    ("SubagentStart", EventKind::SubagentStart),
];

/// Codex 0.165.0 reports its shell tool (`exec_command`) as `Bash` with
/// `tool_input.command` and the output *string* as `tool_response`.
pub const CODEX: Vocabulary = Vocabulary {
    event_keys: &["hook_event_name"],
    events: CODEX_EVENTS,
    tool_keys: &["tool_name"],
    input_keys: &["tool_input"],
    cwd_keys: &["cwd"],
    output_keys: &[&["tool_response"]],
    command_tools: &["Bash"],
    write_tools: &[],
    edit_tools: &[],
    read_tools: &[],
    session_fields: true,
    tool_call: None,
    tool_use_id_key: "tool_use_id",
    session_key: "session_id",
    transcript_key: "transcript_path",
    command_keys: &COMMAND_KEYS,
    path_keys: &PATH_KEYS,
    session_extras: true,
};

/// The events the generated OMP/Pi extension forwards (its shim payload,
/// design §32.x `feat/1b-codex-omp-adapters`; unmeasured).
const EXTENSION_EVENTS: &[(&str, EventKind)] = &[
    ("tool_call", EventKind::PreTool),
    ("tool_result", EventKind::PostTool),
];

/// The shim payload of the generated extension: OMP/Pi `toolName`/`input`
/// under the af names, text content joined into `tool_response.stdout`,
/// `details`/`is_error` as the host reported them, `cwd` and `session_id`
/// from the extension context. Tool names are the pi-lineage ones (#195).
pub const EXTENSION: Vocabulary = Vocabulary {
    event_keys: &["hook_event_name"],
    events: EXTENSION_EVENTS,
    tool_keys: &["tool_name"],
    input_keys: &["tool_input"],
    cwd_keys: &["cwd"],
    output_keys: &[&["tool_response", "stdout"]],
    command_tools: &["bash"],
    write_tools: &["write"],
    edit_tools: &["edit"],
    read_tools: &["read"],
    session_fields: true,
    tool_call: None,
    tool_use_id_key: "tool_use_id",
    session_key: "session_id",
    transcript_key: "transcript_path",
    command_keys: &COMMAND_KEYS,
    path_keys: &PATH_KEYS,
    session_extras: true,
};

const AGY_EVENTS: &[(&str, EventKind)] = &[
    ("SessionStart", EventKind::SessionStart),
    ("PreToolUse", EventKind::PreTool),
    ("PostToolUse", EventKind::PostTool),
    ("Stop", EventKind::Stop),
];

/// agy command key of `run_command` (documented `CommandLine`; one key, so
/// the #319 priority of the other hosts is untouched).
pub const AGY_COMMAND_KEYS: [&str; 1] = ["CommandLine"];
pub const AGY_PATH_KEYS: [&str; 3] = ["Path", "AbsolutePath", "TargetFile"];

/// agy hook payloads (documented camelCase shape, unmeasured — design §8.2
/// agy column): `hookEventName`, `conversationId`, `transcriptPath`, `cwd`
/// and the nested `toolCall{id,name,args}`. `PreInvocation` and
/// `PostInvocation` are delivery channels, not events, and stay unmapped.
pub const AGY: Vocabulary = Vocabulary {
    event_keys: &["hookEventName"],
    events: AGY_EVENTS,
    tool_keys: &["name"],
    input_keys: &["args"],
    cwd_keys: &["cwd"],
    output_keys: &[],
    command_tools: &["run_command"],
    write_tools: &["write_file"],
    edit_tools: &["edit_file"],
    read_tools: &["read_file"],
    session_fields: true,
    tool_call: Some("toolCall"),
    tool_use_id_key: "id",
    session_key: "conversationId",
    transcript_key: "transcriptPath",
    command_keys: &AGY_COMMAND_KEYS,
    path_keys: &AGY_PATH_KEYS,
    session_extras: false,
};

/// The vocabulary of a host adapter (every host has one since 1b PR 6).
pub fn vocabulary(host: Host) -> Option<&'static Vocabulary> {
    match host {
        Host::Claude => Some(&CLAUDE),
        Host::Codex => Some(&CODEX),
        Host::Omp | Host::Pi => Some(&EXTENSION),
        Host::Agy => Some(&AGY),
        Host::Generic => Some(&GENERIC),
    }
}

/// Codex `apply_patch` runs through the shell tool (`Bash` PreToolUse with
/// the patch as a heredoc, measured; no PostToolUse follows). The paths of
/// its file headers are what it writes, so the event is an edit of them.
pub fn apply_patch_paths(command: &str) -> Option<Vec<String>> {
    let head = command.trim_start();
    let rest = head
        .strip_prefix("apply_patch")
        .or_else(|| head.strip_prefix("applypatch"))?;
    if !rest.starts_with([' ', '\t', '<', '\n']) {
        return None;
    }
    const HEADERS: [&str; 4] = [
        "*** Add File: ",
        "*** Update File: ",
        "*** Delete File: ",
        "*** Move to: ",
    ];
    let mut paths: Vec<String> = Vec::new();
    for line in rest.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        for header in HEADERS {
            if let Some(path) = line.strip_prefix(header) {
                let path = path.trim();
                if !path.is_empty() && !paths.iter().any(|p| p == path) {
                    paths.push(path.to_owned());
                }
            }
        }
    }
    (!paths.is_empty()).then_some(paths)
}

/// OMP/Pi `tool_result` (#160, v2 form): an integer `details.exitCode` is
/// the exit code (rule 1); otherwise a result that is not an error, not
/// still running and not timed out is a host success report (`true`, exit
/// code `null` — never 0, #326); an error or a timeout is `false`; a
/// running result is `null`.
fn extension_reported_success(map: &Map<String, Value>) -> Option<bool> {
    let details = map.get("details").and_then(Value::as_object);
    let running = details
        .and_then(|d| d.get("async"))
        .and_then(Value::as_object)
        .and_then(|a| a.get("state"))
        .and_then(Value::as_str)
        == Some("running");
    let timed_out = details.and_then(|d| d.get("timedOut")) == Some(&Value::Bool(true));
    match map.get("is_error") {
        _ if running => None,
        _ if timed_out => Some(false),
        Some(Value::Bool(true)) => Some(false),
        Some(Value::Bool(false)) => Some(true),
        _ => None,
    }
}

/// Top-level keys whose *names* may appear in `unrecognized_payload`.
const KEY_ALLOWLIST: &[&str] = &[
    "agent_id",
    "agent_type",
    "artifactDirectoryPath",
    "cmd",
    "continuationActive",
    "conversationId",
    "custom_instructions",
    "cwd",
    "details",
    "error",
    "event",
    "executionNum",
    "exitCode",
    "exit_code",
    "fullyIdle",
    "hookEventName",
    "hook_event_name",
    "initialNumSteps",
    "input",
    "invocationNum",
    "is_error",
    "is_interrupt",
    "message",
    "model",
    "modelName",
    "output",
    "parameters",
    "permission_mode",
    "project_root",
    "prompt",
    "reason",
    "response",
    "result",
    "return_code",
    "returncode",
    "session_id",
    "source",
    "stdout",
    "stepIdx",
    "stop_hook_active",
    "terminationReason",
    "tool",
    "toolCall",
    "toolName",
    "tool_input",
    "tool_name",
    "tool_response",
    "tool_result",
    "tool_use_id",
    "transcriptPath",
    "transcript_path",
    "trigger",
    "turn_id",
    "workspace",
    "workspacePaths",
];

fn shape(value: &Value) -> (&'static str, u64) {
    let len = |n: usize| u64::try_from(n).unwrap_or(u64::MAX);
    match value {
        Value::Null => ("null", 0),
        Value::Bool(_) => ("bool", 0),
        Value::Number(_) => ("number", 0),
        Value::String(s) => ("string", len(s.len())),
        Value::Array(items) => ("array", len(items.len())),
        Value::Object(map) => ("object", len(map.len())),
    }
}

fn key_shapes(map: &Map<String, Value>) -> Vec<KeyShape> {
    let mut keys: Vec<KeyShape> = map
        .iter()
        .map(|(key, value)| {
            let (kind, size) = shape(value);
            KeyShape {
                name: KEY_ALLOWLIST.iter().copied().find(|k| *k == key),
                kind,
                size,
            }
        })
        .collect();
    af_core::sort::by(&mut keys, &mut |a, b| {
        (a.name.is_none(), a.name, a.kind, a.size).cmp(&(b.name.is_none(), b.name, b.kind, b.size))
    });
    keys
}

fn first_present<'a>(map: &'a Map<String, Value>, keys: &[&str]) -> Option<&'a Value> {
    keys.iter().find_map(|key| map.get(*key))
}

fn string_field(map: &Map<String, Value>, key: &str) -> Option<String> {
    match map.get(key) {
        Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
        _ => None,
    }
}

/// A POSIX exit status is 0–255; anything else is not an exit code (`null`).
fn exit_status(code: i64) -> Option<i64> {
    (0..=255).contains(&code).then_some(code)
}

fn integer(value: &Value) -> Option<i64> {
    match value {
        Value::Number(n) => n.as_i64().and_then(exit_status),
        _ => None,
    }
}

/// Rule 1, payload half: the first present exit-code key decides, in the
/// fixed location order; a non-integer value is `null`, not a search miss.
fn payload_exit_code(map: &Map<String, Value>) -> (bool, Option<i64>) {
    let locations = std::iter::once(Some(map)).chain(
        EXIT_CODE_CONTAINERS
            .iter()
            .map(|key| map.get(*key).and_then(Value::as_object)),
    );
    for location in locations.flatten() {
        if let Some(value) = first_present(location, &EXIT_CODE_KEYS) {
            return (true, integer(value));
        }
    }
    (false, None)
}

/// Rule 1, Claude failure half: the first line is exactly `Exit code N`.
pub fn failure_exit_code(error: &str) -> Option<i64> {
    let first = error.split('\n').next().unwrap_or("");
    let first = first.strip_suffix('\r').unwrap_or(first);
    let number = first.strip_prefix("Exit code ")?;
    if number.is_empty() || number.len() > 10 || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    number.parse().ok().and_then(exit_status)
}

/// agy PostToolUse `error` that is exactly `exit status N` (documented
/// example, unmeasured): the only text an exit code is read from.
pub fn agy_failure_exit_code(error: &str) -> Option<i64> {
    let number = error.strip_prefix("exit status ")?;
    if number.is_empty() || number.len() > 10 || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    number.parse().ok().and_then(exit_status)
}

/// v1 `successful_tool_event`: a Claude PostToolUse of `Bash` whose
/// response has exactly the success shape and no exit-code key.
fn claude_reported_success(map: &Map<String, Value>) -> bool {
    let Some(Value::Object(response)) = map.get("tool_response") else {
        return false;
    };
    map.get("tool_name") == Some(&Value::String("Bash".to_owned()))
        && matches!(response.get("stdout"), Some(Value::String(_)))
        && matches!(response.get("stderr"), Some(Value::String(_)))
        && response.get("interrupted") == Some(&Value::Bool(false))
        && response.get("isImage") == Some(&Value::Bool(false))
        && ![map, response]
            .iter()
            .any(|source| EXIT_CODE_KEYS.iter().any(|key| source.contains_key(*key)))
}

fn classify(vocab: &Vocabulary, name: &str) -> ToolClass {
    let hit = |names: &[&str]| names.iter().any(|n| n.eq_ignore_ascii_case(name));
    if hit(vocab.command_tools) {
        ToolClass::Command
    } else if hit(vocab.write_tools) {
        ToolClass::Write
    } else if hit(vocab.edit_tools) {
        ToolClass::Edit
    } else if hit(vocab.read_tools) {
        ToolClass::Read
    } else {
        ToolClass::Other
    }
}

/// Rule 8: known-prefix lines only, at the start of a line.
pub fn output_lines(text: &str) -> Vec<OutputLine> {
    let mut lines = Vec::new();
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        for prefix in OUTPUT_PREFIXES {
            if let Some(rest) = line
                .strip_prefix(prefix)
                .and_then(|rest| rest.strip_prefix(':'))
            {
                if lines.len() == MAX_OUTPUT_LINES {
                    return lines;
                }
                lines.push(OutputLine {
                    prefix,
                    text: rest.trim_start_matches([' ', '\t']).to_owned(),
                });
            }
        }
    }
    lines
}

fn nested_string<'a>(map: &'a Map<String, Value>, path: &[&str]) -> Option<&'a str> {
    let (last, parents) = path.split_last()?;
    let mut current = map;
    for key in parents {
        current = current.get(*key)?.as_object()?;
    }
    current.get(*last)?.as_str()
}

fn empty_event(host: Host, raw_digest: String, reason: UnrecognizedReason) -> HostEvent {
    HostEvent {
        schema: HOST_EVENT_SCHEMA,
        host: host.name().to_owned(),
        host_version: None,
        event: EventKind::Unknown,
        tool: Tool {
            class: ToolClass::None,
            name_raw: None,
        },
        tool_use_id: None,
        command: None,
        cwd: None,
        paths: Vec::new(),
        exit_code: None,
        exit_source: ExitSource::None,
        host_reported_success: None,
        output_lines: Vec::new(),
        session_id: None,
        agent_id: None,
        permission_mode: None,
        transcript_path: None,
        session_source: None,
        compact_trigger: None,
        attribution: None,
        unrecognized_payload: Some(Unrecognized {
            reason,
            keys: Vec::new(),
        }),
        raw_digest,
    }
}

/// The event for a payload over [`MAX_PAYLOAD_BYTES`]: nothing is parsed;
/// `raw_digest` is the digest of the whole input, computed by the reader.
pub fn oversized(host: Host, raw_digest: String) -> Option<HostEvent> {
    vocabulary(host)?;
    Some(empty_event(host, raw_digest, UnrecognizedReason::TooLarge))
}

/// Normalize one raw hook payload. Never fails: input that is not a JSON
/// object is an `unknown` event with a structure-only report. A host
/// without an adapter would be `None` (every host has one since 1b PR 6).
pub fn normalize(host: Host, raw: &[u8]) -> Option<HostEvent> {
    let vocab = vocabulary(host)?;
    if u64::try_from(raw.len()).unwrap_or(u64::MAX) > MAX_PAYLOAD_BYTES {
        return oversized(host, sha256_hex(raw));
    }
    let Some(parsed) = input::parse(raw) else {
        return Some(empty_event(
            host,
            sha256_hex(raw),
            UnrecognizedReason::InvalidJson,
        ));
    };
    let Value::Object(map) = parsed else {
        return Some(empty_event(
            host,
            sha256_hex(raw),
            UnrecognizedReason::NotAnObject,
        ));
    };

    let event = match first_present(&map, vocab.event_keys) {
        Some(Value::String(name)) => vocab
            .events
            .iter()
            .find(|(known, _)| known == name)
            .map_or(EventKind::Unknown, |(_, kind)| *kind),
        _ => EventKind::Unknown,
    };
    let no_tool_call = Map::new();
    let tool_source = match vocab.tool_call {
        Some(key) => map
            .get(key)
            .and_then(Value::as_object)
            .unwrap_or(&no_tool_call),
        None => &map,
    };
    let agy_error = (host == Host::Agy && event == EventKind::PostTool)
        .then(|| map.get("error").and_then(Value::as_str))
        .flatten()
        .filter(|error| !error.is_empty());
    let event = if agy_error.is_some() {
        EventKind::PostToolFailure
    } else {
        event
    };
    let (tool, tool_known) = match first_present(tool_source, vocab.tool_keys) {
        None => (
            Tool {
                class: ToolClass::None,
                name_raw: None,
            },
            true,
        ),
        Some(Value::String(name)) => {
            let class = classify(vocab, name);
            (
                Tool {
                    class,
                    name_raw: Some(name.clone()),
                },
                class != ToolClass::Other,
            )
        }
        Some(_) => (
            Tool {
                class: ToolClass::Other,
                name_raw: None,
            },
            false,
        ),
    };
    let input = first_present(tool_source, vocab.input_keys).and_then(Value::as_object);

    let mut command = match (tool.class, input) {
        (ToolClass::Command, Some(input)) => vocab
            .command_keys
            .iter()
            .find_map(|key| string_field(input, key)),
        _ => None,
    };
    let mut paths: Vec<String> = Vec::new();
    let mut tool = tool;
    if host == Host::Codex
        && let Some(patched) = command.as_deref().and_then(apply_patch_paths)
    {
        tool.class = ToolClass::Edit;
        command = None;
        paths = patched;
    }
    if let (ToolClass::Write | ToolClass::Edit | ToolClass::Read, Some(input)) = (tool.class, input)
    {
        for key in vocab.path_keys {
            if let Some(path) = string_field(input, key)
                && !paths.contains(&path)
            {
                paths.push(path);
            }
        }
    }

    let (has_key, payload_code) = if host == Host::Agy {
        (false, None)
    } else {
        payload_exit_code(&map)
    };
    let (mut exit_code, mut exit_source) = match payload_code {
        Some(code) => (Some(code), ExitSource::Payload),
        None => (None, ExitSource::None),
    };
    let mut host_reported_success = None;
    if host == Host::Claude {
        match event {
            EventKind::PostToolFailure => {
                host_reported_success = Some(false);
                if !has_key
                    && let Some(code) = map
                        .get("error")
                        .and_then(Value::as_str)
                        .and_then(failure_exit_code)
                {
                    exit_code = Some(code);
                    exit_source = ExitSource::FailureError;
                }
            }
            EventKind::PostTool if claude_reported_success(&map) => {
                host_reported_success = Some(true);
            }
            _ => {}
        }
    }
    if host == Host::Agy {
        match event {
            EventKind::PostTool => host_reported_success = Some(true),
            EventKind::PostToolFailure => {
                host_reported_success = Some(false);
                if let Some(code) = agy_error.and_then(agy_failure_exit_code) {
                    exit_code = Some(code);
                    exit_source = ExitSource::FailureError;
                }
            }
            _ => {}
        }
    }
    if matches!(host, Host::Omp | Host::Pi) && event == EventKind::PostTool {
        // An explicit exit code is the report; otherwise the result state.
        host_reported_success = match payload_code {
            Some(code) => Some(code == 0 && map.get("is_error") != Some(&Value::Bool(true))),
            None => extension_reported_success(&map),
        };
    }

    let output = vocab
        .output_keys
        .iter()
        .find_map(|path| nested_string(&map, path))
        .map(output_lines)
        .unwrap_or_default();
    let cwd = vocab.cwd_keys.iter().find_map(|key| match map.get(*key) {
        Some(Value::String(s)) if s.starts_with('/') => Some(s.clone()),
        _ => None,
    });
    let session = |source: &Map<String, Value>, key: &str| {
        if vocab.session_fields {
            string_field(source, key)
        } else {
            None
        }
    };
    let extra = |key: &str| {
        if vocab.session_extras {
            session(&map, key)
        } else {
            None
        }
    };

    let reason = if event == EventKind::Unknown {
        Some(UnrecognizedReason::UnknownEvent)
    } else if !tool_known {
        Some(UnrecognizedReason::UnknownTool)
    } else {
        None
    };
    Some(HostEvent {
        schema: HOST_EVENT_SCHEMA,
        host: host.name().to_owned(),
        host_version: None,
        event,
        tool,
        tool_use_id: session(tool_source, vocab.tool_use_id_key),
        command,
        cwd,
        paths,
        exit_code,
        exit_source,
        host_reported_success,
        output_lines: output,
        session_id: session(&map, vocab.session_key),
        agent_id: extra("agent_id"),
        permission_mode: extra("permission_mode"),
        transcript_path: if vocab.session_fields {
            match map.get(vocab.transcript_key) {
                Some(Value::String(s)) if s.starts_with('/') => Some(s.clone()),
                _ => None,
            }
        } else {
            None
        },
        session_source: match (event, map.get("source")) {
            (EventKind::SessionStart, Some(Value::String(s)))
                if vocab.session_extras
                    && matches!(
                        s.as_str(),
                        "startup" | "resume" | "clear" | "compact" | "fork"
                    ) =>
            {
                Some(s.clone())
            }
            _ => None,
        },
        compact_trigger: match (event, map.get("trigger")) {
            (EventKind::PreCompact, Some(Value::String(s)))
                if vocab.session_extras && matches!(s.as_str(), "manual" | "auto") =>
            {
                Some(s.clone())
            }
            _ => None,
        },
        attribution: None,
        unrecognized_payload: reason.map(|reason| Unrecognized {
            reason,
            keys: key_shapes(&map),
        }),
        raw_digest: sha256_hex(raw),
    })
}

/// Rule 4: the declared host stands only when the registration names the
/// same host; otherwise the event is attributed to `unknown` with the
/// mismatch recorded. Diagnostic only — no Decision or permission reads it.
pub fn attribute(event: &mut HostEvent, declared: Host, registered: Option<Host>) {
    if registered == Some(declared) {
        event.host = declared.name().to_owned();
        event.attribution = None;
    } else {
        event.host = UNKNOWN_HOST.to_owned();
        event.attribution = Some(Attribution {
            mismatch: Mismatch {
                declared,
                registered,
            },
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn norm(host: Host, value: &Value) -> HostEvent {
        normalize(host, value.to_string().as_bytes()).unwrap()
    }

    #[test]
    fn every_host_normalizes() {
        for host in crate::KNOWN_HOSTS {
            assert!(normalize(host, b"{}").is_some(), "{host:?}");
        }
    }

    #[test]
    fn codex_apply_patch_is_an_edit_of_its_header_paths() {
        let cmd = "apply_patch <<'EOF'\n*** Begin Patch\n*** Add File: a.txt\n+x\n*** Update File: /abs/b.rs\n*** Move to: c.rs\n*** Delete File: a.txt\n*** End Patch\nEOF";
        assert_eq!(
            apply_patch_paths(cmd),
            Some(vec!["a.txt".into(), "/abs/b.rs".into(), "c.rs".into()])
        );
        for not in [
            "apply_patchx",
            "echo apply_patch",
            "apply_patch <<EOF\nEOF",
            "ls",
        ] {
            assert_eq!(apply_patch_paths(not), None, "{not:?}");
        }
        let event = norm(
            Host::Codex,
            &json!({"hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": {"command": cmd}}),
        );
        assert_eq!(event.tool.class, ToolClass::Edit);
        assert_eq!(event.command, None);
        assert_eq!(event.paths.len(), 3);
        let shell = norm(
            Host::Claude,
            &json!({"hook_event_name": "PreToolUse", "tool_name": "Bash", "tool_input": {"command": cmd}}),
        );
        assert_eq!(shell.tool.class, ToolClass::Command);
    }

    #[test]
    fn extension_results_report_success_only_when_finished_and_not_an_error() {
        let result = |details: Value, is_error: Value| {
            let e = norm(
                Host::Omp,
                &json!({"hook_event_name": "tool_result", "tool_name": "bash",
                        "tool_input": {"command": "x"}, "details": details, "is_error": is_error}),
            );
            (e.exit_code, e.host_reported_success)
        };
        assert_eq!(
            result(json!({"wallTimeMs": 1}), json!(false)),
            (None, Some(true))
        );
        assert_eq!(
            result(json!({"exitCode": 7}), json!(true)),
            (Some(7), Some(false))
        );
        assert_eq!(
            result(json!({"exitCode": 9}), json!(false)),
            (Some(9), Some(false))
        );
        assert_eq!(
            result(json!({"exitCode": 0}), json!(false)),
            (Some(0), Some(true))
        );
        assert_eq!(
            result(json!({"async": {"state": "running"}}), json!(false)),
            (None, None)
        );
        assert_eq!(
            result(json!({"timedOut": true}), json!(false)),
            (None, Some(false))
        );
        assert_eq!(result(json!({}), json!("no")), (None, None));
    }

    fn agy_payload(name: &str, extra: Value) -> Value {
        let mut payload = json!({
            "hookEventName": name,
            "conversationId": "6f1c2d3e-0000-4000-8000-000000000001",
            "transcriptPath": "/home/u/.gemini/antigravity-cli/brain/c/.system_generated/logs/transcript.jsonl",
            "cwd": "/repo",
            "modelName": "m",
            "lastUserInput": "SECRET-USER-WORDS",
        });
        payload
            .as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        payload
    }

    #[test]
    fn agy_pre_tool_reads_the_nested_tool_call_and_its_own_keys() {
        let run = norm(
            Host::Agy,
            &agy_payload(
                "PreToolUse",
                json!({"toolCall": {"id": "t1", "name": "run_command",
                                    "args": {"CommandLine": "rm -rf x", "command": "ignored"}}, "stepIdx": 3}),
            ),
        );
        assert_eq!(run.event, EventKind::PreTool);
        assert_eq!(run.tool.class, ToolClass::Command);
        assert_eq!(run.command.as_deref(), Some("rm -rf x"));
        assert_eq!(run.tool_use_id.as_deref(), Some("t1"));
        assert_eq!(
            run.session_id.as_deref(),
            Some("6f1c2d3e-0000-4000-8000-000000000001")
        );
        assert_eq!(run.cwd.as_deref(), Some("/repo"));
        assert!(
            run.transcript_path
                .as_deref()
                .unwrap()
                .ends_with("transcript.jsonl")
        );
        assert_eq!(run.unrecognized_payload, None);
        for (name, class) in [
            ("write_file", ToolClass::Write),
            ("edit_file", ToolClass::Edit),
            ("read_file", ToolClass::Read),
        ] {
            let event = norm(
                Host::Agy,
                &agy_payload(
                    "PreToolUse",
                    json!({"toolCall": {"id": "t", "name": name,
                                        "args": {"Path": "/repo/a", "TargetFile": "/repo/b", "AbsolutePath": "/repo/a"}}}),
                ),
            );
            assert_eq!(event.tool.class, class, "{name}");
            assert_eq!(event.paths, vec!["/repo/a", "/repo/b"], "{name}");
            assert_eq!(event.command, None);
        }
        let flat = norm(
            Host::Agy,
            &agy_payload(
                "PreToolUse",
                json!({"name": "run_command", "args": {"CommandLine": "ls"}}),
            ),
        );
        assert_eq!((flat.tool.class, flat.command), (ToolClass::None, None));
        let other_key = norm(
            Host::Agy,
            &agy_payload(
                "PreToolUse",
                json!({"toolCall": {"id": "t", "name": "run_command", "args": {"command": "ls"}}}),
            ),
        );
        assert_eq!(other_key.command, None);
    }

    #[test]
    fn agy_post_tool_error_decides_the_event_and_only_exit_status_n_is_a_code() {
        let post = |error: Value| {
            let event = norm(
                Host::Agy,
                &agy_payload(
                    "PostToolUse",
                    json!({"toolCall": {"id": "t", "name": "run_command", "args": {"CommandLine": "x"}},
                           "stepIdx": 1, "error": error, "exit_code": 9}),
                ),
            );
            (
                event.event,
                event.exit_code,
                event.exit_source,
                event.host_reported_success,
            )
        };
        assert_eq!(
            post(json!("")),
            (EventKind::PostTool, None, ExitSource::None, Some(true))
        );
        assert_eq!(
            post(json!(null)),
            (EventKind::PostTool, None, ExitSource::None, Some(true))
        );
        assert_eq!(
            post(json!("exit status 1")),
            (
                EventKind::PostToolFailure,
                Some(1),
                ExitSource::FailureError,
                Some(false)
            )
        );
        for text in [
            "boom",
            "exit status",
            "exit status 1 ",
            "Exit code 1",
            "exit status 999",
            "exit status -1",
        ] {
            assert_eq!(
                post(json!(text)),
                (
                    EventKind::PostToolFailure,
                    None,
                    ExitSource::None,
                    Some(false)
                ),
                "{text:?}"
            );
        }
    }

    #[test]
    fn agy_events_are_the_documented_four_and_never_carry_the_user_turn() {
        for (name, kind) in [
            ("SessionStart", EventKind::SessionStart),
            ("Stop", EventKind::Stop),
        ] {
            let event = norm(Host::Agy, &agy_payload(name, json!({"fullyIdle": true})));
            assert_eq!(event.event, kind);
            assert_eq!(event.session_source, None);
            assert_eq!(event.unrecognized_payload, None);
        }
        for name in [
            "PreInvocation",
            "PostInvocation",
            "PreCompact",
            "UserPromptSubmit",
            "PostToolUseFailure",
        ] {
            let event = norm(Host::Agy, &agy_payload(name, json!({"invocationNum": 0})));
            assert_eq!(event.event, EventKind::Unknown, "{name}");
            assert_eq!(
                event.unrecognized_payload.as_ref().map(|u| u.reason),
                Some(UnrecognizedReason::UnknownEvent)
            );
        }
        let event = norm(
            Host::Agy,
            &agy_payload(
                "PreToolUse",
                json!({"toolCall": {"id": "t", "name": "list_dir", "args": {}}}),
            ),
        );
        assert_eq!(event.tool.class, ToolClass::Other);
        let shown = serde_json::to_string(&event).unwrap();
        assert!(!shown.contains("SECRET-USER-WORDS"));
        let unknown = norm(Host::Agy, &agy_payload("PreInvocation", json!({})));
        let shown = serde_json::to_string(&unknown).unwrap();
        assert!(!shown.contains("SECRET-USER-WORDS") && !shown.contains("lastUserInput"));
    }

    #[test]
    fn failure_first_line_must_be_exactly_exit_code_n() {
        assert_eq!(failure_exit_code("Exit code 7\nmore"), Some(7));
        assert_eq!(failure_exit_code("Exit code 0\r\nmore"), Some(0));
        for bad in [
            "",
            "Exit code",
            "Exit code ",
            "Exit code -1",
            "Exit code 7 x",
            "exit code 7",
            " Exit code 7",
            "Exit code 99999999999",
        ] {
            assert_eq!(failure_exit_code(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn exit_code_location_order_is_fixed() {
        let event = norm(
            Host::Generic,
            &json!({"event": "post_tool", "tool_name": "bash", "tool_input": {"command": "x"},
                    "details": {"exitCode": 9}, "tool_response": {"exit_code": 3}}),
        );
        assert_eq!(
            (event.exit_code, event.exit_source),
            (Some(3), ExitSource::Payload)
        );
        let first_present_is_null = norm(
            Host::Generic,
            &json!({"event": "post_tool", "tool_name": "bash", "exit_code": null, "returncode": 1}),
        );
        assert_eq!(first_present_is_null.exit_code, None);
    }

    #[test]
    fn attribution_mismatch_is_diagnostic_only() {
        let payload = json!({"hook_event_name": "PostToolUse", "tool_name": "Bash",
                             "tool_input": {"command": "pytest"}});
        let base = norm(Host::Claude, &payload);

        let mut same = base.clone();
        attribute(&mut same, Host::Claude, Some(Host::Claude));
        assert_eq!(same, base);

        for registered in [None, Some(Host::Codex), Some(Host::Generic)] {
            let mut event = base.clone();
            attribute(&mut event, Host::Claude, registered);
            assert_eq!(event.host, "unknown");
            assert_eq!(
                event.attribution,
                Some(Attribution {
                    mismatch: Mismatch {
                        declared: Host::Claude,
                        registered
                    }
                })
            );
            // Nothing but the attribution columns changes.
            let mut restored = event.clone();
            restored.host = base.host.clone();
            restored.attribution = None;
            assert_eq!(restored, base);
        }
        let mut event = base;
        attribute(&mut event, Host::Claude, Some(Host::Codex));
        let shown = serde_json::to_value(&event).unwrap();
        assert_eq!(
            shown["attribution"],
            json!({"mismatch": {"declared": "claude", "registered": "codex"}})
        );
    }

    #[test]
    fn output_lines_need_the_prefix_at_line_start() {
        let lines = output_lines(
            "status_json: {}\r\n status_json: x\nnext_command:af status\nstatus_jsonx: y\ncontinue_receipt:\tr\nbinding_takeover: 2:abc",
        );
        let pairs: Vec<(&str, &str)> = lines.iter().map(|l| (l.prefix, l.text.as_str())).collect();
        assert_eq!(
            pairs,
            vec![
                ("status_json", "{}"),
                ("next_command", "af status"),
                ("continue_receipt", "r"),
                ("binding_takeover", "2:abc"),
            ]
        );
    }

    #[test]
    fn command_tools_are_plain_names() {
        for vocab in [&CLAUDE, &CODEX, &EXTENSION, &AGY, &GENERIC] {
            for name in vocab
                .command_tools
                .iter()
                .chain(vocab.write_tools)
                .chain(vocab.edit_tools)
                .chain(vocab.read_tools)
            {
                assert!(
                    name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'),
                    "{name}"
                );
            }
        }
    }

    #[test]
    fn key_allowlist_is_sorted_and_unique() {
        assert!(KEY_ALLOWLIST.windows(2).all(|w| w[0] < w[1]));
    }
}
