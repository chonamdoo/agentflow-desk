use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use af_desk_db::mobile_push::MobilePushTokenRecord;
use af_desk_db::rusqlite::OptionalExtension;
use af_desk_db::{DbError, DeskDb, InboxItemRecord, SessionRecord, read_settings_json};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::broadcast::error::RecvError;
use tokio::sync::{Notify, Semaphore, watch};
use tokio::time::Instant;

use super::mobile_parity::{MobileParityState, PushMessage, clean_push_name};
use crate::af_inbox_id::is_af_inbox_id;
use crate::approved_recall::RecallProjectScope;
use crate::batch2_state::Batch2State;
use crate::event_hub::{Batch4State, RealtimeEvent};
use crate::features::af_cli::attach_inbox::af_action_key;
use crate::features::read_api::registry::Registry;
use crate::http_primitives::{is_valid_mobile_scope, run_db};

const MAX_PARALLEL_NOTICES: usize = 4;
const DELIVERY_ID_MAX_CHARS: usize = 200;
const MAX_SEEN_AF_KEYS: usize = 4096;
const MAX_AF_RETRY_ATTEMPTS: u8 = 3;
const AF_RETRY_DELAY: Duration = Duration::from_secs(2);
const SEEN_AF_KEYS_FLAG: &str = "mobile_push_seen_af_keys";

struct Notice {
    category: Option<String>,
    text: &'static str,
    project_id: Option<String>,
    session_id: Option<String>,
    delivery_id: String,
}

#[derive(Default)]
struct SeenAfKeys {
    order: VecDeque<String>,
    keys: HashSet<String>,
    active: HashSet<String>,
    in_flight: HashSet<String>,
    persisted: HashSet<String>,
    loaded: bool,
    generation: u64,
    persisted_generation: u64,
}

impl SeenAfKeys {
    fn from_load_result(result: Result<Vec<String>, DbError>) -> Self {
        let mut seen = Self::default();
        if let Ok(loaded) = result {
            seen.merge_loaded(loaded);
            seen.loaded = true;
        }
        seen
    }

    fn merge_loaded(&mut self, loaded: Vec<String>) {
        let mut existing = VecDeque::new();
        for hash in loaded.into_iter().take(MAX_SEEN_AF_KEYS) {
            self.persisted.insert(hash.clone());
            if self.keys.insert(hash.clone()) {
                existing.push_back(hash);
            }
        }
        existing.append(&mut self.order);
        self.order = existing;
        self.loaded = true;
        self.evict_overflow();
    }

    fn contains(&self, hash: &str) -> bool {
        self.keys.contains(hash)
    }

    fn update_active(&mut self, active_hashes: HashSet<String>) {
        for hash in &active_hashes {
            if self.keys.contains(hash) {
                self.touch(hash);
            }
        }
        self.active = active_hashes;
        self.evict_overflow();
    }

    fn claim(&mut self, hash: String) -> bool {
        if !self.keys.insert(hash.clone()) {
            return false;
        }
        self.in_flight.insert(hash.clone());
        self.order.push_back(hash);
        self.evict_overflow();
        true
    }

    fn finish_success(&mut self, hash: &str) -> bool {
        let removed = self.in_flight.remove(hash);
        if removed {
            self.generation = self.generation.wrapping_add(1);
        }
        removed && self.keys.contains(hash)
    }

    fn release(&mut self, hash: &str) {
        self.in_flight.remove(hash);
        if self.persisted.contains(hash) {
            return;
        }
        if self.keys.remove(hash)
            && let Some(pos) = self.order.iter().position(|entry| entry == hash)
        {
            self.order.remove(pos);
        }
    }

    fn touch(&mut self, hash: &str) {
        if let Some(pos) = self.order.iter().position(|entry| entry == hash)
            && pos + 1 < self.order.len()
            && let Some(moved) = self.order.remove(pos)
        {
            self.order.push_back(moved);
        }
    }

    fn evict_overflow(&mut self) {
        if self.order.len() <= MAX_SEEN_AF_KEYS {
            return;
        }
        let len = self.order.len();
        let mut scanned = 0usize;
        while self.order.len() > MAX_SEEN_AF_KEYS && scanned < len {
            scanned += 1;
            let Some(candidate) = self.order.pop_front() else {
                break;
            };
            if self.active.contains(&candidate) || self.in_flight.contains(&candidate) {
                self.order.push_back(candidate);
            } else {
                self.keys.remove(&candidate);
                self.persisted.remove(&candidate);
            }
        }
    }

    fn snapshot_for_persist(&self) -> Option<(u64, Vec<String>)> {
        if !self.loaded || self.generation == self.persisted_generation {
            return None;
        }
        let mut ordered: Vec<String> = self
            .order
            .iter()
            .rev()
            .filter(|hash| !self.in_flight.contains(*hash) || self.persisted.contains(*hash))
            .take(MAX_SEEN_AF_KEYS)
            .cloned()
            .collect();
        ordered.reverse();
        Some((self.generation, ordered))
    }

    fn mark_persisted(&mut self, generation: u64, written: &[String]) {
        for hash in written {
            self.persisted.insert(hash.clone());
        }
        if generation > self.persisted_generation {
            self.persisted_generation = generation;
        }
    }
}

fn load_seen_af_keys(db: &DeskDb) -> Result<Vec<String>, DbError> {
    db.with_conn(|conn| {
        let mut stmt = conn.prepare("SELECT value FROM desk_flags WHERE key = ?1 LIMIT 1")?;
        let raw: Option<String> = stmt
            .query_row([SEEN_AF_KEYS_FLAG], |row| row.get(0))
            .optional()?;
        let Some(raw) = raw else {
            return Ok(Vec::new());
        };
        let Ok(parsed) = serde_json::from_str::<Vec<String>>(&raw) else {
            return Ok(Vec::new());
        };
        Ok(parsed
            .into_iter()
            .filter(|entry| {
                !entry.is_empty()
                    && entry.len() <= 64
                    && entry.bytes().all(|b| b.is_ascii_hexdigit())
            })
            .collect())
    })
}

async fn persist_seen_af_keys(
    db: &Arc<DeskDb>,
    seen_af: &Mutex<SeenAfKeys>,
    persist_lock: &tokio::sync::Mutex<()>,
) {
    let _guard = persist_lock.lock().await;
    let is_loaded = seen_af
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .loaded;
    if !is_loaded {
        let Ok(loaded) = run_db(db, load_seen_af_keys).await else {
            return;
        };
        seen_af
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .merge_loaded(loaded);
    }
    let Some((generation, keys)) = seen_af
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .snapshot_for_persist()
    else {
        return;
    };
    let Ok(payload) = serde_json::to_string(&keys) else {
        return;
    };
    let now_ms = chrono::Utc::now().timestamp_millis();
    if run_db(db, move |conn_db| {
        conn_db.with_write_tx(|tx| {
            tx.execute(
                "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
                af_desk_db::rusqlite::params![SEEN_AF_KEYS_FLAG, payload, now_ms],
            )?;
            Ok(())
        })
    })
    .await
    .is_ok()
    {
        seen_af
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .mark_persisted(generation, &keys);
    }
}

struct AfQueueState {
    latest: HashMap<String, InboxItemRecord>,
    pending: VecDeque<String>,
    pending_set: HashSet<String>,
    in_flight: HashSet<String>,
    attempts: HashMap<String, u8>,
    retry_due: BTreeMap<String, Instant>,
}

impl AfQueueState {
    fn new() -> Self {
        Self {
            latest: HashMap::new(),
            pending: VecDeque::new(),
            pending_set: HashSet::new(),
            in_flight: HashSet::new(),
            attempts: HashMap::new(),
            retry_due: BTreeMap::new(),
        }
    }

    fn apply_snapshot(
        &mut self,
        items: Vec<(String, InboxItemRecord)>,
        seen_af: &SeenAfKeys,
        enqueue: bool,
    ) -> HashSet<String> {
        let mut next = HashMap::with_capacity(items.len());
        let mut active = HashSet::with_capacity(items.len());
        let mut order = Vec::with_capacity(items.len());
        for (hash, item) in items {
            if active.insert(hash.clone()) {
                order.push(hash.clone());
            }
            next.insert(hash, item);
        }
        self.latest = next;
        self.attempts.retain(|hash, _| active.contains(hash));
        self.retry_due.retain(|hash, _| active.contains(hash));
        self.pending.retain(|hash| active.contains(hash));
        self.pending_set.retain(|hash| active.contains(hash));
        if enqueue {
            for hash in order {
                if !seen_af.contains(&hash)
                    && !self.in_flight.contains(&hash)
                    && !self.retry_due.contains_key(&hash)
                    && self.pending_set.insert(hash.clone())
                {
                    self.pending.push_back(hash);
                }
            }
        }
        active
    }

    fn promote_due_retries(&mut self, now: Instant) {
        let ready: Vec<String> = self
            .retry_due
            .iter()
            .filter_map(|(hash, due)| (*due <= now).then_some(hash.clone()))
            .collect();
        for hash in ready {
            self.retry_due.remove(&hash);
            if self.latest.contains_key(&hash)
                && !self.in_flight.contains(&hash)
                && self.pending_set.insert(hash.clone())
            {
                self.pending.push_back(hash);
            }
        }
    }

    fn next_retry_deadline(&self) -> Option<Instant> {
        self.retry_due.values().copied().min()
    }

    fn pop_next_pending(&mut self, seen_af: &mut SeenAfKeys) -> Option<(String, InboxItemRecord)> {
        while let Some(hash) = self.pending.pop_front() {
            self.pending_set.remove(&hash);
            let Some(item) = self.latest.get(&hash).cloned() else {
                continue;
            };
            if self.in_flight.contains(&hash) || !seen_af.claim(hash.clone()) {
                continue;
            }
            self.in_flight.insert(hash.clone());
            return Some((hash, item));
        }
        None
    }

    fn is_active(&self, hash: &str) -> bool {
        self.latest.contains_key(hash)
    }

    fn finish_done(&mut self, hash: &str) {
        self.in_flight.remove(hash);
        self.attempts.remove(hash);
        self.retry_due.remove(hash);
    }

    fn finish_retryable(&mut self, hash: &str, retry_delay: Duration) {
        self.in_flight.remove(hash);
        if !self.latest.contains_key(hash) {
            self.attempts.remove(hash);
            self.retry_due.remove(hash);
            return;
        }
        let count = self.attempts.entry(hash.to_string()).or_insert(0);
        if *count >= MAX_AF_RETRY_ATTEMPTS {
            return;
        }
        *count += 1;
        self.retry_due
            .insert(hash.to_string(), Instant::now() + retry_delay);
    }

    fn finish_aborted(&mut self, hash: &str) {
        self.in_flight.remove(hash);
    }
}

struct InFlightGuard {
    hash: String,
    seen_af: Arc<Mutex<SeenAfKeys>>,
    queue: Arc<Mutex<AfQueueState>>,
    notify: Arc<Notify>,
    settled: bool,
}

impl InFlightGuard {
    fn mark_done(&mut self, hash: &str) {
        self.settled = true;
        self.queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .finish_done(hash);
        self.notify.notify_one();
    }

    fn mark_retryable(&mut self, hash: &str, retry_delay: Duration) {
        self.settled = true;
        self.seen_af
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .release(hash);
        self.queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .finish_retryable(hash, retry_delay);
        self.notify.notify_one();
    }

    fn mark_dropped_inactive(&mut self, hash: &str) {
        self.settled = true;
        self.seen_af
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .release(hash);
        self.queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .finish_aborted(hash);
        self.notify.notify_one();
    }
}

impl Drop for InFlightGuard {
    fn drop(&mut self) {
        if self.settled {
            return;
        }
        self.seen_af
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .release(&self.hash);
        self.queue
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .finish_aborted(&self.hash);
        self.notify.notify_one();
    }
}

struct AfSchedulerEnv {
    db: Arc<DeskDb>,
    b2: Arc<Batch2State>,
    parity: Arc<MobileParityState>,
    seen_af: Arc<Mutex<SeenAfKeys>>,
    persist_lock: Arc<tokio::sync::Mutex<()>>,
    queue: Arc<Mutex<AfQueueState>>,
    notify: Arc<Notify>,
    retry_delay: Duration,
}

fn spawn_af_scheduler(env: Arc<AfSchedulerEnv>, mut shutdown_rx: watch::Receiver<bool>) {
    let slots = Arc::new(Semaphore::new(MAX_PARALLEL_NOTICES));
    tokio::spawn(async move {
        loop {
            let permit = tokio::select! {
                changed = shutdown_rx.changed() => {
                    if changed.is_err() || *shutdown_rx.borrow() {
                        break;
                    }
                    continue;
                }
                permit = Arc::clone(&slots).acquire_owned() => match permit {
                    Ok(permit) => permit,
                    Err(_) => break,
                },
            };

            let next = loop {
                if *shutdown_rx.borrow() {
                    return;
                }
                let notified = env.notify.notified();
                tokio::pin!(notified);
                notified.as_mut().enable();
                let (claimed, next_deadline) = {
                    let mut queue = env
                        .queue
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    let mut seen_af = env
                        .seen_af
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    queue.promote_due_retries(Instant::now());
                    if let Some(pair) = queue.pop_next_pending(&mut seen_af) {
                        (Some(pair), None)
                    } else {
                        (None, queue.next_retry_deadline())
                    }
                };
                if let Some(pair) = claimed {
                    break pair;
                }
                match next_deadline {
                    Some(deadline) => {
                        tokio::select! {
                            changed = shutdown_rx.changed() => {
                                if changed.is_err() || *shutdown_rx.borrow() {
                                    return;
                                }
                            }
                            _ = notified => {}
                            _ = tokio::time::sleep_until(deadline) => {}
                        }
                    }
                    None => {
                        tokio::select! {
                            changed = shutdown_rx.changed() => {
                                if changed.is_err() || *shutdown_rx.borrow() {
                                    return;
                                }
                            }
                            _ = notified => {}
                        }
                    }
                }
            };

            let (key_hash, item) = next;
            let env = Arc::clone(&env);
            tokio::spawn(async move {
                let _permit = permit;
                let mut guard = InFlightGuard {
                    hash: key_hash.clone(),
                    seen_af: Arc::clone(&env.seen_af),
                    queue: Arc::clone(&env.queue),
                    notify: Arc::clone(&env.notify),
                    settled: false,
                };
                if !env
                    .queue
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .is_active(&key_hash)
                {
                    guard.mark_dropped_inactive(&key_hash);
                    return;
                }
                let outcome = notify_computed_af(&env, &key_hash, item).await;
                match outcome {
                    AfNotifyOutcome::Done => guard.mark_done(&key_hash),
                    AfNotifyOutcome::DroppedInactive => guard.mark_dropped_inactive(&key_hash),
                    AfNotifyOutcome::RetryableError => {
                        guard.mark_retryable(&key_hash, env.retry_delay)
                    }
                }
            });
        }
    });
}

fn spawn_with_retry_delay(
    db: Arc<DeskDb>,
    b2: Arc<Batch2State>,
    realtime: &Batch4State,
    parity: Arc<MobileParityState>,
    mut shutdown_rx: watch::Receiver<bool>,
    retry_delay: Duration,
) {
    let mut events = realtime.subscribe();
    let mut af_inbox = realtime.subscribe_computed_af_inbox();
    let seen_before_start = db.head_seq().unwrap_or_default();
    let seen_af = Arc::new(Mutex::new(SeenAfKeys::from_load_result(load_seen_af_keys(
        &db,
    ))));
    let persist_lock = Arc::new(tokio::sync::Mutex::new(()));
    let queue = Arc::new(Mutex::new(AfQueueState::new()));
    let notify = Arc::new(Notify::new());
    let event_slots = Arc::new(Semaphore::new(MAX_PARALLEL_NOTICES));

    spawn_af_scheduler(
        Arc::new(AfSchedulerEnv {
            db: Arc::clone(&db),
            b2: Arc::clone(&b2),
            parity: Arc::clone(&parity),
            seen_af: Arc::clone(&seen_af),
            persist_lock,
            queue: Arc::clone(&queue),
            notify: Arc::clone(&notify),
            retry_delay,
        }),
        shutdown_rx.clone(),
    );

    tokio::spawn(async move {
        loop {
            tokio::select! {
                changed = shutdown_rx.changed() => {
                    if changed.is_err() || *shutdown_rx.borrow() {
                        break;
                    }
                    continue;
                }
                received = events.recv() => {
                    let event = match received {
                        Ok(event) => event,
                        Err(RecvError::Lagged(_)) => continue,
                        Err(RecvError::Closed) => break,
                    };
                    if event.seq <= seen_before_start
                        || !may_notify(&event.event_type)
                        || !parity.push_config().is_any_configured()
                    {
                        continue;
                    }
                    let (db, b2, parity, slots) = (
                        Arc::clone(&db),
                        Arc::clone(&b2),
                        Arc::clone(&parity),
                        Arc::clone(&event_slots),
                    );
                    tokio::spawn(async move {
                        if let Ok(_slot) = slots.acquire_owned().await {
                            self::notify(&db, &b2, &parity, event).await;
                        }
                    });
                }
                received = af_inbox.recv() => {
                    let items = match received {
                        Ok(items) => items,
                        Err(RecvError::Lagged(_)) => continue,
                        Err(RecvError::Closed) => break,
                    };
                    let open_items: Vec<(String, InboxItemRecord)> = items
                        .into_iter()
                        .filter(|item| is_af_inbox_id(&item.id) && item.status == "open")
                        .map(|item| {
                            let hash = af_key_hash(&af_dedup_key(&item));
                            (hash, item)
                        })
                        .collect();
                    let configured = parity.push_config().is_any_configured();
                    {
                        let mut queue_guard = queue
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        let mut seen_guard = seen_af
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        let active = queue_guard.apply_snapshot(open_items, &seen_guard, configured);
                        seen_guard.update_active(active);
                    }
                    notify.notify_one();
                }
            }
        }
    });
}

pub(super) fn spawn(
    db: Arc<DeskDb>,
    b2: Arc<Batch2State>,
    realtime: &Batch4State,
    parity: Arc<MobileParityState>,
    shutdown_rx: watch::Receiver<bool>,
) {
    spawn_with_retry_delay(db, b2, realtime, parity, shutdown_rx, AF_RETRY_DELAY);
}

fn may_notify(event_type: &str) -> bool {
    matches!(
        event_type,
        "agent.turn.completed"
            | "agent.turn.failed"
            | "session.tool_approval.requested"
            | "inbox.created"
    )
}

fn live_phones(b2: &Batch2State) -> HashMap<String, RecallProjectScope> {
    b2.live_mobile_device_ids()
        .into_iter()
        .filter_map(|id| b2.verified_mobile_session_by_id(&id))
        .filter(|phone| is_valid_mobile_scope(&phone.scope))
        .map(|phone| {
            let scope = if phone.project_scope_restricted && phone.allowed_project_ids.is_empty() {
                RecallProjectScope::Projects(Vec::new())
            } else {
                RecallProjectScope::from_allowed(Some(phone.allowed_project_ids))
            };
            (phone.session_id, scope)
        })
        .collect()
}

async fn notify(
    db: &Arc<DeskDb>,
    b2: &Batch2State,
    parity: &MobileParityState,
    event: RealtimeEvent,
) {
    let phones = live_phones(b2);
    if phones.is_empty() {
        return;
    }
    match run_db(db, move |conn_db| plan(conn_db, &event, &phones)).await {
        Ok(Some((targets, message))) => {
            parity
                .dispatcher
                .deliver(db, &parity.push_config(), targets, &message)
                .await;
        }
        Ok(None) => {}
        Err(err) => eprintln!("Phone notice skipped: {err}"),
    }
}

enum AfNotifyOutcome {
    Done,
    DroppedInactive,
    RetryableError,
}

async fn notify_computed_af(
    env: &AfSchedulerEnv,
    key_hash: &str,
    item: InboxItemRecord,
) -> AfNotifyOutcome {
    let phones = live_phones(&env.b2);
    if phones.is_empty() {
        let should_persist = env
            .seen_af
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .finish_success(key_hash);
        if should_persist {
            persist_seen_af_keys(&env.db, &env.seen_af, &env.persist_lock).await;
        }
        return AfNotifyOutcome::Done;
    }
    match run_db(&env.db, move |conn_db| {
        let Some(notice) = notice_for_computed_af(&item) else {
            return Ok(None);
        };
        plan_notice(conn_db, notice, &phones)
    })
    .await
    {
        Ok(Some((targets, message))) => {
            if !env
                .queue
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .is_active(key_hash)
            {
                return AfNotifyOutcome::DroppedInactive;
            }
            env.parity
                .dispatcher
                .deliver(&env.db, &env.parity.push_config(), targets, &message)
                .await;
            let should_persist = env
                .seen_af
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .finish_success(key_hash);
            if should_persist {
                persist_seen_af_keys(&env.db, &env.seen_af, &env.persist_lock).await;
            }
            AfNotifyOutcome::Done
        }
        Ok(None) => {
            let should_persist = env
                .seen_af
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .finish_success(key_hash);
            if should_persist {
                persist_seen_af_keys(&env.db, &env.seen_af, &env.persist_lock).await;
            }
            AfNotifyOutcome::Done
        }
        Err(err) => {
            eprintln!("Phone af inbox notice skipped: {err}");
            AfNotifyOutcome::RetryableError
        }
    }
}

fn plan(
    db: &DeskDb,
    event: &RealtimeEvent,
    phones: &HashMap<String, RecallProjectScope>,
) -> Result<Option<(Vec<MobilePushTokenRecord>, PushMessage)>, DbError> {
    let Some(notice) = notice_for(db, event)? else {
        return Ok(None);
    };
    plan_notice(db, notice, phones)
}

fn plan_notice(
    db: &DeskDb,
    notice: Notice,
    phones: &HashMap<String, RecallProjectScope>,
) -> Result<Option<(Vec<MobilePushTokenRecord>, PushMessage)>, DbError> {
    if let Some(category) = notice.category.as_deref()
        && !category_is_on(db, category)
    {
        return Ok(None);
    }
    let aliases = Registry::aliases(db)?;
    let mut newest_allowed = HashMap::new();
    let targets: Vec<_> = db
        .list_mobile_push_tokens()?
        .into_iter()
        .filter_map(|entry| {
            let scope = phones.get(&entry.device_id)?;
            let allowed = scope.allows(notice.project_id.as_deref(), &aliases);
            let token_allowed = *newest_allowed
                .entry((entry.platform.clone(), entry.token.clone()))
                .or_insert(allowed);
            (token_allowed && allowed).then_some(entry)
        })
        .collect();
    if targets.is_empty() {
        return Ok(None);
    }
    Ok(Some((targets, message(db, &aliases, notice))))
}

fn notice_for(db: &DeskDb, event: &RealtimeEvent) -> Result<Option<Notice>, DbError> {
    if event.event_type == "inbox.created" {
        let Some(notice) = inbox_notice(event.seq, &event.payload["item"]) else {
            return Ok(None);
        };
        if let Some(session_id) = notice.session_id.as_deref() {
            match db.get_session(session_id) {
                Ok(session) if session.archived_at.is_some() || session.status == "archived" => {
                    return Ok(None);
                }
                Ok(_) => {}
                Err(DbError::NotFound { .. }) => return Ok(None),
                Err(err) => return Err(err),
            }
        }
        return Ok(Some(notice));
    }
    let Some(session_id) = event.session_id.as_deref() else {
        return Ok(None);
    };
    let session = db.get_session(session_id)?;
    if session.archived_at.is_some() || session.status == "archived" {
        return Ok(None);
    }
    if event.event_type == "session.tool_approval.requested" {
        return Ok(
            text_field(&event.payload, "approvalId").map(|approval_id| Notice {
                category: None,
                text: "승인을 기다려요",
                project_id: session.project_id,
                session_id: Some(session.id),
                delivery_id: event_delivery_id(event.seq, &approval_id),
            }),
        );
    }
    turn_notice(db, event, session)
}

fn turn_notice(
    db: &DeskDb,
    event: &RealtimeEvent,
    session: SessionRecord,
) -> Result<Option<Notice>, DbError> {
    let server_error = event.payload["reason"] == "internal_error";
    let failed = server_error || event.event_type == "agent.turn.failed";
    let stopped = !server_error && event.payload["interrupted"] == true;
    let started_by = session.started_by["kind"].as_str().unwrap_or_default();
    let has_more_work = matches!(session.status.as_str(), "running" | "starting" | "queued");
    if stopped
        || session.archived_at.is_some()
        || session.is_af_bound()
        || matches!(started_by, "pm" | "orchestrator")
        || (!failed && has_more_work)
    {
        return Ok(None);
    }
    let (category, text) = if failed {
        ("failure", "대화가 실패했어요")
    } else if started_by == "automation" || db.is_automation_run_session(&session.id)? {
        ("automation", "대화가 끝났어요")
    } else {
        (
            af_desk_db::settings::NOTIFICATION_CATEGORY_TURN_COMPLETED,
            "대화가 끝났어요",
        )
    };
    Ok(text_field(&event.payload, "turnId").map(|turn_id| Notice {
        category: Some(category.to_string()),
        text,
        project_id: session.project_id,
        session_id: Some(session.id),
        delivery_id: event_delivery_id(event.seq, &turn_id),
    }))
}

fn inbox_notice_label(kind: &str, category: &str, over_budget: bool) -> (bool, &'static str) {
    match kind {
        "question" => (true, "답을 기다리는 질문이 있어요"),
        "approval" | "spec_approval" => (true, "승인을 기다려요"),
        "attach_needs_interactive" => (false, "대화형으로 이어갈 일이 있어요"),
        _ if over_budget => (false, "예산을 넘어 멈춘 일이 있어요"),
        _ => (
            false,
            match category {
                "failure" => "실패한 일이 있어요",
                "factory" => "공장 소식이 있어요",
                "automation" => "자동화 소식이 있어요",
                _ => "확인할 일이 있어요",
            },
        ),
    }
}

fn inbox_notice(seq: i64, item: &Value) -> Option<Notice> {
    let category = text_field(item, "notify")?;
    let id = text_field(item, "id")?;
    let over_budget = item["resolution"]["factoryInboxKind"]["reason"] == "item_budget";
    let (always, text) = if id.starts_with(af_desk_db::limit_resume::LIMIT_RESET_INBOX_PREFIX) {
        (false, "한도가 초기화되었어요")
    } else {
        inbox_notice_label(item["kind"].as_str()?, &category, over_budget)
    };
    Some(Notice {
        category: (!always).then_some(category),
        text,
        project_id: text_field(item, "projectId"),
        session_id: text_field(item, "sessionId"),
        delivery_id: event_delivery_id(seq, &id),
    })
}

fn canonical_af_id<'a>(id: &'a str, kind: &str) -> &'a str {
    if !matches!(kind, "approval" | "question" | "spec_approval") {
        return id;
    }
    let Some((prefix, tail)) = id.rsplit_once(':') else {
        return id;
    };
    if !tail.is_empty() && tail.bytes().all(|b| b.is_ascii_digit()) && prefix.ends_with(kind) {
        prefix
    } else {
        id
    }
}

fn af_dedup_key(item: &InboxItemRecord) -> String {
    let base_id = canonical_af_id(&item.id, &item.kind);
    let af = item.resolution.as_ref().and_then(|res| res.get("af"));
    let run = af
        .and_then(|value| value.get("run"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|text| !text.is_empty());
    let action_part = af.and_then(|value| value.get("action")).and_then(|action| {
        let key = af_action_key(action);
        let question = text_field(action, "question");
        let delta = text_field(action, "delta");
        let argv = action.get("argv").filter(|v| !v.is_null());
        if key.is_none() && question.is_none() && delta.is_none() && argv.is_none() {
            return serde_json::to_string(action).ok();
        }
        serde_json::to_string(&json!([
            key,
            text_field(action, "approval_id"),
            text_field(action, "token"),
            action.get("rev"),
            text_field(action, "decision"),
            question,
            delta,
            argv,
        ]))
        .ok()
    });
    let extra = match item.kind.as_str() {
        "wait_overdue" => af
            .and_then(|value| value.get("waitingSince"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|text| !text.is_empty())
            .map(|since| format!("since:{since}")),
        "attach_stalled" => {
            let created = item.created_at.trim();
            (!created.is_empty()).then(|| format!("stalled:{created}"))
        }
        _ => None,
    };
    let mut parts = vec![base_id.to_string()];
    if let Some(run) = run {
        parts.push(format!("run:{run}"));
    }
    if let Some(action_part) = action_part {
        parts.push(format!("act:{action_part}"));
    }
    if let Some(extra) = extra {
        parts.push(extra);
    }
    parts.join("|")
}

fn af_key_hash(dedup_key: &str) -> String {
    let digest = Sha256::digest(dedup_key.as_bytes());
    let mut hex = String::with_capacity(32);
    for byte in &digest[..16] {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

fn af_delivery_id(kind: &str, key_hash: &str) -> String {
    let clean_kind: String = kind
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_') {
                ch
            } else {
                '_'
            }
        })
        .take(40)
        .collect();
    format!("af:{clean_kind}:{key_hash}")
}

fn notice_for_computed_af(item: &InboxItemRecord) -> Option<Notice> {
    if !is_af_inbox_id(&item.id) || item.status != "open" {
        return None;
    }
    let notify = item.notify.trim();
    if notify.is_empty() {
        return None;
    }
    let project_id = item
        .project_id
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(ToString::to_string);
    let session_id = item
        .session_id
        .as_deref()
        .map(str::trim)
        .filter(|text| !text.is_empty())
        .map(ToString::to_string);
    let over_budget = item
        .resolution
        .as_ref()
        .is_some_and(|res| res["factoryInboxKind"]["reason"] == "item_budget");
    let (always, text) = inbox_notice_label(&item.kind, notify, over_budget);
    let key_hash = af_key_hash(&af_dedup_key(item));
    Some(Notice {
        category: (!always).then(|| notify.to_string()),
        text,
        project_id,
        session_id,
        delivery_id: af_delivery_id(&item.kind, &key_hash),
    })
}

fn event_delivery_id(seq: i64, subject_id: &str) -> String {
    format!("{seq}:{subject_id}")
        .chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || matches!(ch, ':' | '-' | '_') {
                ch
            } else {
                '_'
            }
        })
        .take(DELIVERY_ID_MAX_CHARS)
        .collect()
}

fn text_field(value: &Value, key: &str) -> Option<String> {
    value[key]
        .as_str()
        .filter(|text| !text.is_empty())
        .map(ToString::to_string)
}

fn category_is_on(db: &DeskDb, category: &str) -> bool {
    if category == af_desk_db::settings::NOTIFICATION_CATEGORY_TURN_COMPLETED {
        return turn_completed_category_is_on(db);
    }
    db.data_dir()
        .map(read_settings_json)
        .and_then(|settings| settings["notifications"]["categories"][category].as_bool())
        .unwrap_or(category != "factory")
}

fn turn_completed_category_is_on(db: &DeskDb) -> bool {
    let Some(data_dir) = db.data_dir() else {
        return true;
    };
    let origin = db.notification_install_origin();
    let Ok(settings) =
        af_desk_db::settings::try_read_persisted_settings_json_for_origin(data_dir, origin)
    else {
        return false;
    };
    af_desk_db::settings::resolve_notification_turn_completed_enabled(&settings)
}

fn message(db: &DeskDb, aliases: &Registry, notice: Notice) -> PushMessage {
    let project_name = notice
        .project_id
        .and_then(|id| {
            let mut stored = id.clone();
            aliases.storage_id(&mut stored);
            db.get_project(&stored)
                .or_else(|_| db.get_project(&id))
                .ok()
        })
        .map(|project| clean_push_name(&project.name))
        .filter(|name| !name.is_empty());
    let target = match notice.session_id {
        Some(session_id) => ("sessionId", session_id),
        None => ("targetKind", "notifications".to_string()),
    };
    PushMessage {
        body: match project_name {
            Some(name) => format!("{name}: {}", notice.text),
            None => notice.text.to_string(),
        },
        data: vec![("deliveryId", notice.delivery_id), target],
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::Duration;

    use af_desk_db::write::new_uuid;
    use serde_json::json;
    use tokio::sync::mpsc::{UnboundedReceiver, UnboundedSender, unbounded_channel};

    use super::*;
    use crate::batch2_state::PairExchangeInput;
    use crate::event_hub::sync_db_events_and_notify;
    use crate::routes_batch3::mobile_parity::{
        ApnsConfig, PushConfig, PushDispatcher, PushHttpClient, PushHttpFuture,
    };

    struct NeverAnswers(UnboundedSender<Value>);

    impl PushHttpClient for NeverAnswers {
        fn post<'a>(
            &'a self,
            _url: &'a str,
            _headers: &'a [(&'a str, String)],
            body: &'a [u8],
            _use_http2: bool,
        ) -> PushHttpFuture<'a> {
            let _ = self
                .0
                .send(serde_json::from_slice(body).unwrap_or_default());
            Box::pin(std::future::pending())
        }
    }

    struct Rig {
        db: Arc<DeskDb>,
        b2: Arc<Batch2State>,
        realtime: Arc<Batch4State>,
        parity: Arc<MobileParityState>,
        pushes: UnboundedReceiver<Value>,
        key: PathBuf,
    }

    impl Drop for Rig {
        fn drop(&mut self) {
            let _ = std::fs::remove_file(&self.key);
        }
    }

    impl Rig {
        fn new() -> Self {
            let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .expect("open db");
            let b2 = Batch2State::default();
            let pair = b2.issue_pair_code(
                "127.0.0.1".to_string(),
                "env-push".to_string(),
                "mobile:standard".to_string(),
            );
            let phone = b2
                .exchange_pair_code(PairExchangeInput {
                    code: pair.code,
                    device_name: "phone".to_string(),
                    platform: Some("ios".to_string()),
                    requested_scope: None,
                    env: Some(pair.environment_id),
                    host: Some(pair.bound_host),
                    biometric_public_key: None,
                    node_id: None,
                    requested_project_ids: None,
                    requested_platforms: None,
                })
                .expect("pair")
                .session_id;
            db.upsert_mobile_push_token(&phone, "apns", "phone-token")
                .expect("push token");
            let key = std::env::temp_dir().join(format!("af-push-events-{}.pem", new_uuid()));
            let made = std::process::Command::new("openssl")
                .args([
                    "ecparam",
                    "-name",
                    "prime256v1",
                    "-genkey",
                    "-noout",
                    "-out",
                ])
                .arg(&key)
                .output()
                .expect("openssl");
            assert!(made.status.success());
            let (sender, pushes) = unbounded_channel();
            let mut parity = MobileParityState::default();
            parity.dispatcher = Arc::new(PushDispatcher::new(Arc::new(NeverAnswers(sender))));
            parity.set_push_config_override(Some(PushConfig {
                apns: Some(ApnsConfig {
                    key_path: key.display().to_string(),
                    key_id: "KEY".to_string(),
                    team_id: "TEAM".to_string(),
                    topic: "ai.agentflow.ios".to_string(),
                    sandbox: false,
                    base_url_override: None,
                }),
                fcm: None,
            }));
            Self {
                db: Arc::new(db),
                b2: Arc::new(b2),
                realtime: Arc::default(),
                parity: Arc::new(parity),
                pushes,
                key,
            }
        }

        fn start(&self) -> watch::Sender<bool> {
            let (stop, stopped) = watch::channel(false);
            spawn(
                Arc::clone(&self.db),
                Arc::clone(&self.b2),
                &self.realtime,
                Arc::clone(&self.parity),
                stopped,
            );
            stop
        }

        fn add_inbox_item(&self, id: &str) {
            let payload = json!({ "item": { "id": id, "kind": "message", "notify": "needs_you" } });
            self.db
                .append_event(None, "inbox.created", &payload)
                .expect("append event");
        }

        async fn next_push(&mut self) -> String {
            sync_db_events_and_notify(&self.db, &self.realtime).await;
            let push = tokio::time::timeout(Duration::from_secs(30), self.pushes.recv())
                .await
                .expect("a push goes out")
                .expect("push");
            let delivery = push["deliveryId"].as_str().expect("deliveryId");
            delivery.split_once(':').expect("seq:id").1.to_string()
        }
    }

    #[tokio::test]
    async fn things_from_before_the_start_are_not_sent_again() {
        let mut rig = Rig::new();
        for n in 0..MAX_PARALLEL_NOTICES {
            rig.add_inbox_item(&format!("old-{n}"));
        }
        let _running = rig.start();
        rig.add_inbox_item("new");
        assert_eq!(rig.next_push().await, "new");
    }

    #[tokio::test]
    async fn a_push_that_is_never_answered_does_not_hold_the_next_one() {
        let mut rig = Rig::new();
        let _running = rig.start();
        for id in ["first", "second"] {
            rig.add_inbox_item(id);
            assert_eq!(rig.next_push().await, id);
        }
    }

    #[test]
    fn shared_token_uses_newest_link_for_project_scope() {
        let event = RealtimeEvent {
            seq: 1,
            event_type: "inbox.created".to_string(),
            bot_id: None,
            session_id: None,
            payload: json!({
                "item": {
                    "id": "apr-1",
                    "kind": "approval",
                    "notify": "needs_you",
                    "projectId": "proj-allowed",
                }
            }),
        };
        let phones = HashMap::from([
            (
                "conn-allowed".to_string(),
                RecallProjectScope::from_allowed(Some(vec!["proj-allowed".to_string()])),
            ),
            (
                "conn-restricted".to_string(),
                RecallProjectScope::from_allowed(Some(vec!["proj-other".to_string()])),
            ),
        ]);

        let blocked_db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open db");
        for (device_id, updated_at) in [("conn-allowed", 1_i64), ("conn-restricted", 2_i64)] {
            blocked_db
                .upsert_mobile_push_token(device_id, "apns", "shared-token")
                .expect("push token");
            blocked_db
                .with_conn(|conn| {
                    conn.execute(
                        "UPDATE mobile_push_tokens SET updated_at = ?1 WHERE device_id = ?2",
                        af_desk_db::rusqlite::params![updated_at, device_id],
                    )?;
                    Ok(())
                })
                .expect("set updated_at");
        }
        assert!(plan(&blocked_db, &event, &phones).expect("plan").is_none());

        let allowed_db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open db");
        for (device_id, updated_at) in [("conn-restricted", 1_i64), ("conn-allowed", 2_i64)] {
            allowed_db
                .upsert_mobile_push_token(device_id, "apns", "shared-token")
                .expect("push token");
            allowed_db
                .with_conn(|conn| {
                    conn.execute(
                        "UPDATE mobile_push_tokens SET updated_at = ?1 WHERE device_id = ?2",
                        af_desk_db::rusqlite::params![updated_at, device_id],
                    )?;
                    Ok(())
                })
                .expect("set updated_at");
        }
        let (targets, _) = plan(&allowed_db, &event, &phones)
            .expect("plan")
            .expect("visible target");
        let device_ids: Vec<&str> = targets
            .iter()
            .map(|entry| entry.device_id.as_str())
            .collect();
        assert_eq!(device_ids, ["conn-allowed"]);

        let both_allowed = HashMap::from([
            (
                "conn-allowed".to_string(),
                RecallProjectScope::from_allowed(Some(vec!["proj-allowed".to_string()])),
            ),
            (
                "conn-allowed-2".to_string(),
                RecallProjectScope::from_allowed(Some(vec!["proj-allowed".to_string()])),
            ),
        ]);
        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open db");
        for (device_id, updated_at) in [("conn-allowed", 1_i64), ("conn-allowed-2", 2_i64)] {
            db.upsert_mobile_push_token(device_id, "apns", "shared-token")
                .expect("push token");
            db.with_conn(|conn| {
                conn.execute(
                    "UPDATE mobile_push_tokens SET updated_at = ?1 WHERE device_id = ?2",
                    af_desk_db::rusqlite::params![updated_at, device_id],
                )?;
                Ok(())
            })
            .expect("set updated_at");
        }
        let (targets, _) = plan(&db, &event, &both_allowed)
            .expect("plan")
            .expect("visible target");
        let allowed_ids: Vec<&str> = targets
            .iter()
            .map(|entry| entry.device_id.as_str())
            .collect();
        assert_eq!(allowed_ids.len(), 2);
        assert!(allowed_ids.contains(&"conn-allowed"));
        assert!(allowed_ids.contains(&"conn-allowed-2"));
        assert!(
            targets
                .iter()
                .all(|entry| entry.platform == "apns" && entry.token == "shared-token")
        );
    }

    #[tokio::test]
    async fn shared_token_newest_link_scope_and_quiet_hours_silent_wins() {
        let quiet = af_desk_db::mobile_push::MobilePushQuietHours {
            enabled: true,
            start: "22:00".to_string(),
            end: "07:00".to_string(),
            timezone: "Asia/Seoul".to_string(),
        };
        let now_ms = chrono::DateTime::parse_from_rfc3339("2026-01-15T23:00:00+09:00")
            .expect("rfc3339")
            .timestamp_millis();
        let make_event = |db: &DeskDb, id: &str| {
            let payload = json!({
                "item": {
                    "id": id,
                    "kind": "message",
                    "notify": "needs_you",
                    "projectId": "proj-allowed",
                }
            });
            let seq = db
                .append_event(None, "inbox.created", &payload)
                .expect("append event");
            RealtimeEvent {
                seq,
                event_type: "inbox.created".to_string(),
                bot_id: None,
                session_id: None,
                payload,
            }
        };
        let set_updated_at = |db: &DeskDb, device_id: &str, updated_at: i64| {
            db.with_conn(|conn| {
                conn.execute(
                    "UPDATE mobile_push_tokens SET updated_at = ?1 WHERE device_id = ?2",
                    af_desk_db::rusqlite::params![updated_at, device_id],
                )?;
                Ok(())
            })
            .expect("set updated_at");
        };

        let blocked_rig = Rig::new();
        blocked_rig
            .db
            .upsert_mobile_push_token_with_quiet_hours(
                "dev-allowed-old",
                "apns",
                "shared-scoped-tok",
                Some(quiet.clone()),
            )
            .expect("register old allowed");
        blocked_rig
            .db
            .upsert_mobile_push_token("dev-restricted-new", "apns", "shared-scoped-tok")
            .expect("register new restricted");
        set_updated_at(&blocked_rig.db, "dev-allowed-old", 1000);
        set_updated_at(&blocked_rig.db, "dev-restricted-new", 2000);
        let blocked_phones = HashMap::from([
            (
                "dev-allowed-old".to_string(),
                RecallProjectScope::from_allowed(None),
            ),
            (
                "dev-restricted-new".to_string(),
                RecallProjectScope::from_allowed(Some(vec!["proj-other".to_string()])),
            ),
        ]);
        let blocked_event = make_event(&blocked_rig.db, "scoped-blocked");
        assert!(
            plan(&blocked_rig.db, &blocked_event, &blocked_phones)
                .expect("plan")
                .is_none()
        );

        for (label, rows) in [
            (
                "quiet_oldest_loud_newest_with_middle_denied",
                [
                    ("dev-quiet", Some(quiet.clone()), 1000_i64),
                    ("dev-denied", None, 2000_i64),
                    ("dev-loud", None, 3000_i64),
                ],
            ),
            (
                "denied_oldest_loud_middle_quiet_newest",
                [
                    ("dev-denied", None, 1000_i64),
                    ("dev-loud", None, 2000_i64),
                    ("dev-quiet", Some(quiet.clone()), 3000_i64),
                ],
            ),
        ] {
            let rig = Rig::new();
            let captured = Arc::new(std::sync::Mutex::new(Vec::new()));
            let dispatcher = PushDispatcher::new(Arc::new(CapturePush(Arc::clone(&captured))));
            let cfg = rig.parity.push_config();
            for (device_id, qh, updated_at) in rows {
                rig.db
                    .upsert_mobile_push_token_with_quiet_hours(
                        device_id,
                        "apns",
                        "shared-scoped-tok",
                        qh,
                    )
                    .expect("register token");
                set_updated_at(&rig.db, device_id, updated_at);
            }
            let phones = HashMap::from([
                (
                    "dev-quiet".to_string(),
                    RecallProjectScope::from_allowed(None),
                ),
                (
                    "dev-loud".to_string(),
                    RecallProjectScope::from_allowed(None),
                ),
                (
                    "dev-denied".to_string(),
                    RecallProjectScope::from_allowed(Some(vec!["proj-other".to_string()])),
                ),
            ]);
            let event = make_event(&rig.db, label);
            let (targets, message) = plan(&rig.db, &event, &phones)
                .expect("plan")
                .expect("planned notice");
            let ids: Vec<&str> = targets
                .iter()
                .map(|entry| entry.device_id.as_str())
                .collect();
            assert_eq!(ids.len(), 2, "{label}: {ids:?}");
            assert!(ids.contains(&"dev-quiet"), "{label}: {ids:?}");
            assert!(ids.contains(&"dev-loud"), "{label}: {ids:?}");
            assert!(!ids.contains(&"dev-denied"), "{label}: {ids:?}");
            assert_eq!(
                dispatcher
                    .deliver_with_clock(&rig.db, &cfg, targets, &message, || now_ms)
                    .await,
                1,
                "{label}"
            );
            let sent = captured
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            assert_eq!(sent.len(), 1, "{label}: {sent:?}");
            assert!(
                sent[0].0.ends_with("/3/device/shared-scoped-tok"),
                "{label}: {sent:?}"
            );
            assert!(sent[0].1["aps"].get("sound").is_none(), "{label}: {sent:?}");
        }
    }

    struct CapturePush(Arc<std::sync::Mutex<Vec<(String, Value)>>>);

    impl PushHttpClient for CapturePush {
        fn post<'a>(
            &'a self,
            url: &'a str,
            _headers: &'a [(&'a str, String)],
            body: &'a [u8],
            _use_http2: bool,
        ) -> PushHttpFuture<'a> {
            let url = url.to_string();
            let parsed = serde_json::from_slice(body).unwrap_or_default();
            self.0
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push((url, parsed));
            Box::pin(async { Ok((200, "{}".to_string())) })
        }
    }

    #[tokio::test]
    async fn shared_token_general_notice_is_silent_wins_in_both_registration_orders() {
        let quiet = af_desk_db::mobile_push::MobilePushQuietHours {
            enabled: true,
            start: "22:00".to_string(),
            end: "07:00".to_string(),
            timezone: "Asia/Seoul".to_string(),
        };
        let now_ms = chrono::DateTime::parse_from_rfc3339("2026-01-15T23:00:00+09:00")
            .expect("rfc3339")
            .timestamp_millis();
        for (label, first_is_quiet) in [("quiet_first", true), ("loud_first", false)] {
            let rig = Rig::new();
            let captured = Arc::new(std::sync::Mutex::new(Vec::new()));
            let dispatcher = PushDispatcher::new(Arc::new(CapturePush(Arc::clone(&captured))));
            let cfg = rig.parity.push_config();
            let (first_qh, second_qh) = if first_is_quiet {
                (Some(quiet.clone()), None)
            } else {
                (None, Some(quiet.clone()))
            };
            rig.db
                .upsert_mobile_push_token_with_quiet_hours(
                    "dev-first",
                    "apns",
                    "shared-general-tok",
                    first_qh,
                )
                .expect("register first");
            rig.db
                .upsert_mobile_push_token_with_quiet_hours(
                    "dev-second",
                    "apns",
                    "shared-general-tok",
                    second_qh,
                )
                .expect("register second");
            rig.db
                .with_conn(|conn| {
                    conn.execute(
                        "UPDATE mobile_push_tokens SET updated_at = 1000 WHERE device_id = 'dev-first'",
                        [],
                    )?;
                    conn.execute(
                        "UPDATE mobile_push_tokens SET updated_at = 2000 WHERE device_id = 'dev-second'",
                        [],
                    )?;
                    Ok(())
                })
                .expect("order updated_at");
            let payload = json!({
                "item": {
                    "id": format!("shared-{label}"),
                    "kind": "message",
                    "notify": "needs_you",
                }
            });
            let seq = rig
                .db
                .append_event(None, "inbox.created", &payload)
                .expect("append event");
            let event = RealtimeEvent {
                seq,
                event_type: "inbox.created".to_string(),
                bot_id: None,
                session_id: None,
                payload,
            };
            let mut phones = HashMap::new();
            phones.insert(
                "dev-first".to_string(),
                RecallProjectScope::from_allowed(None),
            );
            phones.insert(
                "dev-second".to_string(),
                RecallProjectScope::from_allowed(None),
            );
            let (targets, message) = plan(&rig.db, &event, &phones)
                .expect("plan")
                .expect("planned notice");
            assert_eq!(targets.len(), 2, "{label}");
            assert_eq!(
                dispatcher
                    .deliver_with_clock(&rig.db, &cfg, targets, &message, || now_ms)
                    .await,
                1,
                "{label}"
            );
            let sent = captured
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            assert_eq!(sent.len(), 1, "{label}: {sent:?}");
            assert!(
                sent[0].0.ends_with("/3/device/shared-general-tok"),
                "{label}: {sent:?}"
            );
            assert!(sent[0].1["aps"].get("sound").is_none(), "{label}: {sent:?}");
        }
    }

    #[test]
    fn archived_session_blocks_tool_approval_creation_and_suppresses_push_notices() {
        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open db");
        let provider_id = crate::providers::SupportedProvider::ALL[0].id();
        let (active, _) = db
            .create_session(
                &json!({ "provider": provider_id, "cwd": "/tmp" }),
                af_desk_db::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create active session");
        let (archived, _) = db
            .create_session(
                &json!({ "provider": provider_id, "cwd": "/tmp" }),
                af_desk_db::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create archived session");
        db.set_session_archived(&archived.id, true)
            .expect("archive session");

        let input = json!({ "command": "echo test" });
        let hash = af_desk_db::session_tool_approvals::compute_tool_action_hash(
            &archived.id,
            "turn-1",
            provider_id,
            "req-archived-1",
            "Bash",
            &input,
        );
        let blocked = db.create_session_tool_approval_unless_estopped(
            &af_desk_db::session_tool_approvals::CreateSessionToolApprovalInput {
                approval_id: "appr-archived-1",
                session_id: &archived.id,
                turn_id: "turn-1",
                provider: provider_id,
                request_id: "req-archived-1",
                tool_name: "Bash",
                tool_input: &input,
                risk_level: af_desk_db::session_tool_approvals::ToolApprovalRiskLevel::Medium,
                security_warning: None,
                action_hash: &hash,
                created_at: "2026-12-25T00:00:00Z",
                expires_at: "2026-12-25T01:00:00Z",
            },
        );
        assert!(matches!(
            blocked,
            Err(DbError::Conflict {
                code: "session_archived",
                ..
            })
        ));
        assert!(
            db.list_session_tool_approvals(
                Some(&archived.id),
                Some("pending"),
                "2026-12-25T00:00:01Z",
            )
            .expect("list archived approvals")
            .is_empty()
        );

        let archived_approval_event = RealtimeEvent {
            seq: 1,
            event_type: "session.tool_approval.requested".to_string(),
            bot_id: None,
            session_id: Some(archived.id.clone()),
            payload: json!({ "approvalId": "appr-race-1" }),
        };
        assert!(
            notice_for(&db, &archived_approval_event)
                .expect("notice_for archived approval")
                .is_none()
        );

        let archived_inbox_event = RealtimeEvent {
            seq: 2,
            event_type: "inbox.created".to_string(),
            bot_id: None,
            session_id: None,
            payload: json!({
                "item": {
                    "id": "inbox-archived-1",
                    "kind": "question",
                    "notify": "needs_you",
                    "sessionId": archived.id
                }
            }),
        };
        assert!(
            notice_for(&db, &archived_inbox_event)
                .expect("notice_for archived inbox")
                .is_none()
        );

        let active_approval_event = RealtimeEvent {
            seq: 3,
            event_type: "session.tool_approval.requested".to_string(),
            bot_id: None,
            session_id: Some(active.id.clone()),
            payload: json!({ "approvalId": "appr-active-1" }),
        };
        assert!(
            notice_for(&db, &active_approval_event)
                .expect("notice_for active approval")
                .is_some()
        );

        let active_inbox_event = RealtimeEvent {
            seq: 4,
            event_type: "inbox.created".to_string(),
            bot_id: None,
            session_id: None,
            payload: json!({
                "item": {
                    "id": "inbox-active-1",
                    "kind": "question",
                    "notify": "needs_you",
                    "sessionId": active.id
                }
            }),
        };
        assert!(
            notice_for(&db, &active_inbox_event)
                .expect("notice_for active inbox")
                .is_some()
        );

        let missing_session_approval = db.create_session_tool_approval_unless_estopped(
            &af_desk_db::session_tool_approvals::CreateSessionToolApprovalInput {
                approval_id: "appr-missing-1",
                session_id: "no-such-session",
                turn_id: "turn-1",
                provider: provider_id,
                request_id: "req-missing-1",
                tool_name: "Bash",
                tool_input: &input,
                risk_level: af_desk_db::session_tool_approvals::ToolApprovalRiskLevel::Medium,
                security_warning: None,
                action_hash: &hash,
                created_at: "2026-12-25T00:00:00Z",
                expires_at: "2026-12-25T01:00:00Z",
            },
        );
        assert!(matches!(
            missing_session_approval,
            Err(DbError::NotFound {
                code: "session_not_found",
                ..
            })
        ));
        assert!(
            db.list_session_tool_approvals(
                Some("no-such-session"),
                Some("pending"),
                "2026-12-25T00:00:01Z",
            )
            .expect("list missing session approvals")
            .is_empty()
        );

        let missing_inbox_event = RealtimeEvent {
            seq: 5,
            event_type: "inbox.created".to_string(),
            bot_id: None,
            session_id: None,
            payload: json!({
                "item": {
                    "id": "inbox-missing-1",
                    "kind": "question",
                    "notify": "needs_you",
                    "sessionId": "no-such-session"
                }
            }),
        };
        assert!(
            notice_for(&db, &missing_inbox_event)
                .expect("notice_for missing session inbox")
                .is_none()
        );

        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE sessions SET deleted_at = '2026-12-25T00:00:00Z' WHERE id = ?1",
                [active.id.as_str()],
            )?;
            Ok(())
        })
        .expect("soft delete session");

        let deleted_session_approval = db.create_session_tool_approval_unless_estopped(
            &af_desk_db::session_tool_approvals::CreateSessionToolApprovalInput {
                approval_id: "appr-deleted-1",
                session_id: &active.id,
                turn_id: "turn-1",
                provider: provider_id,
                request_id: "req-deleted-1",
                tool_name: "Bash",
                tool_input: &input,
                risk_level: af_desk_db::session_tool_approvals::ToolApprovalRiskLevel::Medium,
                security_warning: None,
                action_hash: &hash,
                created_at: "2026-12-25T00:00:00Z",
                expires_at: "2026-12-25T01:00:00Z",
            },
        );
        assert!(matches!(
            deleted_session_approval,
            Err(DbError::NotFound {
                code: "session_not_found",
                ..
            })
        ));

        let deleted_inbox_event = RealtimeEvent {
            seq: 6,
            event_type: "inbox.created".to_string(),
            bot_id: None,
            session_id: None,
            payload: json!({
                "item": {
                    "id": "inbox-deleted-1",
                    "kind": "question",
                    "notify": "needs_you",
                    "sessionId": active.id
                }
            }),
        };
        assert!(
            notice_for(&db, &deleted_inbox_event)
                .expect("notice_for soft-deleted session inbox")
                .is_none()
        );

        let broken_db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open broken db");
        broken_db
            .with_conn(|conn| {
                conn.execute_batch("DROP TABLE sessions;")?;
                Ok(())
            })
            .expect("drop sessions table");
        let broken_inbox_event = RealtimeEvent {
            seq: 7,
            event_type: "inbox.created".to_string(),
            bot_id: None,
            session_id: None,
            payload: json!({
                "item": {
                    "id": "inbox-broken-1",
                    "kind": "question",
                    "notify": "needs_you",
                    "sessionId": active.id
                }
            }),
        };
        assert!(
            notice_for(&broken_db, &broken_inbox_event).is_err(),
            "DB error must fail closed instead of sending push notice"
        );
    }

    fn sample_af_item(
        id: &str,
        kind: &str,
        notify: &str,
        project_id: Option<&str>,
        title: &str,
        body: &str,
        resolution: Option<Value>,
    ) -> InboxItemRecord {
        InboxItemRecord {
            id: id.to_string(),
            kind: kind.to_string(),
            status: "open".to_string(),
            priority: "high".to_string(),
            notify: notify.to_string(),
            title: title.to_string(),
            body: Some(body.to_string()),
            project_id: project_id.map(ToString::to_string),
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
            resolution,
            questions: None,
        }
    }

    #[tokio::test]
    async fn computed_af_inbox_pushes_once_per_run_and_redacts_payload() {
        let mut rig = Rig::new();
        rig.db
            .create_project(&json!({
                "id": "proj-alpha",
                "name": "Alpha",
                "path": "/tmp/proj-alpha",
            }))
            .expect("create project");
        let _running = rig.start();

        let secret_stderr = "sk-secret-token-should-never-push";
        let secret_reason = "gh-token-reason-should-never-push";
        let secret_path = "src/internal_secret.rs";
        let mut fail_tick_1 = sample_af_item(
            "af:proj-alpha:card-1:attach_failed",
            "attach_failed",
            "failure",
            Some("proj-alpha"),
            "워커 붙이기 실패: card-1",
            secret_stderr,
            Some(json!({
                "af": {
                    "project": "proj-alpha",
                    "cardKey": "card-1",
                    "run": "run-1",
                    "exitCode": 1,
                    "stderrTail": secret_stderr,
                    "backoffUntil": "2026-12-27T00:01:00Z",
                }
            })),
        );
        let mut fail_tick_2 = fail_tick_1.clone();
        fail_tick_2.attempts = 2;
        fail_tick_2.updated_at = "2026-12-27T00:02:00Z".to_string();
        fail_tick_2.resolution = Some(json!({
            "af": {
                "project": "proj-alpha",
                "cardKey": "card-1",
                "run": "run-1",
                "exitCode": 1,
                "stderrTail": "sk-updated-secret-token",
                "backoffUntil": "2026-12-27T00:03:00Z",
            }
        }));
        let mut fail_new_run = fail_tick_1.clone();
        fail_new_run.resolution = Some(json!({
            "af": {
                "project": "proj-alpha",
                "cardKey": "card-1",
                "run": "run-2",
                "exitCode": 2,
                "stderrTail": secret_stderr,
            }
        }));
        let needs_interactive = sample_af_item(
            "af:proj-alpha:card-2:attach_needs_interactive",
            "attach_needs_interactive",
            "needs_you",
            Some("proj-alpha"),
            "워커 붙이기 대기: card-2",
            secret_reason,
            Some(json!({
                "af": {
                    "project": "proj-alpha",
                    "cardKey": "card-2",
                    "run": "run-ni-1",
                    "reason": "needs_interactive_session",
                    "cause": "owner_cap",
                }
            })),
        );
        let conflict = sample_af_item(
            "af:proj-alpha:card-3:conflict",
            "conflict",
            "needs_you",
            Some("proj-alpha"),
            "같은 파일을 고치는 작업: card-3",
            secret_path,
            Some(json!({
                "af": {
                    "project": "proj-alpha",
                    "cardKey": "card-3",
                    "run": "run-c-1",
                    "overlappingPaths": [secret_path],
                }
            })),
        );
        let mut conflict_tick_2 = conflict.clone();
        conflict_tick_2.resolution = Some(json!({
            "af": {
                "project": "proj-alpha",
                "cardKey": "card-3",
                "run": "run-c-1",
                "overlappingPaths": [secret_path, "src/another.rs"],
            }
        }));
        fail_tick_1.body = Some(secret_stderr.to_string());

        rig.realtime.publish_computed_af_inbox(vec![
            fail_tick_1,
            needs_interactive.clone(),
            conflict,
        ]);
        rig.realtime.publish_computed_af_inbox(vec![
            fail_tick_2,
            needs_interactive,
            conflict_tick_2,
        ]);

        let mut received = Vec::new();
        for _ in 0..3 {
            let push = tokio::time::timeout(Duration::from_secs(10), rig.pushes.recv())
                .await
                .expect("push received")
                .expect("push payload");
            received.push(push);
        }
        assert!(
            tokio::time::timeout(Duration::from_millis(250), rig.pushes.recv())
                .await
                .is_err(),
            "repeated attach ticks must not emit duplicate pushes"
        );
        let mut bodies: Vec<&str> = received
            .iter()
            .map(|p| p["aps"]["alert"]["body"].as_str().expect("body"))
            .collect();
        bodies.sort();
        assert_eq!(
            bodies,
            vec![
                "Alpha: 대화형으로 이어갈 일이 있어요",
                "Alpha: 실패한 일이 있어요",
                "Alpha: 확인할 일이 있어요",
            ]
        );
        for push in &received {
            let raw = push.to_string();
            for forbidden in [
                secret_stderr,
                secret_reason,
                secret_path,
                "card-1",
                "card-2",
                "card-3",
            ] {
                assert!(!raw.contains(forbidden), "{forbidden} leaked in {raw}");
            }
            let delivery_id = push["deliveryId"].as_str().expect("deliveryId");
            assert!(delivery_id.starts_with("af:"), "{delivery_id}");
            assert!(!delivery_id.contains(['/', '\\', '.']), "{delivery_id}");
            assert!(delivery_id.len() <= DELIVERY_ID_MAX_CHARS, "{delivery_id}");
            assert_eq!(push["targetKind"], "notifications");
        }

        rig.realtime.publish_computed_af_inbox(vec![fail_new_run]);
        let next_push = tokio::time::timeout(Duration::from_secs(10), rig.pushes.recv())
            .await
            .expect("new run emits push")
            .expect("push payload");
        assert_eq!(
            next_push["aps"]["alert"]["body"],
            "Alpha: 실패한 일이 있어요"
        );
        assert_ne!(
            next_push["deliveryId"],
            received
                .iter()
                .find(|p| p["aps"]["alert"]["body"] == "Alpha: 실패한 일이 있어요")
                .expect("first failure")["deliveryId"]
        );
    }

    #[test]
    fn computed_af_inbox_respects_project_scope_shared_token_and_categories() {
        let dir = std::env::temp_dir().join(format!("af-push-scope-cat-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let db = DeskDb::open(
            &dir.join("agentflow.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("open db");
        db.create_project(&json!({
            "id": "proj-allowed",
            "name": "Allowed",
            "path": "/tmp/proj-allowed",
        }))
        .expect("create allowed project");
        db.create_project(&json!({
            "id": "proj-secret",
            "name": "Secret",
            "path": "/tmp/proj-secret",
        }))
        .expect("create secret project");
        for (device_id, token, updated_at) in [
            ("dev-unrestricted", "tok-unrestricted", 10_i64),
            ("dev-allowed", "tok-allowed", 10_i64),
            ("dev-other", "tok-other", 10_i64),
            ("dev-shared", "tok-shared", 10_i64),
            ("dev-shared-new", "tok-shared", 20_i64),
        ] {
            db.upsert_mobile_push_token(device_id, "apns", token)
                .expect("upsert token");
            db.with_conn(|conn| {
                conn.execute(
                    "UPDATE mobile_push_tokens SET updated_at = ?1 WHERE device_id = ?2",
                    af_desk_db::rusqlite::params![updated_at, device_id],
                )?;
                Ok(())
            })
            .expect("set updated_at");
        }
        let phones = HashMap::from([
            (
                "dev-unrestricted".to_string(),
                RecallProjectScope::from_allowed(None),
            ),
            (
                "dev-allowed".to_string(),
                RecallProjectScope::from_allowed(Some(vec!["proj-allowed".to_string()])),
            ),
            (
                "dev-other".to_string(),
                RecallProjectScope::from_allowed(Some(vec!["proj-other".to_string()])),
            ),
            (
                "dev-shared".to_string(),
                RecallProjectScope::from_allowed(None),
            ),
            (
                "dev-shared-new".to_string(),
                RecallProjectScope::from_allowed(Some(vec!["proj-other".to_string()])),
            ),
        ]);

        let target_ids = |item: &InboxItemRecord| -> Vec<String> {
            let notice = notice_for_computed_af(item).expect("notice");
            let Some((targets, _)) = plan_notice(&db, notice, &phones).expect("plan") else {
                return Vec::new();
            };
            let mut ids: Vec<String> = targets.into_iter().map(|t| t.device_id).collect();
            ids.sort();
            ids
        };

        let allowed_item = sample_af_item(
            "af:proj-allowed:card-1:attach_failed",
            "attach_failed",
            "failure",
            Some("proj-allowed"),
            "fail",
            "stderr",
            Some(json!({ "af": { "project": "proj-allowed", "cardKey": "card-1", "run": "r1" } })),
        );
        assert_eq!(
            target_ids(&allowed_item),
            vec!["dev-allowed", "dev-unrestricted"]
        );

        let secret_item = sample_af_item(
            "af:proj-secret:card-2:attach_needs_interactive",
            "attach_needs_interactive",
            "needs_you",
            Some("proj-secret"),
            "ni",
            "secret body",
            Some(json!({ "af": { "project": "proj-secret", "cardKey": "card-2", "run": "r2" } })),
        );
        assert_eq!(target_ids(&secret_item), vec!["dev-unrestricted"]);

        for project_id in [None, Some(""), Some("   ")] {
            let projectless = sample_af_item(
                "af:missing:card-3:attach_stalled",
                "attach_stalled",
                "needs_you",
                project_id,
                "stalled",
                "body",
                None,
            );
            assert_eq!(target_ids(&projectless), vec!["dev-unrestricted"]);
        }

        std::fs::write(
            dir.join("settings.json"),
            json!({ "notifications": { "categories": { "needs_you": false, "failure": false } } })
                .to_string(),
        )
        .expect("write settings");
        assert!(target_ids(&allowed_item).is_empty());
        assert!(target_ids(&secret_item).is_empty());

        for (id, kind, expected_body) in [
            (
                "af:proj-allowed:card-4:approval:0",
                "approval",
                "Allowed: 승인을 기다려요",
            ),
            (
                "af:proj-allowed:card-5:spec_approval:0",
                "spec_approval",
                "Allowed: 승인을 기다려요",
            ),
            (
                "af:proj-allowed:card-6:question:0",
                "question",
                "Allowed: 답을 기다리는 질문이 있어요",
            ),
        ] {
            let item = sample_af_item(
                id,
                kind,
                "needs_you",
                Some("proj-allowed"),
                "title",
                "body",
                Some(json!({
                    "af": {
                        "project": "proj-allowed",
                        "run": "r4",
                        "action": { "approval_id": "tok-1" }
                    }
                })),
            );
            let notice = notice_for_computed_af(&item).expect("notice");
            let (targets, msg) = plan_notice(&db, notice, &phones)
                .expect("plan")
                .expect("always-on notice");
            assert_eq!(targets.len(), 2, "{kind}");
            assert_eq!(msg.body, expected_body, "{kind}");
        }

        let mut approval_tok_1 = sample_af_item(
            "af:proj-allowed:card-4:approval:0",
            "approval",
            "needs_you",
            Some("proj-allowed"),
            "title",
            "body",
            Some(json!({
                "af": {
                    "project": "proj-allowed",
                    "run": "r4",
                    "action": { "approval_id": "tok-1" }
                }
            })),
        );
        let mut approval_tok_2 = approval_tok_1.clone();
        approval_tok_2.resolution = Some(json!({
            "af": {
                "project": "proj-allowed",
                "run": "r4",
                "action": { "approval_id": "tok-2" }
            }
        }));
        assert_ne!(af_dedup_key(&approval_tok_1), af_dedup_key(&approval_tok_2));
        approval_tok_1.updated_at = "2026-12-27T01:00:00Z".to_string();
        assert_eq!(
            af_dedup_key(&approval_tok_1),
            af_dedup_key(&sample_af_item(
                "af:proj-allowed:card-4:approval:0",
                "approval",
                "needs_you",
                Some("proj-allowed"),
                "different title",
                "different body",
                Some(json!({
                    "af": {
                        "project": "proj-allowed",
                        "run": "r4",
                        "action": { "approval_id": "tok-1" }
                    }
                })),
            ))
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn seen_af_keys_evicts_oldest_and_releases_cleanly() {
        let mut seen = SeenAfKeys::default();
        assert!(seen.claim("k0".to_string()));
        assert!(!seen.claim("k0".to_string()));
        seen.release("k0");
        assert!(seen.claim("k0".to_string()));
        assert!(seen.finish_success("k0"));
        for i in 1..=MAX_SEEN_AF_KEYS {
            let key = format!("k{i}");
            assert!(seen.claim(key.clone()));
            assert!(seen.finish_success(&key));
        }
        assert!(seen.claim("k0".to_string()));
    }

    #[test]
    fn seen_af_keys_protects_active_items_past_capacity() {
        let mut seen = SeenAfKeys::default();
        let active: HashSet<String> = (0..=MAX_SEEN_AF_KEYS).map(|i| format!("a{i}")).collect();
        seen.update_active(active.clone());
        for hash in &active {
            assert!(seen.claim(hash.clone()));
            assert!(seen.finish_success(hash));
        }
        for hash in &active {
            assert!(!seen.claim(hash.clone()), "active key {hash} evicted");
        }
        seen.update_active(HashSet::new());
        assert!(seen.order.len() <= MAX_SEEN_AF_KEYS);
    }

    #[test]
    fn real_board_approve_argv_tokens_index_shift_and_timestamps_dedup_accurately() {
        let approve_tok_1 = sample_af_item(
            "af:proj-a:card-1:approval:0",
            "approval",
            "needs_you",
            Some("proj-a"),
            "Approve 1",
            "body",
            Some(json!({
                "af": {
                    "project": "proj-a",
                    "cardKey": "card-1",
                    "run": "run-1",
                    "action": {
                        "op": "approve",
                        "label": "Approve",
                        "argv": ["continue", "--run", "run-1", "--approve", "tok-secret-1"],
                    }
                }
            })),
        );
        let approve_tok_2 = sample_af_item(
            "af:proj-a:card-1:approval:0",
            "approval",
            "needs_you",
            Some("proj-a"),
            "Approve 2",
            "body",
            Some(json!({
                "af": {
                    "project": "proj-a",
                    "cardKey": "card-1",
                    "run": "run-1",
                    "action": {
                        "op": "approve",
                        "label": "Approve",
                        "argv": ["continue", "--run", "run-1", "--approve", "tok-secret-2"],
                    }
                }
            })),
        );
        let hash_1 = af_key_hash(&af_dedup_key(&approve_tok_1));
        let hash_2 = af_key_hash(&af_dedup_key(&approve_tok_2));
        assert_ne!(hash_1, hash_2);
        let delivery_1 = af_delivery_id("approval", &hash_1);
        assert!(!delivery_1.contains("tok-secret-1"));
        assert!(!delivery_1.contains("card-1"));

        let q_idx_1 = sample_af_item(
            "af:proj-a:card-1:question:1",
            "question",
            "needs_you",
            Some("proj-a"),
            "Question",
            "body",
            Some(json!({
                "af": {
                    "project": "proj-a",
                    "cardKey": "card-1",
                    "run": "run-1",
                    "action": {
                        "op": "decide",
                        "decision": "d-1",
                        "question": "Pick one",
                    }
                }
            })),
        );
        let mut q_idx_0 = q_idx_1.clone();
        q_idx_0.id = "af:proj-a:card-1:question:0".to_string();
        assert_eq!(af_dedup_key(&q_idx_1), af_dedup_key(&q_idx_0));

        let wait_1 = sample_af_item(
            "af:proj-a:card-1:wait_overdue",
            "wait_overdue",
            "needs_you",
            Some("proj-a"),
            "Wait overdue",
            "body",
            Some(json!({
                "af": {
                    "project": "proj-a",
                    "cardKey": "card-1",
                    "run": "run-1",
                    "waitingSince": "2026-12-27T00:00:00Z",
                }
            })),
        );
        let mut wait_2 = wait_1.clone();
        wait_2.resolution = Some(json!({
            "af": {
                "project": "proj-a",
                "cardKey": "card-1",
                "run": "run-1",
                "waitingSince": "2026-12-27T01:00:00Z",
            }
        }));
        assert_ne!(af_dedup_key(&wait_1), af_dedup_key(&wait_2));

        let stalled_1 = sample_af_item(
            "af:proj-a:card-1:attach_stalled",
            "attach_stalled",
            "needs_you",
            Some("proj-a"),
            "Stalled",
            "body",
            Some(json!({
                "af": {
                    "project": "proj-a",
                    "cardKey": "card-1",
                    "run": "run-1",
                }
            })),
        );
        let mut stalled_2 = stalled_1.clone();
        stalled_2.created_at = "2026-12-27T02:00:00Z".to_string();
        assert_ne!(af_dedup_key(&stalled_1), af_dedup_key(&stalled_2));
    }

    #[tokio::test]
    async fn real_board_approve_argv_and_restart_persistence_and_broadcaster() {
        let dir = std::env::temp_dir().join(format!("af-push-r2-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let db = Arc::new(
            DeskDb::open(
                &dir.join("agentflow.db"),
                Some(&af_desk_db::test_support::migrations_dir()),
            )
            .expect("open db"),
        );
        let b2 = Arc::new(Batch2State::default());
        let pair = b2.issue_pair_code(
            "127.0.0.1".to_string(),
            "env-r2".to_string(),
            "mobile:standard".to_string(),
        );
        let phone = b2
            .exchange_pair_code(PairExchangeInput {
                code: pair.code,
                device_name: "phone-r2".to_string(),
                platform: Some("ios".to_string()),
                requested_scope: None,
                env: Some(pair.environment_id),
                host: Some(pair.bound_host),
                biometric_public_key: None,
                node_id: None,
                requested_project_ids: None,
                requested_platforms: None,
            })
            .expect("pair")
            .session_id;
        db.upsert_mobile_push_token(&phone, "apns", "tok-r2")
            .expect("push token");
        db.create_project(&json!({
            "id": "proj-r2",
            "name": "R2",
            "path": "/tmp/proj-r2",
        }))
        .expect("project");
        let key = dir.join("apns.pem");
        let made = std::process::Command::new("openssl")
            .args([
                "ecparam",
                "-name",
                "prime256v1",
                "-genkey",
                "-noout",
                "-out",
            ])
            .arg(&key)
            .output()
            .expect("openssl");
        assert!(made.status.success());
        let captured = Arc::new(Mutex::new(Vec::new()));
        let mut parity = MobileParityState::default();
        parity.dispatcher = Arc::new(PushDispatcher::new(Arc::new(CapturePush(Arc::clone(
            &captured,
        )))));
        parity.set_push_config_override(Some(PushConfig {
            apns: Some(ApnsConfig {
                key_path: key.display().to_string(),
                key_id: "KEY".to_string(),
                team_id: "TEAM".to_string(),
                topic: "ai.agentflow.ios".to_string(),
                sandbox: false,
                base_url_override: None,
            }),
            fcm: None,
        }));
        let parity = Arc::new(parity);
        let realtime = Arc::new(Batch4State::default());

        let (stop_1, stopped_1) = watch::channel(false);
        spawn_with_retry_delay(
            Arc::clone(&db),
            Arc::clone(&b2),
            &realtime,
            Arc::clone(&parity),
            stopped_1.clone(),
            Duration::from_millis(30),
        );
        let (pr_tx, pr_rx) = watch::channel(Vec::new());
        let supervisor = crate::features::af_cli::attach::AfAttachSupervisor::new(
            dir.clone(),
            crate::routes_wave0::HostRuntimeState::new(crate::config::HostMode::Normal)
                .mode_handle(),
            None,
            stopped_1,
            crate::features::af_cli::attach::AfAttachConfig::default(),
        );
        crate::features::af_cli::attach_inbox::spawn_af_inbox_broadcaster(
            &supervisor,
            dir.clone(),
            Arc::clone(&db),
            Arc::clone(&realtime),
            pr_rx,
            stop_1.subscribe(),
        );

        let approve_1 = sample_af_item(
            "af:proj-r2:card-secret:approval:0",
            "approval",
            "needs_you",
            Some("proj-r2"),
            "Approve",
            "body",
            Some(json!({
                "af": {
                    "project": "proj-r2",
                    "cardKey": "card-secret",
                    "run": "run-r2",
                    "action": {
                        "op": "approve",
                        "label": "Approve",
                        "argv": ["continue", "--run", "run-r2", "--approve", "argv-tok-1"],
                    }
                }
            })),
        );
        let mut approve_2 = approve_1.clone();
        approve_2.resolution = Some(json!({
            "af": {
                "project": "proj-r2",
                "cardKey": "card-secret",
                "run": "run-r2",
                "action": {
                    "op": "approve",
                    "label": "Approve",
                    "argv": ["continue", "--run", "run-r2", "--approve", "argv-tok-2"],
                }
            }
        }));
        let wait_for_len = |want: usize| {
            let captured = Arc::clone(&captured);
            async move {
                let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
                loop {
                    let len = captured
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .len();
                    if len >= want {
                        break;
                    }
                    assert!(
                        tokio::time::Instant::now() < deadline,
                        "timed out waiting for {want} pushes (got {len})"
                    );
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            }
        };
        pr_tx.send(vec![approve_1.clone()]).expect("send 1");
        wait_for_len(1).await;
        pr_tx.send(vec![approve_2]).expect("send 2");
        wait_for_len(2).await;
        let (p1, p2) = {
            let guard = captured
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            (guard[0].1.clone(), guard[1].1.clone())
        };
        assert!(!p1.to_string().contains("argv-tok-1"));
        assert_ne!(p1["deliveryId"], p2["deliveryId"]);
        assert!(!p2.to_string().contains("argv-tok-2"));

        let saved_raw: String = {
            let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
            loop {
                let found = db
                    .with_conn(|conn| {
                        let mut stmt =
                            conn.prepare("SELECT value FROM desk_flags WHERE key = ?1")?;
                        Ok(stmt
                            .query_row([SEEN_AF_KEYS_FLAG], |row| row.get::<_, String>(0))
                            .ok())
                    })
                    .expect("query desk_flags");
                if let Some(raw) = found
                    && let Ok(list) = serde_json::from_str::<Vec<String>>(&raw)
                    && list.len() >= 2
                {
                    break raw;
                }
                assert!(tokio::time::Instant::now() < deadline, "flag not persisted");
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        };
        assert!(!saved_raw.contains("card-secret"));
        assert!(!saved_raw.contains("argv-tok-1"));
        assert!(!saved_raw.contains("argv-tok-2"));

        let _ = stop_1.send(true);
        tokio::time::sleep(Duration::from_millis(40)).await;

        let (stop_2, stopped_2) = watch::channel(false);
        spawn_with_retry_delay(
            Arc::clone(&db),
            Arc::clone(&b2),
            &realtime,
            Arc::clone(&parity),
            stopped_2,
            Duration::from_millis(30),
        );
        realtime.publish_computed_af_inbox(vec![approve_1]);
        tokio::time::sleep(Duration::from_millis(200)).await;
        assert_eq!(
            captured
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .len(),
            2,
            "persisted hash must suppress push after restart"
        );
        let _ = stop_2.send(true);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn transient_db_error_retries_latest_active_af_item_after_recovery() {
        let mut rig = Rig::new();
        rig.db
            .with_conn(|conn| {
                conn.execute_batch(
                    "ALTER TABLE mobile_push_tokens RENAME TO mobile_push_tokens_temp_hidden;",
                )?;
                Ok(())
            })
            .expect("hide push tokens table");
        let (stop, stopped) = watch::channel(false);
        spawn_with_retry_delay(
            Arc::clone(&rig.db),
            Arc::clone(&rig.b2),
            &rig.realtime,
            Arc::clone(&rig.parity),
            stopped,
            Duration::from_millis(40),
        );
        let item = sample_af_item(
            "af:proj-retry:card-1:attach_failed",
            "attach_failed",
            "failure",
            Some("proj-retry"),
            "fail",
            "stderr",
            Some(json!({ "af": { "project": "proj-retry", "run": "run-retry" } })),
        );
        rig.realtime.publish_computed_af_inbox(vec![item]);
        assert!(
            tokio::time::timeout(Duration::from_millis(25), rig.pushes.recv())
                .await
                .is_err()
        );
        rig.db
            .with_conn(|conn| {
                conn.execute_batch(
                    "ALTER TABLE mobile_push_tokens_temp_hidden RENAME TO mobile_push_tokens;",
                )?;
                Ok(())
            })
            .expect("restore push tokens table");
        let push = tokio::time::timeout(Duration::from_secs(5), rig.pushes.recv())
            .await
            .expect("retry delivers push after db recovery")
            .expect("payload");
        assert_eq!(push["aps"]["alert"]["body"], "실패한 일이 있어요");
        let _ = stop.send(true);
    }

    #[tokio::test]
    async fn af_burst_over_64_and_concurrent_tool_approval_all_deliver() {
        let dir = std::env::temp_dir().join(format!("af-push-burst-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let db = Arc::new(
            DeskDb::open(
                &dir.join("agentflow.db"),
                Some(&af_desk_db::test_support::migrations_dir()),
            )
            .expect("open db"),
        );
        let b2 = Arc::new(Batch2State::default());
        let pair = b2.issue_pair_code(
            "127.0.0.1".to_string(),
            "env-burst".to_string(),
            "mobile:standard".to_string(),
        );
        let phone = b2
            .exchange_pair_code(PairExchangeInput {
                code: pair.code,
                device_name: "phone-burst".to_string(),
                platform: Some("ios".to_string()),
                requested_scope: None,
                env: Some(pair.environment_id),
                host: Some(pair.bound_host),
                biometric_public_key: None,
                node_id: None,
                requested_project_ids: None,
                requested_platforms: None,
            })
            .expect("pair")
            .session_id;
        db.upsert_mobile_push_token(&phone, "apns", "tok-burst")
            .expect("push token");
        let provider_id = crate::providers::SupportedProvider::ALL[0].id();
        let (session, _) = db
            .create_session(
                &json!({ "provider": provider_id, "cwd": "/tmp" }),
                af_desk_db::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("session");
        let key = dir.join("apns.pem");
        let made = std::process::Command::new("openssl")
            .args([
                "ecparam",
                "-name",
                "prime256v1",
                "-genkey",
                "-noout",
                "-out",
            ])
            .arg(&key)
            .output()
            .expect("openssl");
        assert!(made.status.success());
        let captured = Arc::new(Mutex::new(Vec::new()));
        let mut parity = MobileParityState::default();
        parity.dispatcher = Arc::new(PushDispatcher::new(Arc::new(CapturePush(Arc::clone(
            &captured,
        )))));
        parity.set_push_config_override(Some(PushConfig {
            apns: Some(ApnsConfig {
                key_path: key.display().to_string(),
                key_id: "KEY".to_string(),
                team_id: "TEAM".to_string(),
                topic: "ai.agentflow.ios".to_string(),
                sandbox: false,
                base_url_override: None,
            }),
            fcm: None,
        }));
        let parity = Arc::new(parity);
        let realtime = Arc::new(Batch4State::default());
        let (stop, stopped) = watch::channel(false);
        spawn_with_retry_delay(
            Arc::clone(&db),
            Arc::clone(&b2),
            &realtime,
            Arc::clone(&parity),
            stopped,
            Duration::from_millis(20),
        );

        let af_items: Vec<InboxItemRecord> = (0..70)
            .map(|idx| {
                sample_af_item(
                    &format!("af:proj-burst:card-{idx}:attach_failed"),
                    "attach_failed",
                    "failure",
                    Some("proj-burst"),
                    "fail",
                    "stderr",
                    Some(json!({ "af": { "project": "proj-burst", "run": format!("r-{idx}") } })),
                )
            })
            .collect();
        realtime.publish_computed_af_inbox(af_items);
        db.append_event(
            Some(&session.id),
            "session.tool_approval.requested",
            &json!({ "approvalId": "apr-burst-1" }),
        )
        .expect("append approval event");
        sync_db_events_and_notify(&db, &realtime).await;

        let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
        loop {
            let len = captured
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .len();
            if len >= 71 {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "expected 71 pushes, got {len}"
            );
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
        let bodies: Vec<String> = captured
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .iter()
            .map(|(_, p)| p["aps"]["alert"]["body"].as_str().unwrap_or("").to_string())
            .collect();
        assert_eq!(bodies.iter().filter(|b| *b == "승인을 기다려요").count(), 1);
        assert_eq!(
            bodies.iter().filter(|b| *b == "실패한 일이 있어요").count(),
            70
        );
        let _ = stop.send(true);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn empty_snapshot_cancels_pending_and_retry_af_items() {
        let mut rig = Rig::new();
        rig.db
            .with_conn(|conn| {
                conn.execute_batch(
                    "ALTER TABLE mobile_push_tokens RENAME TO mobile_push_tokens_temp_hidden;",
                )?;
                Ok(())
            })
            .expect("hide push tokens table");
        let (stop, stopped) = watch::channel(false);
        spawn_with_retry_delay(
            Arc::clone(&rig.db),
            Arc::clone(&rig.b2),
            &rig.realtime,
            Arc::clone(&rig.parity),
            stopped,
            Duration::from_millis(60),
        );
        let item = sample_af_item(
            "af:proj-clear:card-1:attach_failed",
            "attach_failed",
            "failure",
            Some("proj-clear"),
            "fail",
            "stderr",
            Some(json!({ "af": { "project": "proj-clear", "run": "run-clear" } })),
        );
        rig.realtime.publish_computed_af_inbox(vec![item]);
        tokio::time::sleep(Duration::from_millis(25)).await;
        rig.realtime.publish_computed_af_inbox(Vec::new());
        rig.db
            .with_conn(|conn| {
                conn.execute_batch(
                    "ALTER TABLE mobile_push_tokens_temp_hidden RENAME TO mobile_push_tokens;",
                )?;
                Ok(())
            })
            .expect("restore push tokens table");
        assert!(
            tokio::time::timeout(Duration::from_millis(220), rig.pushes.recv())
                .await
                .is_err(),
            "cleared item must not fire after retry deadline"
        );
        let _ = stop.send(true);
    }

    #[tokio::test]
    async fn desk_flags_load_failure_preserves_existing_persisted_keys() {
        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .expect("open db"),
        );
        let existing_hash = "0123456789abcdef0123456789abcdef";
        let initial_payload = serde_json::to_string(&vec![existing_hash]).expect("json");
        db.with_write_tx(|tx| {
            tx.execute(
                "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, 1)",
                af_desk_db::rusqlite::params![SEEN_AF_KEYS_FLAG, initial_payload],
            )?;
            Ok(())
        })
        .expect("seed existing hash");

        db.with_conn(|conn| {
            conn.execute_batch("ALTER TABLE desk_flags RENAME TO desk_flags_temp_hidden;")?;
            Ok(())
        })
        .expect("hide desk_flags");
        let failed_load = load_seen_af_keys(&db);
        assert!(failed_load.is_err());

        let seen_af = Arc::new(Mutex::new(SeenAfKeys::from_load_result(failed_load)));
        let persist_lock = Arc::new(tokio::sync::Mutex::new(()));
        let new_hash = "fedcba9876543210fedcba9876543210";
        {
            let mut guard = seen_af
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            assert!(!guard.loaded);
            assert!(guard.claim(new_hash.to_string()));
            assert!(guard.finish_success(new_hash));
            assert!(guard.snapshot_for_persist().is_none());
        }
        persist_seen_af_keys(&db, &seen_af, &persist_lock).await;

        db.with_conn(|conn| {
            conn.execute_batch("ALTER TABLE desk_flags_temp_hidden RENAME TO desk_flags;")?;
            Ok(())
        })
        .expect("restore desk_flags");
        persist_seen_af_keys(&db, &seen_af, &persist_lock).await;
        let persisted = load_seen_af_keys(&db).expect("reload persisted keys");
        assert!(persisted.contains(&existing_hash.to_string()));
        assert!(persisted.contains(&new_hash.to_string()));
    }

    #[tokio::test]
    async fn desk_flags_recovery_preserves_in_flight_persisted_hash_and_heals_corrupt_json() {
        let db = Arc::new(
            DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .expect("open db"),
        );
        let hash_a = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let hash_b = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        let hash_c = "cccccccccccccccccccccccccccccccc";
        let initial_payload = serde_json::to_string(&vec![hash_a]).expect("json");
        db.with_write_tx(|tx| {
            tx.execute(
                "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, 1)",
                af_desk_db::rusqlite::params![SEEN_AF_KEYS_FLAG, initial_payload],
            )?;
            Ok(())
        })
        .expect("seed hash_a");

        db.with_conn(|conn| {
            conn.execute_batch("ALTER TABLE desk_flags RENAME TO desk_flags_temp_hidden;")?;
            Ok(())
        })
        .expect("hide desk_flags");
        let failed_load = load_seen_af_keys(&db);
        assert!(failed_load.is_err());

        let seen_af = Arc::new(Mutex::new(SeenAfKeys::from_load_result(failed_load)));
        let persist_lock = Arc::new(tokio::sync::Mutex::new(()));
        {
            let mut guard = seen_af
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            assert!(guard.claim(hash_a.to_string()));
            assert!(guard.claim(hash_b.to_string()));
            assert!(guard.finish_success(hash_b));
        }

        db.with_conn(|conn| {
            conn.execute_batch("ALTER TABLE desk_flags_temp_hidden RENAME TO desk_flags;")?;
            Ok(())
        })
        .expect("restore desk_flags");
        persist_seen_af_keys(&db, &seen_af, &persist_lock).await;

        let after_b = load_seen_af_keys(&db).expect("reload after B");
        assert!(after_b.contains(&hash_a.to_string()), "{after_b:?}");
        assert!(after_b.contains(&hash_b.to_string()), "{after_b:?}");

        {
            let mut guard = seen_af
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            guard.release(hash_a);
            assert!(guard.contains(hash_a));
            assert!(guard.claim(hash_c.to_string()));
            assert!(guard.finish_success(hash_c));
        }
        persist_seen_af_keys(&db, &seen_af, &persist_lock).await;

        let after_c = load_seen_af_keys(&db).expect("reload after C");
        assert!(after_c.contains(&hash_a.to_string()), "{after_c:?}");
        assert!(after_c.contains(&hash_b.to_string()), "{after_c:?}");
        assert!(after_c.contains(&hash_c.to_string()), "{after_c:?}");

        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE desk_flags SET value = '{bad-json' WHERE key = ?1",
                [SEEN_AF_KEYS_FLAG],
            )?;
            Ok(())
        })
        .expect("corrupt json");
        let healed = load_seen_af_keys(&db).expect("corrupt json self-heals");
        assert!(healed.is_empty());
        let healed_seen = SeenAfKeys::from_load_result(Ok(healed));
        assert!(healed_seen.loaded);
    }

    #[test]
    fn turn_completed_classification_preserves_legacy_needs_you_and_isolation() {
        let mig = af_desk_db::test_support::migrations_dir();
        let dir =
            std::env::temp_dir().join(format!("af-push-turn-completed-{}", uuid::Uuid::new_v4()));
        std::fs::create_dir_all(&dir).expect("mkdir");
        let db = DeskDb::open(&dir.join("agentflow.db"), Some(&mig)).expect("open fresh db");
        db.create_project(&json!({
            "id": "proj-allowed",
            "name": "Allowed",
            "path": "/tmp/proj-allowed",
        }))
        .expect("create allowed project");
        db.upsert_mobile_push_token("dev-allowed", "apns", "tok-allowed")
            .expect("allowed token");
        db.upsert_mobile_push_token("dev-other", "apns", "tok-other")
            .expect("other token");
        let phones = HashMap::from([
            (
                "dev-allowed".to_string(),
                RecallProjectScope::from_allowed(Some(vec!["proj-allowed".to_string()])),
            ),
            (
                "dev-other".to_string(),
                RecallProjectScope::from_allowed(Some(vec!["proj-other".to_string()])),
            ),
        ]);

        let provider_id = crate::providers::SupportedProvider::ALL[0].id();
        let (general_session, _) = db
            .create_session(
                &json!({
                    "provider": provider_id,
                    "cwd": "/tmp",
                    "projectId": "proj-allowed",
                    "startedBy": { "kind": "user" }
                }),
                af_desk_db::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("general session");
        let (automation_session, _) = db
            .create_session(
                &json!({
                    "provider": provider_id,
                    "cwd": "/tmp",
                    "projectId": "proj-allowed",
                    "startedBy": { "kind": "automation" }
                }),
                af_desk_db::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("automation session");
        let (running_session, _) = db
            .create_session(
                &json!({
                    "provider": provider_id,
                    "cwd": "/tmp",
                    "projectId": "proj-allowed",
                    "status": "running",
                    "startedBy": { "kind": "user" }
                }),
                af_desk_db::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("running session");
        let (archived_session, _) = db
            .create_session(
                &json!({
                    "provider": provider_id,
                    "cwd": "/tmp",
                    "projectId": "proj-allowed",
                    "startedBy": { "kind": "user" }
                }),
                af_desk_db::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("archived session");
        db.set_session_archived(&archived_session.id, true)
            .expect("archive session");

        let turn_done_event = RealtimeEvent {
            seq: 1,
            event_type: "agent.turn.completed".to_string(),
            bot_id: None,
            session_id: Some(general_session.id.clone()),
            payload: json!({ "turnId": "turn-general-1" }),
        };
        let general_notice = notice_for(&db, &turn_done_event)
            .expect("notice_for general")
            .expect("general notice");
        assert_eq!(
            general_notice.category.as_deref(),
            Some(af_desk_db::settings::NOTIFICATION_CATEGORY_TURN_COMPLETED)
        );
        assert!(
            plan(&db, &turn_done_event, &phones)
                .expect("plan fresh general")
                .is_none()
        );

        let failure_event = RealtimeEvent {
            seq: 2,
            event_type: "agent.turn.failed".to_string(),
            bot_id: None,
            session_id: Some(general_session.id.clone()),
            payload: json!({ "turnId": "turn-fail-1" }),
        };
        let (fail_targets, fail_msg) = plan(&db, &failure_event, &phones)
            .expect("plan failure")
            .expect("failure still delivered");
        assert_eq!(fail_targets.len(), 1);
        assert_eq!(fail_targets[0].device_id, "dev-allowed");
        assert_eq!(fail_msg.body, "Allowed: 대화가 실패했어요");

        let auto_event = RealtimeEvent {
            seq: 3,
            event_type: "agent.turn.completed".to_string(),
            bot_id: None,
            session_id: Some(automation_session.id.clone()),
            payload: json!({ "turnId": "turn-auto-1" }),
        };
        let auto_notice = notice_for(&db, &auto_event)
            .expect("notice_for auto")
            .expect("auto notice");
        assert_eq!(auto_notice.category.as_deref(), Some("automation"));
        let (auto_targets, auto_msg) = plan(&db, &auto_event, &phones)
            .expect("plan auto")
            .expect("automation still delivered once");
        assert_eq!(auto_targets.len(), 1);
        assert_eq!(auto_targets[0].device_id, "dev-allowed");
        assert_eq!(auto_msg.body, "Allowed: 대화가 끝났어요");

        for (label, event) in [
            (
                "approval",
                RealtimeEvent {
                    seq: 4,
                    event_type: "session.tool_approval.requested".to_string(),
                    bot_id: None,
                    session_id: Some(general_session.id.clone()),
                    payload: json!({ "approvalId": "apr-1" }),
                },
            ),
            (
                "question",
                RealtimeEvent {
                    seq: 5,
                    event_type: "inbox.created".to_string(),
                    bot_id: None,
                    session_id: None,
                    payload: json!({
                        "item": {
                            "id": "q-1",
                            "kind": "question",
                            "notify": "needs_you",
                            "projectId": "proj-allowed",
                            "sessionId": general_session.id
                        }
                    }),
                },
            ),
        ] {
            let (targets, _) = plan(&db, &event, &phones)
                .expect("plan always-on")
                .unwrap_or_else(|| panic!("{label} must deliver when turn_completed is off"));
            assert_eq!(targets.len(), 1, "{label}");
            assert_eq!(targets[0].device_id, "dev-allowed", "{label}");
        }

        for (label, excluded) in [
            (
                "interrupted",
                RealtimeEvent {
                    seq: 6,
                    event_type: "agent.turn.completed".to_string(),
                    bot_id: None,
                    session_id: Some(general_session.id.clone()),
                    payload: json!({ "turnId": "turn-stop-1", "interrupted": true }),
                },
            ),
            (
                "running",
                RealtimeEvent {
                    seq: 7,
                    event_type: "agent.turn.completed".to_string(),
                    bot_id: None,
                    session_id: Some(running_session.id.clone()),
                    payload: json!({ "turnId": "turn-running-1" }),
                },
            ),
            (
                "archived",
                RealtimeEvent {
                    seq: 8,
                    event_type: "agent.turn.completed".to_string(),
                    bot_id: None,
                    session_id: Some(archived_session.id.clone()),
                    payload: json!({ "turnId": "turn-archived-1" }),
                },
            ),
        ] {
            assert!(
                notice_for(&db, &excluded)
                    .expect("notice_for excluded")
                    .is_none(),
                "{label}"
            );
        }

        let needs_you_inbox = RealtimeEvent {
            seq: 9,
            event_type: "inbox.created".to_string(),
            bot_id: None,
            session_id: None,
            payload: json!({
                "item": {
                    "id": "msg-1",
                    "kind": "message",
                    "notify": "needs_you",
                    "projectId": "proj-allowed"
                }
            }),
        };

        db.patch_settings_json(
            &dir,
            &json!({ "notifications": { "categories": { "turn_completed": true, "needs_you": false } } }),
        )
        .expect("enable turn_completed and disable needs_you");
        let (done_targets, done_msg) = plan(&db, &turn_done_event, &phones)
            .expect("plan enabled general")
            .expect("general delivers when turn_completed is on");
        assert_eq!(done_targets.len(), 1);
        assert_eq!(done_targets[0].device_id, "dev-allowed");
        assert_eq!(done_msg.body, "Allowed: 대화가 끝났어요");
        assert!(
            plan(&db, &needs_you_inbox, &phones)
                .expect("plan needs_you off")
                .is_none()
        );

        db.patch_settings_json(
            &dir,
            &json!({ "notifications": { "categories": { "turn_completed": false, "needs_you": true } } }),
        )
        .expect("disable turn_completed and enable needs_you");
        assert!(
            plan(&db, &turn_done_event, &phones)
                .expect("plan disabled general")
                .is_none()
        );
        let (ny_targets, _) = plan(&db, &needs_you_inbox, &phones)
            .expect("plan needs_you on")
            .expect("needs_you inbox delivers");
        assert_eq!(ny_targets.len(), 1);
        assert_eq!(ny_targets[0].device_id, "dev-allowed");

        std::fs::write(
            dir.join("settings.json"),
            json!({ "version": 1, "notifications": { "categories": { "needs_you": false } } })
                .to_string(),
        )
        .expect("write legacy needs_you false");
        assert!(!turn_completed_category_is_on(&db));

        std::fs::write(
            dir.join("settings.json"),
            json!({ "version": 1, "notifications": { "categories": { "needs_you": true } } })
                .to_string(),
        )
        .expect("write legacy needs_you true");
        assert!(turn_completed_category_is_on(&db));

        std::fs::write(dir.join("settings.json"), "{corrupt").expect("write corrupt settings");
        assert!(!turn_completed_category_is_on(&db));

        let mem_db = DeskDb::open_in_memory(Some(&mig)).expect("open in-memory db");
        assert!(turn_completed_category_is_on(&mem_db));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
