#[cfg(unix)]
mod unix_pty_registry {
    use std::collections::{BTreeSet, HashMap, VecDeque};
    use std::io::ErrorKind;
    use std::process::Stdio;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use tokio::sync::{Notify, mpsc, oneshot};

    pub(crate) const MAX_SCROLLBACK_BYTES: usize = 256 * 1024;
    pub(crate) const MAX_CONCURRENT_PTY_SESSIONS: usize = 64;
    pub(crate) const CLIENT_EVENT_QUEUE_CAP: usize = 1024;
    const SHUTDOWN_REAP_WAIT_TIMEOUT: Duration = Duration::from_secs(2);
    const REAP_TERM_GRACE: Duration = Duration::from_millis(150);
    const REAP_POLL_INTERVAL: Duration = Duration::from_millis(20);
    const DEFAULT_DETACHED_IDLE_TTL: Duration = Duration::from_secs(30 * 60);
    const DEFAULT_EXITED_RETENTION_TTL: Duration = Duration::from_secs(60);

    pub(crate) enum PtySessionCommand {
        Input { bytes: Vec<u8>, client_id: u64 },
        Resize { cols: u16, rows: u16 },
        Kill { reply: oneshot::Sender<Option<i32>> },
        Shutdown { reply: oneshot::Sender<()> },
    }

    pub(crate) enum PtyOutboundEvent {
        Output(String),
        Error(String),
        Exited(Option<i32>),
        Replaced,
    }

    pub(crate) struct AttachedClient {
        pub(crate) id: u64,
        pub(crate) tx: mpsc::Sender<PtyOutboundEvent>,
    }

    pub(crate) struct ScrollbackBuffer {
        chunks: VecDeque<String>,
        total_bytes: usize,
        max_bytes: usize,
    }

    impl ScrollbackBuffer {
        pub(crate) fn new(max_bytes: usize) -> Self {
            Self {
                chunks: VecDeque::new(),
                total_bytes: 0,
                max_bytes,
            }
        }

        pub(crate) fn push(&mut self, text: &str) {
            if text.is_empty() || self.max_bytes == 0 {
                return;
            }
            if text.len() >= self.max_bytes {
                self.chunks.clear();
                let start = ceil_utf8_boundary(text, text.len() - self.max_bytes);
                let tail = &text[start..];
                if !tail.is_empty() {
                    self.total_bytes = tail.len();
                    self.chunks.push_back(tail.to_string());
                } else {
                    self.total_bytes = 0;
                }
                return;
            }
            self.chunks.push_back(text.to_string());
            self.total_bytes += text.len();
            while self.total_bytes > self.max_bytes {
                let Some(front) = self.chunks.pop_front() else {
                    self.total_bytes = 0;
                    break;
                };
                if self.total_bytes - front.len() >= self.max_bytes {
                    self.total_bytes -= front.len();
                    continue;
                }
                let overflow = self.total_bytes - self.max_bytes;
                let cut = ceil_utf8_boundary(&front, overflow);
                let remainder = &front[cut..];
                self.total_bytes -= cut;
                if !remainder.is_empty() {
                    self.chunks.push_front(remainder.to_string());
                }
                break;
            }
        }

        pub(crate) fn snapshot(&self) -> String {
            let mut out = String::with_capacity(self.total_bytes);
            for chunk in &self.chunks {
                out.push_str(chunk);
            }
            out
        }
    }

    fn ceil_utf8_boundary(s: &str, mut idx: usize) -> usize {
        if idx >= s.len() {
            return s.len();
        }
        while idx < s.len() && !s.is_char_boundary(idx) {
            idx += 1;
        }
        idx
    }

    pub(crate) struct PtySessionSharedState {
        pub(crate) scrollback: ScrollbackBuffer,
        pub(crate) cols: u16,
        pub(crate) rows: u16,
        pub(crate) active_client: Option<AttachedClient>,
        pub(crate) detached_at: Option<tokio::time::Instant>,
        pub(crate) exited: bool,
        pub(crate) exit_code: Option<i32>,
        pub(crate) exited_at: Option<tokio::time::Instant>,
    }

    pub(crate) struct ManagedPtyEntry {
        pub(crate) pid: u32,
        pub(crate) session_id: Option<String>,
        pub(crate) cmd_tx: mpsc::Sender<PtySessionCommand>,
        pub(crate) state: Arc<Mutex<PtySessionSharedState>>,
        pub(crate) detach_notify: Arc<Notify>,
        pub(crate) task: tokio::task::JoinHandle<()>,
    }

    struct RegistryInner {
        sessions: HashMap<String, ManagedPtyEntry>,
        shutting_down: bool,
    }

    pub(crate) enum AttachOutcome {
        Live {
            pid: u32,
            cols: u16,
            rows: u16,
            scrollback: String,
            client_id: u64,
            client_rx: mpsc::Receiver<PtyOutboundEvent>,
            cmd_tx: mpsc::Sender<PtySessionCommand>,
        },
        AlreadyExited {
            pid: u32,
            cols: u16,
            rows: u16,
            scrollback: String,
            exit_code: Option<i32>,
        },
        NotFound,
    }

    pub struct PtySessionRegistry {
        inner: Mutex<RegistryInner>,
        next_client_id: AtomicU64,
        pub(crate) detached_idle_ttl: Duration,
        exited_retention_ttl: Duration,
    }

    impl Default for PtySessionRegistry {
        fn default() -> Self {
            Self::new()
        }
    }

    impl PtySessionRegistry {
        pub fn new() -> Self {
            Self::with_ttls(DEFAULT_DETACHED_IDLE_TTL, DEFAULT_EXITED_RETENTION_TTL)
        }

        pub(crate) fn with_ttls(
            detached_idle_ttl: Duration,
            exited_retention_ttl: Duration,
        ) -> Self {
            Self {
                inner: Mutex::new(RegistryInner {
                    sessions: HashMap::new(),
                    shutting_down: false,
                }),
                next_client_id: AtomicU64::new(1),
                detached_idle_ttl,
                exited_retention_ttl,
            }
        }

        pub(crate) fn alloc_client_id(&self) -> u64 {
            self.next_client_id.fetch_add(1, Ordering::Relaxed)
        }

        fn purge_expired_locked(&self, inner: &mut RegistryInner) {
            let now = tokio::time::Instant::now();
            let retention = self.exited_retention_ttl;
            inner.sessions.retain(|_, entry| {
                let expired = entry.state.lock().ok().is_some_and(|st| {
                    st.exited
                        && st
                            .exited_at
                            .is_some_and(|ts| now.saturating_duration_since(ts) >= retention)
                });
                if expired {
                    entry.task.abort();
                }
                !expired
            });
        }

        pub(crate) fn can_open_session(&self) -> Result<(), String> {
            let mut inner = self
                .inner
                .lock()
                .map_err(|_| "PTY session registry unavailable".to_string())?;
            if inner.shutting_down {
                return Err("server is shutting down".to_string());
            }
            self.purge_expired_locked(&mut inner);
            if inner.sessions.len() >= MAX_CONCURRENT_PTY_SESSIONS {
                return Err("maximum concurrent PTY sessions reached".to_string());
            }
            Ok(())
        }

        pub(crate) fn insert_entry(
            &self,
            pty_id: String,
            entry: ManagedPtyEntry,
        ) -> Result<(), ManagedPtyEntry> {
            let Ok(mut inner) = self.inner.lock() else {
                return Err(entry);
            };
            if inner.shutting_down {
                return Err(entry);
            }
            self.purge_expired_locked(&mut inner);
            if inner.sessions.len() >= MAX_CONCURRENT_PTY_SESSIONS {
                return Err(entry);
            }
            inner.sessions.insert(pty_id, entry);
            Ok(())
        }

        pub(crate) fn attach(
            &self,
            pty_id: &str,
            requested_cols: Option<u16>,
            requested_rows: Option<u16>,
        ) -> AttachOutcome {
            let Ok(mut inner) = self.inner.lock() else {
                return AttachOutcome::NotFound;
            };
            if inner.shutting_down {
                return AttachOutcome::NotFound;
            }
            self.purge_expired_locked(&mut inner);

            let Some(entry) = inner.sessions.get(pty_id) else {
                return AttachOutcome::NotFound;
            };

            let (
                exited,
                exit_code,
                scrollback,
                mut cols,
                mut rows,
                prev_client,
                client_id,
                client_rx,
            ) = {
                let Ok(mut st) = entry.state.lock() else {
                    return AttachOutcome::NotFound;
                };
                if st.exited {
                    (
                        true,
                        st.exit_code,
                        st.scrollback.snapshot(),
                        st.cols,
                        st.rows,
                        None,
                        0,
                        None,
                    )
                } else {
                    let client_id = self.alloc_client_id();
                    let (tx, rx) = mpsc::channel(CLIENT_EVENT_QUEUE_CAP);
                    let prev = st
                        .active_client
                        .replace(AttachedClient { id: client_id, tx });
                    st.detached_at = None;
                    if let Some(c) = requested_cols {
                        st.cols = c;
                    }
                    if let Some(r) = requested_rows {
                        st.rows = r;
                    }
                    (
                        false,
                        None,
                        st.scrollback.snapshot(),
                        st.cols,
                        st.rows,
                        prev,
                        client_id,
                        Some(rx),
                    )
                }
            };

            if exited {
                let pid = entry.pid;
                if let Some(removed) = inner.sessions.remove(pty_id) {
                    removed.task.abort();
                }
                return AttachOutcome::AlreadyExited {
                    pid,
                    cols,
                    rows,
                    scrollback,
                    exit_code,
                };
            }

            let pid = entry.pid;
            let cmd_tx = entry.cmd_tx.clone();
            let detach_notify = Arc::clone(&entry.detach_notify);
            if let Some(c) = requested_cols {
                cols = c;
            }
            if let Some(r) = requested_rows {
                rows = r;
            }
            drop(inner);

            detach_notify.notify_one();
            if let Some(prev) = prev_client {
                let _ = prev.tx.try_send(PtyOutboundEvent::Replaced);
            }
            if requested_cols.is_some() || requested_rows.is_some() {
                let _ = cmd_tx.try_send(PtySessionCommand::Resize { cols, rows });
            }

            let Some(client_rx) = client_rx else {
                return AttachOutcome::NotFound;
            };
            AttachOutcome::Live {
                pid,
                cols,
                rows,
                scrollback,
                client_id,
                client_rx,
                cmd_tx,
            }
        }

        pub(crate) fn detach(&self, pty_id: &str, client_id: u64) {
            let notify = {
                let Ok(inner) = self.inner.lock() else {
                    return;
                };
                let Some(entry) = inner.sessions.get(pty_id) else {
                    return;
                };
                let Ok(mut st) = entry.state.lock() else {
                    return;
                };
                if st.active_client.as_ref().is_some_and(|c| c.id == client_id) {
                    st.active_client = None;
                    st.detached_at = Some(tokio::time::Instant::now());
                    Some(Arc::clone(&entry.detach_notify))
                } else {
                    None
                }
            };
            if let Some(notify) = notify {
                notify.notify_one();
            }
        }

        pub(crate) fn remove_from_map(&self, pty_id: &str) -> Option<ManagedPtyEntry> {
            self.inner
                .lock()
                .ok()
                .and_then(|mut inner| inner.sessions.remove(pty_id))
        }

        pub(crate) async fn terminate_entries(entries: Vec<ManagedPtyEntry>) {
            if entries.is_empty() {
                return;
            }
            let mut pending = Vec::with_capacity(entries.len());
            for entry in entries {
                let (reply_tx, reply_rx) = oneshot::channel();
                let sent = entry
                    .cmd_tx
                    .try_send(PtySessionCommand::Shutdown { reply: reply_tx })
                    .is_ok();
                pending.push((entry, sent.then_some(reply_rx)));
            }
            for (entry, reply_rx) in pending {
                let finished_cleanly = if let Some(rx) = reply_rx {
                    tokio::time::timeout(SHUTDOWN_REAP_WAIT_TIMEOUT, rx)
                        .await
                        .is_ok_and(|res| res.is_ok())
                } else {
                    false
                };
                if !finished_cleanly {
                    entry.task.abort();
                    let _ = entry.task.await;
                } else {
                    let _ = tokio::time::timeout(Duration::from_millis(200), entry.task).await;
                }
            }
        }

        pub fn has_live_terminal(&self, session_id: &str) -> bool {
            let Ok(inner) = self.inner.lock() else {
                return true;
            };
            inner.sessions.values().any(|entry| {
                entry.session_id.as_deref() == Some(session_id)
                    && !entry.state.lock().is_ok_and(|state| state.exited)
            })
        }

        pub async fn kill_for_session(&self, session_id: &str) {
            let matching: Vec<ManagedPtyEntry> = {
                let Ok(mut inner) = self.inner.lock() else {
                    return;
                };
                let keys: Vec<String> = inner
                    .sessions
                    .iter()
                    .filter(|(_, entry)| entry.session_id.as_deref() == Some(session_id))
                    .map(|(k, _)| k.clone())
                    .collect();
                keys.into_iter()
                    .filter_map(|k| inner.sessions.remove(&k))
                    .collect()
            };
            Self::terminate_entries(matching).await;
        }

        pub async fn shutdown_all(&self) {
            let entries: Vec<ManagedPtyEntry> = {
                let Ok(mut inner) = self.inner.lock() else {
                    return;
                };
                inner.shutting_down = true;
                inner.sessions.drain().map(|(_, entry)| entry).collect()
            };
            Self::terminate_entries(entries).await;
        }
    }

    impl Drop for PtySessionRegistry {
        fn drop(&mut self) {
            let entries: Vec<ManagedPtyEntry> = match self.inner.lock() {
                Ok(mut inner) => {
                    inner.shutting_down = true;
                    inner.sessions.drain().map(|(_, entry)| entry).collect()
                }
                Err(_) => return,
            };
            for entry in entries {
                entry.task.abort();
            }
        }
    }

    fn run_kill_cmd(signal_arg: &str, target: &str) -> bool {
        for kill_bin in ["/bin/kill", "/usr/bin/kill"] {
            match std::process::Command::new(kill_bin)
                .args([signal_arg, "--", target])
                .env("LC_ALL", "C")
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
            {
                Ok(status) => return status.success(),
                Err(err) if err.kind() == ErrorKind::NotFound => continue,
                Err(_) => return false,
            }
        }
        false
    }

    pub(crate) fn is_pid_running(pid: u32) -> bool {
        let target = pid.to_string();
        for kill_bin in ["/bin/kill", "/usr/bin/kill"] {
            match std::process::Command::new(kill_bin)
                .args(["-0", "--", target.as_str()])
                .env("LC_ALL", "C")
                .stdout(Stdio::null())
                .stderr(Stdio::piped())
                .output()
            {
                Ok(out) => {
                    let stderr = String::from_utf8_lossy(&out.stderr);
                    return crate::lock::interpret_kill_probe(out.status.success(), &stderr);
                }
                Err(err) if err.kind() == ErrorKind::NotFound => continue,
                Err(_) => return false,
            }
        }
        false
    }

    pub(crate) fn collect_pty_targets(root_pid: u32, tty: Option<&str>) -> (Vec<u32>, Vec<u32>) {
        let self_pid = std::process::id();
        let mut all_procs: Vec<(u32, u32, u32)> = Vec::new();
        let mut self_pgid: Option<u32> = None;

        if let Ok(out) = std::process::Command::new("ps")
            .args(["-ax", "-o", "pid=,ppid=,pgid="])
            .env("LC_ALL", "C")
            .output()
            && out.status.success()
        {
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                let mut parts = line.split_whitespace();
                let (Some(p), Some(pp), Some(pg)) = (
                    parts.next().and_then(|s| s.parse::<u32>().ok()),
                    parts.next().and_then(|s| s.parse::<u32>().ok()),
                    parts.next().and_then(|s| s.parse::<u32>().ok()),
                ) else {
                    continue;
                };
                if p == self_pid {
                    self_pgid = Some(pg);
                }
                all_procs.push((p, pp, pg));
            }
        }

        let is_safe = |id: u32| -> bool {
            id > 1 && id <= i32::MAX as u32 && id != self_pid && Some(id) != self_pgid
        };

        let mut target_pids = BTreeSet::new();
        let mut target_pgids = BTreeSet::new();
        if is_safe(root_pid) {
            target_pids.insert(root_pid);
            target_pgids.insert(root_pid);
        }

        let mut queue = VecDeque::new();
        queue.push_back(root_pid);
        while let Some(parent) = queue.pop_front() {
            for &(pid, ppid, pgid) in &all_procs {
                if ppid == parent && is_safe(pid) && target_pids.insert(pid) {
                    if is_safe(pgid) {
                        target_pgids.insert(pgid);
                    }
                    queue.push_back(pid);
                }
            }
        }

        if let Some(tty_name) = tty
            && let Ok(out) = std::process::Command::new("ps")
                .args(["-t", tty_name, "-o", "pid=,pgid="])
                .env("LC_ALL", "C")
                .output()
            && out.status.success()
        {
            for line in String::from_utf8_lossy(&out.stdout).lines() {
                let mut parts = line.split_whitespace();
                let (Some(pid), Some(pgid)) = (
                    parts.next().and_then(|s| s.parse::<u32>().ok()),
                    parts.next().and_then(|s| s.parse::<u32>().ok()),
                ) else {
                    continue;
                };
                if is_safe(pid) {
                    target_pids.insert(pid);
                }
                if is_safe(pgid) {
                    target_pgids.insert(pgid);
                }
            }
        }

        (
            target_pids.into_iter().collect(),
            target_pgids.into_iter().collect(),
        )
    }

    pub(crate) fn signal_targets(pids: &[u32], pgids: &[u32], signal: &str) {
        let sig_arg = format!("-{signal}");
        for &pgid in pgids {
            let _ = run_kill_cmd(&sig_arg, &format!("-{pgid}"));
        }
        for &pid in pids {
            let _ = run_kill_cmd(&sig_arg, &pid.to_string());
        }
    }

    pub(crate) fn terminate_pty_tree_blocking(root_pid: u32, tty: Option<&str>) {
        let (pids, pgids) = collect_pty_targets(root_pid, tty);
        if pids.is_empty() && pgids.is_empty() {
            return;
        }
        signal_targets(&pids, &pgids, "TERM");
        let deadline = std::time::Instant::now() + REAP_TERM_GRACE;
        while pids.iter().any(|&pid| is_pid_running(pid)) {
            let now = std::time::Instant::now();
            if now >= deadline {
                signal_targets(&pids, &pgids, "KILL");
                break;
            }
            std::thread::sleep(REAP_POLL_INTERVAL.min(deadline - now));
        }
        let (post_pids, post_pgids) = collect_pty_targets(root_pid, tty);
        let survivors: Vec<u32> = post_pids
            .into_iter()
            .filter(|&pid| is_pid_running(pid))
            .collect();
        if !survivors.is_empty() {
            signal_targets(&survivors, &post_pgids, "KILL");
        }
    }

    pub(crate) async fn terminate_pty_tree_async(
        root_pid: u32,
        tty: Option<&str>,
        seed_pids: &[u32],
        seed_pgids: &[u32],
    ) {
        let (fresh_pids, fresh_pgids) = collect_pty_targets(root_pid, tty);
        let mut all_pids: BTreeSet<u32> = seed_pids.iter().copied().collect();
        all_pids.extend(fresh_pids);
        let mut all_pgids: BTreeSet<u32> = seed_pgids.iter().copied().collect();
        all_pgids.extend(fresh_pgids);
        let pids: Vec<u32> = all_pids.into_iter().collect();
        let pgids: Vec<u32> = all_pgids.into_iter().collect();
        if pids.is_empty() && pgids.is_empty() {
            return;
        }
        signal_targets(&pids, &pgids, "TERM");
        let deadline = tokio::time::Instant::now() + REAP_TERM_GRACE;
        while pids.iter().any(|&pid| is_pid_running(pid)) {
            let now = tokio::time::Instant::now();
            if now >= deadline {
                signal_targets(&pids, &pgids, "KILL");
                break;
            }
            tokio::time::sleep(REAP_POLL_INTERVAL.min(deadline - now)).await;
        }
        let (post_pids, post_pgids) = collect_pty_targets(root_pid, tty);
        let mut final_pids: BTreeSet<u32> = pids.into_iter().collect();
        final_pids.extend(post_pids);
        let mut final_pgids: BTreeSet<u32> = pgids.into_iter().collect();
        final_pgids.extend(post_pgids);
        let survivors: Vec<u32> = final_pids
            .into_iter()
            .filter(|&pid| is_pid_running(pid))
            .collect();
        let pgid_vec: Vec<u32> = final_pgids.into_iter().collect();
        if !survivors.is_empty() {
            signal_targets(&survivors, &pgid_vec, "KILL");
        }
    }
}

#[cfg(unix)]
pub use unix_pty_registry::PtySessionRegistry;

#[cfg(unix)]
pub(crate) use unix_pty_registry::{
    AttachOutcome, AttachedClient, CLIENT_EVENT_QUEUE_CAP, MAX_SCROLLBACK_BYTES, ManagedPtyEntry,
    PtyOutboundEvent, PtySessionCommand, PtySessionSharedState, ScrollbackBuffer,
    collect_pty_targets, signal_targets, terminate_pty_tree_async, terminate_pty_tree_blocking,
};

#[cfg(all(unix, test))]
pub(crate) use unix_pty_registry::is_pid_running;

#[cfg(not(unix))]
#[derive(Default)]
pub struct PtySessionRegistry;

#[cfg(not(unix))]
impl PtySessionRegistry {
    pub fn new() -> Self {
        Self
    }

    pub fn has_live_terminal(&self, _session_id: &str) -> bool {
        false
    }

    pub async fn kill_for_session(&self, _session_id: &str) {}

    pub async fn shutdown_all(&self) {}
}
