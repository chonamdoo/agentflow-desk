use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::rusqlite::{Connection, OptionalExtension, params};
use af_desk_db::write::append_event_on_conn;
use af_desk_db::write_sessions::sync_item_search_by_id_on_conn;
use af_desk_db::{DbError, DeskDb};
use af_redact::{RedactedText, is_sensitive_key, redacted_marker, sha256_hex};
use serde_json::{Map, Value, json};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio::time::Instant;

use crate::event_hub::{Batch4State, sync_db_events_and_notify};
use crate::providers::live_progress::{NormalizedItemStatus, NormalizedProgressEvent};
use crate::providers::tool_calls::{FileChange, NormalizedToolCall, ToolAction};
use crate::routes_batch1::run_db;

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

pub(super) struct LiveToolCalls {
    cwd: PathBuf,
    known_secrets: Arc<KnownSecrets>,
    running_output_interval: Duration,
    rows: HashMap<String, ToolCallRow>,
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
    pub(super) fn new(cwd: PathBuf, known_secrets: KnownSecrets) -> Self {
        Self {
            cwd,
            known_secrets: Arc::new(known_secrets),
            running_output_interval: RUNNING_OUTPUT_INTERVAL,
            rows: HashMap::new(),
            turn_closed: false,
            rows_to_announce: 0,
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub(super) fn with_running_output_interval(mut self, interval: Duration) -> Self {
        self.running_output_interval = interval;
        self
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

fn redact_text(known: &KnownSecrets, raw: &str) -> String {
    let without_known = known.hide(raw);
    let raw: &str = &without_known;
    let redacted = RedactedText::redact(raw).into_inner();
    if redacted != redacted_marker(raw) {
        return redacted;
    }
    shown_despite_open_brackets(raw).unwrap_or(redacted)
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

fn redact_value<'a>(
    known: &KnownSecrets,
    seen: &mut HashMap<&'a str, String>,
    key: &str,
    value: &'a Value,
) -> Value {
    let named_secret = is_sensitive_key(key);
    match value {
        Value::Null | Value::Bool(_) => value.clone(),
        Value::String(text) if named_secret => Value::String(redacted_marker(text)),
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
                .map(|item| redact_value(known, seen, "", item))
                .collect(),
        ),
        Value::Object(fields) => Value::Object(redact_fields(known, seen, fields)),
    }
}

fn redact_fields<'a>(
    known: &KnownSecrets,
    seen: &mut HashMap<&'a str, String>,
    fields: &'a Map<String, Value>,
) -> Map<String, Value> {
    fields
        .iter()
        .map(|(key, value)| {
            (
                redact_once(known, seen, key),
                redact_value(known, seen, key, value),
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
                Some(full_path(cwd, folder.as_deref().unwrap_or(".")))
                    .filter(|_| !cwd.as_os_str().is_empty() || folder.is_some())
                    .map(Value::String),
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
}
