use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use bytes::Bytes;
use tokio::sync::{broadcast, mpsc, oneshot};

use crate::admission::{HostKeyFingerprint, random_route_id};
use crate::config::RelayConfig;
use crate::metrics::RelayMetrics;
use crate::quota::KeyedRateLimiter;
use crate::relay_protocol::{
    ClientAttachedPayload, ClientDetachedPayload, EnvelopeKind, RelayEnvelope, RouteId,
};

const RECENT_SESSION_TTL: Duration = Duration::from_secs(120);

struct ClientSlot {
    session_slot: String,
    client_conn_id: String,
    tx: mpsc::Sender<Bytes>,
    shutdown_tx: Option<oneshot::Sender<&'static str>>,
}

struct HostSlot {
    generation: u64,
    key_fingerprint: HostKeyFingerprint,
    tx: mpsc::Sender<RelayEnvelope>,
    shutdown_tx: Option<oneshot::Sender<&'static str>>,
    clients: HashMap<RouteId, ClientSlot>,
    session_routes: HashMap<String, RouteId>,
    recent_sessions: HashMap<String, Instant>,
    recent_order: VecDeque<(String, Instant)>,
}

impl HostSlot {
    fn record_recent_session(&mut self, session_slot: String, now: Instant, max_entries: usize) {
        self.prune_recent_sessions(now);
        while self.recent_sessions.len() >= max_entries {
            if let Some((oldest, ts)) = self.recent_order.pop_front() {
                if self.recent_sessions.get(&oldest).copied() == Some(ts) {
                    self.recent_sessions.remove(&oldest);
                }
            } else {
                break;
            }
        }
        self.recent_sessions.insert(session_slot.clone(), now);
        self.recent_order.push_back((session_slot, now));
    }

    fn prune_recent_sessions(&mut self, now: Instant) {
        while let Some((_, ts)) = self.recent_order.front() {
            if now.saturating_duration_since(*ts) >= RECENT_SESSION_TTL {
                let (key, recorded_ts) = self.recent_order.pop_front().expect("checked front");
                if self.recent_sessions.get(&key).copied() == Some(recorded_ts) {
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
    pub rx: mpsc::Receiver<RelayEnvelope>,
    pub shutdown_rx: oneshot::Receiver<&'static str>,
}

pub struct AttachedClient {
    pub host_id: String,
    pub host_generation: u64,
    pub route_id: RouteId,
    pub handover: bool,
    pub rx: mpsc::Receiver<Bytes>,
    pub shutdown_rx: oneshot::Receiver<&'static str>,
}

pub struct RelayHub {
    config: RelayConfig,
    metrics: Arc<RelayMetrics>,
    host_frame_limiter: KeyedRateLimiter<String>,
    host_byte_limiter: KeyedRateLimiter<String>,
    state: Mutex<HubState>,
    drain_tx: broadcast::Sender<()>,
}

impl RelayHub {
    pub fn new(config: RelayConfig, metrics: Arc<RelayMetrics>) -> Self {
        let host_cap = config.max_hosts.max(1);
        let host_frame_limiter = KeyedRateLimiter::new(
            host_cap,
            u64::from(config.host_rate_burst),
            u64::from(config.host_rate_per_sec),
        );
        let host_byte_limiter =
            KeyedRateLimiter::new(host_cap, config.host_byte_burst, config.host_bytes_per_sec);
        let (drain_tx, _) = broadcast::channel(1);
        Self {
            config,
            metrics,
            host_frame_limiter,
            host_byte_limiter,
            state: Mutex::new(HubState {
                next_generation: 1,
                hosts: HashMap::new(),
                total_clients: 0,
            }),
            drain_tx,
        }
    }

    pub fn subscribe_drain(&self) -> broadcast::Receiver<()> {
        self.drain_tx.subscribe()
    }

    pub fn trigger_drain(&self) {
        self.metrics.set_draining();
        let _ = self.drain_tx.send(());
    }

    pub fn register_host(
        &self,
        host_id: String,
        key_fingerprint: HostKeyFingerprint,
        replace_existing: bool,
    ) -> Result<RegisteredHost, RegisterHostError> {
        let (tx, rx) = mpsc::channel(self.config.max_queue_depth);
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
                    tx,
                    shutdown_tx: Some(shutdown_tx),
                    clients: HashMap::new(),
                    session_routes: HashMap::new(),
                    recent_sessions: HashMap::new(),
                    recent_order: VecDeque::new(),
                },
            );
            generation
        };

        if let Some(mut old) = evicted_host {
            self.metrics.dec_active_hosts();
            if let Some(sig) = old.shutdown_tx.take() {
                let _ = sig.send("replaced");
            }
            for (_, mut client) in old.clients.drain() {
                self.metrics.dec_active_clients();
                if let Some(sig) = client.shutdown_tx.take() {
                    let _ = sig.send("host_replaced");
                }
            }
        }

        self.metrics.inc_active_hosts();
        Ok(RegisteredHost {
            host_id,
            generation,
            rx,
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
            slot
        };

        if let Some(mut slot) = removed {
            self.metrics.dec_active_hosts();
            self.host_frame_limiter.remove(&host_id.to_string());
            self.host_byte_limiter.remove(&host_id.to_string());
            for (_, mut client) in slot.clients.drain() {
                self.metrics.dec_active_clients();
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

        let (host_generation, handover, displaced_client) = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let total_clients = state.total_clients;
            let Some(host) = state.hosts.get_mut(host_id) else {
                self.metrics.inc_rejected_host_offline();
                return Err(AttachClientError::HostOffline);
            };

            let existing_route = host.session_routes.get(&session_slot).copied();
            if existing_route.is_none() {
                if host.clients.len() >= self.config.max_clients_per_host {
                    self.metrics.inc_rejected_client_limit();
                    return Err(AttachClientError::HostClientLimit);
                }
                if total_clients >= self.config.max_total_clients {
                    self.metrics.inc_rejected_client_limit();
                    return Err(AttachClientError::GlobalClientLimit);
                }
            }

            let handover = existing_route.is_some() || host.had_recent_session(&session_slot, now);

            let attached_payload = serde_json::to_vec(&ClientAttachedPayload {
                session_slot: session_slot.clone(),
                client_conn_id: client_conn_id.clone(),
                handover,
            })
            .map_err(|_| AttachClientError::Backpressure)?;
            let attached_env = RelayEnvelope::control(
                EnvelopeKind::ClientAttached,
                route_id,
                Bytes::from(attached_payload),
            );

            if let Some(prev_id) = existing_route {
                let Some(prev_slot) = host.clients.get(&prev_id) else {
                    host.session_routes.remove(&session_slot);
                    return Err(AttachClientError::Backpressure);
                };
                let detached_payload = serde_json::to_vec(&ClientDetachedPayload {
                    session_slot: prev_slot.session_slot.clone(),
                    client_conn_id: prev_slot.client_conn_id.clone(),
                    reason: "handover".to_string(),
                })
                .map_err(|_| AttachClientError::Backpressure)?;
                let detached_env = RelayEnvelope::control(
                    EnvelopeKind::ClientDetached,
                    prev_id,
                    Bytes::from(detached_payload),
                );
                if host.tx.try_send(detached_env).is_err() {
                    self.metrics.inc_backpressure_disconnect();
                    return Err(AttachClientError::Backpressure);
                }
            }

            if host.tx.try_send(attached_env).is_err() {
                self.metrics.inc_backpressure_disconnect();
                return Err(AttachClientError::Backpressure);
            }

            let displaced = existing_route.and_then(|prev_id| host.clients.remove(&prev_id));
            host.clients.insert(
                route_id,
                ClientSlot {
                    session_slot: session_slot.clone(),
                    client_conn_id,
                    tx,
                    shutdown_tx: Some(shutdown_tx),
                },
            );
            host.session_routes.insert(session_slot, route_id);
            let host_generation = host.generation;
            if displaced.is_none() {
                state.total_clients = state.total_clients.saturating_add(1);
            }
            (host_generation, handover, displaced)
        };

        if let Some(mut old_client) = displaced_client {
            if let Some(sig) = old_client.shutdown_tx.take() {
                let _ = sig.send("handover");
            }
        } else {
            self.metrics.inc_active_clients();
        }
        if handover {
            self.metrics.inc_handover();
        }

        Ok(AttachedClient {
            host_id: host_id.to_string(),
            host_generation,
            route_id,
            handover,
            rx,
            shutdown_rx,
        })
    }

    pub fn detach_client(
        &self,
        host_id: &str,
        host_generation: u64,
        route_id: RouteId,
        reason: &str,
    ) {
        let max_recent = self.config.max_clients_per_host.saturating_mul(4).max(16);
        let removed = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let Some(host) = state.hosts.get_mut(host_id) else {
                return;
            };
            if host.generation != host_generation {
                return;
            }
            let Some(client) = host.clients.remove(&route_id) else {
                return;
            };
            if host.session_routes.get(&client.session_slot).copied() == Some(route_id) {
                host.session_routes.remove(&client.session_slot);
            }
            host.record_recent_session(client.session_slot.clone(), Instant::now(), max_recent);
            let payload = serde_json::to_vec(&ClientDetachedPayload {
                session_slot: client.session_slot,
                client_conn_id: client.client_conn_id,
                reason: reason.to_string(),
            });
            if let Ok(bytes) = payload {
                let env = RelayEnvelope::control(
                    EnvelopeKind::ClientDetached,
                    route_id,
                    Bytes::from(bytes),
                );
                let _ = host.tx.try_send(env);
            }
            state.total_clients = state.total_clients.saturating_sub(1);
            true
        };

        if removed {
            self.metrics.dec_active_clients();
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
        if payload_len > self.config.max_frame_bytes {
            self.metrics.inc_rejected_oversized();
            return Err(ForwardError::Oversized);
        }
        if !self.host_frame_limiter.allow(host_id.to_string(), 1)
            || !self
                .host_byte_limiter
                .allow(host_id.to_string(), payload_len as u64)
        {
            self.metrics.inc_rejected_rate_limit();
            return Err(ForwardError::RateLimited);
        }

        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let Some(host) = state.hosts.get(host_id) else {
            return Err(ForwardError::HostOffline);
        };
        if host.generation != host_generation {
            return Err(ForwardError::HostOffline);
        }
        if !host.clients.contains_key(&route_id) {
            return Err(ForwardError::UnknownRoute);
        }
        let env = RelayEnvelope::data(route_id, payload);
        match host.tx.try_send(env) {
            Ok(()) => {
                self.metrics.record_forwarded(payload_len);
                Ok(())
            }
            Err(_) => {
                self.metrics.inc_backpressure_disconnect();
                Err(ForwardError::Backpressure)
            }
        }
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
        if payload_len > self.config.max_frame_bytes {
            self.metrics.inc_rejected_oversized();
            return Err(ForwardError::Oversized);
        }
        if !self.host_frame_limiter.allow(host_id.to_string(), 1)
            || !self
                .host_byte_limiter
                .allow(host_id.to_string(), payload_len as u64)
        {
            self.metrics.inc_rejected_rate_limit();
            return Err(ForwardError::RateLimited);
        }

        let slow_client: Option<ClientSlot> = {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            let Some(host) = state.hosts.get_mut(host_id) else {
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
                        if host.session_routes.get(&c.session_slot).copied()
                            == Some(envelope.route_id)
                        {
                            host.session_routes.remove(&c.session_slot);
                        }
                        let payload = serde_json::to_vec(&ClientDetachedPayload {
                            session_slot: c.session_slot.clone(),
                            client_conn_id: c.client_conn_id.clone(),
                            reason: "slow_consumer".to_string(),
                        });
                        if let Ok(bytes) = payload {
                            let env = RelayEnvelope::control(
                                EnvelopeKind::ClientDetached,
                                envelope.route_id,
                                Bytes::from(bytes),
                            );
                            let _ = host.tx.try_send(env);
                        }
                        state.total_clients = state.total_clients.saturating_sub(1);
                    }
                    removed
                }
            }
        };

        if let Some(mut client) = slow_client {
            self.metrics.dec_active_clients();
            self.metrics.inc_backpressure_disconnect();
            if let Some(sig) = client.shutdown_tx.take() {
                let _ = sig.send("slow_consumer");
            }
            return Err(ForwardError::SlowConsumer);
        }
        Ok(false)
    }
}
