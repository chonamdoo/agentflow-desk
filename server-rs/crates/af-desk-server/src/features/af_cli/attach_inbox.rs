use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, OnceLock};

use af_desk_db::write::{new_uuid, now_iso};
use af_desk_db::{DeskDb, InboxItemRecord};
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::event_hub::Batch4State;
use crate::features::af_cli::attach::{
    ATTACH_FAILED_KIND, ATTACH_STALLED_KIND, AfAttachSupervisor, AttachBlockedCard,
    attach_contract_json, epoch_ms_to_rfc3339,
};
use crate::routes_batch1::{AF_INBOX_ID_PREFIX, AfAttachReadView, run_db};

pub const AF_INBOX_READ_ONLY_CODE: &str = "af_inbox_read_only";
pub const AF_INBOX_FRAME_DB_LIMIT: usize = 500;

struct AfInboxVersion {
    server_id: String,
    revision: AtomicU64,
}

static AF_INBOX_VERSION: OnceLock<AfInboxVersion> = OnceLock::new();

pub fn next_af_inbox_version() -> Value {
    let version = AF_INBOX_VERSION.get_or_init(|| AfInboxVersion {
        server_id: new_uuid(),
        revision: AtomicU64::new(0),
    });
    let revision = version.revision.fetch_add(1, Ordering::SeqCst) + 1;
    json!({ "serverId": version.server_id, "revision": revision })
}

pub fn is_af_inbox_id(id: &str) -> bool {
    id.starts_with(AF_INBOX_ID_PREFIX)
}

pub fn split_af_inbox_ids(ids: Vec<String>) -> (Vec<String>, Vec<String>) {
    ids.into_iter().partition(|id| !is_af_inbox_id(id))
}

pub fn af_inbox_read_only_message(id: &str) -> String {
    let attach_suffixes = [ATTACH_FAILED_KIND, ATTACH_STALLED_KIND];
    if attach_suffixes
        .iter()
        .any(|kind| id.ends_with(&format!(":{kind}")))
    {
        format!(
            "Inbox item {id} is computed by the attach loop and is read-only; use POST /api/af/attach/retry."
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
    })
}

pub fn computed_af_inbox(supervisor: Option<&AfAttachSupervisor>) -> Vec<InboxItemRecord> {
    let Some(supervisor) = supervisor else {
        return Vec::new();
    };
    let mut items: Vec<InboxItemRecord> = supervisor
        .attach_report()
        .blocked
        .iter()
        .filter_map(computed_item)
        .collect();
    items.sort_by(|a, b| a.id.cmp(&b.id));
    items
}

pub struct AfAttachRead {
    supervisor: Option<Arc<AfAttachSupervisor>>,
}

impl AfAttachRead {
    pub fn new(supervisor: Option<Arc<AfAttachSupervisor>>) -> Self {
        Self { supervisor }
    }
}

impl AfAttachReadView for AfAttachRead {
    fn attach_state(&self) -> Value {
        attach_contract_json(self.supervisor.as_deref())
    }

    fn computed_inbox(&self, project_id: Option<&str>) -> Vec<InboxItemRecord> {
        computed_af_inbox(self.supervisor.as_deref())
            .into_iter()
            .filter(|item| project_id.is_none_or(|pid| item.project_id.as_deref() == Some(pid)))
            .collect()
    }

    fn next_inbox_version(&self) -> Value {
        next_af_inbox_version()
    }
}

pub fn spawn_af_inbox_broadcaster(
    supervisor: &Arc<AfAttachSupervisor>,
    db: Arc<DeskDb>,
    realtime: Arc<Batch4State>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let mut changes = supervisor.subscribe_changes();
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
                _ = shutdown_rx.wait_for(|v| *v) => break,
            }
            let Some(supervisor) = weak.upgrade() else {
                break;
            };
            let computed = computed_af_inbox(Some(&supervisor));
            drop(supervisor);
            let current = serde_json::to_value(&computed).unwrap_or(Value::Null);
            if current == last_sent {
                continue;
            }
            last_sent = current;
            let mut items = run_db(&db, |d| {
                d.list_inbox(Some("open"), None, AF_INBOX_FRAME_DB_LIMIT)
            })
            .await
            .unwrap_or_default();
            items.extend(computed);
            realtime.publish_frame(json!({
                "type": "inbox",
                "items": items,
                "afInboxVersion": next_af_inbox_version(),
            }));
        }
    });
}
