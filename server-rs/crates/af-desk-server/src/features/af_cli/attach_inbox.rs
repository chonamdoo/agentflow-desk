use std::sync::{Arc, Mutex, OnceLock};

use af_desk_db::write::{new_uuid, now_iso};
use af_desk_db::{DeskDb, InboxItemRecord};
use serde_json::{Value, json};
use tokio::sync::watch;

use crate::event_hub::Batch4State;
use crate::features::af_cli::attach::{
    ATTACH_FAILED_KIND, ATTACH_STALLED_KIND, AfAttachSupervisor, AttachBlockedCard,
    attach_contract_json, epoch_ms_to_rfc3339,
};
use crate::features::read_api::registry::Registry;
use crate::routes_batch1::{AF_INBOX_ID_PREFIX, AfAttachReadView, run_db};

pub const AF_INBOX_READ_ONLY_CODE: &str = "af_inbox_read_only";
pub const AF_INBOX_FRAME_DB_LIMIT: usize = 500;

struct AfInboxVersion {
    server_id: String,
    revision: Mutex<u64>,
}

impl AfInboxVersion {
    fn new() -> Self {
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

pub fn versioned_af_inbox(
    supervisor: Option<&AfAttachSupervisor>,
) -> (Vec<InboxItemRecord>, Value) {
    AF_INBOX_VERSION
        .get_or_init(AfInboxVersion::new)
        .versioned(|| computed_af_inbox(supervisor))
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

    fn versioned_inbox(&self) -> (Vec<InboxItemRecord>, Value) {
        versioned_af_inbox(self.supervisor.as_deref())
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
            let peek =
                serde_json::to_value(computed_af_inbox(Some(&supervisor))).unwrap_or(Value::Null);
            drop(supervisor);
            if peek == last_sent {
                continue;
            }
            let Ok(mut items) = run_db(&db, |db| {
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
                Ok(items)
            })
            .await
            else {
                continue;
            };
            let Some(supervisor) = weak.upgrade() else {
                break;
            };
            let (computed, version) = versioned_af_inbox(Some(&supervisor));
            drop(supervisor);
            last_sent = serde_json::to_value(&computed).unwrap_or(Value::Null);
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
}
