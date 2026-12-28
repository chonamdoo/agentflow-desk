use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use tokio::sync::{mpsc, oneshot, watch};

use crate::admission::{HostKeyFingerprint, random_route_id};
use crate::config::RelayConfig;
use crate::metrics::RelayMetrics;
use crate::quota::{KeyedRateLimiter, TokenBucket};
use crate::relay_protocol::{
    ClientAttachedPayload, ClientDetachedPayload, EnvelopeKind, RelayEnvelope, RouteId,
};

const RECENT_SESSION_TTL: Duration = Duration::from_secs(120);
const MIN_CONTROL_QUEUE_DEPTH: usize = 64;
const MAX_CONTROL_QUEUE_DEPTH: usize = 16_384;

struct ClientSlot {
    session_slot: String,
    client_conn_id: String,
    is_pending_handover: bool,
    tx: mpsc::Sender<Bytes>,
    shutdown_tx: Option<oneshot::Sender<&'static str>>,
    promoted_tx: Option<oneshot::Sender<()>>,
    frame_bucket: TokenBucket,
    byte_bucket: TokenBucket,
}

pub struct OutboundEnvelope {
    pub seq: u64,
    pub envelope: RelayEnvelope,
}

pub struct OutboundMerger {
    control_rx: mpsc::Receiver<OutboundEnvelope>,
    data_rx: mpsc::Receiver<OutboundEnvelope>,
    next_control: Option<OutboundEnvelope>,
    next_data: Option<OutboundEnvelope>,
    control_closed: bool,
    data_closed: bool,
}

impl OutboundMerger {
    fn new(
        control_rx: mpsc::Receiver<OutboundEnvelope>,
        data_rx: mpsc::Receiver<OutboundEnvelope>,
    ) -> Self {
        Self {
            control_rx,
            data_rx,
            next_control: None,
            next_data: None,
            control_closed: false,
            data_closed: false,
        }
    }

    fn fill_ready(&mut self) {
        if self.next_control.is_none() && !self.control_closed {
            match self.control_rx.try_recv() {
                Ok(item) => self.next_control = Some(item),
                Err(mpsc::error::TryRecvError::Disconnected) => self.control_closed = true,
                Err(mpsc::error::TryRecvError::Empty) => {}
            }
        }
        if self.next_data.is_none() && !self.data_closed {
            match self.data_rx.try_recv() {
                Ok(item) => self.next_data = Some(item),
                Err(mpsc::error::TryRecvError::Disconnected) => self.data_closed = true,
                Err(mpsc::error::TryRecvError::Empty) => {}
            }
        }
    }

    fn pop_next(&mut self) -> Option<RelayEnvelope> {
        self.fill_ready();
        match (&self.next_control, &self.next_data) {
            (Some(c), Some(d)) => {
                if c.seq <= d.seq {
                    self.next_control.take().map(|item| item.envelope)
                } else {
                    self.next_data.take().map(|item| item.envelope)
                }
            }
            (Some(_), None) => self.next_control.take().map(|item| item.envelope),
            (None, Some(_)) => self.next_data.take().map(|item| item.envelope),
            (None, None) => None,
        }
    }

    pub async fn next(&mut self) -> Option<RelayEnvelope> {
        if let Some(env) = self.pop_next() {
            return Some(env);
        }
        loop {
            if self.control_closed && self.data_closed {
                return None;
            }
            tokio::select! {
                ctrl = self.control_rx.recv(), if !self.control_closed => {
                    match ctrl {
                        Some(item) => self.next_control = Some(item),
                        None => self.control_closed = true,
                    }
                }
                data = self.data_rx.recv(), if !self.data_closed => {
                    match data {
                        Some(item) => self.next_data = Some(item),
                        None => self.data_closed = true,
                    }
                }
            }
            if let Some(env) = self.pop_next() {
                return Some(env);
            }
        }
    }
}

struct HostSlot {
    generation: u64,
    key_fingerprint: HostKeyFingerprint,
    control_tx: mpsc::Sender<OutboundEnvelope>,
    data_tx: mpsc::Sender<OutboundEnvelope>,
    next_outbound_seq: u64,
    shutdown_tx: Option<oneshot::Sender<&'static str>>,
    clients: HashMap<RouteId, ClientSlot>,
    session_routes: HashMap<String, RouteId>,
    pending_handovers: HashMap<String, RouteId>,
    recent_sessions: HashMap<String, (Instant, u64)>,
    recent_order: VecDeque<(String, Instant, u64)>,
    next_recent_generation: u64,
}

fn next_seq(counter: &mut u64) -> u64 {
    let seq = *counter;
    *counter = counter.wrapping_add(1);
    seq
}

impl HostSlot {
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
        let Ok(permit) = self.control_tx.try_reserve() else {
            if let Some(sig) = self.shutdown_tx.take() {
                let _ = sig.send("control_backpressure");
            }
            return false;
        };
        let seq = next_seq(&mut self.next_outbound_seq);
        permit.send(OutboundEnvelope { seq, envelope: env });
        true
    }
}

struct HubState {
    next_generation: u64,
    hosts: HashMap<String, HostSlot>,
    total_clients: usize,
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
    pub rx: mpsc::Receiver<Bytes>,
    pub shutdown_rx: oneshot::Receiver<&'static str>,
    pub promoted_rx: Option<oneshot::Receiver<()>>,
}

pub struct RelayHub {
    config: RelayConfig,
    metrics: Arc<RelayMetrics>,
    host_outbound_frame_limiter: KeyedRateLimiter<String>,
    host_outbound_byte_limiter: KeyedRateLimiter<String>,
    state: Mutex<HubState>,
    drain_tx: watch::Sender<bool>,
}

impl RelayHub {
    pub fn new(config: RelayConfig, metrics: Arc<RelayMetrics>) -> Self {
        let host_cap = config.max_hosts.max(1);
        let host_outbound_frame_limiter = KeyedRateLimiter::new(
            host_cap,
            u64::from(config.host_rate_burst),
            u64::from(config.host_rate_per_sec),
        );
        let host_outbound_byte_limiter =
            KeyedRateLimiter::new(host_cap, config.host_byte_burst, config.host_bytes_per_sec);
        let (drain_tx, _) = watch::channel(false);
        Self {
            config,
            metrics,
            host_outbound_frame_limiter,
            host_outbound_byte_limiter,
            state: Mutex::new(HubState {
                next_generation: 1,
                hosts: HashMap::new(),
                total_clients: 0,
            }),
            drain_tx,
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
        let (control_tx, control_rx) = mpsc::channel(self.control_queue_depth());
        let (data_tx, data_rx) = mpsc::channel(self.config.max_queue_depth);
        let (shutdown_tx, shutdown_rx) = oneshot::channel();
        let mut evicted_host: Option<HostSlot> = None;

        let generation = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(existing) = state.hosts.get(&host_id) {
                if !replace_existing || existing.key_fingerprint != key_fingerprint {
                    self.metrics.inc_rejected_host_slot_occupied();
                    return Err(RegisterHostError::SlotOccupied);
                }
                let removed = state.hosts.remove(&host_id);
                if let Some(slot) = removed {
                    state.total_clients = state.total_clients.saturating_sub(slot.clients.len());
                    evicted_host = Some(slot);
                }
            } else if state.hosts.len() >= self.config.max_hosts {
                self.metrics.inc_rejected_host_limit();
                return Err(RegisterHostError::HostLimitReached);
            }

            let generation = state.next_generation;
            state.next_generation = state.next_generation.saturating_add(1);
            state.hosts.insert(
                host_id.clone(),
                HostSlot {
                    generation,
                    key_fingerprint,
                    control_tx,
                    data_tx,
                    next_outbound_seq: 1,
                    shutdown_tx: Some(shutdown_tx),
                    clients: HashMap::new(),
                    session_routes: HashMap::new(),
                    pending_handovers: HashMap::new(),
                    recent_sessions: HashMap::new(),
                    recent_order: VecDeque::new(),
                    next_recent_generation: 1,
                },
            );
            self.metrics.set_active_hosts(state.hosts.len());
            self.metrics.set_active_clients(state.total_clients);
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
            outbound: OutboundMerger::new(control_rx, data_rx),
            shutdown_rx,
        })
    }

    pub fn unregister_host(&self, host_id: &str, generation: u64) {
        let removed = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let should_remove = state
                .hosts
                .get(host_id)
                .is_some_and(|slot| slot.generation == generation);
            if !should_remove {
                return;
            }
            let slot = state.hosts.remove(host_id);
            if let Some(ref s) = slot {
                state.total_clients = state.total_clients.saturating_sub(s.clients.len());
            }
            self.metrics.set_active_hosts(state.hosts.len());
            self.metrics.set_active_clients(state.total_clients);
            slot
        };

        if let Some(mut slot) = removed {
            let host_key = host_id.to_string();
            self.host_outbound_frame_limiter.remove(&host_key);
            self.host_outbound_byte_limiter.remove(&host_key);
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
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let HubState {
                hosts,
                total_clients,
                ..
            } = &mut *state;
            let Some(host) = hosts.get_mut(host_id) else {
                self.metrics.inc_rejected_host_offline();
                return Err(AttachClientError::HostOffline);
            };

            let active_route = host.session_routes.get(&session_slot).copied();
            let existing_pending = host.pending_handovers.get(&session_slot).copied();
            let is_pending_handover = active_route.is_some();

            let adds_slot = usize::from(existing_pending.is_none());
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
            if total_clients.saturating_add(adds_slot) > self.config.max_total_clients {
                self.metrics.inc_rejected_client_limit();
                return Err(AttachClientError::GlobalClientLimit);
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

            let (superseded_permit, attached_permit) = if superseded_env.is_some() {
                let Ok(p1) = host.control_tx.try_reserve() else {
                    self.metrics.inc_backpressure_disconnect();
                    return Err(AttachClientError::Backpressure);
                };
                let Ok(p2) = host.control_tx.try_reserve() else {
                    drop(p1);
                    self.metrics.inc_backpressure_disconnect();
                    return Err(AttachClientError::Backpressure);
                };
                (Some(p1), p2)
            } else {
                let Ok(p) = host.control_tx.try_reserve() else {
                    self.metrics.inc_backpressure_disconnect();
                    return Err(AttachClientError::Backpressure);
                };
                (None, p)
            };

            let displaced = if let Some((prev_id, env)) = superseded_env {
                if let Some(permit) = superseded_permit {
                    let seq = next_seq(&mut host.next_outbound_seq);
                    permit.send(OutboundEnvelope { seq, envelope: env });
                }
                host.pending_handovers.remove(&session_slot);
                host.clients.remove(&prev_id)
            } else {
                None
            };

            let (promoted_tx, promoted_rx) = if is_pending_handover {
                let (ptx, prx) = oneshot::channel();
                (Some(ptx), Some(prx))
            } else {
                (None, None)
            };

            let attached_seq = next_seq(&mut host.next_outbound_seq);
            attached_permit.send(OutboundEnvelope {
                seq: attached_seq,
                envelope: attached_env,
            });
            host.clients.insert(
                route_id,
                ClientSlot {
                    session_slot: session_slot.clone(),
                    client_conn_id,
                    is_pending_handover,
                    tx,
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

            if displaced.is_none() {
                *total_clients = total_clients.saturating_add(1);
            }
            let host_generation = host.generation;
            self.metrics.set_active_clients(*total_clients);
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
            rx,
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
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let HubState {
                hosts,
                total_clients,
                ..
            } = &mut *state;
            let Some(host) = hosts.get_mut(host_id) else {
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

            let old_permit = if old_detach_env.is_some() {
                match host.control_tx.try_reserve() {
                    Ok(p) => Some(p),
                    Err(_) => {
                        self.metrics.inc_backpressure_disconnect();
                        return Err(ActivateRouteError::Backpressure);
                    }
                }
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

            let displaced = if let Some((old_id, env)) = old_detach_env {
                if let Some(permit) = old_permit {
                    let seq = next_seq(&mut host.next_outbound_seq);
                    permit.send(OutboundEnvelope { seq, envelope: env });
                }
                let removed = host.clients.remove(&old_id);
                if removed.is_some() {
                    *total_clients = total_clients.saturating_sub(1);
                }
                removed
            } else {
                None
            };
            self.metrics.set_active_clients(*total_clients);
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
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let HubState {
                hosts,
                total_clients,
                ..
            } = &mut *state;
            let Some(host) = hosts.get_mut(host_id) else {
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
            } else {
                if host.session_routes.get(&client.session_slot).copied() == Some(route_id) {
                    host.session_routes.remove(&client.session_slot);
                }
                host.record_recent_session(client.session_slot.clone(), Instant::now(), max_recent);
            }
            *total_clients = total_clients.saturating_sub(1);
            self.metrics.set_active_clients(*total_clients);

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
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(host) = state.hosts.get_mut(host_id) else {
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
        let Ok(permit) = host.data_tx.try_reserve() else {
            self.metrics.inc_backpressure_disconnect();
            return Err(ForwardError::Backpressure);
        };
        let seq = next_seq(&mut host.next_outbound_seq);
        permit.send(OutboundEnvelope { seq, envelope: env });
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
        let host_key = host_id.to_string();
        if !self.host_outbound_frame_limiter.allow(host_key.clone(), 1)
            || !self
                .host_outbound_byte_limiter
                .allow(host_key, payload_len as u64)
        {
            self.metrics.inc_rejected_rate_limit();
            return Err(ForwardError::RateLimited);
        }

        let slow_client: Option<ClientSlot> = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let HubState {
                hosts,
                total_clients,
                ..
            } = &mut *state;
            let Some(host) = hosts.get_mut(host_id) else {
                return Err(ForwardError::HostOffline);
            };
            if host.generation != host_generation {
                return Err(ForwardError::HostOffline);
            }
            let Some(client) = host.clients.get(&envelope.route_id) else {
                return Ok(false);
            };
            match client.tx.try_send(envelope.payload) {
                Ok(()) => {
                    self.metrics.record_forwarded(payload_len);
                    return Ok(true);
                }
                Err(_) => {
                    let removed = host.clients.remove(&envelope.route_id);
                    if let Some(ref c) = removed {
                        if c.is_pending_handover {
                            if host.pending_handovers.get(&c.session_slot).copied()
                                == Some(envelope.route_id)
                            {
                                host.pending_handovers.remove(&c.session_slot);
                            }
                        } else if host.session_routes.get(&c.session_slot).copied()
                            == Some(envelope.route_id)
                        {
                            host.session_routes.remove(&c.session_slot);
                        }
                        *total_clients = total_clients.saturating_sub(1);
                        self.metrics.set_active_clients(*total_clients);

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
                }
            }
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
        let mut slot = HostSlot {
            generation: 1,
            key_fingerprint: HostKeyFingerprint::Hmac([0u8; 32]),
            control_tx: mpsc::channel(4).0,
            data_tx: mpsc::channel(4).0,
            next_outbound_seq: 1,
            shutdown_tx: None,
            clients: HashMap::new(),
            session_routes: HashMap::new(),
            pending_handovers: HashMap::new(),
            recent_sessions: HashMap::new(),
            recent_order: VecDeque::new(),
            next_recent_generation: 1,
        };
        let t0 = Instant::now();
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
}
