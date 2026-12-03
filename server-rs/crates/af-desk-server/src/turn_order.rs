use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::Duration;

use af_desk_db::{DbError, DeskDb};
use tokio::sync::Notify;

use crate::routes_batch4::{Batch4State, sync_db_events_and_notify};

const ABANDONED_FAILURE_CONTENT: &str = "실행 실패 · 작업이 비정상 종료되었습니다.";
const ABANDON_RETRY_MAX_ATTEMPTS: usize = 3;

static SHARED_TURN_ORDER_REGISTRY: OnceLock<Arc<TurnOrderRegistry>> = OnceLock::new();

pub fn shared_turn_order_registry() -> Arc<TurnOrderRegistry> {
    Arc::clone(SHARED_TURN_ORDER_REGISTRY.get_or_init(|| Arc::new(TurnOrderRegistry::new())))
}

struct ConversationQueue {
    order: VecDeque<i64>,
    wake: Arc<Notify>,
}

impl ConversationQueue {
    fn new() -> Self {
        Self {
            order: VecDeque::new(),
            wake: Arc::new(Notify::new()),
        }
    }
}

pub struct TurnEnqueueMeta {
    pub conversation_id: String,
    pub user_seq: i64,
    pub assistant_message_id: String,
    pub db: DeskDb,
}

#[derive(Default)]
pub struct TurnOrderRegistry {
    inner: Mutex<HashMap<String, ConversationQueue>>,
}

impl TurnOrderRegistry {
    pub fn new() -> Self {
        Self {
            inner: Mutex::new(HashMap::new()),
        }
    }

    fn lock_inner(&self) -> MutexGuard<'_, HashMap<String, ConversationQueue>> {
        self.inner.lock().unwrap_or_else(|err| err.into_inner())
    }

    pub fn enqueue_with_commit<T, E>(
        self: &Arc<Self>,
        commit: impl FnOnce() -> Result<(T, Option<TurnEnqueueMeta>), E>,
    ) -> Result<(T, Option<TurnTicket>), E> {
        let mut guard = self.lock_inner();
        let (value, maybe_meta) = commit()?;
        let ticket = maybe_meta.map(|meta| {
            let queue = guard
                .entry(meta.conversation_id.clone())
                .or_insert_with(ConversationQueue::new);
            queue.order.push_back(meta.user_seq);
            TurnTicket {
                conversation_id: meta.conversation_id,
                user_seq: meta.user_seq,
                assistant_message_id: meta.assistant_message_id,
                db: meta.db,
                realtime: Mutex::new(None),
                registry: Arc::clone(self),
                terminal_committed: AtomicBool::new(false),
                queue_released: AtomicBool::new(false),
            }
        });
        drop(guard);
        Ok((value, ticket))
    }

    pub fn queue_snapshot(&self, conversation_id: &str) -> Vec<i64> {
        let guard = self.lock_inner();
        guard
            .get(conversation_id)
            .map(|q| q.order.iter().copied().collect())
            .unwrap_or_default()
    }
}

pub struct TurnTicket {
    conversation_id: String,
    user_seq: i64,
    assistant_message_id: String,
    db: DeskDb,
    realtime: Mutex<Option<Arc<Batch4State>>>,
    registry: Arc<TurnOrderRegistry>,
    terminal_committed: AtomicBool,
    queue_released: AtomicBool,
}

impl TurnTicket {
    pub fn conversation_id(&self) -> &str {
        &self.conversation_id
    }

    pub fn user_seq(&self) -> i64 {
        self.user_seq
    }

    pub fn assistant_message_id(&self) -> &str {
        &self.assistant_message_id
    }

    pub fn is_terminal_committed(&self) -> bool {
        self.terminal_committed.load(Ordering::Acquire)
    }

    pub fn attach_realtime(&self, realtime: Arc<Batch4State>) {
        let mut guard = self.realtime.lock().unwrap_or_else(|err| err.into_inner());
        *guard = Some(realtime);
    }

    pub fn mark_terminal_committed(&self) {
        self.terminal_committed.store(true, Ordering::Release);
    }

    pub fn release_queue_slot(&self) {
        if self.queue_released.swap(true, Ordering::AcqRel) {
            return;
        }
        let wake = {
            let mut guard = self.registry.lock_inner();
            let mut wake_handle = None;
            let mut remove_empty = false;
            if let Some(queue) = guard.get_mut(&self.conversation_id) {
                if let Some(pos) = queue.order.iter().position(|seq| *seq == self.user_seq) {
                    queue.order.remove(pos);
                }
                wake_handle = Some(Arc::clone(&queue.wake));
                remove_empty = queue.order.is_empty();
            }
            if remove_empty {
                guard.remove(&self.conversation_id);
            }
            wake_handle
        };
        if let Some(notify) = wake {
            notify.notify_waiters();
        }
    }

    pub async fn wait_until_head(&self) {
        loop {
            let notify = {
                let guard = self.registry.lock_inner();
                let Some(queue) = guard.get(&self.conversation_id) else {
                    return;
                };
                if queue.order.front().copied() == Some(self.user_seq)
                    || !queue.order.contains(&self.user_seq)
                {
                    return;
                }
                Arc::clone(&queue.wake)
            };
            let notified = notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            {
                let guard = self.registry.lock_inner();
                let Some(queue) = guard.get(&self.conversation_id) else {
                    return;
                };
                if queue.order.front().copied() == Some(self.user_seq)
                    || !queue.order.contains(&self.user_seq)
                {
                    return;
                }
            }
            notified.await;
        }
    }
}

fn abandon_open_bot_message_with_retries(db: &DeskDb, message_id: &str) -> bool {
    for attempt in 1..=ABANDON_RETRY_MAX_ATTEMPTS {
        match db.abandon_open_bot_message(message_id, ABANDONED_FAILURE_CONTENT) {
            Ok(updated) => return updated,
            Err(
                DbError::NotFound { .. }
                | DbError::Conflict {
                    code: "bot_message_phase_conflict",
                    ..
                },
            ) => return false,
            Err(err) => {
                if attempt < ABANDON_RETRY_MAX_ATTEMPTS {
                    std::thread::sleep(Duration::from_millis(25 * attempt as u64));
                } else {
                    eprintln!("Failed to abandon bot message {message_id} on ticket drop: {err}");
                }
            }
        }
    }
    false
}

impl Drop for TurnTicket {
    fn drop(&mut self) {
        self.release_queue_slot();
        if self.terminal_committed.load(Ordering::Acquire) {
            return;
        }
        let db = self.db.clone();
        let message_id = self.assistant_message_id.clone();
        let realtime = self
            .realtime
            .lock()
            .unwrap_or_else(|err| err.into_inner())
            .clone();
        if let Ok(handle) = tokio::runtime::Handle::try_current() {
            let notify_handle = handle.clone();
            drop(handle.spawn_blocking(move || {
                let updated = abandon_open_bot_message_with_retries(&db, &message_id);
                if updated && let Some(rt) = realtime {
                    let db_arc = Arc::new(db);
                    notify_handle.spawn(async move {
                        sync_db_events_and_notify(&db_arc, &rt).await;
                    });
                }
            }));
        } else {
            let _ = abandon_open_bot_message_with_retries(&db, &message_id);
        }
    }
}
