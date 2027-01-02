use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::time::Instant;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MetricsSnapshot {
    pub status: String,
    pub draining: bool,
    pub uptime_secs: u64,
    pub active_hosts: usize,
    pub active_clients: usize,
    pub pending_auth: usize,
    pub forwarded_frames: u64,
    pub forwarded_bytes: u64,
    pub handover_count: u64,
    pub rejected_oversized_frames: u64,
    pub rejected_auth: u64,
    pub rejected_rate_limit: u64,
    pub rejected_host_offline: u64,
    pub rejected_host_slot_occupied: u64,
    pub rejected_client_limit: u64,
    pub rejected_host_limit: u64,
    pub backpressure_disconnects: u64,
}

pub struct RelayMetrics {
    started_at: Instant,
    draining: AtomicBool,
    active_hosts: AtomicUsize,
    active_clients: AtomicUsize,
    pending_auth: AtomicUsize,
    forwarded_frames: AtomicU64,
    forwarded_bytes: AtomicU64,
    handover_count: AtomicU64,
    rejected_oversized_frames: AtomicU64,
    rejected_auth: AtomicU64,
    rejected_rate_limit: AtomicU64,
    rejected_host_offline: AtomicU64,
    rejected_host_slot_occupied: AtomicU64,
    rejected_client_limit: AtomicU64,
    rejected_host_limit: AtomicU64,
    backpressure_disconnects: AtomicU64,
}

impl Default for RelayMetrics {
    fn default() -> Self {
        Self::new()
    }
}

impl RelayMetrics {
    pub fn new() -> Self {
        Self {
            started_at: Instant::now(),
            draining: AtomicBool::new(false),
            active_hosts: AtomicUsize::new(0),
            active_clients: AtomicUsize::new(0),
            pending_auth: AtomicUsize::new(0),
            forwarded_frames: AtomicU64::new(0),
            forwarded_bytes: AtomicU64::new(0),
            handover_count: AtomicU64::new(0),
            rejected_oversized_frames: AtomicU64::new(0),
            rejected_auth: AtomicU64::new(0),
            rejected_rate_limit: AtomicU64::new(0),
            rejected_host_offline: AtomicU64::new(0),
            rejected_host_slot_occupied: AtomicU64::new(0),
            rejected_client_limit: AtomicU64::new(0),
            rejected_host_limit: AtomicU64::new(0),
            backpressure_disconnects: AtomicU64::new(0),
        }
    }

    pub fn set_draining(&self) {
        self.draining.store(true, Ordering::Release);
    }

    pub fn is_draining(&self) -> bool {
        self.draining.load(Ordering::Acquire)
    }

    pub fn set_active_hosts(&self, count: usize) {
        self.active_hosts.store(count, Ordering::Relaxed);
    }

    pub fn inc_active_hosts(&self) {
        self.active_hosts.fetch_add(1, Ordering::Relaxed);
    }

    pub fn dec_active_hosts(&self) {
        self.active_hosts.fetch_sub(1, Ordering::Relaxed);
    }

    pub fn set_active_clients(&self, count: usize) {
        self.active_clients.store(count, Ordering::Relaxed);
    }

    pub fn inc_active_clients(&self) {
        self.active_clients.fetch_add(1, Ordering::Relaxed);
    }

    pub fn sub_active_clients(&self, count: usize) {
        if count > 0 {
            self.active_clients.fetch_sub(count, Ordering::Relaxed);
        }
    }

    pub fn try_acquire_pending_auth(&self, max_pending: usize) -> bool {
        loop {
            let current = self.pending_auth.load(Ordering::Acquire);
            if current >= max_pending {
                return false;
            }
            if self
                .pending_auth
                .compare_exchange_weak(current, current + 1, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                return true;
            }
        }
    }

    pub fn release_pending_auth(&self) {
        self.pending_auth.fetch_sub(1, Ordering::Release);
    }

    pub fn record_forwarded(&self, bytes: usize) {
        self.forwarded_frames.fetch_add(1, Ordering::Relaxed);
        self.forwarded_bytes
            .fetch_add(bytes as u64, Ordering::Relaxed);
    }

    pub fn inc_handover(&self) {
        self.handover_count.fetch_add(1, Ordering::Relaxed);
    }

    pub fn inc_rejected_oversized(&self) {
        self.rejected_oversized_frames
            .fetch_add(1, Ordering::Relaxed);
    }

    pub fn inc_rejected_auth(&self) {
        self.rejected_auth.fetch_add(1, Ordering::Relaxed);
    }

    pub fn inc_rejected_rate_limit(&self) {
        self.rejected_rate_limit.fetch_add(1, Ordering::Relaxed);
    }

    pub fn inc_rejected_host_offline(&self) {
        self.rejected_host_offline.fetch_add(1, Ordering::Relaxed);
    }

    pub fn inc_rejected_host_slot_occupied(&self) {
        self.rejected_host_slot_occupied
            .fetch_add(1, Ordering::Relaxed);
    }

    pub fn inc_rejected_client_limit(&self) {
        self.rejected_client_limit.fetch_add(1, Ordering::Relaxed);
    }

    pub fn inc_rejected_host_limit(&self) {
        self.rejected_host_limit.fetch_add(1, Ordering::Relaxed);
    }

    pub fn inc_backpressure_disconnect(&self) {
        self.backpressure_disconnects
            .fetch_add(1, Ordering::Relaxed);
    }

    pub fn snapshot(&self) -> MetricsSnapshot {
        let draining = self.is_draining();
        MetricsSnapshot {
            status: if draining { "draining" } else { "ok" }.to_string(),
            draining,
            uptime_secs: self.started_at.elapsed().as_secs(),
            active_hosts: self.active_hosts.load(Ordering::Relaxed),
            active_clients: self.active_clients.load(Ordering::Relaxed),
            pending_auth: self.pending_auth.load(Ordering::Relaxed),
            forwarded_frames: self.forwarded_frames.load(Ordering::Relaxed),
            forwarded_bytes: self.forwarded_bytes.load(Ordering::Relaxed),
            handover_count: self.handover_count.load(Ordering::Relaxed),
            rejected_oversized_frames: self.rejected_oversized_frames.load(Ordering::Relaxed),
            rejected_auth: self.rejected_auth.load(Ordering::Relaxed),
            rejected_rate_limit: self.rejected_rate_limit.load(Ordering::Relaxed),
            rejected_host_offline: self.rejected_host_offline.load(Ordering::Relaxed),
            rejected_host_slot_occupied: self.rejected_host_slot_occupied.load(Ordering::Relaxed),
            rejected_client_limit: self.rejected_client_limit.load(Ordering::Relaxed),
            rejected_host_limit: self.rejected_host_limit.load(Ordering::Relaxed),
            backpressure_disconnects: self.backpressure_disconnects.load(Ordering::Relaxed),
        }
    }
}
