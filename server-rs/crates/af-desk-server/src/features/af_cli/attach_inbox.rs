use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, OnceLock};

use af_desk_db::write::{new_uuid, now_iso};
use af_desk_db::{DeskDb, InboxItemRecord, ProjectedNeedsYouRun, ProjectionReader};
use serde_json::{Map, Value, json};
use tokio::sync::watch;

use crate::event_hub::Batch4State;
use crate::features::af_cli::attach::{
    ATTACH_FAILED_KIND, ATTACH_NEEDS_INTERACTIVE_KIND, ATTACH_STALLED_KIND, AfAttachSupervisor,
    AttachBlockedCard, NeedsInteractiveCause, attach_contract_json, epoch_ms_to_rfc3339,
};
use crate::features::af_cli::conflict_inbox::CONFLICT_KIND;
use crate::features::af_cli::wait_overdue_inbox::{WAIT_OVERDUE_KIND, overdue_wait_items};
use crate::features::read_api::registry::Registry;
use crate::http_primitives::{AfAttachReadView, run_db};

pub use crate::af_inbox_id::{AF_INBOX_FRAME_DB_LIMIT, is_af_inbox_id};

pub const AF_INBOX_READ_ONLY_CODE: &str = "af_inbox_read_only";

struct AfInboxVersion {
    server_id: String,
    revision: Mutex<u64>,
}

impl AfInboxVersion {
    pub fn new() -> Self {
        Self {
            server_id: new_uuid(),
            revision: Mutex::new(0),
        }
    }

    fn versioned<T>(&self, compute: impl FnOnce() -> T) -> (T, Value) {
        let mut revision = self
            .revision
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        let value = compute();
        *revision += 1;
        (
            value,
            json!({ "serverId": self.server_id, "revision": *revision }),
        )
    }
}

static AF_INBOX_VERSION: OnceLock<AfInboxVersion> = OnceLock::new();

pub fn versioned_af_inbox_with_db(
    db: Option<&DeskDb>,
    data_dir: Option<&Path>,
    supervisor: Option<&AfAttachSupervisor>,
    pr_notices: &watch::Receiver<Vec<InboxItemRecord>>,
) -> (Vec<InboxItemRecord>, Value) {
    AF_INBOX_VERSION
        .get_or_init(AfInboxVersion::new)
        .versioned(|| computed_af_inbox_with_db(db, data_dir, supervisor, pr_notices))
}

pub fn split_af_inbox_ids(ids: Vec<String>) -> (Vec<String>, Vec<String>) {
    ids.into_iter().partition(|id| !is_af_inbox_id(id))
}

pub fn af_inbox_read_only_message(id: &str) -> String {
    if id.ends_with(&format!(":{WAIT_OVERDUE_KIND}")) {
        return format!(
            "Inbox item {id} is computed from how long the run has waited and is read-only; it clears when the wait ends, or when its af.progress deadline is raised or set to 0."
        );
    }
    if id.ends_with(&format!(":{ATTACH_NEEDS_INTERACTIVE_KIND}")) {
        return format!(
            "Inbox item {id} is computed by the attach loop and is read-only; check resolution.af.cause, update settings if needed and start a new run (already-started runs keep their launch arguments), or continue interactively on desktop."
        );
    }
    let attach_suffixes = [ATTACH_FAILED_KIND, ATTACH_STALLED_KIND];
    if attach_suffixes
        .iter()
        .any(|kind| id.ends_with(&format!(":{kind}")))
    {
        format!(
            "Inbox item {id} is computed by the attach loop and is read-only; use POST /api/af/attach/retry."
        )
    } else if id.ends_with(&format!(":{CONFLICT_KIND}")) {
        format!(
            "Inbox item {id} is computed from overlapping worktree changes and is read-only; remove the overlapping paths from one of the worktrees or slices, or have a person decide which work lands first."
        )
    } else if af_desk_db::parse_work_run_failed_inbox_id(id).is_some() {
        format!(
            "Inbox item {id} is computed from an archived parent conversation's failed work task; dismiss it with POST /api/inbox/dismiss and review the task in that conversation's work-task list."
        )
    } else {
        format!("Inbox item {id} is computed from af and is read-only.")
    }
}

fn computed_item(card: &AttachBlockedCard) -> Option<InboxItemRecord> {
    let kind = card.inbox_kind()?;
    let id = card.inbox_id()?;
    let updated_at = card
        .updated_ms
        .and_then(epoch_ms_to_rfc3339)
        .unwrap_or_else(now_iso);
    let created_at = card
        .since_ms
        .and_then(epoch_ms_to_rfc3339)
        .unwrap_or_else(|| updated_at.clone());
    let count = card.count.unwrap_or(1).max(1);
    let (notify, title, body, af) = if kind == ATTACH_FAILED_KIND {
        let until = card.until_ms.and_then(epoch_ms_to_rfc3339);
        (
            "failure",
            format!("워커 붙이기 실패: {}", card.card),
            format!(
                "워커가 시작 직후 {count}번 이어서 끝나 {}까지 붙이기를 쉽니다.",
                until.as_deref().unwrap_or("잠시 뒤")
            ),
            json!({
                "project": card.project,
                "cardKey": card.card,
                "run": card.run,
                "exitCode": card.exit_code,
                "stderrTail": card.stderr_tail,
                "backoffUntil": until,
            }),
        )
    } else if kind == ATTACH_NEEDS_INTERACTIVE_KIND {
        let cause = card
            .needs_interactive_cause
            .unwrap_or(NeedsInteractiveCause::ProjectSupervised);
        let body = match cause {
            NeedsInteractiveCause::OwnerCap => {
                "소유자 권한 상한(settings.autonomy.ownerCap) 때문에 비대화형 권한 인자 없이 시작되어 자동 붙이기를 멈췄습니다. 이미 시작한 run의 실행 인자는 바뀌지 않으므로, 설정을 높인 뒤 새 run으로 다시 시작하거나 데스크톱 터미널에서 대화형으로 이어서 진행하세요."
            }
            NeedsInteractiveCause::UnattendedCap => {
                "무인 권한 상한(settings.autonomy.unattendedCap) 때문에 비대화형 권한 인자 없이 시작되어 자동 붙이기를 멈췄습니다. 이미 시작한 run의 실행 인자는 바뀌지 않으므로, 설정을 높인 뒤 새 run으로 다시 시작하거나 데스크톱 터미널에서 대화형으로 이어서 진행하세요."
            }
            NeedsInteractiveCause::SettingsUnreadable => {
                "settings.json을 읽지 못해 비대화형 권한 인자 없이 시작되어 자동 붙이기를 멈췄습니다. 이미 시작한 run의 실행 인자는 바뀌지 않으므로, settings.json을 복구한 뒤 새 run으로 다시 시작하거나 데스크톱 터미널에서 대화형으로 이어서 진행하세요."
            }
            NeedsInteractiveCause::ProjectSupervised => {
                "비대화형 권한 인자가 없는 상태(프로젝트 supervised/read_only 또는 미설정)로 시작되어 자동 붙이기를 멈췄습니다. 이미 시작한 run의 실행 인자는 바뀌지 않으므로, 프로젝트 권한을 확인한 뒤 새 run으로 다시 시작하거나 데스크톱 터미널에서 대화형으로 이어서 진행하세요."
            }
        };
        (
            "needs_you",
            format!("워커 붙이기 대기 (대화형 필요): {}", card.card),
            body.to_string(),
            json!({
                "project": card.project,
                "cardKey": card.card,
                "run": card.run,
                "reason": card.code,
                "cause": cause.as_str(),
                "restartRequired": true,
                "nextActions": cause.next_actions(),
            }),
        )
    } else {
        let fingerprint = card.stalled_fingerprint.clone().unwrap_or_default();
        (
            "needs_you",
            format!("워커 붙이기 멈춤: {}", card.card),
            format!(
                "워커가 {count}턴 동안 진전 없이 끝나 붙이기를 멈췄습니다. 다시 붙이기를 누르거나 터미널에서 이어서 진행하세요."
            ),
            json!({
                "project": card.project,
                "cardKey": card.card,
                "run": card.run,
                "attempt": { "task": fingerprint.attempt_task, "n": fingerprint.attempt_n },
                "waitingKind": fingerprint.waiting_kind,
                "cardState": fingerprint.card_state,
                "turns": count,
            }),
        )
    };
    Some(InboxItemRecord {
        id,
        kind: kind.to_string(),
        status: "open".to_string(),
        priority: "high".to_string(),
        notify: notify.to_string(),
        title,
        body: Some(body),
        project_id: Some(card.project.clone()),
        session_id: None,
        thread_id: None,
        item_id: None,
        request_id: card.request_id.clone(),
        issue: None,
        pr: None,
        automation_run_id: None,
        attempts: i64::from(count),
        created_at,
        updated_at,
        resolved_at: None,
        resolution: Some(json!({ "af": af })),
        questions: None,
    })
}

pub fn is_valid_text_decision_argv(argv: &[String]) -> bool {
    argv.len() == 9
        && argv[0] == "decision"
        && argv[1] == "answer"
        && argv[2] == "--worktree"
        && !argv[3].is_empty()
        && argv[4] == "--run"
        && !argv[5].is_empty()
        && argv[6] == "--id"
        && !argv[7].is_empty()
        && argv[8] == "--text-stdin"
}

pub fn is_valid_conditional_choice_argv(argv: &[String]) -> bool {
    argv.len() == 11
        && argv[0] == "decision"
        && argv[1] == "answer"
        && argv[2] == "--worktree"
        && !argv[3].is_empty()
        && argv[4] == "--run"
        && !argv[5].is_empty()
        && argv[6] == "--option"
        && !argv[7].is_empty()
        && !argv[7].starts_with('0')
        && argv[7].bytes().all(|b| b.is_ascii_digit())
        && argv[8] == "--if-unanswered"
        && argv[9] == "--"
        && !argv[10].is_empty()
}

fn parse_non_empty_argv(val: Option<&Value>) -> Option<Vec<String>> {
    let items = val?.as_array()?;
    if items.is_empty() {
        return None;
    }
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        let s = item.as_str()?;
        if s.is_empty() {
            return None;
        }
        out.push(s.to_string());
    }
    Some(out)
}

pub fn af_action_key(action: &Value) -> Option<String> {
    let obj = action.as_object()?;
    let op = obj.get("op").and_then(Value::as_str)?;
    if !matches!(op, "approve" | "spec_approve" | "spec_confirm" | "decide") {
        return None;
    }
    let approval_id = match obj.get("approval_id") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.as_str()),
        Some(_) => return None,
    };
    let token = match obj.get("token") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.as_str()),
        Some(_) => return None,
    };
    let rev = match obj.get("rev") {
        None | Some(Value::Null) => None,
        Some(Value::Number(n)) => Some(n.clone()),
        Some(_) => return None,
    };
    let decision = match obj.get("decision") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if !s.is_empty() => Some(s.as_str()),
        Some(_) => return None,
    };
    let argv = match obj.get("argv") {
        None | Some(Value::Null) => None,
        Some(v) => Some(parse_non_empty_argv(Some(v))?),
    };
    let input = match obj.get("input") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) if s == "text" => Some("text"),
        Some(_) => return None,
    };
    if op == "decide" {
        decision?;
    } else {
        argv.as_ref()?;
    }
    if input == Some("text") {
        if op != "decide" || !argv.as_deref().is_some_and(is_valid_text_decision_argv) {
            return None;
        }
        return serde_json::to_string(&json!([
            op,
            approval_id,
            token,
            rev,
            decision,
            argv,
            "text"
        ]))
        .ok();
    }
    serde_json::to_string(&json!([op, approval_id, token, rev, decision, argv])).ok()
}

pub fn af_action_choice_key(choice: &Value) -> Option<String> {
    let obj = choice.as_object()?;
    let label = obj.get("label").and_then(Value::as_str)?;
    if label.is_empty() {
        return None;
    }
    let value = match obj.get("value") {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.as_str()),
        Some(_) => return None,
    };
    let argv = parse_non_empty_argv(obj.get("argv"))?;
    serde_json::to_string(&json!([label, value, argv])).ok()
}

fn map_board_action_kind(op: &str) -> Option<&'static str> {
    match op {
        "approve" => Some("approval"),
        "decide" => Some("question"),
        "spec_approve" | "spec_confirm" => Some("spec_approval"),
        _ => None,
    }
}

fn build_board_action_resolution(
    entry: &ProjectedNeedsYouRun,
    action: &Value,
    idx: usize,
) -> Value {
    let mut payload_action = Map::new();
    let op = action.get("op").and_then(Value::as_str).unwrap_or("");
    payload_action.insert("op".to_string(), Value::String(op.to_string()));
    for key in [
        "label",
        "decision",
        "question",
        "delta",
        "approval_id",
        "token",
    ] {
        if let Some(s) = action.get(key).and_then(Value::as_str) {
            payload_action.insert(key.to_string(), Value::String(s.to_string()));
        }
    }
    if let Some(input) = action.get("input").and_then(Value::as_str)
        && input == "text"
    {
        payload_action.insert("input".to_string(), Value::String("text".to_string()));
    }
    if let Some(rev) = action.get("rev").and_then(Value::as_number) {
        payload_action.insert("rev".to_string(), Value::Number(rev.clone()));
    }
    if let Some(argv) = action.get("argv").filter(|v| v.is_array()) {
        payload_action.insert("argv".to_string(), argv.clone());
    }
    if let Some(choices) = action.get("choices").filter(|v| v.is_array()) {
        payload_action.insert("choices".to_string(), choices.clone());
    }

    let action_key = af_action_key(action);
    let body = match (entry.run.as_deref(), action_key) {
        (Some(run), Some(key)) => json!({
            "project": entry.project,
            "run": run,
            "op": op,
            "index": idx,
            "action_key": key,
        }),
        _ => Value::Null,
    };

    let mut af = Map::new();
    af.insert("op".to_string(), Value::String("act".to_string()));
    af.insert(
        "endpoint".to_string(),
        Value::String("/api/af/act".to_string()),
    );
    af.insert("body".to_string(), body);
    af.insert("project".to_string(), Value::String(entry.project.clone()));
    af.insert("cardKey".to_string(), Value::String(entry.card_key.clone()));
    af.insert("action".to_string(), Value::Object(payload_action));
    if let Some(run) = &entry.run {
        af.insert("run".to_string(), Value::String(run.clone()));
    }
    if let Some(argv) = action.get("argv").filter(|v| v.is_array()) {
        af.insert("argv".to_string(), argv.clone());
    }
    json!({ "af": Value::Object(af) })
}

fn deterministic_board_entry_timestamp(entry: &ProjectedNeedsYouRun) -> String {
    entry
        .row_json
        .as_ref()
        .and_then(|row| {
            row.get("waiting")
                .and_then(|w| w.get("since"))
                .and_then(Value::as_str)
                .or_else(|| row.get("updated_at").and_then(Value::as_str))
                .or_else(|| row.get("created_at").and_then(Value::as_str))
        })
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(ToString::to_string)
        .unwrap_or_else(|| "1970-01-01T00:00:00Z".to_string())
}

fn computed_board_inbox(data_dir: &Path) -> Vec<InboxItemRecord> {
    let entries = ProjectionReader::for_data_dir(data_dir).list_needs_you_board_entries();
    let mut items = Vec::new();
    for entry in entries {
        let timestamp = deterministic_board_entry_timestamp(&entry);
        let actions = entry
            .row_json
            .as_ref()
            .and_then(|row| row.get("actions"))
            .and_then(Value::as_array);
        let mut emitted = false;
        if let Some(actions) = actions {
            for (idx, action) in actions.iter().enumerate() {
                let Some(op) = action.get("op").and_then(Value::as_str) else {
                    continue;
                };
                let Some(kind) = map_board_action_kind(op) else {
                    continue;
                };
                emitted = true;
                let title = action
                    .get("label")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(ToString::to_string)
                    .unwrap_or_else(|| match entry.title.as_deref() {
                        Some(t) if !t.is_empty() => format!("Action needed: {t}"),
                        _ => format!("Action needed: {}", entry.card_key),
                    });
                let body = action
                    .get("question")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .or_else(|| {
                        action
                            .get("delta")
                            .and_then(Value::as_str)
                            .filter(|s| !s.is_empty())
                    })
                    .map(ToString::to_string)
                    .or_else(|| {
                        entry
                            .title
                            .as_deref()
                            .filter(|t| !t.is_empty())
                            .map(|t| format!("Action required for {t}"))
                    });
                let id = format!("af:{}:{}:{kind}:{idx}", entry.project, entry.card_key);
                let resolution = build_board_action_resolution(&entry, action, idx);
                items.push(InboxItemRecord {
                    id,
                    kind: kind.to_string(),
                    status: "open".to_string(),
                    priority: "high".to_string(),
                    notify: "needs_you".to_string(),
                    title,
                    body,
                    project_id: Some(entry.project.clone()),
                    session_id: None,
                    thread_id: None,
                    item_id: None,
                    request_id: entry.request_id.clone(),
                    issue: None,
                    pr: None,
                    automation_run_id: None,
                    attempts: 1,
                    created_at: timestamp.clone(),
                    updated_at: timestamp.clone(),
                    resolved_at: None,
                    resolution: Some(resolution),
                    questions: None,
                });
            }
        }
        if !emitted {
            let waiting_human = entry
                .row_json
                .as_ref()
                .and_then(|row| row.get("waiting"))
                .and_then(|w| w.get("kind"))
                .and_then(Value::as_str)
                == Some("human");
            if waiting_human {
                let id = format!("af:{}:{}:approval", entry.project, entry.card_key);
                let title = match entry.title.as_deref() {
                    Some(t) if !t.is_empty() => format!("Action needed: {t}"),
                    _ => format!("Action needed: {}", entry.card_key),
                };
                items.push(InboxItemRecord {
                    id,
                    kind: "approval".to_string(),
                    status: "open".to_string(),
                    priority: "high".to_string(),
                    notify: "needs_you".to_string(),
                    title,
                    body: None,
                    project_id: Some(entry.project.clone()),
                    session_id: None,
                    thread_id: None,
                    item_id: None,
                    request_id: entry.request_id.clone(),
                    issue: None,
                    pr: None,
                    automation_run_id: None,
                    attempts: 1,
                    created_at: timestamp.clone(),
                    updated_at: timestamp.clone(),
                    resolved_at: None,
                    resolution: Some(json!({
                        "af": {
                            "op": "act",
                            "endpoint": "/api/af/act",
                            "body": Value::Null,
                            "project": entry.project,
                            "cardKey": entry.card_key,
                            "run": entry.run,
                        }
                    })),
                    questions: None,
                });
            }
        }
    }
    items
}

fn computed_work_run_failed_items(db: &DeskDb, data_dir: &Path) -> Vec<InboxItemRecord> {
    if !crate::capability::pm_work_tasks_enabled_for_data_dir(Some(data_dir)) {
        return Vec::new();
    }
    let board_json =
        af_desk_db::ProjectionReader::for_data_dir(data_dir).work_board_snapshot_json();
    let Ok(items) = db.list_archived_parent_run_failed(board_json.as_ref()) else {
        return Vec::new();
    };
    if items.is_empty() {
        return Vec::new();
    }
    let aliases = Registry::aliases(db).ok();
    items
        .into_iter()
        .map(|entry| {
            let mut project_id = entry.project_id;
            if let Some(aliases) = aliases.as_ref() {
                aliases.public_id(&mut project_id);
            }
            let title = if entry.reason == "run_blocked" {
                format!("작업 막힘: {}", entry.title)
            } else {
                format!("작업 실패: {}", entry.title)
            };
            let body = if entry.reason == "run_blocked" {
                "보관된 부모 대화의 작업 실행이 막혔어요. 알림을 닫거나 보관된 대화의 작업 목록에서 상태를 확인해 주세요."
            } else {
                "보관된 부모 대화의 작업이 실패했어요. 알림을 닫거나 보관된 대화의 작업 목록에서 상태를 확인해 주세요."
            };
            InboxItemRecord {
                id: af_desk_db::work_run_failed_inbox_id(&project_id, &entry.task_id),
                kind: "run_failed".to_string(),
                status: "open".to_string(),
                priority: "high".to_string(),
                notify: "failure".to_string(),
                title,
                body: Some(body.to_string()),
                project_id: Some(project_id.clone()),
                session_id: Some(entry.parent_session_id.clone()),
                thread_id: None,
                item_id: None,
                request_id: None,
                issue: None,
                pr: None,
                automation_run_id: None,
                attempts: i64::from(entry.attempt + 1),
                created_at: entry.at.clone(),
                updated_at: entry.at,
                resolved_at: None,
                resolution: Some(json!({
                    "af": {
                        "project": project_id,
                        "taskId": entry.task_id,
                        "parentSessionId": entry.parent_session_id,
                        "run": entry.run_id,
                        "reason": entry.reason,
                    }
                })),
                questions: None,
            }
        })
        .collect()
}

pub fn computed_af_inbox_with_db(
    db: Option<&DeskDb>,
    data_dir: Option<&Path>,
    supervisor: Option<&AfAttachSupervisor>,
    pr_notices: &watch::Receiver<Vec<InboxItemRecord>>,
) -> Vec<InboxItemRecord> {
    let mut items = pr_notices.borrow().clone();
    if let Some(dir) = data_dir {
        if let Some(host) = supervisor.filter(|host| !host.is_class_b_off()) {
            items.extend(overdue_wait_items(dir, host.now_ms()));
        }
        items.extend(computed_board_inbox(dir));
        if let Some(db) = db {
            items.extend(computed_work_run_failed_items(db, dir));
        }
    }
    if let Some(supervisor) = supervisor {
        items.extend(
            supervisor
                .attach_report()
                .blocked
                .iter()
                .filter_map(computed_item),
        );
        items.extend(supervisor.conflicts().items());
    }
    items.sort_by(|a, b| a.id.cmp(&b.id));
    items
}

pub struct AfAttachRead {
    supervisor: Option<Arc<AfAttachSupervisor>>,
    db: Option<Arc<DeskDb>>,
    data_dir: Option<PathBuf>,
    pr_notices: watch::Receiver<Vec<InboxItemRecord>>,
}

impl AfAttachRead {
    pub fn new(
        supervisor: Option<Arc<AfAttachSupervisor>>,
        db: Option<Arc<DeskDb>>,
        data_dir: Option<PathBuf>,
        pr_notices: watch::Receiver<Vec<InboxItemRecord>>,
    ) -> Self {
        Self {
            supervisor,
            db,
            data_dir,
            pr_notices,
        }
    }
}

impl AfAttachReadView for AfAttachRead {
    fn attach_state(&self) -> Value {
        attach_contract_json(self.supervisor.as_deref())
    }

    fn computed_inbox(&self, project_id: Option<&str>) -> Vec<InboxItemRecord> {
        computed_af_inbox_with_db(
            self.db.as_deref(),
            self.data_dir.as_deref(),
            self.supervisor.as_deref(),
            &self.pr_notices,
        )
        .into_iter()
        .filter(|item| project_id.is_none_or(|pid| item.project_id.as_deref() == Some(pid)))
        .collect()
    }

    fn versioned_inbox(&self) -> (Vec<InboxItemRecord>, Value) {
        versioned_af_inbox_with_db(
            self.db.as_deref(),
            self.data_dir.as_deref(),
            self.supervisor.as_deref(),
            &self.pr_notices,
        )
    }

    fn snapshot_state_digest(&self) -> Option<String> {
        use sha2::{Digest, Sha256};

        let mut hasher = Sha256::new();
        let attach = attach_contract_json(self.supervisor.as_deref());
        if let Ok(encoded) = serde_json::to_vec(&attach) {
            hasher.update((encoded.len() as u64).to_le_bytes());
            hasher.update(&encoded);
        } else {
            return None;
        }
        if let Some(supervisor) = self.supervisor.as_deref() {
            hasher.update([u8::from(supervisor.is_class_b_off())]);
            let blocked = supervisor.attach_report().blocked;
            hasher.update((blocked.len() as u64).to_le_bytes());
            for card in &blocked {
                if card.inbox_kind().is_some()
                    && (card.since_ms.is_none() || card.updated_ms.is_none())
                {
                    return None;
                }
                hasher.update(card.project.as_bytes());
                hasher.update([0]);
                hasher.update(card.card.as_bytes());
                hasher.update([0]);
                hasher.update(card.run.as_bytes());
                hasher.update([0]);
                hasher.update(card.code.as_bytes());
                hasher.update([0]);
                hasher.update(card.until_ms.unwrap_or(0).to_le_bytes());
                hasher.update(card.count.unwrap_or(0).to_le_bytes());
                hasher.update(card.since_ms.unwrap_or(0).to_le_bytes());
                hasher.update(card.updated_ms.unwrap_or(0).to_le_bytes());
                hasher.update(card.exit_code.unwrap_or(0).to_le_bytes());
                let cause = format!("{:?}", card.needs_interactive_cause);
                hasher.update((cause.len() as u64).to_le_bytes());
                hasher.update(cause.as_bytes());
                if let Some(req_id) = card.request_id.as_deref() {
                    hasher.update([1]);
                    hasher.update((req_id.len() as u64).to_le_bytes());
                    hasher.update(req_id.as_bytes());
                } else {
                    hasher.update([0]);
                }
                let stalled = format!("{:?}", card.stalled_fingerprint);
                hasher.update((stalled.len() as u64).to_le_bytes());
                hasher.update(stalled.as_bytes());
                if let Some(tail) = card.stderr_tail.as_deref() {
                    hasher.update([1]);
                    hasher.update(tail.as_bytes());
                } else {
                    hasher.update([0]);
                }
                hasher.update([0xff]);
            }
            let conflicts = supervisor.conflicts().items();
            if let Ok(encoded) = serde_json::to_vec(&conflicts) {
                hasher.update((encoded.len() as u64).to_le_bytes());
                hasher.update(&encoded);
            } else {
                return None;
            }
        } else {
            hasher.update([2u8]);
        }
        let notices = self.pr_notices.borrow();
        if let Ok(encoded) = serde_json::to_vec(&*notices) {
            hasher.update((encoded.len() as u64).to_le_bytes());
            hasher.update(&encoded);
        } else {
            return None;
        }
        Some(format!("{:x}", hasher.finalize()))
    }
}

const DB_NOTIFY_SETTLE_DELAY: std::time::Duration = std::time::Duration::from_millis(150);

pub fn spawn_af_inbox_broadcaster(
    supervisor: &Arc<AfAttachSupervisor>,
    data_dir: PathBuf,
    db: Arc<DeskDb>,
    realtime: Arc<Batch4State>,
    mut pr_notices: watch::Receiver<Vec<InboxItemRecord>>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let mut changes = supervisor.subscribe_changes();
    let mut db_changes = realtime.db_notify_tx.subscribe();
    let weak = Arc::downgrade(supervisor);
    tokio::spawn(async move {
        let mut last_sent = Value::Array(Vec::new());
        loop {
            tokio::select! {
                changed = changes.changed() => {
                    if changed.is_err() {
                        break;
                    }
                }
                noticed = pr_notices.changed() => {
                    if noticed.is_err() {
                        break;
                    }
                }
                db_changed = db_changes.recv() => {
                    if matches!(db_changed, Err(tokio::sync::broadcast::error::RecvError::Closed)) {
                        break;
                    }
                    let has_work_run_failed = last_sent
                        .as_array()
                        .is_some_and(|items| {
                            items.iter().any(|item| {
                                item.get("id")
                                    .and_then(Value::as_str)
                                    .is_some_and(|id| {
                                        af_desk_db::parse_work_run_failed_inbox_id(id).is_some()
                                    })
                            })
                        });
                    if !crate::capability::pm_work_tasks_enabled_for_data_dir(Some(&data_dir))
                        && !has_work_run_failed
                    {
                        db_changes = db_changes.resubscribe();
                        continue;
                    }
                    tokio::select! {
                        () = tokio::time::sleep(DB_NOTIFY_SETTLE_DELAY) => {}
                        stopped = shutdown_rx.changed() => {
                            if stopped.is_err() || *shutdown_rx.borrow() {
                                break;
                            }
                        }
                    }
                    db_changes = db_changes.resubscribe();
                }
                stopped = shutdown_rx.changed() => {
                    if stopped.is_err() || *shutdown_rx.borrow() {
                        break;
                    }
                }
            }
            let Some(supervisor) = weak.upgrade() else {
                break;
            };
            let peek_dir = data_dir.clone();
            let peek_sup = Arc::clone(&supervisor);
            let peek_notices = pr_notices.clone();
            let Ok(peek) = run_db(&db, move |db| {
                Ok(serde_json::to_value(computed_af_inbox_with_db(
                    Some(db),
                    Some(&peek_dir),
                    Some(&peek_sup),
                    &peek_notices,
                ))
                .unwrap_or(Value::Null))
            })
            .await
            else {
                continue;
            };
            drop(supervisor);
            if peek == last_sent {
                continue;
            }
            let Some(supervisor) = weak.upgrade() else {
                break;
            };
            let frame_dir = data_dir.clone();
            let frame_sup = Arc::clone(&supervisor);
            let frame_notices = pr_notices.clone();
            let Ok((mut items, computed, version)) = run_db(&db, move |db| {
                let mut items = db.list_inbox(Some("open"), None, AF_INBOX_FRAME_DB_LIMIT)?;
                let mut ids = items
                    .iter_mut()
                    .filter_map(|item| item.project_id.as_mut())
                    .peekable();
                if ids.peek().is_some() {
                    let registry = Registry::aliases(db)?;
                    for id in ids {
                        registry.public_id(id);
                    }
                }
                let (computed, version) = versioned_af_inbox_with_db(
                    Some(db),
                    Some(&frame_dir),
                    Some(&frame_sup),
                    &frame_notices,
                );
                Ok((items, computed, version))
            })
            .await
            else {
                continue;
            };
            drop(supervisor);
            last_sent = serde_json::to_value(&computed).unwrap_or(Value::Null);
            realtime.publish_computed_af_inbox(computed.clone());
            items.extend(computed);
            realtime.publish_frame(json!({
                "type": "inbox",
                "items": items,
                "afInboxVersion": version,
            }));
        }
    });
}

#[cfg(test)]
mod tests {
    use std::sync::mpsc;
    use std::time::Duration;

    use super::*;

    #[test]
    fn versioned_computes_and_allocates_the_revision_as_one_step() {
        let version = Arc::new(AfInboxVersion::new());
        let (entered_tx, entered_rx) = mpsc::channel();
        let (release_tx, release_rx) = mpsc::channel::<()>();
        let slow = {
            let version = Arc::clone(&version);
            std::thread::spawn(move || {
                version.versioned(|| {
                    entered_tx.send(()).expect("signal entered");
                    release_rx.recv().expect("release slow compute");
                    "slow"
                })
            })
        };
        entered_rx.recv().expect("slow compute entered");
        let (fast_tx, fast_rx) = mpsc::channel();
        let fast = {
            let version = Arc::clone(&version);
            std::thread::spawn(move || {
                let out = version.versioned(|| "fast");
                fast_tx.send(()).expect("signal fast done");
                out
            })
        };
        assert!(
            fast_rx.recv_timeout(Duration::from_millis(200)).is_err(),
            "a second slice must wait for the slice being computed"
        );
        release_tx.send(()).expect("release");
        let (_, slow_version) = slow.join().expect("slow thread");
        let (_, fast_version) = fast.join().expect("fast thread");
        assert_eq!(slow_version["serverId"], fast_version["serverId"]);
        assert_eq!(slow_version["revision"], 1);
        assert_eq!(fast_version["revision"], 2);
    }

    #[test]
    fn computed_board_inbox_is_deterministic_across_repeated_polls() {
        let dir =
            std::env::temp_dir().join(format!("af-computed-inbox-stable-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let snapshot = json!({
            "schema": "af-board/1",
            "state_root": "/tmp/state",
            "global": { "hold": null, "roles": [] },
            "self": { "version": "2.0.0-alpha.2" },
            "projects": [{
                "id": "proj-det",
                "path": "/tmp/proj-det",
                "kit": { "version": "2.0.0-alpha.2" },
                "board": {
                    "schema": "af-board/1",
                    "runs": [{
                        "run": "run-det-1",
                        "origin": "card:det-1",
                        "desired": "live",
                        "card_state": "NEEDS_YOU",
                        "waiting": { "kind": "human", "since": "2026-12-15T01:02:03Z" },
                        "actions": [{
                            "op": "approve",
                            "label": "Approve deterministic",
                            "approval_id": "tok-det",
                            "argv": ["continue", "--run", "run-det-1", "--approve", "tok-det"]
                        }]
                    }],
                    "requests": [],
                    "cards": [{
                        "key": "det-1",
                        "origin": "card:det-1",
                        "title": "Det Card",
                        "provider": "claude",
                        "host": "host-1",
                        "request_id": "req-det-1",
                        "run": "run-det-1",
                        "card_state": "NEEDS_YOU"
                    }],
                    "prs": [],
                    "roles": [],
                    "scope": null,
                    "control": { "hold": null },
                    "project": { "id": "proj-det" },
                    "capacity": { "max_live_runs": 2, "counted": 1 }
                }
            }]
        });
        assert!(
            af_desk_db::ProjectionWriter::for_data_dir(&dir)
                .apply_snapshot_json(&snapshot.to_string())
                .expect("apply snapshot")
                .is_complete()
        );
        let first = serde_json::to_value(computed_board_inbox(&dir)).expect("first");
        std::thread::sleep(Duration::from_millis(15));
        let second = serde_json::to_value(computed_board_inbox(&dir)).expect("second");
        assert_eq!(first, second);
        assert_eq!(first[0]["createdAt"], "2026-12-15T01:02:03Z");
        assert_eq!(first[0]["updatedAt"], "2026-12-15T01:02:03Z");
        std::fs::remove_dir_all(&dir).expect("cleanup");
    }

    #[test]
    fn needs_interactive_inbox_item_reports_exact_cause_and_restart_notice() {
        let cases = [
            (
                NeedsInteractiveCause::OwnerCap,
                "owner_cap",
                json!(["raise_owner_cap", "continue_interactively_on_desktop"]),
                "settings.autonomy.ownerCap",
            ),
            (
                NeedsInteractiveCause::UnattendedCap,
                "unattended_cap",
                json!(["raise_unattended_cap", "continue_interactively_on_desktop"]),
                "settings.autonomy.unattendedCap",
            ),
            (
                NeedsInteractiveCause::SettingsUnreadable,
                "settings_unreadable",
                json!(["fix_settings_json", "continue_interactively_on_desktop"]),
                "settings.json",
            ),
            (
                NeedsInteractiveCause::ProjectSupervised,
                "project_supervised",
                json!(["continue_interactively_on_desktop"]),
                "supervised/read_only",
            ),
        ];
        for (cause, expected_cause, expected_actions, expected_needle) in cases {
            let card = AttachBlockedCard {
                project: "proj-a".to_string(),
                card: "card:1".to_string(),
                run: "run-1".to_string(),
                code: "needs_interactive_session".to_string(),
                needs_interactive_cause: Some(cause),
                until_ms: None,
                count: None,
                request_id: None,
                since_ms: Some(1_000_000),
                updated_ms: Some(1_000_000),
                exit_code: None,
                stderr_tail: None,
                stalled_fingerprint: None,
            };
            let item = computed_item(&card).expect("computed item");
            let af = &item.resolution.as_ref().expect("resolution")["af"];
            assert_eq!(af["cause"], expected_cause);
            assert_eq!(af["restartRequired"], true);
            assert_eq!(af["nextActions"], expected_actions);
            let body = item.body.as_deref().expect("body");
            assert!(body.contains(expected_needle), "{body}");
            assert!(body.contains("새 run"), "{body}");
            assert_eq!(
                af["nextActions"]
                    .as_array()
                    .expect("actions")
                    .iter()
                    .any(|a| a == "raise_owner_cap"),
                cause == NeedsInteractiveCause::OwnerCap
            );
        }
        let msg = af_inbox_read_only_message("af:proj-a:card:1:attach_needs_interactive");
        assert!(msg.contains("resolution.af.cause"), "{msg}");
        assert!(!msg.contains("raise settings.autonomy.ownerCap"), "{msg}");
    }

    #[tokio::test]
    async fn broadcaster_forwards_non_empty_computed_af_items_to_push_channel() {
        let dir =
            std::env::temp_dir().join(format!("af-broadcaster-push-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let db = Arc::new(
            DeskDb::open(
                &dir.join("agentflow.db"),
                Some(&af_desk_db::test_support::migrations_dir()),
            )
            .expect("open db"),
        );
        let realtime = Arc::new(Batch4State::default());
        let mut af_rx = realtime.subscribe_computed_af_inbox();
        let mut frame_rx = realtime.subscribe_frames();
        let (shutdown_tx, shutdown_rx) = watch::channel(false);
        let (pr_tx, pr_rx) = watch::channel(Vec::new());
        let supervisor = AfAttachSupervisor::new(
            dir.clone(),
            crate::routes_wave0::HostRuntimeState::new(crate::config::HostMode::Normal)
                .mode_handle(),
            None,
            shutdown_rx.clone(),
            crate::features::af_cli::attach::AfAttachConfig::default(),
        );
        spawn_af_inbox_broadcaster(
            &supervisor,
            dir.clone(),
            Arc::clone(&db),
            Arc::clone(&realtime),
            pr_rx,
            shutdown_rx,
        );

        let item = InboxItemRecord {
            id: "af:proj-a:card-1:run-1:pr_unreachable".to_string(),
            kind: "run_failed".to_string(),
            status: "open".to_string(),
            priority: "high".to_string(),
            notify: "failure".to_string(),
            title: "PR unreachable".to_string(),
            body: Some("secret stderr".to_string()),
            project_id: Some("proj-a".to_string()),
            session_id: None,
            thread_id: None,
            item_id: None,
            request_id: None,
            issue: None,
            pr: None,
            automation_run_id: None,
            attempts: 1,
            created_at: "2026-12-27T00:00:00Z".to_string(),
            updated_at: "2026-12-27T00:00:00Z".to_string(),
            resolved_at: None,
            resolution: Some(json!({ "af": { "project": "proj-a", "run": "run-1" } })),
            questions: None,
        };
        pr_tx.send(vec![item.clone()]).expect("send pr notice");
        let forwarded = tokio::time::timeout(Duration::from_secs(5), af_rx.recv())
            .await
            .expect("forwarded timeout")
            .expect("forwarded items");
        assert_eq!(forwarded.len(), 1);
        assert_eq!(forwarded[0].id, item.id);
        let frame = tokio::time::timeout(Duration::from_secs(5), frame_rx.recv())
            .await
            .expect("frame timeout")
            .expect("frame");
        assert!(frame.contains(&item.id), "{frame}");

        pr_tx.send(Vec::new()).expect("clear pr notices");
        let cleared = tokio::time::timeout(Duration::from_secs(5), af_rx.recv())
            .await
            .expect("cleared push snapshot timeout")
            .expect("cleared push snapshot");
        assert!(cleared.is_empty(), "{cleared:?}");
        let _ = tokio::time::timeout(Duration::from_secs(5), frame_rx.recv())
            .await
            .expect("clear frame timeout")
            .expect("clear frame");

        let _ = shutdown_tx.send(true);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
