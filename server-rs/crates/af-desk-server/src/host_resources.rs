use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU16, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use af_desk_db::DeskDb;
use af_protocol::host_mode::{
    HostLocalServer, HostPressureKind, HostResourcesChangedPayload, HostResourcesSnapshot,
    HostServerSource,
};
use serde_json::{Value, json};
use tokio::sync::{Notify, watch};

use crate::disk_guard::{DiskGuard, MIN_FREE_DISK_BYTES};
use crate::event_hub::Batch4State;
use crate::features::read_api::registry::Registry;
use crate::http_primitives::run_db;
use crate::recall_scope::RecallProjectScope;

pub const CACHE_TTL: Duration = Duration::from_secs(4);
pub const POLL_INTERVAL: Duration = Duration::from_secs(5);
const SUBPROCESS_TIMEOUT: Duration = Duration::from_secs(2);
const SUBPROCESS_POLL_INTERVAL: Duration = Duration::from_millis(15);
pub const CPU_OVERLOAD_RATIO: f64 = 0.85;
pub const MEMORY_PRESSURE_RATIO: f64 = 0.90;

#[derive(Debug, Clone, PartialEq)]
pub struct HostResourcesBundle {
    pub host_resources: HostResourcesSnapshot,
    pub servers: Option<Vec<HostLocalServer>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PressureFingerprint {
    pressure_kind: Option<HostPressureKind>,
    overloaded: bool,
    disk_low: bool,
    waiting_tasks_count: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MaterialFingerprint {
    pressure: PressureFingerprint,
    servers: Option<Vec<HostLocalServer>>,
}

impl PressureFingerprint {
    fn from_snapshot(snap: &HostResourcesSnapshot) -> Self {
        Self {
            pressure_kind: snap.pressure_kind,
            overloaded: snap.overloaded,
            disk_low: snap.disk_low,
            waiting_tasks_count: snap.waiting_tasks_count,
        }
    }

    fn has_active_pressure(&self) -> bool {
        self.pressure_kind.is_some()
            || self.overloaded
            || self.disk_low
            || self.waiting_tasks_count > 0
    }
}

fn decide_publish_servers(
    last_emitted: Option<&MaterialFingerprint>,
    snapshot: &HostResourcesSnapshot,
    probed_servers: Option<&[HostLocalServer]>,
    last_good_servers: Option<&[HostLocalServer]>,
) -> Option<(MaterialFingerprint, Option<Vec<HostLocalServer>>)> {
    let pressure = PressureFingerprint::from_snapshot(snapshot);
    let pressure_changed = last_emitted.is_none_or(|prev| prev.pressure != pressure);
    match probed_servers {
        Some(live) => {
            let live_vec = live.to_vec();
            let servers_changed =
                last_emitted.is_none_or(|prev| prev.servers.as_deref() != Some(live));
            if !pressure_changed && !servers_changed {
                return None;
            }
            Some((
                MaterialFingerprint {
                    pressure,
                    servers: Some(live_vec.clone()),
                },
                Some(live_vec),
            ))
        }
        None => match last_good_servers {
            Some(prev) => {
                if !pressure_changed {
                    return None;
                }
                let prev_vec = prev.to_vec();
                Some((
                    MaterialFingerprint {
                        pressure,
                        servers: Some(prev_vec.clone()),
                    },
                    Some(prev_vec),
                ))
            }
            None => {
                if last_emitted.is_none() && !pressure.has_active_pressure() {
                    return None;
                }
                if !pressure_changed {
                    return None;
                }
                Some((
                    MaterialFingerprint {
                        pressure,
                        servers: None,
                    },
                    None,
                ))
            }
        },
    }
}

#[derive(Debug, Clone)]
struct SampledHostResources {
    bundle: HostResourcesBundle,
    probed_servers: Option<Vec<HostLocalServer>>,
}

pub struct HostResourcesMonitor {
    disk_guard: Arc<DiskGuard>,
    data_dir: Mutex<Option<PathBuf>>,
    own_port: AtomicU16,
    cache_generation: AtomicU64,
    cache: Mutex<Option<(Instant, SampledHostResources)>>,
    last_good_servers: Mutex<Option<Vec<HostLocalServer>>>,
    last_emitted: Mutex<Option<MaterialFingerprint>>,
    refresh_lock: tokio::sync::Mutex<()>,
    #[cfg(any(test, feature = "test-support"))]
    test_snapshot_override: Mutex<Option<HostResourcesSnapshot>>,
    #[cfg(any(test, feature = "test-support"))]
    test_servers_override: Mutex<Option<Vec<HostLocalServer>>>,
    notify: Arc<Notify>,
}

impl HostResourcesMonitor {
    pub fn new(disk_guard: Arc<DiskGuard>) -> Self {
        Self {
            disk_guard,
            data_dir: Mutex::new(None),
            own_port: AtomicU16::new(0),
            cache_generation: AtomicU64::new(0),
            cache: Mutex::new(None),
            last_good_servers: Mutex::new(None),
            last_emitted: Mutex::new(None),
            refresh_lock: tokio::sync::Mutex::new(()),
            #[cfg(any(test, feature = "test-support"))]
            test_snapshot_override: Mutex::new(None),
            #[cfg(any(test, feature = "test-support"))]
            test_servers_override: Mutex::new(None),
            notify: Arc::new(Notify::new()),
        }
    }

    pub fn set_data_dir(&self, dir: Option<PathBuf>) {
        if let Ok(mut guard) = self.data_dir.lock() {
            *guard = dir;
        }
        self.invalidate_cache();
    }

    pub fn set_own_port(&self, port: u16) {
        self.own_port.store(port, Ordering::Release);
        self.invalidate_cache();
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_snapshot_override(&self, snapshot: Option<HostResourcesSnapshot>) {
        if let Ok(mut guard) = self.test_snapshot_override.lock() {
            *guard = snapshot;
        }
        self.invalidate_cache();
        self.notify.notify_waiters();
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_servers_override(&self, servers: Option<Vec<HostLocalServer>>) {
        let is_clear = servers.is_none();
        let sorted = servers.map(|mut list| {
            sort_servers(&mut list);
            list
        });
        if let Ok(mut guard) = self.test_servers_override.lock() {
            *guard = sorted;
        }
        if is_clear && let Ok(mut last) = self.last_good_servers.lock() {
            *last = None;
        }
        self.invalidate_cache();
        self.notify.notify_waiters();
    }

    pub fn invalidate_cache(&self) {
        self.cache_generation.fetch_add(1, Ordering::AcqRel);
        if let Ok(mut guard) = self.cache.lock() {
            *guard = None;
        }
    }

    pub fn notify_handle(&self) -> Arc<Notify> {
        Arc::clone(&self.notify)
    }

    fn cached_fresh(&self) -> Option<SampledHostResources> {
        let guard = self.cache.lock().ok()?;
        let (captured_at, sampled) = guard.as_ref()?;
        (captured_at.elapsed() < CACHE_TTL).then(|| sampled.clone())
    }

    pub async fn sample(&self, db: Option<&Arc<DeskDb>>) -> HostResourcesBundle {
        self.sample_internal(db).await.bundle
    }

    async fn sample_internal(&self, db: Option<&Arc<DeskDb>>) -> SampledHostResources {
        if let Some(sampled) = self.cached_fresh() {
            return sampled;
        }

        let _flight = self.refresh_lock.lock().await;
        if let Some(sampled) = self.cached_fresh() {
            return sampled;
        }

        let generation = self.cache_generation.load(Ordering::Acquire);
        #[cfg(any(test, feature = "test-support"))]
        let snap_override = self
            .test_snapshot_override
            .lock()
            .ok()
            .and_then(|g| g.clone());
        #[cfg(not(any(test, feature = "test-support")))]
        let snap_override: Option<HostResourcesSnapshot> = None;
        #[cfg(any(test, feature = "test-support"))]
        let servers_override = self
            .test_servers_override
            .lock()
            .ok()
            .and_then(|g| g.clone());
        #[cfg(not(any(test, feature = "test-support")))]
        let servers_override: Option<Vec<HostLocalServer>> = None;

        let (waiting_tasks_count, projects) = match db {
            Some(db_ref) if snap_override.is_none() || servers_override.is_none() => {
                let need_waiting = snap_override.is_none();
                let need_projects = servers_override.is_none();
                run_db(db_ref, move |d| {
                    let waiting = if need_waiting {
                        d.count_waiting_tasks().unwrap_or(0)
                    } else {
                        0
                    };
                    let projects = if need_projects {
                        Registry::load(d, false)
                            .map(|reg| reg.projects)
                            .or_else(|_| d.list_projects(false))
                            .unwrap_or_default()
                            .into_iter()
                            .map(|p| (p.id, p.name, p.path))
                            .collect()
                    } else {
                        Vec::new()
                    };
                    Ok((waiting, projects))
                })
                .await
                .unwrap_or((0, Vec::new()))
            }
            _ => (0, Vec::new()),
        };

        let sampled = if let (Some(snapshot), Some(mut servers)) =
            (snap_override.clone(), servers_override.clone())
        {
            sort_servers(&mut servers);
            SampledHostResources {
                bundle: HostResourcesBundle {
                    host_resources: snapshot,
                    servers: Some(servers.clone()),
                },
                probed_servers: Some(servers),
            }
        } else {
            let disk_guard = Arc::clone(&self.disk_guard);
            let data_dir = self
                .data_dir
                .lock()
                .ok()
                .and_then(|g| g.clone())
                .unwrap_or_else(std::env::temp_dir);
            let own_port = self.own_port.load(Ordering::Acquire);
            let (host_resources, probed_servers) = tokio::task::spawn_blocking(move || {
                let host_resources = match snap_override {
                    Some(override_snap) => override_snap,
                    None => probe_host_resources(&disk_guard, &data_dir, waiting_tasks_count),
                };
                let servers = match servers_override {
                    Some(mut override_servers) => {
                        sort_servers(&mut override_servers);
                        Some(override_servers)
                    }
                    None => probe_local_servers(own_port, std::process::id(), &projects),
                };
                (host_resources, servers)
            })
            .await
            .unwrap_or_else(|_| (fallback_snapshot(waiting_tasks_count), None));

            let servers = match probed_servers.as_ref() {
                Some(list) => {
                    if generation == self.cache_generation.load(Ordering::Acquire)
                        && let Ok(mut last) = self.last_good_servers.lock()
                    {
                        *last = Some(list.clone());
                    }
                    Some(list.clone())
                }
                None => self.last_good_servers.lock().ok().and_then(|g| g.clone()),
            };
            SampledHostResources {
                bundle: HostResourcesBundle {
                    host_resources,
                    servers,
                },
                probed_servers,
            }
        };

        if generation == self.cache_generation.load(Ordering::Acquire)
            && let Ok(mut guard) = self.cache.lock()
        {
            *guard = Some((Instant::now(), sampled.clone()));
        }
        sampled
    }

    pub async fn sample_for_scope(
        &self,
        db: Option<&Arc<DeskDb>>,
        scope: &RecallProjectScope,
    ) -> HostResourcesBundle {
        let mut bundle = self.sample(db).await;
        if scope.is_restricted()
            && let Some(servers) = bundle.servers.take()
        {
            let Some(db_ref) = db else {
                bundle.servers = Some(Vec::new());
                return bundle;
            };
            let scope_clone = scope.clone();
            let filtered = run_db(db_ref, move |d| {
                let aliases = Registry::aliases(d)?;
                Ok(filter_servers_for_scope(&servers, &scope_clone, &aliases))
            })
            .await
            .unwrap_or_default();
            bundle.servers = Some(filtered);
        }
        bundle
    }

    pub async fn publish_if_changed(
        &self,
        db: Option<&Arc<DeskDb>>,
        realtime: &Batch4State,
    ) -> bool {
        let sampled = self.sample_internal(db).await;
        let last_good = self.last_good_servers.lock().ok().and_then(|g| g.clone());
        let servers_to_emit = match self.last_emitted.lock() {
            Ok(mut guard) => {
                let decision = decide_publish_servers(
                    guard.as_ref(),
                    &sampled.bundle.host_resources,
                    sampled.probed_servers.as_deref(),
                    last_good.as_deref(),
                );
                let Some((next_fp, emit_servers)) = decision else {
                    return false;
                };
                *guard = Some(next_fp);
                emit_servers
            }
            Err(_) => return false,
        };
        let payload = HostResourcesChangedPayload {
            host_resources: sampled.bundle.host_resources,
            servers: servers_to_emit,
        };
        let value = serde_json::to_value(&payload).unwrap_or_else(|_| json!({}));
        realtime.publish_ephemeral_event("host.resources.changed", None, None, value);
        true
    }
}

pub fn spawn_host_resources_watcher(
    monitor: Arc<HostResourcesMonitor>,
    db: Option<Arc<DeskDb>>,
    realtime: Arc<Batch4State>,
    mut shutdown_rx: watch::Receiver<bool>,
) {
    let notify = monitor.notify_handle();
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(POLL_INTERVAL);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        ticker.tick().await;
        loop {
            if *shutdown_rx.borrow() {
                break;
            }
            if realtime.ephemeral_receiver_count() > 0 {
                monitor.publish_if_changed(db.as_ref(), &realtime).await;
            }
            tokio::select! {
                _ = ticker.tick() => {}
                _ = notify.notified() => {}
                changed = shutdown_rx.changed() => {
                    if changed.is_err() || *shutdown_rx.borrow() {
                        break;
                    }
                }
            }
        }
    });
}

pub fn compute_cpu_busy_ratio(load_avg_1m: Option<f64>, cpu_cores: u32) -> Option<f64> {
    let load = load_avg_1m?;
    if cpu_cores == 0 || !load.is_finite() || load < 0.0 {
        return None;
    }
    Some((load / f64::from(cpu_cores)).clamp(0.0, 1.0))
}

pub fn compute_cpu_overloaded(
    load_avg_1m: Option<f64>,
    cpu_cores: u32,
    cpu_busy_ratio: Option<f64>,
) -> bool {
    let ratio_high = cpu_busy_ratio.is_some_and(|r| r >= CPU_OVERLOAD_RATIO);
    let load_high =
        cpu_cores > 0 && load_avg_1m.is_some_and(|l| l.is_finite() && l >= f64::from(cpu_cores));
    ratio_high || load_high
}

pub fn compute_pressure_kind(
    overloaded: bool,
    memory_total_bytes: Option<u64>,
    memory_used_bytes: Option<u64>,
    disk_low: bool,
) -> Option<HostPressureKind> {
    if overloaded {
        return Some(HostPressureKind::Cpu);
    }
    let memory_high = match (memory_total_bytes, memory_used_bytes) {
        (Some(total), Some(used)) if total > 0 => {
            (used as f64) / (total as f64) >= MEMORY_PRESSURE_RATIO
        }
        _ => false,
    };
    if memory_high {
        return Some(HostPressureKind::Memory);
    }
    if disk_low {
        return Some(HostPressureKind::Disk);
    }
    None
}

pub fn sort_servers(servers: &mut [HostLocalServer]) {
    servers.sort_by(|a, b| {
        a.source
            .sort_rank()
            .cmp(&b.source.sort_rank())
            .then_with(|| a.port.cmp(&b.port))
            .then_with(|| a.label.cmp(&b.label))
    });
}

pub fn filter_servers_for_scope(
    servers: &[HostLocalServer],
    scope: &RecallProjectScope,
    aliases: &Registry,
) -> Vec<HostLocalServer> {
    if !scope.is_restricted() {
        return servers.to_vec();
    }
    servers
        .iter()
        .filter(|srv| {
            srv.source == HostServerSource::Project
                && srv
                    .project_id
                    .as_deref()
                    .is_some_and(|pid| scope.allows(Some(pid), aliases))
        })
        .cloned()
        .collect()
}

pub fn filter_host_resources_payload_value(
    payload: &mut Value,
    scope: &RecallProjectScope,
    aliases: &Registry,
) {
    if !scope.is_restricted() {
        return;
    }
    let Some(obj) = payload.as_object_mut() else {
        return;
    };
    match obj.get_mut("servers") {
        None => {}
        Some(Value::Array(items)) => {
            items.retain(|entry| {
                let is_project = entry.get("source").and_then(Value::as_str) == Some("project");
                let project_id = entry
                    .get("projectId")
                    .and_then(Value::as_str)
                    .filter(|id| !id.trim().is_empty());
                is_project && project_id.is_some_and(|pid| scope.allows(Some(pid), aliases))
            });
        }
        Some(_) => {
            obj.insert("servers".to_string(), Value::Array(Vec::new()));
        }
    }
}

fn fallback_snapshot(waiting_tasks_count: u32) -> HostResourcesSnapshot {
    let cpu_cores = std::thread::available_parallelism()
        .map(|n| u32::try_from(n.get()).unwrap_or(1))
        .unwrap_or(1);
    HostResourcesSnapshot {
        host_name: cached_host_name(),
        cpu_cores,
        load_avg_1m: None,
        cpu_busy_ratio: None,
        overloaded: false,
        pressure_kind: None,
        memory_total_bytes: None,
        memory_used_bytes: None,
        disk_total_bytes: None,
        disk_free_bytes: None,
        disk_low: false,
        waiting_tasks_count,
        sampled_at: chrono::Utc::now().to_rfc3339(),
    }
}

fn probe_host_resources(
    disk_guard: &DiskGuard,
    data_dir: &Path,
    waiting_tasks_count: u32,
) -> HostResourcesSnapshot {
    let cpu_cores = std::thread::available_parallelism()
        .map(|n| u32::try_from(n.get()).unwrap_or(1))
        .unwrap_or(1);
    let load_avg_1m = probe_load_avg_1m();
    let cpu_busy_ratio = compute_cpu_busy_ratio(load_avg_1m, cpu_cores);
    let overloaded = compute_cpu_overloaded(load_avg_1m, cpu_cores, cpu_busy_ratio);
    let (memory_total_bytes, memory_used_bytes) = probe_memory_bytes();
    let disk_total_bytes = probe_df_total_bytes(data_dir).ok();
    let disk_free_bytes = disk_guard.available_bytes(data_dir).ok();
    let disk_low = disk_free_bytes.is_some_and(|free| free < MIN_FREE_DISK_BYTES);
    let pressure_kind =
        compute_pressure_kind(overloaded, memory_total_bytes, memory_used_bytes, disk_low);
    HostResourcesSnapshot {
        host_name: cached_host_name(),
        cpu_cores,
        load_avg_1m,
        cpu_busy_ratio,
        overloaded,
        pressure_kind,
        memory_total_bytes,
        memory_used_bytes,
        disk_total_bytes,
        disk_free_bytes,
        disk_low,
        waiting_tasks_count,
        sampled_at: chrono::Utc::now().to_rfc3339(),
    }
}

fn run_scrubbed_output(program: &str, args: &[&str]) -> Option<String> {
    run_scrubbed_output_with_policy(program, args, false)
}

fn run_scrubbed_output_with_policy(
    program: &str,
    args: &[&str],
    allow_exit_one_with_stdout: bool,
) -> Option<String> {
    let mut cmd = Command::new(program);
    crate::vault::scrub_std_command_env(&mut cmd);
    let mut child = cmd
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    let mut stdout_pipe = child.stdout.take()?;
    let mut stderr_pipe = child.stderr.take();
    let stdout_thread = std::thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = stdout_pipe.read_to_end(&mut buf);
        buf
    });
    let stderr_thread = std::thread::spawn(move || {
        if let Some(mut pipe) = stderr_pipe.take() {
            let mut buf = Vec::new();
            let _ = pipe.read_to_end(&mut buf);
        }
    });
    let deadline = Instant::now() + SUBPROCESS_TIMEOUT;
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if Instant::now() >= deadline {
                    let _ = child.kill();
                    let _ = child.wait();
                    let _ = stdout_thread.join();
                    let _ = stderr_thread.join();
                    return None;
                }
                std::thread::sleep(SUBPROCESS_POLL_INTERVAL);
            }
            Err(_) => {
                let _ = child.kill();
                let _ = child.wait();
                let _ = stdout_thread.join();
                let _ = stderr_thread.join();
                return None;
            }
        }
    };
    let stdout_bytes = stdout_thread.join().ok()?;
    let _ = stderr_thread.join();
    let stdout = String::from_utf8_lossy(&stdout_bytes).into_owned();
    if status.success()
        || (allow_exit_one_with_stdout && status.code() == Some(1) && !stdout.is_empty())
    {
        return Some(stdout);
    }
    None
}

fn cached_host_name() -> Option<String> {
    static HOST_NAME: OnceLock<Option<String>> = OnceLock::new();
    HOST_NAME.get_or_init(probe_host_name).clone()
}

fn probe_host_name() -> Option<String> {
    #[cfg(target_os = "macos")]
    {
        if let Some(name) = run_scrubbed_output("/usr/sbin/scutil", &["--get", "ComputerName"]) {
            let trimmed = name.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    #[cfg(target_os = "linux")]
    {
        if let Ok(raw) = std::fs::read_to_string("/proc/sys/kernel/hostname") {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    run_scrubbed_output("hostname", &[])
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

fn probe_load_avg_1m() -> Option<f64> {
    #[cfg(target_os = "macos")]
    {
        let out = run_scrubbed_output("/usr/sbin/sysctl", &["-n", "vm.loadavg"])?;
        parse_macos_vm_loadavg(&out)
    }
    #[cfg(target_os = "linux")]
    {
        let contents = std::fs::read_to_string("/proc/loadavg").ok()?;
        parse_linux_loadavg(&contents)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        None
    }
}

pub fn parse_macos_vm_loadavg(output: &str) -> Option<f64> {
    let inner = output
        .trim()
        .trim_start_matches('{')
        .trim_end_matches('}')
        .trim();
    let first = inner.split_whitespace().next()?;
    let value = first.parse::<f64>().ok()?;
    value.is_finite().then_some(value)
}

pub fn parse_linux_loadavg(contents: &str) -> Option<f64> {
    let first = contents.split_whitespace().next()?;
    let value = first.parse::<f64>().ok()?;
    value.is_finite().then_some(value)
}

fn probe_memory_bytes() -> (Option<u64>, Option<u64>) {
    #[cfg(target_os = "macos")]
    {
        let total = run_scrubbed_output("/usr/sbin/sysctl", &["-n", "hw.memsize"])
            .and_then(|s| s.trim().parse::<u64>().ok());
        let used = match (total, run_scrubbed_output("/usr/bin/vm_stat", &[])) {
            (Some(t), Some(vs)) => parse_macos_vm_stat(&vs, t),
            _ => None,
        };
        (total, used)
    }
    #[cfg(target_os = "linux")]
    {
        match std::fs::read_to_string("/proc/meminfo") {
            Ok(raw) => parse_linux_meminfo(&raw),
            Err(_) => (None, None),
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        (None, None)
    }
}

pub fn parse_macos_vm_stat(stdout: &str, total_bytes: u64) -> Option<u64> {
    let mut page_size: u64 = 4096;
    let mut free_pages: u64 = 0;
    let mut speculative_pages: u64 = 0;
    let mut inactive_pages: u64 = 0;
    let mut saw_page = false;
    for line in stdout.lines() {
        if let Some(rest) = line.split("page size of ").nth(1)
            && let Some(num) = rest.split_whitespace().next()
            && let Ok(parsed) = num.parse::<u64>()
            && parsed > 0
        {
            page_size = parsed;
            continue;
        }
        let Some((key, raw_val)) = line.split_once(':') else {
            continue;
        };
        let digits = raw_val.trim().trim_end_matches('.');
        let Ok(pages) = digits.parse::<u64>() else {
            continue;
        };
        match key.trim() {
            "Pages free" => {
                free_pages = pages;
                saw_page = true;
            }
            "Pages speculative" => {
                speculative_pages = pages;
                saw_page = true;
            }
            "Pages inactive" => {
                inactive_pages = pages;
                saw_page = true;
            }
            _ => {}
        }
    }
    if !saw_page {
        return None;
    }
    let available = free_pages
        .saturating_add(speculative_pages)
        .saturating_add(inactive_pages)
        .saturating_mul(page_size);
    Some(total_bytes.saturating_sub(available))
}

pub fn parse_linux_meminfo(contents: &str) -> (Option<u64>, Option<u64>) {
    let mut total_kb = None;
    let mut available_kb = None;
    for line in contents.lines() {
        if let Some(rest) = line.strip_prefix("MemTotal:") {
            total_kb = rest
                .split_whitespace()
                .next()
                .and_then(|n| n.parse::<u64>().ok());
        } else if let Some(rest) = line.strip_prefix("MemAvailable:") {
            available_kb = rest
                .split_whitespace()
                .next()
                .and_then(|n| n.parse::<u64>().ok());
        }
    }
    let total = total_kb.map(|kb| kb.saturating_mul(1024));
    let used = match (total_kb, available_kb) {
        (Some(t), Some(a)) => Some(t.saturating_sub(a).saturating_mul(1024)),
        _ => None,
    };
    (total, used)
}

pub fn parse_df_pk_total_bytes(stdout: &str) -> Result<u64, String> {
    let data_line = stdout
        .lines()
        .skip(1)
        .find(|line| !line.trim().is_empty())
        .ok_or_else(|| "df output missing data line".to_string())?;
    let cols: Vec<&str> = data_line.split_whitespace().collect();
    if cols.len() < 4 {
        return Err(format!("unexpected df output: {data_line}"));
    }
    let total_kb = cols[1]
        .parse::<u64>()
        .map_err(|err| format!("failed to parse df total KiB '{}': {err}", cols[1]))?;
    Ok(total_kb.saturating_mul(1024))
}

fn probe_df_total_bytes(dir: &Path) -> Result<u64, String> {
    let target = if dir.exists() {
        dir
    } else {
        dir.parent().unwrap_or_else(|| Path::new("/"))
    };
    let out = run_scrubbed_output("df", &["-Pk", "--", &target.to_string_lossy()])
        .ok_or_else(|| "df failed".to_string())?;
    parse_df_pk_total_bytes(&out)
}

fn filter_listener_pairs(
    listeners: Vec<(u32, u16)>,
    own_port: u16,
    own_pid: u32,
) -> Vec<(u32, u16)> {
    let mut seen_ports = HashSet::new();
    listeners
        .into_iter()
        .filter(|(pid, port)| *pid != own_pid && *port != 0 && *port != own_port)
        .filter(|(_, port)| seen_ports.insert(*port))
        .collect()
}

fn probe_local_servers(
    own_port: u16,
    own_pid: u32,
    projects: &[(String, String, String)],
) -> Option<Vec<HostLocalServer>> {
    let listeners = probe_listening_pid_ports()?;
    if listeners.is_empty() {
        return Some(Vec::new());
    }
    let deduped = filter_listener_pairs(listeners, own_port, own_pid);
    if deduped.is_empty() {
        return Some(Vec::new());
    }
    let pids: Vec<u32> = {
        let mut set = HashSet::new();
        deduped
            .iter()
            .filter_map(|(pid, _)| set.insert(*pid).then_some(*pid))
            .collect()
    };
    let cwds = probe_pid_cwds(&pids)?;
    let comms = probe_pid_commands(&pids)?;
    let mut sorted_projects = projects.to_vec();
    sorted_projects.sort_by_key(|a| std::cmp::Reverse(a.2.len()));

    let mut out = Vec::with_capacity(deduped.len());
    for (pid, port) in deduped {
        let cwd = cwds.get(&pid).map(String::as_str);
        let (comm, args) = comms
            .get(&pid)
            .map(|(c, a)| (c.as_str(), a.as_str()))
            .unwrap_or(("", ""));
        if let Some(srv) = classify_listener(port, cwd, comm, args, &sorted_projects) {
            out.push(srv);
        }
    }
    sort_servers(&mut out);
    Some(out)
}

fn probe_listening_pid_ports() -> Option<Vec<(u32, u16)>> {
    #[cfg(target_os = "macos")]
    {
        run_scrubbed_output_with_policy(
            "/usr/sbin/lsof",
            &["-nP", "-iTCP", "-sTCP:LISTEN", "-F", "pn"],
            true,
        )
        .map(|out| parse_lsof_listeners(&out))
    }
    #[cfg(target_os = "linux")]
    {
        run_scrubbed_output("ss", &["-ltnpH"]).map(|out| parse_ss_listeners(&out))
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        Some(Vec::new())
    }
}

pub fn parse_lsof_listeners(stdout: &str) -> Vec<(u32, u16)> {
    let mut current_pid: Option<u32> = None;
    let mut results = Vec::new();
    for line in stdout.lines() {
        if let Some(rest) = line.strip_prefix('p') {
            current_pid = rest.trim().parse::<u32>().ok();
        } else if let Some(rest) = line.strip_prefix('n')
            && let Some(pid) = current_pid
            && let Some(port) = extract_local_port(rest.trim())
        {
            results.push((pid, port));
        }
    }
    results
}

pub fn parse_ss_listeners(stdout: &str) -> Vec<(u32, u16)> {
    let mut results = Vec::new();
    for line in stdout.lines() {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() < 4 {
            continue;
        }
        let Some(port) = extract_local_port(cols[3]) else {
            continue;
        };
        let pid = cols
            .iter()
            .skip(4)
            .find_map(|c| c.split("pid=").nth(1))
            .and_then(|rest| rest.split(|ch: char| !ch.is_ascii_digit()).next())
            .and_then(|digits| digits.parse::<u32>().ok());
        if let Some(pid) = pid {
            results.push((pid, port));
        }
    }
    results
}

fn extract_local_port(endpoint: &str) -> Option<u16> {
    let cleaned = endpoint.split_whitespace().next()?;
    let port_str = cleaned.rsplit(':').next()?;
    if port_str == "*" {
        return None;
    }
    port_str.parse::<u16>().ok().filter(|p| *p > 0)
}

fn probe_pid_cwds(pids: &[u32]) -> Option<HashMap<u32, String>> {
    if pids.is_empty() {
        return Some(HashMap::new());
    }
    #[cfg(target_os = "macos")]
    {
        let joined = pids
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(",");
        run_scrubbed_output_with_policy(
            "/usr/sbin/lsof",
            &["-a", "-d", "cwd", "-F", "pn", "-p", &joined],
            true,
        )
        .map(|out| parse_lsof_cwds(&out))
    }
    #[cfg(target_os = "linux")]
    {
        if !Path::new("/proc").is_dir() {
            return None;
        }
        let mut map = HashMap::new();
        for pid in pids {
            if let Ok(path) = std::fs::read_link(format!("/proc/{pid}/cwd")) {
                map.insert(*pid, path.to_string_lossy().into_owned());
            }
        }
        Some(map)
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        Some(HashMap::new())
    }
}

pub fn parse_lsof_cwds(stdout: &str) -> HashMap<u32, String> {
    let mut current_pid: Option<u32> = None;
    let mut map = HashMap::new();
    for line in stdout.lines() {
        if let Some(rest) = line.strip_prefix('p') {
            current_pid = rest.trim().parse::<u32>().ok();
        } else if let Some(rest) = line.strip_prefix('n')
            && let Some(pid) = current_pid
        {
            let trimmed = rest.trim();
            if !trimmed.is_empty() {
                map.insert(pid, trimmed.to_string());
            }
        }
    }
    map
}

pub fn parse_proc_exe_basename(path: &Path) -> Option<String> {
    let file_name = path.file_name()?.to_str()?.trim();
    let without_deleted = file_name
        .strip_suffix(" (deleted)")
        .unwrap_or(file_name)
        .trim();
    (!without_deleted.is_empty()).then(|| without_deleted.to_string())
}

fn is_known_server_binary(raw: &str) -> bool {
    let lower = normalize_process_name(raw).to_ascii_lowercase();
    is_known_host_binary(&lower) || is_agent_binary(&lower)
}

pub fn resolve_pid_identity(proc_exe: Option<&Path>, ucomm: Option<&str>) -> Option<String> {
    let exe_name = proc_exe.and_then(parse_proc_exe_basename);
    if let Some(ref exe) = exe_name
        && is_known_server_binary(exe)
    {
        return Some(exe.clone());
    }
    let ucomm_norm = ucomm.map(normalize_process_name).filter(|s| !s.is_empty());
    if let Some(comm) = ucomm_norm
        && is_known_server_binary(comm)
    {
        return Some(comm.to_string());
    }
    exe_name.or_else(|| ucomm_norm.map(str::to_string))
}

fn probe_pid_commands(pids: &[u32]) -> Option<HashMap<u32, (String, String)>> {
    if pids.is_empty() {
        return Some(HashMap::new());
    }
    #[cfg(target_os = "macos")]
    {
        let joined = pids
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let ucomm_out = run_scrubbed_output("ps", &["-o", "pid=,ucomm=", "-p", &joined])?;
        let args_out = run_scrubbed_output("ps", &["-o", "pid=,args=", "-p", &joined])?;
        let ucomms = parse_ps_comms(&ucomm_out);
        let args = parse_ps_args(&args_out);
        Some(merge_ps_maps(&ucomms, &args))
    }
    #[cfg(target_os = "linux")]
    {
        let mut exe_paths: HashMap<u32, Option<PathBuf>> = HashMap::new();
        let mut identities = HashMap::new();
        let mut need_ucomm_pids = Vec::new();
        for &pid in pids {
            let exe = std::fs::read_link(format!("/proc/{pid}/exe")).ok();
            let exe_name = exe.as_deref().and_then(parse_proc_exe_basename);
            match exe_name {
                Some(name) if is_known_server_binary(&name) => {
                    identities.insert(pid, name);
                }
                _ => {
                    exe_paths.insert(pid, exe);
                    need_ucomm_pids.push(pid);
                }
            }
        }
        if !need_ucomm_pids.is_empty() {
            let ucomm_joined = need_ucomm_pids
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(",");
            let ucomms = run_scrubbed_output("ps", &["-o", "pid=,ucomm=", "-p", &ucomm_joined])
                .map(|out| parse_ps_comms(&out))
                .unwrap_or_default();
            for pid in need_ucomm_pids {
                let exe = exe_paths.get(&pid).and_then(Option::as_deref);
                let ucomm = ucomms.get(&pid).map(String::as_str);
                if let Some(identity) = resolve_pid_identity(exe, ucomm) {
                    identities.insert(pid, identity);
                }
            }
        }
        let joined = pids
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(",");
        let args_out = run_scrubbed_output("ps", &["-o", "pid=,args=", "-p", &joined])?;
        let args = parse_ps_args(&args_out);
        Some(merge_ps_maps(&identities, &args))
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        Some(HashMap::new())
    }
}

pub fn merge_ps_maps(
    comms: &HashMap<u32, String>,
    args: &HashMap<u32, String>,
) -> HashMap<u32, (String, String)> {
    let mut map = HashMap::new();
    for (pid, comm) in comms {
        let arg = args.get(pid).cloned().unwrap_or_default();
        map.insert(*pid, (comm.clone(), arg));
    }
    for (pid, arg) in args {
        map.entry(*pid)
            .or_insert_with(|| (String::new(), arg.clone()));
    }
    map
}

pub fn parse_ps_args(stdout: &str) -> HashMap<u32, String> {
    let mut map = HashMap::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.splitn(2, char::is_whitespace);
        let Some(pid_str) = parts.next() else {
            continue;
        };
        let Ok(pid) = pid_str.parse::<u32>() else {
            continue;
        };
        let args = parts.next().unwrap_or("").trim().to_string();
        map.insert(pid, args);
    }
    map
}

pub fn parse_ps_comms(stdout: &str) -> HashMap<u32, String> {
    let mut map = HashMap::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.splitn(2, char::is_whitespace);
        let Some(pid_str) = parts.next() else {
            continue;
        };
        let Ok(pid) = pid_str.parse::<u32>() else {
            continue;
        };
        let comm = parts.next().unwrap_or("").trim().to_string();
        if !comm.is_empty() {
            map.insert(pid, comm);
        }
    }
    map
}

fn path_matches_project(candidate: &str, project_path: &str) -> bool {
    let cand = candidate.trim().trim_end_matches('/');
    let proj = project_path.trim().trim_end_matches('/');
    if cand.is_empty() || proj.is_empty() {
        return false;
    }
    cand == proj
        || cand
            .strip_prefix(proj)
            .is_some_and(|rest| rest.starts_with('/'))
}

fn normalize_process_name(raw: &str) -> &str {
    let trimmed = raw.trim();
    let base = Path::new(trimmed)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(trimmed)
        .trim();
    let without_deleted = base.strip_suffix(" (deleted)").unwrap_or(base).trim();
    let without_paren = without_deleted
        .split_once(" (")
        .map(|(head, _)| head.trim())
        .unwrap_or(without_deleted);
    if let Some((head, _)) = without_paren.split_once(':') {
        let h = head.trim();
        if !h.is_empty() {
            return h;
        }
    }
    without_paren.trim_end_matches(':').trim()
}

fn resolve_effective_executable<'a>(comm: &'a str, args: &'a str) -> &'a str {
    let comm_name = normalize_process_name(comm);
    let first_arg = args.split_whitespace().next().unwrap_or("");
    let arg_name = if first_arg.is_empty() {
        ""
    } else {
        normalize_process_name(first_arg)
    };
    if comm_name.is_empty() {
        return arg_name;
    }
    if comm_name.len() == 15
        && !comm_name.contains(' ')
        && !arg_name.is_empty()
        && arg_name.len() > comm_name.len()
        && arg_name.starts_with(comm_name)
    {
        return arg_name;
    }
    comm_name
}

fn executable_basename(raw: &str) -> &str {
    normalize_process_name(raw)
}

fn token_path_candidates(token: &str) -> impl Iterator<Item = &str> {
    let trimmed = token.trim();
    let flag_value = trimmed.split_once('=').map(|(_, v)| v.trim());
    std::iter::once(trimmed).chain(flag_value)
}

fn match_project_by_cwd<'a>(
    cwd: &str,
    projects: &'a [(String, String, String)],
) -> Option<&'a (String, String, String)> {
    projects
        .iter()
        .filter(|(_, _, path)| path_matches_project(cwd, path))
        .max_by_key(|(_, _, path)| path.trim().trim_end_matches('/').len())
}

fn match_project_by_args<'a>(
    args: &str,
    projects: &'a [(String, String, String)],
) -> Option<&'a (String, String, String)> {
    let mut best: Option<&(String, String, String)> = None;
    let mut best_len = 0usize;
    for token in args.split_whitespace() {
        for candidate in token_path_candidates(token) {
            if !candidate.starts_with('/') {
                continue;
            }
            for project in projects {
                let norm_len = project.2.trim().trim_end_matches('/').len();
                if norm_len > best_len && path_matches_project(candidate, &project.2) {
                    best = Some(project);
                    best_len = norm_len;
                }
            }
        }
    }
    best
}

fn is_python_binary(lower_base: &str) -> bool {
    lower_base == "python"
        || lower_base
            .strip_prefix("python3")
            .is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

fn is_agent_binary(lower_base: &str) -> bool {
    matches!(
        lower_base,
        "sccache" | "af-desk" | "af-desk-server" | "agentflow" | "agentflow-desk"
    )
}

fn is_known_host_binary(lower_base: &str) -> bool {
    is_python_binary(lower_base)
        || matches!(
            lower_base,
            "node"
                | "nodejs"
                | "vite"
                | "next"
                | "next-server"
                | "bun"
                | "deno"
                | "uvicorn"
                | "gunicorn"
                | "postgres"
                | "postgresql"
                | "postmaster"
                | "redis"
                | "redis-server"
                | "mysql"
                | "mysqld"
                | "mongo"
                | "mongod"
                | "nginx"
                | "caddy"
                | "cargo"
                | "ruby"
                | "rails"
                | "go"
                | "java"
                | "docker"
                | "docker-proxy"
        )
}

fn arg_script_hint(args: &str) -> Option<&'static str> {
    for (idx, token) in args.split_whitespace().enumerate() {
        if idx == 0 && token.starts_with('/') {
            continue;
        }
        let lower = executable_basename(token).to_ascii_lowercase();
        match lower.as_str() {
            "vite" | "vite.js" => return Some("Vite"),
            "next" | "next-server" => return Some("Next.js"),
            "uvicorn" => return Some("uvicorn"),
            "gunicorn" => return Some("gunicorn"),
            "rails" => return Some("Rails"),
            _ => {}
        }
    }
    None
}

fn sanitized_process_label(comm: &str, args: &str) -> String {
    let raw = executable_basename(comm);
    let lower_base = raw.to_ascii_lowercase();
    if matches!(
        lower_base.as_str(),
        "postgres" | "postgresql" | "postmaster"
    ) {
        return "PostgreSQL".to_string();
    }
    if matches!(lower_base.as_str(), "redis" | "redis-server") {
        return "Redis".to_string();
    }
    if matches!(lower_base.as_str(), "mysql" | "mysqld") {
        return "MySQL".to_string();
    }
    if matches!(lower_base.as_str(), "next" | "next-server") {
        return "Next.js".to_string();
    }
    if lower_base == "nginx" {
        return "nginx".to_string();
    }
    if lower_base == "sccache" {
        return "sccache".to_string();
    }
    if let Some(hint) = arg_script_hint(args) {
        return hint.to_string();
    }
    if matches!(lower_base.as_str(), "node" | "nodejs") {
        return "Node".to_string();
    }
    if !raw.is_empty() {
        return raw.to_string();
    }
    "localhost".to_string()
}

pub fn classify_listener(
    port: u16,
    cwd: Option<&str>,
    comm: &str,
    args: &str,
    projects: &[(String, String, String)],
) -> Option<HostLocalServer> {
    if port == 0 {
        return None;
    }
    let host = "localhost".to_string();
    let url = format!("http://localhost:{port}");

    let matched_project = match cwd.map(str::trim).filter(|c| !c.is_empty()) {
        Some(dir) => match_project_by_cwd(dir, projects),
        None => match_project_by_args(args, projects),
    };
    if let Some((project_id, project_name, _)) = matched_project {
        let label = if project_name.trim().is_empty() {
            project_id.clone()
        } else {
            project_name.trim().to_string()
        };
        return Some(HostLocalServer {
            port,
            host,
            url,
            label,
            source: HostServerSource::Project,
            project_id: Some(project_id.clone()),
        });
    }

    let effective_base = resolve_effective_executable(comm, args);
    let lower_base = effective_base.to_ascii_lowercase();
    if is_agent_binary(&lower_base) {
        return Some(HostLocalServer {
            port,
            host,
            url,
            label: sanitized_process_label(effective_base, args),
            source: HostServerSource::Agent,
            project_id: None,
        });
    }

    if !is_known_host_binary(&lower_base) {
        return None;
    }

    Some(HostLocalServer {
        port,
        host,
        url,
        label: sanitized_process_label(effective_base, args),
        source: HostServerSource::Host,
        project_id: None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pressure_priority_prefers_cpu_then_memory_then_disk() {
        assert_eq!(
            compute_pressure_kind(true, Some(100), Some(99), true),
            Some(HostPressureKind::Cpu)
        );
        assert_eq!(
            compute_pressure_kind(false, Some(100), Some(90), true),
            Some(HostPressureKind::Memory)
        );
        assert_eq!(
            compute_pressure_kind(false, Some(100), Some(89), true),
            Some(HostPressureKind::Disk)
        );
        assert_eq!(
            compute_pressure_kind(false, Some(100), Some(50), false),
            None
        );
        assert_eq!(compute_cpu_busy_ratio(Some(22.6), 12), Some(1.0));
        assert!(compute_cpu_overloaded(Some(10.2), 12, Some(0.85)));
        assert!(!compute_cpu_overloaded(Some(3.1), 12, Some(3.1 / 12.0)));
    }

    #[test]
    fn parsers_handle_macos_and_linux_outputs() {
        assert_eq!(parse_macos_vm_loadavg("{ 3.12 2.85 2.40 }\n"), Some(3.12));
        assert_eq!(
            parse_linux_loadavg("1.75 1.20 0.90 2/400 1234\n"),
            Some(1.75)
        );
        let vm_stat = "Mach Virtual Memory Statistics: (page size of 16384 bytes)\nPages free: 100.\nPages inactive: 200.\nPages speculative: 100.\n";
        assert_eq!(
            parse_macos_vm_stat(vm_stat, 16 * 1024 * 1024),
            Some(16 * 1024 * 1024 - 400 * 16384)
        );
        let meminfo = "MemTotal:       16384000 kB\nMemFree:         2000000 kB\nMemAvailable:    4096000 kB\n";
        assert_eq!(
            parse_linux_meminfo(meminfo),
            (
                Some(16_384_000 * 1024),
                Some((16_384_000 - 4_096_000) * 1024)
            )
        );
        assert_eq!(
            parse_df_pk_total_bytes(
                "Filesystem 1024-blocks Used Available Capacity Mounted on\n/dev/disk3s5 971298980 579788276 351179804 63% /System/Volumes/Data\n"
            )
            .expect("df total"),
            971_298_980 * 1024
        );
        assert_eq!(
            parse_lsof_listeners("p123\nn127.0.0.1:5173\nn*:3000\np456\nn[::1]:4226\n"),
            vec![(123, 5173), (123, 3000), (456, 4226)]
        );
        assert_eq!(
            parse_ss_listeners(
                "LISTEN 0 128 127.0.0.1:5173 0.0.0.0:* users:((\"node\",pid=77,fd=12))\n"
            ),
            vec![(77, 5173)]
        );
    }

    #[test]
    fn classify_sort_and_mobile_scope_filter_servers() {
        let projects = vec![
            (
                "prj_a".to_string(),
                "Alpha".to_string(),
                "/work/alpha".to_string(),
            ),
            (
                "prj_b".to_string(),
                "Beta".to_string(),
                "/work/beta".to_string(),
            ),
        ];
        let mut servers = vec![
            classify_listener(
                5432,
                Some("/var"),
                "postgres",
                "postgres -D /var",
                &projects,
            )
            .expect("postgres"),
            classify_listener(
                4226,
                Some("/tmp"),
                "sccache",
                "sccache --start-server",
                &projects,
            )
            .expect("sccache"),
            classify_listener(5174, Some("/work/beta/web"), "node", "vite", &projects)
                .expect("beta"),
            classify_listener(5173, Some("/work/alpha/web"), "node", "vite", &projects)
                .expect("alpha"),
        ];
        sort_servers(&mut servers);
        let ordered: Vec<(u16, HostServerSource)> =
            servers.iter().map(|s| (s.port, s.source)).collect();
        assert_eq!(
            ordered,
            vec![
                (5173, HostServerSource::Project),
                (5174, HostServerSource::Project),
                (4226, HostServerSource::Agent),
                (5432, HostServerSource::Host),
            ]
        );
        assert!(!servers[0].label.contains('/'));

        assert!(
            classify_listener(
                7777,
                Some("/Applications"),
                "Google Drive",
                "/Applications/Google Drive.app/Contents/MacOS/Google Drive --helper",
                &projects,
            )
            .is_none()
        );
        let go_srv = classify_listener(8088, Some("/tmp"), "go", "go run .", &projects)
            .expect("exact go binary");
        assert_eq!(go_srv.source, HostServerSource::Host);
        assert_eq!(go_srv.label, "go");

        let boundary_projects = vec![
            (
                "prj_a".to_string(),
                "AppA".to_string(),
                "/work/a".to_string(),
            ),
            (
                "prj_app".to_string(),
                "App".to_string(),
                "/work/app".to_string(),
            ),
            (
                "prj_longer_b".to_string(),
                "LongerB".to_string(),
                "/work/longer-b".to_string(),
            ),
        ];
        assert!(
            classify_listener(
                3001,
                Some("/work/app-admin"),
                "node",
                "node server.js",
                &boundary_projects,
            )
            .is_some_and(|s| s.source == HostServerSource::Host)
        );
        assert!(
            classify_listener(
                3002,
                Some("/secret"),
                "node",
                "node --config=/work/app/config.json",
                &boundary_projects,
            )
            .is_some_and(|s| s.source == HostServerSource::Host)
        );
        let cwd_wins = classify_listener(
            3003,
            Some("/work/a"),
            "node",
            "node /work/longer-b/c.json",
            &boundary_projects,
        )
        .expect("cwd wins over arg");
        assert_eq!(cwd_wins.source, HostServerSource::Project);
        assert_eq!(cwd_wins.project_id.as_deref(), Some("prj_a"));
        let arg_match = classify_listener(
            3004,
            None,
            "node",
            "node --root=/work/app/sub",
            &boundary_projects,
        )
        .expect("exact token arg match");
        assert_eq!(arg_match.project_id.as_deref(), Some("prj_app"));
        assert!(
            classify_listener(
                3005,
                None,
                "node",
                "node --root=/work/app-admin/sub",
                &boundary_projects,
            )
            .is_some_and(|s| s.source == HostServerSource::Host)
        );
        assert_eq!(
            filter_listener_pairs(
                vec![(42, 4317), (42, 5555), (99, 4317), (99, 5173)],
                4317,
                42
            ),
            vec![(99, 5173)]
        );
        let ps_ucomms_out = concat!(
            "301 redis-server\n",
            "302 redis-server\n",
            "303 nginx\n",
            "304 nginx\n",
            "305 MainThread\n",
            "306 node-MainThread\n",
            "307 node\n",
            "308 Google Drive\n",
            "309 Go Server\n",
            "310 Redis Insight\n",
            "311 node\n",
            "312 mysqld\n",
            "313 MainThread\n",
            "314 redis-server\n",
            "315 ruby\n",
            "316 ruby\n",
            "317 node\n",
        );
        let ps_args_out = concat!(
            "301 /opt/homebrew/opt/redis/bin/redis-server 127.0.0.1:6379\n",
            "302 redis-server *:6379\n",
            "303 nginx: master process /opt/homebrew/opt/nginx/bin/nginx -g daemon off;\n",
            "304 nginx: master process nginx -c /etc/nginx/nginx.conf\n",
            "305 node server.js\n",
            "306 /usr/bin/node server.js\n",
            "307 next-server (v15.1.0)\n",
            "308 /Applications/Google Drive.app/Contents/MacOS/Google Drive\n",
            "309 /Applications/Go Server.app/Contents/MacOS/Go Server\n",
            "310 /Applications/Redis Insight.app/Contents/MacOS/Redis Insight\n",
            "311 /Users/u/Library/Application Support/nvm/bin/node server.js\n",
            "312 /Users/u/Library/Application Support/mysql/bin/mysqld\n",
            "313 /Users/u/Projects (old)/bin/node server.js\n",
            "314 redis-server 127.0.0.1:6379\n",
            "315 ruby bin/rails server\n",
            "316 ruby server.rb\n",
            "317 /Users/u/next (old)/bin/node server.js\n",
        );
        let ucomms = parse_ps_comms(ps_ucomms_out);
        let proc_exes: HashMap<u32, &str> = HashMap::from([
            (305, "/usr/bin/node"),
            (306, "/usr/bin/node"),
            (313, "/Users/u/Projects (old)/bin/node"),
            (314, "/usr/bin/redis-check-rdb"),
            (315, "/usr/bin/ruby3.3"),
            (316, "/usr/bin/ruby3.3"),
            (317, "/Users/u/next (old)/bin/node"),
        ]);
        let mut identities = HashMap::new();
        for (&pid, ucomm) in &ucomms {
            let exe = proc_exes.get(&pid).map(|p| Path::new(*p));
            if let Some(identity) = resolve_pid_identity(exe, Some(ucomm)) {
                identities.insert(pid, identity);
            }
        }
        assert_eq!(
            parse_proc_exe_basename(Path::new("/usr/bin/node (deleted)")).as_deref(),
            Some("node")
        );
        assert_eq!(
            parse_proc_exe_basename(Path::new("/Users/u/Projects (old)/bin/node")).as_deref(),
            Some("node")
        );
        let merged = merge_ps_maps(&identities, &parse_ps_args(ps_args_out));
        let classify_pid = |pid: u32, port: u16| {
            let (comm, args) = merged.get(&pid).expect("pid entry");
            classify_listener(port, Some("/tmp"), comm, args, &projects)
        };
        let expected_cases = [
            (301, 6379, Some((HostServerSource::Host, "Redis"))),
            (302, 6380, Some((HostServerSource::Host, "Redis"))),
            (303, 8080, Some((HostServerSource::Host, "nginx"))),
            (304, 8081, Some((HostServerSource::Host, "nginx"))),
            (305, 3005, Some((HostServerSource::Host, "Node"))),
            (306, 3006, Some((HostServerSource::Host, "Node"))),
            (307, 3007, Some((HostServerSource::Host, "Next.js"))),
            (308, 7708, None),
            (309, 7709, None),
            (310, 7710, None),
            (311, 3011, Some((HostServerSource::Host, "Node"))),
            (312, 3306, Some((HostServerSource::Host, "MySQL"))),
            (313, 3013, Some((HostServerSource::Host, "Node"))),
            (314, 6381, Some((HostServerSource::Host, "Redis"))),
            (315, 3015, Some((HostServerSource::Host, "Rails"))),
            (316, 3016, Some((HostServerSource::Host, "ruby"))),
            (317, 3017, Some((HostServerSource::Host, "Node"))),
        ];
        for (pid, port, expected) in expected_cases {
            let actual = classify_pid(pid, port).map(|s| (s.source, s.label));
            let expected_owned = expected.map(|(src, lbl)| (src, lbl.to_string()));
            assert_eq!(actual, expected_owned, "pid={pid}");
        }

        let base_snap = fallback_snapshot(0);
        let mut busy_snap = base_snap.clone();
        busy_snap.overloaded = true;
        busy_snap.pressure_kind = Some(HostPressureKind::Cpu);
        let prior_servers = vec![HostLocalServer {
            port: 5173,
            host: "localhost".to_string(),
            url: "http://localhost:5173".to_string(),
            label: "Alpha".to_string(),
            source: HostServerSource::Project,
            project_id: Some("prj_a".to_string()),
        }];
        let (first_fp, first_emit) =
            decide_publish_servers(None, &base_snap, Some(&prior_servers), None)
                .expect("live probe emits first snapshot");
        assert_eq!(first_fp.servers.as_deref(), Some(prior_servers.as_slice()));
        assert_eq!(first_emit.as_deref(), Some(prior_servers.as_slice()));
        assert!(
            decide_publish_servers(Some(&first_fp), &base_snap, Some(&prior_servers), None)
                .is_none()
        );
        let (changed_fp, changed_emit) =
            decide_publish_servers(Some(&first_fp), &base_snap, Some(&[]), None)
                .expect("server list change emits");
        assert_eq!(changed_fp.servers.as_deref(), Some(&[][..]));
        assert_eq!(changed_emit.as_deref(), Some(&[][..]));

        assert!(
            decide_publish_servers(Some(&first_fp), &base_snap, None, Some(&prior_servers))
                .is_none()
        );
        let (next_fp, emitted_servers) =
            decide_publish_servers(Some(&first_fp), &busy_snap, None, Some(&prior_servers))
                .expect("pressure change emits prior servers when scan fails");
        assert_eq!(next_fp.servers.as_deref(), Some(prior_servers.as_slice()));
        assert_eq!(emitted_servers.as_deref(), Some(prior_servers.as_slice()));

        assert!(
            decide_publish_servers(None, &base_snap, None, None).is_none(),
            "initial idle with failed scan must not emit"
        );

        let (overload_fp, overload_emit) = decide_publish_servers(None, &busy_snap, None, None)
            .expect("initial overload with failed scan must emit without servers");
        assert_eq!(overload_fp.servers, None);
        assert_eq!(overload_emit, None);
        assert!(
            decide_publish_servers(Some(&overload_fp), &busy_snap, None, None).is_none(),
            "unchanged pressure with continued failed scan must not spam"
        );
        let (recovered_fp, recovered_emit) =
            decide_publish_servers(Some(&overload_fp), &base_snap, None, None)
                .expect("pressure recovery emits without servers");
        assert_eq!(recovered_fp.servers, None);
        assert_eq!(recovered_emit, None);
        let (confirmed_empty_fp, confirmed_empty_emit) =
            decide_publish_servers(Some(&overload_fp), &busy_snap, Some(&[]), None)
                .expect("first confirmed empty scan emits after unknown servers");
        assert_eq!(confirmed_empty_fp.servers.as_deref(), Some(&[][..]));
        assert_eq!(confirmed_empty_emit.as_deref(), Some(&[][..]));

        let omitted_wire = serde_json::to_value(HostResourcesChangedPayload {
            host_resources: busy_snap,
            servers: overload_emit,
        })
        .expect("omitted payload json");
        assert!(omitted_wire.get("servers").is_none());

        assert_eq!(
            parse_ps_args("  101 /usr/local/bin/node /work/app/server.js\n"),
            HashMap::from([(101, "/usr/local/bin/node /work/app/server.js".to_string())])
        );

        let mut payload = serde_json::to_value(HostResourcesChangedPayload {
            host_resources: fallback_snapshot(0),
            servers: Some(servers.clone()),
        })
        .expect("payload json");
        let db =
            af_desk_db::DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                .expect("db");
        let aliases = Registry::aliases(&db).expect("aliases");
        let scope = RecallProjectScope::from_allowed(Some(vec!["prj_a".to_string()]));
        let filtered = filter_servers_for_scope(&servers, &scope, &aliases);
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].project_id.as_deref(), Some("prj_a"));
        assert_eq!(filtered[0].source, HostServerSource::Project);

        filter_host_resources_payload_value(&mut payload, &scope, &aliases);
        let json_servers = payload["servers"].as_array().expect("servers array");
        assert_eq!(json_servers.len(), 1);
        assert_eq!(json_servers[0]["projectId"], "prj_a");

        let mut absent_payload = omitted_wire;
        filter_host_resources_payload_value(&mut absent_payload, &scope, &aliases);
        assert!(
            absent_payload.get("servers").is_none(),
            "restricted scope must not inject empty servers array when absent"
        );
        let mut malformed_payload = json!({ "servers": "invalid" });
        filter_host_resources_payload_value(&mut malformed_payload, &scope, &aliases);
        assert_eq!(malformed_payload["servers"], json!([]));
    }
}
