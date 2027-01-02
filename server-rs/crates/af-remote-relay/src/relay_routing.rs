use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use tokio::sync::{Notify, mpsc, oneshot, watch};

use crate::admission::{HostKeyFingerprint, random_route_id};
use crate::config::{DEFAULT_MAX_FRAME_BYTES, RelayConfig};
use crate::metrics::RelayMetrics;
use crate::quota::TokenBucket;
use crate::relay_protocol::{
    ClientAttachedPayload, ClientDetachedPayload, EnvelopeKind, RelayEnvelope, RouteId,
};

const RECENT_SESSION_TTL: Duration = Duration::from_secs(120);
const MIN_CONTROL_QUEUE_DEPTH: usize = 64;
const MAX_CONTROL_QUEUE_DEPTH: usize = 16_384;
const HOST_SHARDS: usize = 64;
const INTERACTIVE_MAX_PAYLOAD_BYTES: usize = 2 * 1024;
const WRR_FAST_WEIGHT: u8 = 4;

fn shard_index(host_id: &str) -> usize {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &b in host_id.as_bytes() {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    (hash as usize) & (HOST_SHARDS - 1)
}

struct QueuedClientBytes {
    bytes: Bytes,
    len: usize,
    client_queued_bytes: Arc<AtomicUsize>,
    host_queued_bytes: Arc<AtomicUsize>,
}

impl Drop for QueuedClientBytes {
    fn drop(&mut self) {
        if self.len > 0 {
            self.client_queued_bytes
                .fetch_sub(self.len, Ordering::AcqRel);
            self.host_queued_bytes.fetch_sub(self.len, Ordering::AcqRel);
        }
    }
}

pub struct ClientOutboundReceiver {
    rx: mpsc::Receiver<QueuedClientBytes>,
}

impl ClientOutboundReceiver {
    pub async fn recv(&mut self) -> Option<Bytes> {
        self.rx.recv().await.map(|item| item.bytes.clone())
    }

    pub fn try_recv(&mut self) -> Result<Bytes, mpsc::error::TryRecvError> {
        self.rx.try_recv().map(|item| item.bytes.clone())
    }
}

struct ClientSlot {
    session_slot: String,
    client_conn_id: String,
    is_pending_handover: bool,
    tx: mpsc::Sender<QueuedClientBytes>,
    queued_bytes: Arc<AtomicUsize>,
    shutdown_tx: Option<oneshot::Sender<&'static str>>,
    promoted_tx: Option<oneshot::Sender<()>>,
    frame_bucket: TokenBucket,
    byte_bucket: TokenBucket,
}

struct QueuedOutbound {
    envelope: RelayEnvelope,
    is_control: bool,
    counts_as_bulk: bool,
}

struct OutboundQueueState {
    fast_queue: VecDeque<QueuedOutbound>,
    fast_route_counts: HashMap<RouteId, usize>,
    bulk_routes: VecDeque<RouteId>,
    bulk_queues: HashMap<RouteId, VecDeque<QueuedOutbound>>,
    route_data_len: HashMap<RouteId, usize>,
    route_data_bytes: HashMap<RouteId, usize>,
    fast_streak: u8,
    control_len: usize,
    data_len: usize,
    data_bytes: usize,
    bulk_data_len: usize,
    bulk_data_bytes: usize,
    control_cap: usize,
    data_cap: usize,
    data_byte_cap: usize,
    per_route_data_cap: usize,
    per_route_byte_cap: usize,
    bulk_data_cap: usize,
    bulk_byte_cap: usize,
    closed: bool,
}

impl OutboundQueueState {
    #[cfg(test)]
    fn is_empty(&self) -> bool {
        self.fast_queue.is_empty() && self.bulk_routes.is_empty() && self.bulk_queues.is_empty()
    }

    fn promote_bulk_route_to_fast(&mut self, route_id: RouteId) {
        let Some(mut queue) = self.bulk_queues.remove(&route_id) else {
            return;
        };
        self.bulk_routes.retain(|r| *r != route_id);
        let moved = queue.len();
        if moved == 0 {
            return;
        }
        while let Some(item) = queue.pop_front() {
            self.fast_queue.push_back(item);
        }
        *self.fast_route_counts.entry(route_id).or_insert(0) += moved;
    }

    fn pop_fast(&mut self) -> Option<QueuedOutbound> {
        let item = self.fast_queue.pop_front()?;
        let route_id = item.envelope.route_id;
        if let Some(count) = self.fast_route_counts.get_mut(&route_id) {
            *count = count.saturating_sub(1);
            if *count == 0 {
                self.fast_route_counts.remove(&route_id);
            }
        }
        Some(item)
    }

    fn pop_eligible_bulk(&mut self) -> Option<QueuedOutbound> {
        let count = self.bulk_routes.len();
        for _ in 0..count {
            let route_id = self.bulk_routes.pop_front()?;
            let blocked_by_fast = self.fast_route_counts.get(&route_id).copied().unwrap_or(0) > 0;
            if blocked_by_fast {
                self.bulk_routes.push_back(route_id);
                continue;
            }
            let Some(queue) = self.bulk_queues.get_mut(&route_id) else {
                continue;
            };
            let Some(item) = queue.pop_front() else {
                self.bulk_queues.remove(&route_id);
                continue;
            };
            if queue.is_empty() {
                self.bulk_queues.remove(&route_id);
            } else {
                self.bulk_routes.push_back(route_id);
            }
            return Some(item);
        }
        None
    }

    fn pop(&mut self) -> Option<RelayEnvelope> {
        let item = if self.fast_queue.is_empty() {
            self.fast_streak = 0;
            self.pop_eligible_bulk()?
        } else if self.bulk_routes.is_empty() {
            self.fast_streak = 0;
            self.pop_fast()?
        } else if self.fast_streak >= WRR_FAST_WEIGHT {
            if let Some(bulk_item) = self.pop_eligible_bulk() {
                self.fast_streak = 0;
                bulk_item
            } else {
                self.pop_fast()?
            }
        } else {
            self.fast_streak = self.fast_streak.saturating_add(1);
            self.pop_fast()?
        };
        if item.is_control {
            self.control_len = self.control_len.saturating_sub(1);
        } else {
            let route_id = item.envelope.route_id;
            let payload_len = item.envelope.payload.len();
            self.data_len = self.data_len.saturating_sub(1);
            self.data_bytes = self.data_bytes.saturating_sub(payload_len);
            if item.counts_as_bulk {
                self.bulk_data_len = self.bulk_data_len.saturating_sub(1);
                self.bulk_data_bytes = self.bulk_data_bytes.saturating_sub(payload_len);
            }
            if let Some(route_count) = self.route_data_len.get_mut(&route_id) {
                *route_count = route_count.saturating_sub(1);
                if *route_count == 0 {
                    self.route_data_len.remove(&route_id);
                }
            }
            if let Some(route_bytes) = self.route_data_bytes.get_mut(&route_id) {
                *route_bytes = route_bytes.saturating_sub(payload_len);
                if *route_bytes == 0 {
                    self.route_data_bytes.remove(&route_id);
                }
            }
        }
        Some(item.envelope)
    }

    fn push(&mut self, envelope: RelayEnvelope, is_control: bool) {
        let route_id = envelope.route_id;
        let payload_len = envelope.payload.len();
        let is_bulk = !is_control && payload_len > INTERACTIVE_MAX_PAYLOAD_BYTES;
        if let Some(queue) = self.bulk_queues.get_mut(&route_id) {
            queue.push_back(QueuedOutbound {
                envelope,
                is_control,
                counts_as_bulk: !is_control,
            });
            if !is_control {
                self.bulk_data_len = self.bulk_data_len.saturating_add(1);
                self.bulk_data_bytes = self.bulk_data_bytes.saturating_add(payload_len);
            }
        } else if is_bulk {
            let mut queue = VecDeque::new();
            queue.push_back(QueuedOutbound {
                envelope,
                is_control,
                counts_as_bulk: true,
            });
            self.bulk_queues.insert(route_id, queue);
            self.bulk_routes.push_back(route_id);
            self.bulk_data_len = self.bulk_data_len.saturating_add(1);
            self.bulk_data_bytes = self.bulk_data_bytes.saturating_add(payload_len);
        } else {
            self.fast_queue.push_back(QueuedOutbound {
                envelope,
                is_control,
                counts_as_bulk: false,
            });
            *self.fast_route_counts.entry(route_id).or_insert(0) += 1;
        }
        if is_control {
            self.control_len = self.control_len.saturating_add(1);
        } else {
            self.data_len = self.data_len.saturating_add(1);
            self.data_bytes = self.data_bytes.saturating_add(payload_len);
            *self.route_data_len.entry(route_id).or_insert(0) += 1;
            *self.route_data_bytes.entry(route_id).or_insert(0) += payload_len;
        }
    }
}

struct OutboundQueueInner {
    state: Mutex<OutboundQueueState>,
    notify: Notify,
}

struct OutboundSender {
    inner: Arc<OutboundQueueInner>,
}

impl OutboundSender {
    fn promote_route(&self, route_id: RouteId) {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        if !state.closed {
            state.promote_bulk_route_to_fast(route_id);
        }
    }

    fn try_send_control(&self, envelope: RelayEnvelope) -> bool {
        self.try_send_control_after_route(None, envelope)
    }

    fn try_send_control_after_route(
        &self,
        predecessor_route: Option<RouteId>,
        envelope: RelayEnvelope,
    ) -> bool {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.closed || state.control_len >= state.control_cap {
            return false;
        }
        if let Some(prev_route) = predecessor_route {
            state.promote_bulk_route_to_fast(prev_route);
        }
        state.push(envelope, true);
        drop(state);
        self.inner.notify.notify_one();
        true
    }

    fn try_send_control_pair_after_route(
        &self,
        predecessor_route: Option<RouteId>,
        first: RelayEnvelope,
        second: RelayEnvelope,
    ) -> bool {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.closed || state.control_len.saturating_add(2) > state.control_cap {
            return false;
        }
        if let Some(prev_route) = predecessor_route {
            state.promote_bulk_route_to_fast(prev_route);
        }
        state.promote_bulk_route_to_fast(first.route_id);
        if second.route_id != first.route_id {
            state.promote_bulk_route_to_fast(second.route_id);
        }
        state.push(first, true);
        state.push(second, true);
        drop(state);
        self.inner.notify.notify_one();
        true
    }

    #[cfg(test)]
    fn try_send_control_pair(&self, first: RelayEnvelope, second: RelayEnvelope) -> bool {
        self.try_send_control_pair_after_route(None, first, second)
    }

    fn try_send_data(&self, envelope: RelayEnvelope) -> bool {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.closed || state.data_len >= state.data_cap {
            return false;
        }
        let route_id = envelope.route_id;
        let payload_len = envelope.payload.len();
        if state.data_bytes.saturating_add(payload_len) > state.data_byte_cap {
            return false;
        }
        let route_count = state.route_data_len.get(&route_id).copied().unwrap_or(0);
        if route_count >= state.per_route_data_cap {
            return false;
        }
        let route_bytes = state.route_data_bytes.get(&route_id).copied().unwrap_or(0);
        if route_bytes.saturating_add(payload_len) > state.per_route_byte_cap {
            return false;
        }
        let will_be_bulk = state.bulk_queues.contains_key(&route_id)
            || payload_len > INTERACTIVE_MAX_PAYLOAD_BYTES;
        if will_be_bulk
            && (state.bulk_data_len >= state.bulk_data_cap
                || state.bulk_data_bytes.saturating_add(payload_len) > state.bulk_byte_cap)
        {
            return false;
        }
        state.push(envelope, false);
        drop(state);
        self.inner.notify.notify_one();
        true
    }
}

impl Drop for OutboundSender {
    fn drop(&mut self) {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        state.closed = true;
        drop(state);
        self.inner.notify.notify_waiters();
    }
}

pub struct OutboundEnvelope {
    pub seq: u64,
    pub envelope: RelayEnvelope,
}

pub struct OutboundMerger {
    inner: Arc<OutboundQueueInner>,
}

fn outbound_channel_with_bytes(
    control_cap: usize,
    data_cap: usize,
    data_byte_cap: usize,
) -> (OutboundSender, OutboundMerger) {
    let per_route_data_cap = if data_cap <= 4 {
        data_cap
    } else {
        (data_cap / 2).max(1)
    };
    let bulk_data_cap = if data_cap < 8 {
        data_cap
    } else {
        data_cap.saturating_sub(data_cap / 4)
    };
    let per_route_byte_cap = if data_cap <= 4 {
        data_byte_cap
    } else {
        (data_byte_cap / 2)
            .max(DEFAULT_MAX_FRAME_BYTES)
            .min(data_byte_cap)
    };
    let bulk_byte_cap = if data_cap < 8 {
        data_byte_cap
    } else {
        data_byte_cap.saturating_sub(data_byte_cap / 4)
    };
    let inner = Arc::new(OutboundQueueInner {
        state: Mutex::new(OutboundQueueState {
            fast_queue: VecDeque::new(),
            fast_route_counts: HashMap::new(),
            bulk_routes: VecDeque::new(),
            bulk_queues: HashMap::new(),
            route_data_len: HashMap::new(),
            route_data_bytes: HashMap::new(),
            fast_streak: 0,
            control_len: 0,
            data_len: 0,
            data_bytes: 0,
            bulk_data_len: 0,
            bulk_data_bytes: 0,
            control_cap,
            data_cap,
            data_byte_cap,
            per_route_data_cap,
            per_route_byte_cap,
            bulk_data_cap,
            bulk_byte_cap,
            closed: false,
        }),
        notify: Notify::new(),
    });
    (
        OutboundSender {
            inner: Arc::clone(&inner),
        },
        OutboundMerger { inner },
    )
}

#[cfg(test)]
fn outbound_channel(control_cap: usize, data_cap: usize) -> (OutboundSender, OutboundMerger) {
    outbound_channel_with_bytes(
        control_cap,
        data_cap,
        crate::config::DEFAULT_MAX_QUEUE_BYTES,
    )
}

impl Drop for OutboundMerger {
    fn drop(&mut self) {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        state.closed = true;
        state.fast_queue.clear();
        state.fast_route_counts.clear();
        state.bulk_routes.clear();
        state.bulk_queues.clear();
        state.route_data_len.clear();
        state.route_data_bytes.clear();
        state.fast_streak = 0;
        state.control_len = 0;
        state.data_len = 0;
        state.data_bytes = 0;
        state.bulk_data_len = 0;
        state.bulk_data_bytes = 0;
    }
}

impl OutboundMerger {
    fn pop_next(&self) -> (Option<RelayEnvelope>, bool) {
        let mut state = self.inner.state.lock().unwrap_or_else(|e| e.into_inner());
        let next = state.pop();
        let closed = state.closed;
        (next, closed)
    }

    pub async fn next(&mut self) -> Option<RelayEnvelope> {
        loop {
            let (item, closed) = self.pop_next();
            if item.is_some() {
                return item;
            }
            if closed {
                return None;
            }
            let notified = self.inner.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            let (item, closed) = self.pop_next();
            if item.is_some() {
                return item;
            }
            if closed {
                return None;
            }
            notified.await;
        }
    }
}

struct HostSlot {
    generation: u64,
    key_fingerprint: HostKeyFingerprint,
    outbound: OutboundSender,
    shutdown_tx: Option<oneshot::Sender<&'static str>>,
    outbound_frame_bucket: TokenBucket,
    outbound_byte_bucket: TokenBucket,
    total_client_queued_bytes: Arc<AtomicUsize>,
    clients: HashMap<RouteId, ClientSlot>,
    session_routes: HashMap<String, RouteId>,
    pending_handovers: HashMap<String, RouteId>,
    recent_sessions: HashMap<String, (Instant, u64)>,
    recent_detached_routes: HashMap<String, (RouteId, u64)>,
    recent_detached_order: VecDeque<(String, u64)>,
    next_detached_generation: u64,
    recent_order: VecDeque<(String, Instant, u64)>,
    next_recent_generation: u64,
}

impl HostSlot {
    fn record_detached_route(
        &mut self,
        session_slot: String,
        route_id: RouteId,
        max_entries: usize,
    ) {
        if !self.recent_detached_routes.contains_key(&session_slot) {
            while self.recent_detached_routes.len() >= max_entries {
                if let Some((oldest, generation)) = self.recent_detached_order.pop_front() {
                    if self
                        .recent_detached_routes
                        .get(&oldest)
                        .is_some_and(|(_, g)| *g == generation)
                    {
                        self.recent_detached_routes.remove(&oldest);
                    }
                } else {
                    break;
                }
            }
        }
        let generation = self.next_detached_generation;
        self.next_detached_generation = self.next_detached_generation.wrapping_add(1);
        if let Some((prev_route_id, _)) = self
            .recent_detached_routes
            .insert(session_slot.clone(), (route_id, generation))
            && prev_route_id != route_id
        {
            self.outbound.promote_route(prev_route_id);
        }
        self.recent_detached_order
            .push_back((session_slot, generation));
        let threshold = max_entries.saturating_mul(4).max(64);
        if self.recent_detached_order.len() > threshold {
            let detached = &self.recent_detached_routes;
            self.recent_detached_order
                .retain(|(k, g)| detached.get(k).is_some_and(|(_, cur)| cur == g));
        }
    }

    fn record_recent_session(&mut self, session_slot: String, now: Instant, max_entries: usize) {
        self.prune_recent_sessions(now);
        if !self.recent_sessions.contains_key(&session_slot) {
            while self.recent_sessions.len() >= max_entries {
                if let Some((oldest, ts, generation)) = self.recent_order.pop_front() {
                    if self.recent_sessions.get(&oldest).copied() == Some((ts, generation)) {
                        self.recent_sessions.remove(&oldest);
                    }
                } else {
                    break;
                }
            }
        }
        let generation = self.next_recent_generation;
        self.next_recent_generation = self.next_recent_generation.wrapping_add(1);
        self.recent_sessions
            .insert(session_slot.clone(), (now, generation));
        self.recent_order.push_back((session_slot, now, generation));
        let threshold = max_entries.saturating_mul(4).max(64);
        if self.recent_order.len() > threshold {
            let recent = &self.recent_sessions;
            self.recent_order
                .retain(|(k, ts, entry_gen)| recent.get(k).copied() == Some((*ts, *entry_gen)));
        }
    }

    fn prune_recent_sessions(&mut self, now: Instant) {
        while let Some((_, ts, _)) = self.recent_order.front() {
            if now.saturating_duration_since(*ts) >= RECENT_SESSION_TTL {
                let (key, recorded_ts, generation) =
                    self.recent_order.pop_front().expect("checked front");
                if self.recent_sessions.get(&key).copied() == Some((recorded_ts, generation)) {
                    self.recent_sessions.remove(&key);
                }
            } else {
                break;
            }
        }
    }

    fn had_recent_session(&mut self, session_slot: &str, now: Instant) -> bool {
        self.prune_recent_sessions(now);
        self.recent_sessions.contains_key(session_slot)
    }

    fn send_control_or_shutdown(&mut self, env: RelayEnvelope) -> bool {
        if !self.outbound.try_send_control(env) {
            if let Some(sig) = self.shutdown_tx.take() {
                let _ = sig.send("control_backpressure");
            }
            return false;
        }
        true
    }
}

struct HostShard {
    hosts: HashMap<String, HostSlot>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RegisterHostError {
    SlotOccupied,
    HostLimitReached,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AttachClientError {
    HostOffline,
    HostClientLimit,
    GlobalClientLimit,
    Backpressure,
    RngFailed,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivateRouteError {
    HostOffline,
    UnknownPendingRoute,
    Backpressure,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForwardError {
    HostOffline,
    UnknownRoute,
    Oversized,
    RateLimited,
    Backpressure,
    SlowConsumer,
}

pub struct RegisteredHost {
    pub host_id: String,
    pub generation: u64,
    pub outbound: OutboundMerger,
    pub shutdown_rx: oneshot::Receiver<&'static str>,
}

pub struct AttachedClient {
    pub host_id: String,
    pub host_generation: u64,
    pub route_id: RouteId,
    pub handover: bool,
    pub pending_handover: bool,
    pub rx: ClientOutboundReceiver,
    pub shutdown_rx: oneshot::Receiver<&'static str>,
    pub promoted_rx: Option<oneshot::Receiver<()>>,
}

pub struct RelayHub {
    config: RelayConfig,
    metrics: Arc<RelayMetrics>,
    shards: Box<[Mutex<HostShard>; HOST_SHARDS]>,
    next_generation: AtomicU64,
    total_hosts: AtomicUsize,
    total_clients: AtomicUsize,
    drain_tx: watch::Sender<bool>,
}

impl RelayHub {
    pub fn new(config: RelayConfig, metrics: Arc<RelayMetrics>) -> Self {
        let shards = std::array::from_fn(|_| {
            Mutex::new(HostShard {
                hosts: HashMap::new(),
            })
        });
        let (drain_tx, _) = watch::channel(false);
        Self {
            config,
            metrics,
            shards: Box::new(shards),
            next_generation: AtomicU64::new(1),
            total_hosts: AtomicUsize::new(0),
            total_clients: AtomicUsize::new(0),
            drain_tx,
        }
    }

    fn shard_for(&self, host_id: &str) -> &Mutex<HostShard> {
        &self.shards[shard_index(host_id)]
    }

    fn try_reserve_counter(counter: &AtomicUsize, limit: usize) -> Option<usize> {
        let mut current = counter.load(Ordering::Acquire);
        loop {
            if current >= limit {
                return None;
            }
            match counter.compare_exchange_weak(
                current,
                current + 1,
                Ordering::AcqRel,
                Ordering::Acquire,
            ) {
                Ok(_) => return Some(current + 1),
                Err(observed) => current = observed,
            }
        }
    }

    pub fn subscribe_drain(&self) -> watch::Receiver<bool> {
        self.drain_tx.subscribe()
    }

    pub fn trigger_drain(&self) {
        self.metrics.set_draining();
        let _ = self.drain_tx.send(true);
    }

    fn control_queue_depth(&self) -> usize {
        self.config
            .max_clients_per_host
            .saturating_mul(4)
            .clamp(MIN_CONTROL_QUEUE_DEPTH, MAX_CONTROL_QUEUE_DEPTH)
    }

    pub fn register_host(
        &self,
        host_id: String,
        key_fingerprint: HostKeyFingerprint,
        replace_existing: bool,
    ) -> Result<RegisteredHost, RegisterHostError> {
        let (outbound_tx, outbound_rx) = outbound_channel_with_bytes(
            self.control_queue_depth(),
            self.config.max_queue_depth,
            self.config.max_queue_bytes,
        );
        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        let now = Instant::now();
        let mut evicted_host: Option<HostSlot> = None;

        let generation = {
            let mut shard = self
                .shard_for(&host_id)
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if let Some(existing) = shard.hosts.get(&host_id) {
                if !replace_existing || existing.key_fingerprint != key_fingerprint {
                    self.metrics.inc_rejected_host_slot_occupied();
                    return Err(RegisterHostError::SlotOccupied);
                }
                if let Some(slot) = shard.hosts.remove(&host_id) {
                    let removed_clients = slot.clients.len();
                    if removed_clients > 0 {
                        self.total_clients
                            .fetch_sub(removed_clients, Ordering::AcqRel);
                        self.metrics.sub_active_clients(removed_clients);
                    }
                    evicted_host = Some(slot);
                }
            } else if Self::try_reserve_counter(&self.total_hosts, self.config.max_hosts).is_none()
            {
                self.metrics.inc_rejected_host_limit();
                return Err(RegisterHostError::HostLimitReached);
            } else {
                self.metrics.inc_active_hosts();
            }

            let generation = self.next_generation.fetch_add(1, Ordering::Relaxed);
            shard.hosts.insert(
                host_id.clone(),
                HostSlot {
                    generation,
                    key_fingerprint,
                    outbound: outbound_tx,
                    shutdown_tx: Some(shutdown_tx),
                    outbound_frame_bucket: TokenBucket::new(
                        f64::from(self.config.host_rate_burst),
                        now,
                    ),
                    outbound_byte_bucket: TokenBucket::new(self.config.host_byte_burst as f64, now),
                    total_client_queued_bytes: Arc::new(AtomicUsize::new(0)),
                    clients: HashMap::new(),
                    session_routes: HashMap::new(),
                    pending_handovers: HashMap::new(),
                    recent_sessions: HashMap::new(),
                    recent_detached_routes: HashMap::new(),
                    recent_detached_order: VecDeque::new(),
                    next_detached_generation: 1,
                    recent_order: VecDeque::new(),
                    next_recent_generation: 1,
                },
            );
            generation
        };

        if let Some(mut old) = evicted_host {
            if let Some(sig) = old.shutdown_tx.take() {
                let _ = sig.send("replaced");
            }
            for (_, mut client) in old.clients.drain() {
                if let Some(sig) = client.shutdown_tx.take() {
                    let _ = sig.send("host_replaced");
                }
            }
        }

        Ok(RegisteredHost {
            host_id,
            generation,
            outbound: outbound_rx,
            shutdown_rx,
        })
    }

    pub fn unregister_host(&self, host_id: &str, generation: u64) {
        let removed = {
            let mut shard = self
                .shard_for(host_id)
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let should_remove = shard
                .hosts
                .get(host_id)
                .is_some_and(|slot| slot.generation == generation);
            if !should_remove {
                return;
            }
            let slot = shard.hosts.remove(host_id);
            if let Some(ref s) = slot {
                self.total_hosts.fetch_sub(1, Ordering::AcqRel);
                self.metrics.dec_active_hosts();
                let removed_clients = s.clients.len();
                if removed_clients > 0 {
                    self.total_clients
                        .fetch_sub(removed_clients, Ordering::AcqRel);
                    self.metrics.sub_active_clients(removed_clients);
                }
            }
            slot
        };

        if let Some(mut slot) = removed {
            for (_, mut client) in slot.clients.drain() {
                if let Some(sig) = client.shutdown_tx.take() {
                    let _ = sig.send("host_offline");
                }
            }
        }
    }

    pub fn attach_client(
        &self,
        host_id: &str,
        session_slot: String,
        client_conn_id: String,
    ) -> Result<AttachedClient, AttachClientError> {
        let route_id = random_route_id().map_err(|_| AttachClientError::RngFailed)?;
        let (tx, rx) = mpsc::channel(self.config.max_queue_depth);
        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        let now = Instant::now();

        let (host_generation, handover, requires_activation, promoted_rx, displaced_pending) = {
            let mut shard = self
                .shard_for(host_id)
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let Some(host) = shard.hosts.get_mut(host_id) else {
                self.metrics.inc_rejected_host_offline();
                return Err(AttachClientError::HostOffline);
            };

            let active_route = host.session_routes.get(&session_slot).copied();
            let existing_pending = host.pending_handovers.get(&session_slot).copied();
            let is_pending_handover = active_route.is_some();

            let superseded_env = if let Some(prev_id) = existing_pending {
                host.clients.get(&prev_id).and_then(|prev_slot| {
                    serde_json::to_vec(&ClientDetachedPayload {
                        session_slot: prev_slot.session_slot.clone(),
                        client_conn_id: prev_slot.client_conn_id.clone(),
                        reason: "handover_superseded".to_string(),
                    })
                    .ok()
                    .map(|bytes| {
                        (
                            prev_id,
                            RelayEnvelope::control(
                                EnvelopeKind::ClientDetached,
                                prev_id,
                                Bytes::from(bytes),
                            ),
                        )
                    })
                })
            } else {
                None
            };

            let adds_slot = usize::from(superseded_env.is_none());
            let host_occupied = host
                .clients
                .values()
                .filter(|c| !c.is_pending_handover)
                .count()
                .saturating_add(host.pending_handovers.len());
            if host_occupied.saturating_add(adds_slot) > self.config.max_clients_per_host {
                self.metrics.inc_rejected_client_limit();
                return Err(AttachClientError::HostClientLimit);
            }

            let handover = is_pending_handover || host.had_recent_session(&session_slot, now);

            let attached_payload = serde_json::to_vec(&ClientAttachedPayload {
                session_slot: session_slot.clone(),
                client_conn_id: client_conn_id.clone(),
                handover,
                requires_activation: is_pending_handover,
            })
            .map_err(|_| AttachClientError::Backpressure)?;
            let attached_env = RelayEnvelope::control(
                EnvelopeKind::ClientAttached,
                route_id,
                Bytes::from(attached_payload),
            );

            let reserved_global_slot = if adds_slot == 1 {
                if Self::try_reserve_counter(&self.total_clients, self.config.max_total_clients)
                    .is_none()
                {
                    self.metrics.inc_rejected_client_limit();
                    return Err(AttachClientError::GlobalClientLimit);
                }
                true
            } else {
                false
            };

            let prev_detached_route = host
                .recent_detached_routes
                .get(&session_slot)
                .map(|(route_id, _)| *route_id);
            let displaced = if let Some((prev_id, env)) = superseded_env {
                if !host.outbound.try_send_control_pair_after_route(
                    prev_detached_route,
                    env,
                    attached_env,
                ) {
                    if reserved_global_slot {
                        self.total_clients.fetch_sub(1, Ordering::AcqRel);
                    }
                    self.metrics.inc_backpressure_disconnect();
                    return Err(AttachClientError::Backpressure);
                }
                host.recent_detached_routes.remove(&session_slot);
                host.pending_handovers.remove(&session_slot);
                host.clients.remove(&prev_id)
            } else {
                if !host
                    .outbound
                    .try_send_control_after_route(prev_detached_route, attached_env)
                {
                    if reserved_global_slot {
                        self.total_clients.fetch_sub(1, Ordering::AcqRel);
                    }
                    self.metrics.inc_backpressure_disconnect();
                    return Err(AttachClientError::Backpressure);
                }
                host.recent_detached_routes.remove(&session_slot);
                None
            };

            let (promoted_tx, promoted_rx) = if is_pending_handover {
                let (ptx, prx) = oneshot::channel();
                (Some(ptx), Some(prx))
            } else {
                (None, None)
            };

            host.clients.insert(
                route_id,
                ClientSlot {
                    session_slot: session_slot.clone(),
                    client_conn_id,
                    is_pending_handover,
                    tx,
                    queued_bytes: Arc::new(AtomicUsize::new(0)),
                    shutdown_tx: Some(shutdown_tx),
                    promoted_tx,
                    frame_bucket: TokenBucket::new(f64::from(self.config.client_rate_burst), now),
                    byte_bucket: TokenBucket::new(self.config.client_byte_burst as f64, now),
                },
            );
            if is_pending_handover {
                host.pending_handovers.insert(session_slot, route_id);
            } else {
                host.session_routes.insert(session_slot, route_id);
            }

            if reserved_global_slot {
                self.metrics.inc_active_clients();
            }
            let host_generation = host.generation;
            (
                host_generation,
                handover,
                is_pending_handover,
                promoted_rx,
                displaced,
            )
        };

        if let Some(mut old_pending) = displaced_pending
            && let Some(sig) = old_pending.shutdown_tx.take()
        {
            let _ = sig.send("handover_superseded");
        }
        if handover && !requires_activation {
            self.metrics.inc_handover();
        }

        Ok(AttachedClient {
            host_id: host_id.to_string(),
            host_generation,
            route_id,
            handover,
            pending_handover: requires_activation,
            rx: ClientOutboundReceiver { rx },
            shutdown_rx,
            promoted_rx,
        })
    }

    pub fn activate_route(
        &self,
        host_id: &str,
        host_generation: u64,
        route_id: RouteId,
    ) -> Result<(), ActivateRouteError> {
        let (promoted_tx, old_client) = {
            let mut shard = self
                .shard_for(host_id)
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let Some(host) = shard.hosts.get_mut(host_id) else {
                return Err(ActivateRouteError::HostOffline);
            };
            if host.generation != host_generation {
                return Err(ActivateRouteError::HostOffline);
            }
            let Some(candidate) = host.clients.get(&route_id) else {
                return Err(ActivateRouteError::UnknownPendingRoute);
            };
            if !candidate.is_pending_handover {
                return Err(ActivateRouteError::UnknownPendingRoute);
            }
            let session_slot = candidate.session_slot.clone();
            if host.pending_handovers.get(&session_slot).copied() != Some(route_id) {
                return Err(ActivateRouteError::UnknownPendingRoute);
            }

            let old_route_id = host
                .session_routes
                .get(&session_slot)
                .copied()
                .filter(|id| *id != route_id);

            let old_detach_env = old_route_id.and_then(|old_id| {
                host.clients.get(&old_id).and_then(|old_slot| {
                    serde_json::to_vec(&ClientDetachedPayload {
                        session_slot: old_slot.session_slot.clone(),
                        client_conn_id: old_slot.client_conn_id.clone(),
                        reason: "handover".to_string(),
                    })
                    .ok()
                    .map(|bytes| {
                        (
                            old_id,
                            RelayEnvelope::control(
                                EnvelopeKind::ClientDetached,
                                old_id,
                                Bytes::from(bytes),
                            ),
                        )
                    })
                })
            });

            let old_to_remove = if let Some((old_id, env)) = old_detach_env {
                if !host.outbound.try_send_control(env) {
                    self.metrics.inc_backpressure_disconnect();
                    return Err(ActivateRouteError::Backpressure);
                }
                Some(old_id)
            } else {
                None
            };

            let promoted_tx = if let Some(cand_mut) = host.clients.get_mut(&route_id) {
                cand_mut.is_pending_handover = false;
                cand_mut.promoted_tx.take()
            } else {
                None
            };
            host.pending_handovers.remove(&session_slot);
            host.session_routes.insert(session_slot, route_id);

            let displaced = if let Some(old_id) = old_to_remove {
                let removed = host.clients.remove(&old_id);
                if removed.is_some() {
                    self.total_clients.fetch_sub(1, Ordering::AcqRel);
                    self.metrics.sub_active_clients(1);
                }
                removed
            } else {
                None
            };
            (promoted_tx, displaced)
        };

        if let Some(tx) = promoted_tx {
            let _ = tx.send(());
        }
        if let Some(mut old) = old_client
            && let Some(sig) = old.shutdown_tx.take()
        {
            let _ = sig.send("handover");
        }
        self.metrics.inc_handover();
        Ok(())
    }

    pub fn detach_client(
        &self,
        host_id: &str,
        host_generation: u64,
        route_id: RouteId,
        reason: &str,
    ) {
        let max_recent = self.config.max_clients_per_host.saturating_mul(4).max(16);
        let control_failed = {
            let mut shard = self
                .shard_for(host_id)
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let Some(host) = shard.hosts.get_mut(host_id) else {
                return;
            };
            if host.generation != host_generation {
                return;
            }
            let Some(client) = host.clients.remove(&route_id) else {
                return;
            };
            if client.is_pending_handover {
                if host.pending_handovers.get(&client.session_slot).copied() == Some(route_id) {
                    host.pending_handovers.remove(&client.session_slot);
                }
                host.record_detached_route(client.session_slot.clone(), route_id, max_recent);
            } else {
                if host.session_routes.get(&client.session_slot).copied() == Some(route_id) {
                    host.session_routes.remove(&client.session_slot);
                }
                host.record_recent_session(client.session_slot.clone(), Instant::now(), max_recent);
                host.record_detached_route(client.session_slot.clone(), route_id, max_recent);
            }
            self.total_clients.fetch_sub(1, Ordering::AcqRel);
            self.metrics.sub_active_clients(1);

            let mut failed = false;
            if let Ok(bytes) = serde_json::to_vec(&ClientDetachedPayload {
                session_slot: client.session_slot,
                client_conn_id: client.client_conn_id,
                reason: reason.to_string(),
            }) {
                let env = RelayEnvelope::control(
                    EnvelopeKind::ClientDetached,
                    route_id,
                    Bytes::from(bytes),
                );
                if !host.send_control_or_shutdown(env) {
                    failed = true;
                }
            }
            failed
        };

        if control_failed {
            self.metrics.inc_backpressure_disconnect();
        }
    }

    pub fn forward_client_to_host(
        &self,
        host_id: &str,
        host_generation: u64,
        route_id: RouteId,
        payload: Bytes,
    ) -> Result<(), ForwardError> {
        let payload_len = payload.len();
        if payload_len > self.config.max_payload_bytes() {
            self.metrics.inc_rejected_oversized();
            return Err(ForwardError::Oversized);
        }

        let now = Instant::now();
        let mut shard = self
            .shard_for(host_id)
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let Some(host) = shard.hosts.get_mut(host_id) else {
            return Err(ForwardError::HostOffline);
        };
        if host.generation != host_generation {
            return Err(ForwardError::HostOffline);
        }
        let Some(client) = host.clients.get_mut(&route_id) else {
            return Err(ForwardError::UnknownRoute);
        };
        let frame_ok = client.frame_bucket.take(
            1.0,
            f64::from(self.config.client_rate_burst),
            f64::from(self.config.client_rate_per_sec),
            now,
        );
        let byte_ok = frame_ok
            && client.byte_bucket.take(
                payload_len as f64,
                self.config.client_byte_burst as f64,
                self.config.client_bytes_per_sec as f64,
                now,
            );
        if !byte_ok {
            self.metrics.inc_rejected_rate_limit();
            return Err(ForwardError::RateLimited);
        }

        let env = RelayEnvelope::data(route_id, payload);
        if !host.outbound.try_send_data(env) {
            self.metrics.inc_backpressure_disconnect();
            return Err(ForwardError::Backpressure);
        }
        self.metrics.record_forwarded(payload_len);
        Ok(())
    }

    pub fn forward_host_to_client(
        &self,
        host_id: &str,
        host_generation: u64,
        envelope: RelayEnvelope,
    ) -> Result<bool, ForwardError> {
        if envelope.kind != EnvelopeKind::Data {
            return Ok(false);
        }
        let payload_len = envelope.payload.len();
        if payload_len > self.config.max_payload_bytes() {
            self.metrics.inc_rejected_oversized();
            return Err(ForwardError::Oversized);
        }

        let now = Instant::now();
        let slow_client: Option<ClientSlot> = {
            let mut shard = self
                .shard_for(host_id)
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let Some(host) = shard.hosts.get_mut(host_id) else {
                return Err(ForwardError::HostOffline);
            };
            if host.generation != host_generation {
                return Err(ForwardError::HostOffline);
            }
            let frame_ok = host.outbound_frame_bucket.take(
                1.0,
                f64::from(self.config.host_rate_burst),
                f64::from(self.config.host_rate_per_sec),
                now,
            );
            let byte_ok = frame_ok
                && host.outbound_byte_bucket.take(
                    payload_len as f64,
                    self.config.host_byte_burst as f64,
                    self.config.host_bytes_per_sec as f64,
                    now,
                );
            if !byte_ok {
                self.metrics.inc_rejected_rate_limit();
                return Err(ForwardError::RateLimited);
            }
            let Some(client) = host.clients.get(&envelope.route_id) else {
                return Ok(false);
            };
            let client_bytes_ok = client
                .queued_bytes
                .load(Ordering::Acquire)
                .saturating_add(payload_len)
                <= self.config.max_queue_bytes;
            let host_bytes_ok = host
                .total_client_queued_bytes
                .load(Ordering::Acquire)
                .saturating_add(payload_len)
                <= self.config.max_host_total_queued_bytes;
            let send_ok = if client_bytes_ok && host_bytes_ok {
                client.queued_bytes.fetch_add(payload_len, Ordering::AcqRel);
                host.total_client_queued_bytes
                    .fetch_add(payload_len, Ordering::AcqRel);
                let queued = QueuedClientBytes {
                    bytes: envelope.payload,
                    len: payload_len,
                    client_queued_bytes: Arc::clone(&client.queued_bytes),
                    host_queued_bytes: Arc::clone(&host.total_client_queued_bytes),
                };
                match client.tx.try_send(queued) {
                    Ok(()) => true,
                    Err(err) => {
                        drop(err);
                        false
                    }
                }
            } else {
                false
            };
            if send_ok {
                self.metrics.record_forwarded(payload_len);
                return Ok(true);
            }
            let max_recent = self.config.max_clients_per_host.saturating_mul(4).max(16);
            let removed = host.clients.remove(&envelope.route_id);
            if let Some(ref c) = removed {
                if c.is_pending_handover {
                    if host.pending_handovers.get(&c.session_slot).copied()
                        == Some(envelope.route_id)
                    {
                        host.pending_handovers.remove(&c.session_slot);
                    }
                    host.record_detached_route(
                        c.session_slot.clone(),
                        envelope.route_id,
                        max_recent,
                    );
                } else {
                    if host.session_routes.get(&c.session_slot).copied() == Some(envelope.route_id)
                    {
                        host.session_routes.remove(&c.session_slot);
                    }
                    host.record_recent_session(c.session_slot.clone(), now, max_recent);
                    host.record_detached_route(
                        c.session_slot.clone(),
                        envelope.route_id,
                        max_recent,
                    );
                }
                self.total_clients.fetch_sub(1, Ordering::AcqRel);
                self.metrics.sub_active_clients(1);

                if let Ok(bytes) = serde_json::to_vec(&ClientDetachedPayload {
                    session_slot: c.session_slot.clone(),
                    client_conn_id: c.client_conn_id.clone(),
                    reason: "slow_consumer".to_string(),
                }) {
                    let env = RelayEnvelope::control(
                        EnvelopeKind::ClientDetached,
                        envelope.route_id,
                        Bytes::from(bytes),
                    );
                    let _ = host.send_control_or_shutdown(env);
                }
            }
            removed
        };

        if let Some(mut client) = slow_client {
            self.metrics.inc_backpressure_disconnect();
            if let Some(sig) = client.shutdown_tx.take() {
                let _ = sig.send("slow_consumer");
            }
            return Err(ForwardError::SlowConsumer);
        }
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recent_session_bookkeeping_is_generation_tagged_and_bounded() {
        let t0 = Instant::now();
        let mut slot = HostSlot {
            generation: 1,
            key_fingerprint: HostKeyFingerprint::Hmac([0u8; 32]),
            outbound: outbound_channel(4, 4).0,
            shutdown_tx: None,
            outbound_frame_bucket: TokenBucket::new(100.0, t0),
            outbound_byte_bucket: TokenBucket::new(1024.0, t0),
            total_client_queued_bytes: Arc::new(AtomicUsize::new(0)),
            clients: HashMap::new(),
            session_routes: HashMap::new(),
            pending_handovers: HashMap::new(),
            recent_sessions: HashMap::new(),
            recent_detached_routes: HashMap::new(),
            recent_detached_order: VecDeque::new(),
            next_detached_generation: 1,
            recent_order: VecDeque::new(),
            next_recent_generation: 1,
        };
        slot.record_recent_session("s1".to_string(), t0, 2);
        slot.record_recent_session("s1".to_string(), t0, 2);
        slot.record_recent_session("s2".to_string(), t0, 2);
        assert!(slot.had_recent_session("s1", t0));
        assert!(slot.had_recent_session("s2", t0));

        for _ in 0..200 {
            slot.record_recent_session("s1".to_string(), t0, 2);
        }
        assert!(slot.recent_order.len() <= 64);
        assert!(slot.had_recent_session("s1", t0));
        assert!(slot.had_recent_session("s2", t0));
    }

    fn test_hub(max_clients_per_host: usize, max_total_clients: usize) -> RelayHub {
        let mut secrets = HashMap::new();
        secrets.insert(
            "host-1".to_string(),
            crate::config::SecretBytes::new(vec![0x11u8; 32]),
        );
        secrets.insert(
            "host-2".to_string(),
            crate::config::SecretBytes::new(vec![0x22u8; 32]),
        );
        let mut cfg = RelayConfig::with_hmac_allowlist("127.0.0.1:0".parse().unwrap(), secrets);
        cfg.client_ticket_secret = Some(crate::config::SecretBytes::new(vec![0x33u8; 32]));
        cfg.max_clients_per_host = max_clients_per_host;
        cfg.max_total_clients = max_total_clients;
        RelayHub::new(cfg, Arc::new(RelayMetrics::new()))
    }

    #[test]
    fn pending_handovers_count_against_per_host_and_global_caps() {
        let hub = test_hub(2, 3);
        let _h1 = hub
            .register_host(
                "host-1".to_string(),
                HostKeyFingerprint::Hmac([1u8; 32]),
                false,
            )
            .unwrap();
        let _h2 = hub
            .register_host(
                "host-2".to_string(),
                HostKeyFingerprint::Hmac([2u8; 32]),
                false,
            )
            .unwrap();

        let _c1 = hub
            .attach_client("host-1", "s1".to_string(), "c1".to_string())
            .unwrap();
        let _p1 = hub
            .attach_client("host-1", "s1".to_string(), "c1-pending".to_string())
            .unwrap();
        assert!(matches!(
            hub.attach_client("host-1", "s2".to_string(), "c2".to_string()),
            Err(AttachClientError::HostClientLimit)
        ));
        let _p2 = hub
            .attach_client("host-1", "s1".to_string(), "c1-pending-2".to_string())
            .unwrap();

        let _h2_c1 = hub
            .attach_client("host-2", "sa".to_string(), "ca".to_string())
            .unwrap();
        assert!(matches!(
            hub.attach_client("host-2", "sa".to_string(), "ca-pending".to_string()),
            Err(AttachClientError::GlobalClientLimit)
        ));
    }

    #[tokio::test]
    async fn client_detached_never_overtakes_queued_data_frames() {
        let hub = test_hub(4, 8);
        let mut host = hub
            .register_host(
                "host-1".to_string(),
                HostKeyFingerprint::Hmac([1u8; 32]),
                false,
            )
            .unwrap();

        let c1 = hub
            .attach_client("host-1", "s1".to_string(), "c1".to_string())
            .unwrap();
        hub.forward_client_to_host(
            "host-1",
            host.generation,
            c1.route_id,
            Bytes::from_static(b"msg-1"),
        )
        .unwrap();
        let c2 = hub
            .attach_client("host-1", "s2".to_string(), "c2".to_string())
            .unwrap();
        hub.forward_client_to_host(
            "host-1",
            host.generation,
            c2.route_id,
            Bytes::from_static(b"b-1"),
        )
        .unwrap();
        hub.forward_client_to_host(
            "host-1",
            host.generation,
            c1.route_id,
            Bytes::from_static(b"msg-2"),
        )
        .unwrap();
        hub.detach_client("host-1", host.generation, c1.route_id, "disconnected");
        hub.forward_client_to_host(
            "host-1",
            host.generation,
            c2.route_id,
            Bytes::from_static(b"b-2"),
        )
        .unwrap();
        hub.detach_client("host-1", host.generation, c2.route_id, "disconnected");

        let mut events = Vec::new();
        for _ in 0..8 {
            events.push(host.outbound.next().await.unwrap());
        }
        assert_eq!(events[0].kind, EnvelopeKind::ClientAttached);
        assert_eq!(events[0].route_id, c1.route_id);
        assert_eq!(events[1].kind, EnvelopeKind::Data);
        assert_eq!(events[1].route_id, c1.route_id);
        assert_eq!(events[1].payload, Bytes::from_static(b"msg-1"));
        assert_eq!(events[2].kind, EnvelopeKind::ClientAttached);
        assert_eq!(events[2].route_id, c2.route_id);
        assert_eq!(events[3].kind, EnvelopeKind::Data);
        assert_eq!(events[3].route_id, c2.route_id);
        assert_eq!(events[3].payload, Bytes::from_static(b"b-1"));
        assert_eq!(events[4].kind, EnvelopeKind::Data);
        assert_eq!(events[4].route_id, c1.route_id);
        assert_eq!(events[4].payload, Bytes::from_static(b"msg-2"));
        assert_eq!(events[5].kind, EnvelopeKind::ClientDetached);
        assert_eq!(events[5].route_id, c1.route_id);
        assert_eq!(events[6].kind, EnvelopeKind::Data);
        assert_eq!(events[6].route_id, c2.route_id);
        assert_eq!(events[6].payload, Bytes::from_static(b"b-2"));
        assert_eq!(events[7].kind, EnvelopeKind::ClientDetached);
        assert_eq!(events[7].route_id, c2.route_id);
    }

    #[tokio::test]
    async fn outbound_queue_isolates_full_data_from_control_and_never_stalls() {
        let (tx, mut rx) = outbound_channel(2, 2);
        let r1 = [1u8; 16];
        let r2 = [2u8; 16];

        assert!(tx.try_send_data(RelayEnvelope::data(r1, Bytes::from_static(b"d1"))));
        assert!(tx.try_send_data(RelayEnvelope::data(r1, Bytes::from_static(b"d2"))));
        assert!(!tx.try_send_data(RelayEnvelope::data(r1, Bytes::from_static(b"d3"))));

        assert!(tx.try_send_control(RelayEnvelope::control(
            EnvelopeKind::ClientAttached,
            r2,
            Bytes::from_static(b"c1"),
        )));
        assert!(tx.try_send_control(RelayEnvelope::control(
            EnvelopeKind::ClientDetached,
            r2,
            Bytes::from_static(b"c2"),
        )));
        assert!(!tx.try_send_control(RelayEnvelope::control(
            EnvelopeKind::ClientAttached,
            r2,
            Bytes::from_static(b"c3"),
        )));
        drop(tx);

        let e1 = tokio::time::timeout(Duration::from_secs(1), rx.next())
            .await
            .unwrap()
            .unwrap();
        let e2 = tokio::time::timeout(Duration::from_secs(1), rx.next())
            .await
            .unwrap()
            .unwrap();
        let e3 = tokio::time::timeout(Duration::from_secs(1), rx.next())
            .await
            .unwrap()
            .unwrap();
        let e4 = tokio::time::timeout(Duration::from_secs(1), rx.next())
            .await
            .unwrap()
            .unwrap();
        let e5 = tokio::time::timeout(Duration::from_secs(1), rx.next())
            .await
            .unwrap();

        assert_eq!(e1.kind, EnvelopeKind::Data);
        assert_eq!(e1.payload, Bytes::from_static(b"d1"));
        assert_eq!(e2.kind, EnvelopeKind::Data);
        assert_eq!(e2.payload, Bytes::from_static(b"d2"));
        assert_eq!(e3.kind, EnvelopeKind::ClientAttached);
        assert_eq!(e3.payload, Bytes::from_static(b"c1"));
        assert_eq!(e4.kind, EnvelopeKind::ClientDetached);
        assert_eq!(e4.payload, Bytes::from_static(b"c2"));
        assert!(e5.is_none());
    }

    #[test]
    fn dropping_outbound_merger_rejects_sends_and_clears_queue() {
        let (tx, rx) = outbound_channel(4, 4);
        let r1 = [1u8; 16];
        assert!(tx.try_send_data(RelayEnvelope::data(r1, Bytes::from_static(b"d1"))));
        assert!(tx.try_send_control(RelayEnvelope::control(
            EnvelopeKind::ClientAttached,
            r1,
            Bytes::from_static(b"c1"),
        )));

        drop(rx);

        {
            let state = tx.inner.state.lock().unwrap_or_else(|e| e.into_inner());
            assert!(state.closed);
            assert!(state.is_empty());
            assert_eq!(state.control_len, 0);
            assert_eq!(state.data_len, 0);
        }
        assert!(!tx.try_send_control(RelayEnvelope::control(
            EnvelopeKind::ClientDetached,
            r1,
            Bytes::from_static(b"c2"),
        )));
        assert!(!tx.try_send_control_pair(
            RelayEnvelope::control(EnvelopeKind::ClientDetached, r1, Bytes::from_static(b"p1")),
            RelayEnvelope::control(EnvelopeKind::ClientAttached, r1, Bytes::from_static(b"p2")),
        ));
        assert!(!tx.try_send_data(RelayEnvelope::data(r1, Bytes::from_static(b"d2"))));
    }

    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn client_attached_always_precedes_data_under_concurrent_enqueue_and_drops() {
        let mut secrets = HashMap::new();
        secrets.insert(
            "host-1".to_string(),
            crate::config::SecretBytes::new(vec![0x11u8; 32]),
        );
        let mut cfg = RelayConfig::with_hmac_allowlist("127.0.0.1:0".parse().unwrap(), secrets);
        cfg.client_ticket_secret = Some(crate::config::SecretBytes::new(vec![0x33u8; 32]));
        cfg.max_clients_per_host = 256;
        cfg.max_total_clients = 256;
        cfg.max_queue_depth = 4;
        cfg.client_rate_burst = 10_000;
        cfg.client_rate_per_sec = 10_000;
        cfg.client_byte_burst = 10 * 1024 * 1024;
        cfg.client_bytes_per_sec = 10 * 1024 * 1024;
        let hub = Arc::new(RelayHub::new(cfg, Arc::new(RelayMetrics::new())));

        let mut host = hub
            .register_host(
                "host-1".to_string(),
                HostKeyFingerprint::Hmac([1u8; 32]),
                false,
            )
            .unwrap();
        let host_gen = host.generation;

        let consumer = tokio::spawn(async move {
            let mut attached: HashMap<RouteId, Option<u64>> = HashMap::new();
            let mut detached_count = 0usize;
            let mut data_count = 0usize;
            while let Some(env) = host.outbound.next().await {
                match env.kind {
                    EnvelopeKind::ClientAttached => {
                        assert!(attached.insert(env.route_id, None).is_none());
                    }
                    EnvelopeKind::Data => {
                        let last = attached
                            .get_mut(&env.route_id)
                            .expect("data arrived before ClientAttached");
                        let seq = u64::from_be_bytes(env.payload.as_ref().try_into().unwrap());
                        if let Some(prev) = *last {
                            assert!(seq > prev);
                        }
                        *last = Some(seq);
                        data_count += 1;
                    }
                    EnvelopeKind::ClientDetached => {
                        assert!(attached.remove(&env.route_id).is_some());
                        detached_count += 1;
                    }
                    EnvelopeKind::ActivateRoute | EnvelopeKind::Error => {
                        panic!("unexpected control envelope: {:?}", env.kind)
                    }
                }
            }
            (detached_count, data_count)
        });

        let tasks = 8usize;
        let rounds = 40usize;
        let mut handles = Vec::new();
        for task_idx in 0..tasks {
            let hub = Arc::clone(&hub);
            handles.push(tokio::spawn(async move {
                let mut attached_total = 0usize;
                let mut accepted_data_total = 0usize;
                for round in 0..rounds {
                    let slot = format!("s-{task_idx}-{round}");
                    let conn_id = format!("c-{task_idx}-{round}");
                    let client = loop {
                        match hub.attach_client("host-1", slot.clone(), conn_id.clone()) {
                            Ok(client) => break client,
                            Err(AttachClientError::Backpressure) => {
                                tokio::task::yield_now().await;
                            }
                            Err(other) => panic!("unexpected attach error: {other:?}"),
                        }
                    };
                    attached_total += 1;
                    for seq in 0u64..8 {
                        let payload = Bytes::copy_from_slice(&seq.to_be_bytes());
                        match hub.forward_client_to_host(
                            "host-1",
                            host_gen,
                            client.route_id,
                            payload,
                        ) {
                            Ok(()) => accepted_data_total += 1,
                            Err(ForwardError::Backpressure) => {}
                            Err(other) => panic!("unexpected forward error: {other:?}"),
                        }
                    }
                    hub.detach_client("host-1", host_gen, client.route_id, "done");
                }
                (attached_total, accepted_data_total)
            }));
        }

        let mut expected_total = 0usize;
        let mut accepted_data_count = 0usize;
        for h in handles {
            let (attached, accepted_data) = h.await.unwrap();
            expected_total += attached;
            accepted_data_count += accepted_data;
        }
        hub.unregister_host("host-1", host_gen);

        let (detached_count, received_data_count) =
            tokio::time::timeout(Duration::from_secs(5), consumer)
                .await
                .unwrap()
                .unwrap();
        assert_eq!(detached_count, expected_total);
        assert!(accepted_data_count > 0);
        assert_eq!(received_data_count, accepted_data_count);
    }

    #[tokio::test]
    async fn wrr_prioritizes_interactive_and_control_while_preserving_per_route_order() {
        let (tx, mut rx) = outbound_channel(64, 256);
        let bulk_route = [1u8; 16];
        let fast_route = [2u8; 16];
        let ctrl_route = [3u8; 16];

        for seq in 0u8..12 {
            let mut buf = vec![0x11u8; 16 * 1024];
            buf[0] = seq;
            assert!(tx.try_send_data(RelayEnvelope::data(bulk_route, Bytes::from(buf))));
        }
        assert!(tx.try_send_control(RelayEnvelope::control(
            EnvelopeKind::ClientDetached,
            bulk_route,
            Bytes::from_static(b"bulk-detach"),
        )));

        for seq in 0u8..8 {
            assert!(
                tx.try_send_data(RelayEnvelope::data(fast_route, Bytes::from(vec![seq; 128]),))
            );
        }
        assert!(tx.try_send_control(RelayEnvelope::control(
            EnvelopeKind::ClientAttached,
            ctrl_route,
            Bytes::from_static(b"ctrl-attach"),
        )));
        drop(tx);

        let mut popped = Vec::new();
        while let Some(env) = rx.next().await {
            popped.push(env);
        }
        assert_eq!(popped.len(), 22);

        let mut fast_positions = Vec::new();
        let mut bulk_seqs = Vec::new();
        let mut bulk_detach_pos = None;
        let mut last_bulk_data_pos = 0usize;
        let mut ctrl_pos = None;

        for (idx, env) in popped.iter().enumerate() {
            if env.route_id == fast_route {
                fast_positions.push((idx, env.payload[0]));
            } else if env.route_id == bulk_route {
                if env.kind == EnvelopeKind::Data {
                    bulk_seqs.push(env.payload[0]);
                    last_bulk_data_pos = idx;
                } else if env.kind == EnvelopeKind::ClientDetached {
                    bulk_detach_pos = Some(idx);
                }
            } else if env.route_id == ctrl_route {
                ctrl_pos = Some(idx);
            }
        }

        assert_eq!(fast_positions.len(), 8);
        assert_eq!(fast_positions[0].0, 0);
        assert!(fast_positions.last().unwrap().0 <= 10);
        for (i, (_, seq)) in fast_positions.iter().enumerate() {
            assert_eq!(*seq, i as u8);
        }
        assert!(ctrl_pos.unwrap() <= 11);
        assert_eq!(bulk_seqs, (0u8..12).collect::<Vec<_>>());
        assert!(bulk_detach_pos.unwrap() > last_bulk_data_pos);
    }

    #[tokio::test]
    async fn wrr_never_lets_bulk_overtake_earlier_fast_frame_on_same_route() {
        let (tx, mut rx) = outbound_channel(64, 256);
        let route_a = [0xAAu8; 16];
        let route_b = [0xBBu8; 16];

        for i in 0u8..5 {
            assert!(tx.try_send_data(RelayEnvelope::data(route_b, Bytes::from(vec![i; 64]))));
        }
        assert!(tx.try_send_control(RelayEnvelope::control(
            EnvelopeKind::ClientAttached,
            route_a,
            Bytes::from_static(b"attach-a"),
        )));
        assert!(tx.try_send_data(RelayEnvelope::data(
            route_a,
            Bytes::from(vec![0x55u8; 16 * 1024]),
        )));
        drop(tx);

        let mut seen_attach_a = false;
        let mut seen_data_a = false;
        while let Some(env) = rx.next().await {
            if env.route_id == route_a {
                match env.kind {
                    EnvelopeKind::ClientAttached => {
                        assert!(!seen_data_a);
                        seen_attach_a = true;
                    }
                    EnvelopeKind::Data => {
                        assert!(seen_attach_a);
                        seen_data_a = true;
                    }
                    _ => panic!("unexpected kind"),
                }
            }
        }
        assert!(seen_attach_a && seen_data_a);
    }

    #[tokio::test]
    async fn wrr_round_robins_multiple_bulk_routes_without_starvation() {
        let (tx, mut rx) = outbound_channel(16, 64);
        let r1 = [1u8; 16];
        let r2 = [2u8; 16];

        for i in 0u8..4 {
            let mut p1 = vec![0x11u8; 8 * 1024];
            p1[0] = i;
            assert!(tx.try_send_data(RelayEnvelope::data(r1, Bytes::from(p1))));
        }
        for i in 0u8..4 {
            let mut p2 = vec![0x22u8; 8 * 1024];
            p2[0] = i;
            assert!(tx.try_send_data(RelayEnvelope::data(r2, Bytes::from(p2))));
        }
        drop(tx);

        let mut order = Vec::new();
        while let Some(env) = rx.next().await {
            order.push((env.route_id[0], env.payload[0]));
        }
        assert_eq!(
            order,
            vec![
                (1, 0),
                (2, 0),
                (1, 1),
                (2, 1),
                (1, 2),
                (2, 2),
                (1, 3),
                (2, 3),
            ]
        );
    }

    #[test]
    fn sharded_hub_enforces_host_and_client_limits_concurrently() {
        let mut secrets = HashMap::new();
        for i in 0..32 {
            let mut key = vec![0u8; 32];
            key[0] = i as u8;
            key[31] = 0xAA;
            secrets.insert(format!("host-{i}"), crate::config::SecretBytes::new(key));
        }
        let mut cfg = RelayConfig::with_hmac_allowlist("127.0.0.1:0".parse().unwrap(), secrets);
        cfg.client_ticket_secret = Some(crate::config::SecretBytes::new(vec![0x77u8; 32]));
        cfg.max_hosts = 8;
        cfg.max_clients_per_host = 4;
        cfg.max_total_clients = 12;
        let metrics = Arc::new(RelayMetrics::new());
        let hub = Arc::new(RelayHub::new(cfg, Arc::clone(&metrics)));

        let hosts: Arc<Mutex<Vec<RegisteredHost>>> = Arc::new(Mutex::new(Vec::new()));
        std::thread::scope(|s| {
            for i in 0..32 {
                let hub = Arc::clone(&hub);
                let hosts = Arc::clone(&hosts);
                s.spawn(move || {
                    if let Ok(reg) = hub.register_host(
                        format!("host-{i}"),
                        HostKeyFingerprint::Hmac([i as u8; 32]),
                        false,
                    ) {
                        hosts.lock().unwrap().push(reg);
                    }
                });
            }
        });
        let registered = hosts.lock().unwrap();
        assert_eq!(registered.len(), 8);
        assert_eq!(metrics.snapshot().active_hosts, 8);

        let clients: Arc<Mutex<Vec<AttachedClient>>> = Arc::new(Mutex::new(Vec::new()));
        std::thread::scope(|s| {
            for reg in registered.iter() {
                for slot_idx in 0..4 {
                    let hub = Arc::clone(&hub);
                    let clients = Arc::clone(&clients);
                    let host_id = reg.host_id.clone();
                    s.spawn(move || {
                        if let Ok(c) = hub.attach_client(
                            &host_id,
                            format!("slot-{slot_idx}"),
                            format!("conn-{slot_idx}"),
                        ) {
                            clients.lock().unwrap().push(c);
                        }
                    });
                }
            }
        });
        let attached = clients.lock().unwrap();
        assert_eq!(attached.len(), 12);
        assert_eq!(metrics.snapshot().active_clients, 12);

        for reg in registered.iter() {
            hub.unregister_host(&reg.host_id, reg.generation);
        }
        assert_eq!(metrics.snapshot().active_hosts, 0);
        assert_eq!(metrics.snapshot().active_clients, 0);
    }

    #[test]
    fn default_config_host_rate_limits_allow_4mib_burst() {
        let mut secrets = HashMap::new();
        secrets.insert(
            "host-1".to_string(),
            crate::config::SecretBytes::new(vec![0x11u8; 32]),
        );
        let mut cfg = RelayConfig::with_hmac_allowlist("127.0.0.1:0".parse().unwrap(), secrets);
        cfg.client_ticket_secret = Some(crate::config::SecretBytes::new(vec![0x33u8; 32]));
        let metrics = Arc::new(RelayMetrics::new());
        let hub = RelayHub::new(cfg, Arc::clone(&metrics));
        let host = hub
            .register_host(
                "host-1".to_string(),
                HostKeyFingerprint::Hmac([1u8; 32]),
                false,
            )
            .unwrap();
        let mut client = hub
            .attach_client("host-1", "s1".to_string(), "c1".to_string())
            .unwrap();
        let chunk = Bytes::from(vec![0x7Au8; 16 * 1024]);
        for _ in 0..256 {
            let sent = hub
                .forward_host_to_client(
                    "host-1",
                    host.generation,
                    RelayEnvelope::data(client.route_id, chunk.clone()),
                )
                .unwrap();
            assert!(sent);
            assert_eq!(client.rx.try_recv().unwrap().len(), 16 * 1024);
        }
        assert_eq!(metrics.snapshot().rejected_rate_limit, 0);
    }

    #[test]
    fn bulk_flood_cannot_backpressure_disconnect_interactive_client() {
        let mut secrets = HashMap::new();
        secrets.insert(
            "host-1".to_string(),
            crate::config::SecretBytes::new(vec![0x11u8; 32]),
        );
        let mut cfg = RelayConfig::with_hmac_allowlist("127.0.0.1:0".parse().unwrap(), secrets);
        cfg.client_ticket_secret = Some(crate::config::SecretBytes::new(vec![0x33u8; 32]));
        let hub = RelayHub::new(cfg, Arc::new(RelayMetrics::new()));
        let host = hub
            .register_host(
                "host-1".to_string(),
                HostKeyFingerprint::Hmac([1u8; 32]),
                false,
            )
            .unwrap();
        let bulk = hub
            .attach_client("host-1", "s-bulk".to_string(), "c-bulk".to_string())
            .unwrap();
        let inter = hub
            .attach_client("host-1", "s-inter".to_string(), "c-inter".to_string())
            .unwrap();

        let chunk = Bytes::from(vec![0x7Au8; 16 * 1024]);
        let mut bulk_rejected = false;
        let mut bulk_a_sent = 0usize;
        for _ in 0..256 {
            match hub.forward_client_to_host(
                "host-1",
                host.generation,
                bulk.route_id,
                chunk.clone(),
            ) {
                Ok(()) => bulk_a_sent += 1,
                Err(ForwardError::Backpressure) => {
                    bulk_rejected = true;
                    break;
                }
                Err(other) => panic!("unexpected bulk error: {other:?}"),
            }
        }
        assert!(bulk_rejected);

        hub.detach_client("host-1", host.generation, bulk.route_id, "closed");
        let bulk_reattached = hub
            .attach_client("host-1", "s-bulk".to_string(), "c-bulk-2".to_string())
            .unwrap();
        let mut bulk_b_sent = 0usize;
        let mut bulk_b_rejected = false;
        for _ in 0..256 {
            match hub.forward_client_to_host(
                "host-1",
                host.generation,
                bulk_reattached.route_id,
                chunk.clone(),
            ) {
                Ok(()) => bulk_b_sent += 1,
                Err(ForwardError::Backpressure) => {
                    bulk_b_rejected = true;
                    break;
                }
                Err(other) => panic!("unexpected reattached bulk error: {other:?}"),
            }
        }
        assert!(bulk_b_rejected);
        assert!(bulk_a_sent + bulk_b_sent <= 240);

        for _ in 0..16 {
            hub.forward_client_to_host(
                "host-1",
                host.generation,
                inter.route_id,
                Bytes::from_static(b"ping"),
            )
            .unwrap();
        }
    }

    #[test]
    fn host_to_client_enforces_per_client_and_per_host_byte_caps() {
        let mut secrets = HashMap::new();
        secrets.insert(
            "host-1".to_string(),
            crate::config::SecretBytes::new(vec![0x11u8; 32]),
        );
        let mut cfg = RelayConfig::with_hmac_allowlist("127.0.0.1:0".parse().unwrap(), secrets);
        cfg.client_ticket_secret = Some(crate::config::SecretBytes::new(vec![0x33u8; 32]));
        let max_payload = cfg.max_payload_bytes();
        let max_queue_bytes = cfg.max_queue_bytes;
        let max_host_bytes = cfg.max_host_total_queued_bytes;
        cfg.host_rate_burst = 100_000;
        cfg.host_rate_per_sec = 100_000;
        cfg.host_byte_burst = 10 * 1024 * 1024 * 1024;
        cfg.host_bytes_per_sec = 10 * 1024 * 1024 * 1024;

        let hub = RelayHub::new(cfg, Arc::new(RelayMetrics::new()));
        let host = hub
            .register_host(
                "host-1".to_string(),
                HostKeyFingerprint::Hmac([1u8; 32]),
                false,
            )
            .unwrap();

        let mut clients = Vec::new();
        let mut accepted_per_client = Vec::new();
        for idx in 0..32 {
            clients.push(
                hub.attach_client("host-1", format!("s-{idx}"), format!("c-{idx}"))
                    .unwrap(),
            );
            accepted_per_client.push(0usize);
        }

        let big_frame = Bytes::from(vec![0x33u8; max_payload]);
        let mut total_accepted_bytes = 0usize;
        for _ in 0..64 {
            for (idx, client) in clients.iter().enumerate() {
                if let Ok(true) = hub.forward_host_to_client(
                    "host-1",
                    host.generation,
                    RelayEnvelope::data(client.route_id, big_frame.clone()),
                ) {
                    accepted_per_client[idx] += max_payload;
                    total_accepted_bytes += max_payload;
                }
            }
        }

        assert!(total_accepted_bytes > 0);
        assert!(total_accepted_bytes <= max_host_bytes);
        for per_client in accepted_per_client {
            assert!(per_client <= max_queue_bytes);
        }

        drop(clients);
        let shard = hub.shard_for("host-1").lock().unwrap();
        let host_slot = shard.hosts.get("host-1").unwrap();
        assert_eq!(
            host_slot.total_client_queued_bytes.load(Ordering::Acquire),
            0
        );
    }

    #[tokio::test]
    async fn control_pair_and_reattach_preserve_detached_before_attached_with_queued_bulk() {
        let mut secrets = HashMap::new();
        secrets.insert(
            "host-1".to_string(),
            crate::config::SecretBytes::new(vec![0x11u8; 32]),
        );
        let mut cfg = RelayConfig::with_hmac_allowlist("127.0.0.1:0".parse().unwrap(), secrets);
        cfg.client_ticket_secret = Some(crate::config::SecretBytes::new(vec![0x33u8; 32]));
        let hub = RelayHub::new(cfg, Arc::new(RelayMetrics::new()));
        let mut host = hub
            .register_host(
                "host-1".to_string(),
                HostKeyFingerprint::Hmac([1u8; 32]),
                false,
            )
            .unwrap();

        let c1 = hub
            .attach_client("host-1", "s1".to_string(), "c1".to_string())
            .unwrap();
        let c2 = hub
            .attach_client("host-1", "s1".to_string(), "c2-pending".to_string())
            .unwrap();
        let _ = host.outbound.next().await.unwrap();
        let _ = host.outbound.next().await.unwrap();

        let bulk_chunk = Bytes::from(vec![0x44u8; 16 * 1024]);
        for _ in 0..4 {
            hub.forward_client_to_host("host-1", host.generation, c2.route_id, bulk_chunk.clone())
                .unwrap();
        }
        let c3 = hub
            .attach_client("host-1", "s1".to_string(), "c3-supersede".to_string())
            .unwrap();

        let mut saw_c2_data = 0usize;
        let mut saw_c2_detach = false;
        let mut saw_c3_attach = false;
        for _ in 0..6 {
            let env = host.outbound.next().await.unwrap();
            if env.route_id == c2.route_id && env.kind == EnvelopeKind::Data {
                assert!(!saw_c2_detach && !saw_c3_attach);
                saw_c2_data += 1;
            } else if env.route_id == c2.route_id && env.kind == EnvelopeKind::ClientDetached {
                assert_eq!(saw_c2_data, 4);
                assert!(!saw_c3_attach);
                saw_c2_detach = true;
            } else if env.route_id == c3.route_id && env.kind == EnvelopeKind::ClientAttached {
                assert!(saw_c2_detach);
                saw_c3_attach = true;
            }
        }
        assert!(saw_c2_detach && saw_c3_attach);

        hub.detach_client("host-1", host.generation, c3.route_id, "closed");
        let _ = host.outbound.next().await.unwrap();

        for _ in 0..4 {
            hub.forward_client_to_host("host-1", host.generation, c1.route_id, bulk_chunk.clone())
                .unwrap();
        }
        hub.detach_client("host-1", host.generation, c1.route_id, "closed");
        let c4 = hub
            .attach_client("host-1", "s1".to_string(), "c4-reattach".to_string())
            .unwrap();

        let mut saw_c1_data = 0usize;
        let mut saw_c1_detach = false;
        let mut saw_c4_attach = false;
        for _ in 0..6 {
            let env = host.outbound.next().await.unwrap();
            if env.route_id == c1.route_id && env.kind == EnvelopeKind::Data {
                assert!(!saw_c1_detach && !saw_c4_attach);
                saw_c1_data += 1;
            } else if env.route_id == c1.route_id && env.kind == EnvelopeKind::ClientDetached {
                assert_eq!(saw_c1_data, 4);
                assert!(!saw_c4_attach);
                saw_c1_detach = true;
            } else if env.route_id == c4.route_id && env.kind == EnvelopeKind::ClientAttached {
                assert!(saw_c1_detach);
                saw_c4_attach = true;
            }
        }
        assert!(saw_c1_detach && saw_c4_attach);

        let c5 = hub
            .attach_client("host-1", "s1".to_string(), "c5-pending".to_string())
            .unwrap();
        let _ = host.outbound.next().await.unwrap();
        for _ in 0..4 {
            hub.forward_client_to_host("host-1", host.generation, c5.route_id, bulk_chunk.clone())
                .unwrap();
        }
        hub.detach_client("host-1", host.generation, c5.route_id, "closed");
        let c6 = hub
            .attach_client("host-1", "s1".to_string(), "c6-pending-next".to_string())
            .unwrap();

        let mut saw_c5_data = 0usize;
        let mut saw_c5_detach = false;
        let mut saw_c6_attach = false;
        for _ in 0..6 {
            let env = host.outbound.next().await.unwrap();
            if env.route_id == c5.route_id && env.kind == EnvelopeKind::Data {
                assert!(!saw_c5_detach && !saw_c6_attach);
                saw_c5_data += 1;
            } else if env.route_id == c5.route_id && env.kind == EnvelopeKind::ClientDetached {
                assert_eq!(saw_c5_data, 4);
                assert!(!saw_c6_attach);
                saw_c5_detach = true;
            } else if env.route_id == c6.route_id && env.kind == EnvelopeKind::ClientAttached {
                assert!(saw_c5_detach);
                saw_c6_attach = true;
            }
        }
        assert!(saw_c5_detach && saw_c6_attach);
        let _ = c4;
    }
}
