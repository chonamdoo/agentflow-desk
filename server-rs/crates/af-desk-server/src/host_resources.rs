use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU16, Ordering};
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

pub const HOST_RESOURCES_EVENT: &str = "host.resources.changed";
pub const CACHE_TTL: Duration = Duration::from_secs(4);
pub const POLL_INTERVAL: Duration = Duration::from_secs(5);
pub const CPU_OVERLOAD_RATIO: f64 = 0.85;
pub const MEMORY_PRESSURE_RATIO: f64 = 0.90;

#[derive(Debug, Clone, PartialEq)]
pub struct HostResourcesBundle {
    pub host_resources: HostResourcesSnapshot,
    pub servers: Vec<HostLocalServer>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MaterialFingerprint {
    pressure_kind: Option<HostPressureKind>,
    overloaded: bool,
    disk_low: bool,
    waiting_tasks_count: u32,
    servers: Vec<HostLocalServer>,
}

impl MaterialFingerprint {
    fn from_bundle(bundle: &HostResourcesBundle) -> Self {
        Self {
            pressure_kind: bundle.host_resources.pressure_kind,
            overloaded: bundle.host_resources.overloaded,
            disk_low: bundle.host_resources.disk_low,
            waiting_tasks_count: bundle.host_resources.waiting_tasks_count,
            servers: bundle.servers.clone(),
        }
    }
}

pub struct HostResourcesMonitor {
    disk_guard: Arc<DiskGuard>,
    data_dir: Mutex<Option<PathBuf>>,
    own_port: AtomicU16,
    cache: Mutex<Option<(Instant, HostResourcesBundle)>>,
    last_emitted: Mutex<Option<MaterialFingerprint>>,
    test_snapshot_override: Mutex<Option<HostResourcesSnapshot>>,
    test_servers_override: Mutex<Option<Vec<HostLocalServer>>>,
    notify: Arc<Notify>,
}

impl HostResourcesMonitor {
    pub fn new(disk_guard: Arc<DiskGuard>) -> Self {
        Self {
            disk_guard,
            data_dir: Mutex::new(None),
            own_port: AtomicU16::new(0),
            cache: Mutex::new(None),
            last_emitted: Mutex::new(None),
            test_snapshot_override: Mutex::new(None),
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

    pub fn set_test_snapshot_override(&self, snapshot: Option<HostResourcesSnapshot>) {
        if let Ok(mut guard) = self.test_snapshot_override.lock() {
            *guard = snapshot;
        }
        self.invalidate_cache();
        self.notify.notify_waiters();
    }

    pub fn set_test_servers_override(&self, servers: Option<Vec<HostLocalServer>>) {
        let sorted = servers.map(|mut list| {
            sort_servers(&mut list);
            list
        });
        if let Ok(mut guard) = self.test_servers_override.lock() {
            *guard = sorted;
        }
        self.invalidate_cache();
        self.notify.notify_waiters();
    }

    pub fn invalidate_cache(&self) {
        if let Ok(mut guard) = self.cache.lock() {
            *guard = None;
        }
    }

    pub fn notify_handle(&self) -> Arc<Notify> {
        Arc::clone(&self.notify)
    }

    pub async fn sample(&self, db: Option<&Arc<DeskDb>>) -> HostResourcesBundle {
        if let Ok(guard) = self.cache.lock()
            && let Some((captured_at, bundle)) = guard.as_ref()
            && captured_at.elapsed() < CACHE_TTL
        {
            return bundle.clone();
        }

        let snap_override = self
            .test_snapshot_override
            .lock()
            .ok()
            .and_then(|g| g.clone());
        let servers_override = self
            .test_servers_override
            .lock()
            .ok()
            .and_then(|g| g.clone());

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
                        d.list_projects(false)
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

        let bundle = if let (Some(snapshot), Some(mut servers)) =
            (snap_override.clone(), servers_override.clone())
        {
            sort_servers(&mut servers);
            HostResourcesBundle {
                host_resources: snapshot,
                servers,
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
            tokio::task::spawn_blocking(move || {
                let host_resources = match snap_override {
                    Some(override_snap) => override_snap,
                    None => probe_host_resources(&disk_guard, &data_dir, waiting_tasks_count),
                };
                let mut servers = match servers_override {
                    Some(override_servers) => override_servers,
                    None => probe_local_servers(own_port, &projects),
                };
                sort_servers(&mut servers);
                HostResourcesBundle {
                    host_resources,
                    servers,
                }
            })
            .await
            .unwrap_or_else(|_| HostResourcesBundle {
                host_resources: fallback_snapshot(waiting_tasks_count),
                servers: Vec::new(),
            })
        };

        if let Ok(mut guard) = self.cache.lock() {
            *guard = Some((Instant::now(), bundle.clone()));
        }
        bundle
    }

    pub async fn sample_for_scope(
        &self,
        db: Option<&Arc<DeskDb>>,
        scope: &RecallProjectScope,
    ) -> HostResourcesBundle {
        let mut bundle = self.sample(db).await;
        if scope.is_restricted() {
            let Some(db_ref) = db else {
                bundle.servers.clear();
                return bundle;
            };
            let scope_clone = scope.clone();
            let servers = bundle.servers;
            bundle.servers = run_db(db_ref, move |d| {
                let aliases = Registry::aliases(d)?;
                Ok(filter_servers_for_scope(&servers, &scope_clone, &aliases))
            })
            .await
            .unwrap_or_default();
        }
        bundle
    }

    pub async fn publish_if_changed(
        &self,
        db: Option<&Arc<DeskDb>>,
        realtime: &Batch4State,
    ) -> bool {
        let bundle = self.sample(db).await;
        let fingerprint = MaterialFingerprint::from_bundle(&bundle);
        let should_emit = match self.last_emitted.lock() {
            Ok(mut guard) => {
                if guard.as_ref() == Some(&fingerprint) {
                    false
                } else {
                    *guard = Some(fingerprint);
                    true
                }
            }
            Err(_) => false,
        };
        if !should_emit {
            return false;
        }
        let payload = HostResourcesChangedPayload {
            host_resources: bundle.host_resources,
            servers: bundle.servers,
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
            monitor.publish_if_changed(db.as_ref(), &realtime).await;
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
    let Some(Value::Array(items)) = obj.get_mut("servers") else {
        obj.insert("servers".to_string(), Value::Array(Vec::new()));
        return;
    };
    items.retain(|entry| {
        let is_project = entry.get("source").and_then(Value::as_str) == Some("project");
        let project_id = entry
            .get("projectId")
            .and_then(Value::as_str)
            .filter(|id| !id.trim().is_empty());
        is_project && project_id.is_some_and(|pid| scope.allows(Some(pid), aliases))
    });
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
    let mut cmd = Command::new(program);
    crate::vault::scrub_std_command_env(&mut cmd);
    let output = cmd.args(args).output().ok()?;
    if !output.status.success() {
        return None;
    }
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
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

fn probe_local_servers(
    own_port: u16,
    projects: &[(String, String, String)],
) -> Vec<HostLocalServer> {
    let listeners = probe_listening_pid_ports();
    if listeners.is_empty() {
        return Vec::new();
    }
    let filtered: Vec<(u32, u16)> = listeners
        .into_iter()
        .filter(|(_, port)| *port != 0 && *port != own_port)
        .collect();
    if filtered.is_empty() {
        return Vec::new();
    }
    let mut seen_ports = HashSet::new();
    let deduped: Vec<(u32, u16)> = filtered
        .into_iter()
        .filter(|(_, port)| seen_ports.insert(*port))
        .collect();
    let pids: Vec<u32> = {
        let mut set = HashSet::new();
        deduped
            .iter()
            .filter_map(|(pid, _)| set.insert(*pid).then_some(*pid))
            .collect()
    };
    let cwds = probe_pid_cwds(&pids);
    let comms = probe_pid_commands(&pids);
    let mut sorted_projects = projects.to_vec();
    sorted_projects.sort_by(|a, b| b.2.len().cmp(&a.2.len()));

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
    out
}

fn probe_listening_pid_ports() -> Vec<(u32, u16)> {
    #[cfg(target_os = "macos")]
    {
        run_scrubbed_output(
            "/usr/sbin/lsof",
            &["-nP", "-iTCP", "-sTCP:LISTEN", "-F", "pn"],
        )
        .map(|out| parse_lsof_listeners(&out))
        .unwrap_or_default()
    }
    #[cfg(target_os = "linux")]
    {
        run_scrubbed_output("ss", &["-ltnpH"])
            .map(|out| parse_ss_listeners(&out))
            .unwrap_or_default()
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        Vec::new()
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

fn probe_pid_cwds(pids: &[u32]) -> HashMap<u32, String> {
    if pids.is_empty() {
        return HashMap::new();
    }
    #[cfg(target_os = "macos")]
    {
        let joined = pids
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(",");
        run_scrubbed_output(
            "/usr/sbin/lsof",
            &["-a", "-d", "cwd", "-F", "pn", "-p", &joined],
        )
        .map(|out| parse_lsof_cwds(&out))
        .unwrap_or_default()
    }
    #[cfg(target_os = "linux")]
    {
        let mut map = HashMap::new();
        for pid in pids {
            if let Ok(path) = std::fs::read_link(format!("/proc/{pid}/cwd")) {
                map.insert(*pid, path.to_string_lossy().into_owned());
            }
        }
        map
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        HashMap::new()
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

fn probe_pid_commands(pids: &[u32]) -> HashMap<u32, (String, String)> {
    if pids.is_empty() {
        return HashMap::new();
    }
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    {
        let joined = pids
            .iter()
            .map(ToString::to_string)
            .collect::<Vec<_>>()
            .join(",");
        run_scrubbed_output("ps", &["-o", "pid=,comm=,args=", "-p", &joined])
            .map(|out| parse_ps_commands(&out))
            .unwrap_or_default()
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    {
        HashMap::new()
    }
}

pub fn parse_ps_commands(stdout: &str) -> HashMap<u32, (String, String)> {
    let mut map = HashMap::new();
    for line in stdout.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let mut parts = trimmed.splitn(3, char::is_whitespace);
        let Some(pid_str) = parts.next() else {
            continue;
        };
        let Ok(pid) = pid_str.parse::<u32>() else {
            continue;
        };
        let comm = parts.next().unwrap_or("").trim().to_string();
        let args = parts.next().unwrap_or("").trim().to_string();
        map.insert(pid, (comm, args));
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

fn sanitized_process_label(comm: &str, args: &str) -> String {
    let raw = Path::new(comm)
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or(comm)
        .trim();
    let lower_comm = raw.to_ascii_lowercase();
    let lower_args = args.to_ascii_lowercase();
    if lower_comm.contains("postgres") || lower_args.contains("postgres") {
        return "PostgreSQL".to_string();
    }
    if lower_comm.contains("redis") || lower_args.contains("redis-server") {
        return "Redis".to_string();
    }
    if lower_comm.contains("sccache") || lower_args.contains("sccache") {
        return "sccache".to_string();
    }
    if lower_args.contains("vite") {
        return "Vite".to_string();
    }
    if lower_args.contains("next") {
        return "Next.js".to_string();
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

    if let Some((project_id, project_name, _)) = projects.iter().find(|(_, _, path)| {
        cwd.is_some_and(|c| path_matches_project(c, path))
            || (!path.trim().is_empty() && args.contains(path.trim()))
    }) {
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

    let lower_comm = comm.to_ascii_lowercase();
    let lower_args = args.to_ascii_lowercase();
    let is_agent = lower_comm.contains("sccache")
        || lower_args.contains("sccache")
        || lower_comm.contains("af-desk")
        || lower_comm.contains("agentflow")
        || lower_args.contains("af-desk");
    if is_agent {
        return Some(HostLocalServer {
            port,
            host,
            url,
            label: sanitized_process_label(comm, args),
            source: HostServerSource::Agent,
            project_id: None,
        });
    }

    let is_known_host_server = [
        "node", "vite", "next", "bun", "deno", "python", "uvicorn", "gunicorn", "postgres",
        "redis", "mysql", "mongo", "nginx", "caddy", "cargo", "ruby", "rails", "go", "java",
        "docker",
    ]
    .iter()
    .any(|tok| lower_comm.contains(tok) || lower_args.contains(tok));
    if !is_known_host_server {
        return None;
    }

    Some(HostLocalServer {
        port,
        host,
        url,
        label: sanitized_process_label(comm, args),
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

        let mut payload = serde_json::to_value(HostResourcesChangedPayload {
            host_resources: fallback_snapshot(0),
            servers: servers.clone(),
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
    }
}
