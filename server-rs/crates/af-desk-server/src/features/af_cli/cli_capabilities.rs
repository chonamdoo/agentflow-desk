use std::collections::HashMap;
use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
use std::process::Stdio;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

use serde_json::Value;
use sha2::{Digest, Sha256};
use tokio::io::AsyncReadExt;
use tokio::process::Command;

use crate::af_exec::{AfInvokeError, read_effective_af_env, resolve_af_launch_for_probe_with_env};
pub use crate::capability::{AfCliCapabilitySummary, FeatureSupport};
use crate::publish_credential::strip_publish_credential_env_with_isolation;

#[cfg(test)]
use super::cli::{default_xdg_af_state_root_if_locked_from, resolve_af_executable_with_env};

pub(crate) const PROBE_TIMEOUT: Duration = Duration::from_secs(2);
pub(crate) const PROBE_MAX_OUTPUT_BYTES: usize = 64 * 1024;
pub(crate) const POSITIVE_CACHE_TTL: Duration = Duration::from_secs(300);
pub(crate) const NEGATIVE_CACHE_TTL: Duration = Duration::from_secs(15);
const MAX_LOCK_READ_BYTES: u64 = 1024 * 1024;
const MAX_BINARY_DIGEST_BYTES: u64 = 512 * 1024 * 1024;
const MAX_CACHE_ENTRIES: usize = 16;
const AFDESK_PARALLEL_REVIEW_KIT_CAP: &str = "afdesk/9";

type FileStatTuple = ((u64, u64), u64, u128);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StageModelSyntax {
    StageModelFlag,
    ModelRolePrefix,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum EffortMaxSyntax {
    RolePrefixed,
    Plain,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AfCliCapabilities {
    pub(crate) executable_path: PathBuf,
    pub(crate) executable_sha256: String,
    pub(crate) version: String,
    pub(crate) stage_models: FeatureSupport,
    pub(crate) stage_model_syntax: Option<StageModelSyntax>,
    pub(crate) parallel_review: FeatureSupport,
    pub(crate) effort_max: FeatureSupport,
    pub(crate) effort_max_syntax: Option<EffortMaxSyntax>,
    pub(crate) managed_cost_observation: FeatureSupport,
    pub(crate) gc_run: FeatureSupport,
}

impl AfCliCapabilities {
    pub fn summary(&self) -> AfCliCapabilitySummary {
        AfCliCapabilitySummary {
            stage_models: self.stage_models,
            parallel_review: self.parallel_review,
            effort_max: self.effort_max,
            managed_cost_observation: self.managed_cost_observation,
            gc_run: self.gc_run,
        }
    }
    pub(crate) fn unavailable_all(
        executable_path: PathBuf,
        executable_sha256: String,
        version: String,
        support: FeatureSupport,
    ) -> Self {
        Self {
            executable_path,
            executable_sha256,
            version,
            stage_models: support,
            stage_model_syntax: None,
            parallel_review: support,
            effort_max: support,
            effort_max_syntax: None,
            managed_cost_observation: support,
            gc_run: support,
        }
    }

    pub(crate) fn has_probe_failure(&self) -> bool {
        [
            self.stage_models,
            self.parallel_review,
            self.effort_max,
            self.managed_cost_observation,
            self.gc_run,
        ]
        .into_iter()
        .any(|s| {
            matches!(
                s,
                FeatureSupport::MissingDependency | FeatureSupport::ProbeFailed
            )
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AfProbeOutput {
    pub(crate) exit_code: Option<i32>,
    pub(crate) stdout: String,
    pub(crate) stderr: String,
    pub(crate) timed_out: bool,
    pub(crate) truncated: bool,
}

pub(crate) type AfProbeFuture<'a> =
    Pin<Box<dyn Future<Output = Result<AfProbeOutput, String>> + Send + 'a>>;

pub(crate) trait AfProbeRunner: Send + Sync {
    fn run<'a>(
        &'a self,
        executable: &'a Path,
        cwd: &'a Path,
        args: &'a [&'a str],
        timeout: Duration,
        max_bytes: usize,
        isolation_active: bool,
    ) -> AfProbeFuture<'a>;
}

#[derive(Default)]
pub(crate) struct ProcessAfProbeRunner {
    #[cfg(any(test, feature = "test-support"))]
    data_dir: Option<PathBuf>,
}

async fn read_bounded<R: tokio::io::AsyncRead + Unpin>(
    mut reader: R,
    max_bytes: usize,
) -> (Vec<u8>, bool) {
    let mut buf = Vec::new();
    let mut chunk = [0u8; 4096];
    let mut truncated = false;
    loop {
        match reader.read(&mut chunk).await {
            Ok(0) => break,
            Ok(n) => {
                let remaining = max_bytes.saturating_sub(buf.len());
                if n > remaining {
                    buf.extend_from_slice(&chunk[..remaining]);
                    truncated = true;
                    break;
                }
                buf.extend_from_slice(&chunk[..n]);
            }
            Err(_) => break,
        }
    }
    (buf, truncated)
}

impl AfProbeRunner for ProcessAfProbeRunner {
    fn run<'a>(
        &'a self,
        executable: &'a Path,
        cwd: &'a Path,
        args: &'a [&'a str],
        timeout: Duration,
        max_bytes: usize,
        isolation_active: bool,
    ) -> AfProbeFuture<'a> {
        Box::pin(async move {
            let mut cmd = Command::new(executable);
            #[cfg(any(test, feature = "test-support"))]
            crate::af_exec::apply_test_af_exec_env(&mut cmd, self.data_dir.as_deref());
            cmd.args(args)
                .current_dir(cwd)
                .env_remove("AF_HUMAN_SURFACE")
                .stdin(Stdio::null())
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .kill_on_drop(true);
            strip_publish_credential_env_with_isolation(&mut cmd, isolation_active);
            let mut child = cmd
                .spawn()
                .map_err(|err| format!("failed to spawn af probe: {err}"))?;
            let stdout_pipe = child.stdout.take();
            let stderr_pipe = child.stderr.take();
            let wait_future = async {
                let stdout_task = async {
                    match stdout_pipe {
                        Some(r) => read_bounded(r, max_bytes).await,
                        None => (Vec::new(), false),
                    }
                };
                let stderr_task = async {
                    match stderr_pipe {
                        Some(r) => read_bounded(r, max_bytes).await,
                        None => (Vec::new(), false),
                    }
                };
                let (stdout_res, stderr_res) = tokio::join!(stdout_task, stderr_task);
                let truncated = stdout_res.1 || stderr_res.1;
                if truncated {
                    let _ = child.start_kill();
                }
                let status = child
                    .wait()
                    .await
                    .map_err(|err| format!("failed waiting for af probe: {err}"))?;
                Ok::<AfProbeOutput, String>(AfProbeOutput {
                    exit_code: status.code(),
                    stdout: String::from_utf8_lossy(&stdout_res.0).into_owned(),
                    stderr: String::from_utf8_lossy(&stderr_res.0).into_owned(),
                    timed_out: false,
                    truncated,
                })
            };
            match tokio::time::timeout(timeout, wait_future).await {
                Ok(res) => res,
                Err(_) => {
                    let _ = child.start_kill();
                    let _ = child.wait().await;
                    Ok(AfProbeOutput {
                        exit_code: None,
                        stdout: String::new(),
                        stderr: String::new(),
                        timed_out: true,
                        truncated: false,
                    })
                }
            }
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct BinaryFingerprint {
    home_dir: PathBuf,
    executable_path: PathBuf,
    file_id: (u64, u64),
    len: u64,
    mtime_nanos: u128,
    sha256: String,
    lock_stat: Option<(PathBuf, FileStatTuple)>,
    lock_digest: Option<String>,
    state_root: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct CacheKey {
    executable_path: PathBuf,
    state_root: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct InFlightKey {
    executable_path: PathBuf,
    sha256: String,
    lock_digest: Option<String>,
    state_root: Option<PathBuf>,
}

#[derive(Debug, Clone)]
struct CacheEntry {
    fingerprint: Option<BinaryFingerprint>,
    caps: AfCliCapabilities,
    expires_at: Instant,
    stored_at: Instant,
}

struct RefreshGuard(Arc<AtomicBool>);

impl Drop for RefreshGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

struct PrimaryKeyState {
    key: Option<CacheKey>,
    generation: u64,
}

struct ResolvedProbe<'a> {
    home_dir: &'a Path,
    cwd: &'a Path,
    exe_path: &'a Path,
    state_root: Option<PathBuf>,
    isolation_active: bool,
    force_refresh: bool,
    generation: u64,
}

pub struct AfCliCapabilityProbe {
    data_dir: Option<PathBuf>,
    publish_isolation: bool,
    runner: Arc<dyn AfProbeRunner>,
    cache: Mutex<HashMap<CacheKey, CacheEntry>>,
    last_primary_key: Mutex<PrimaryKeyState>,
    next_refresh_gen: AtomicU64,
    refreshing: Arc<AtomicBool>,
    in_flight: Mutex<HashMap<InFlightKey, Arc<tokio::sync::Mutex<()>>>>,
    timeout: Duration,
    max_output_bytes: usize,
    positive_ttl: Duration,
    negative_ttl: Duration,
}

#[cfg(test)]
pub(crate) struct ProbeRequest<'a> {
    pub(crate) home_dir: &'a Path,
    pub(crate) cwd: &'a Path,
    pub(crate) state_root_hint: Option<&'a Path>,
    pub(crate) af_bin_env: Option<&'a str>,
    pub(crate) state_root_env: Option<&'a str>,
    pub(crate) isolation_active: bool,
    pub(crate) force_refresh: bool,
}

impl AfCliCapabilityProbe {
    pub fn new(data_dir: Option<PathBuf>) -> Self {
        let runner = Arc::new(ProcessAfProbeRunner {
            #[cfg(any(test, feature = "test-support"))]
            data_dir: data_dir.clone(),
        });
        Self::with_runner(data_dir, runner)
    }

    pub(crate) fn with_runner(data_dir: Option<PathBuf>, runner: Arc<dyn AfProbeRunner>) -> Self {
        Self {
            data_dir,
            publish_isolation: false,
            runner,
            cache: Mutex::new(HashMap::new()),
            last_primary_key: Mutex::new(PrimaryKeyState {
                key: None,
                generation: 0,
            }),
            next_refresh_gen: AtomicU64::new(0),
            refreshing: Arc::new(AtomicBool::new(false)),
            in_flight: Mutex::new(HashMap::new()),
            timeout: PROBE_TIMEOUT,
            max_output_bytes: PROBE_MAX_OUTPUT_BYTES,
            positive_ttl: POSITIVE_CACHE_TTL,
            negative_ttl: NEGATIVE_CACHE_TTL,
        }
    }

    pub fn with_publish_isolation(mut self, active: bool) -> Self {
        self.publish_isolation = active;
        self
    }

    #[cfg(test)]
    pub(crate) fn with_limits(
        mut self,
        timeout: Duration,
        max_output_bytes: usize,
        positive_ttl: Duration,
        negative_ttl: Duration,
    ) -> Self {
        self.timeout = timeout;
        self.max_output_bytes = max_output_bytes;
        self.positive_ttl = positive_ttl;
        self.negative_ttl = negative_ttl;
        self
    }

    pub(crate) fn cached_capabilities(&self) -> Option<AfCliCapabilities> {
        let key = self
            .last_primary_key
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .key
            .clone()?;
        let mut guard = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let entry = guard.get(&key)?;
        if Instant::now() >= entry.expires_at {
            guard.remove(&key);
            return None;
        }
        if let Some(ref fp) = entry.fingerprint
            && !quick_stat_matches(fp)
        {
            guard.remove(&key);
            return None;
        }
        Some(entry.caps.clone())
    }

    pub fn cached_version(&self) -> Option<String> {
        let caps = self.cached_capabilities()?;
        if caps.executable_path.as_os_str().is_empty()
            || caps.version.trim().is_empty()
            || caps.has_probe_failure()
        {
            return None;
        }
        Some(caps.version)
    }

    pub fn cached_summary(self: &Arc<Self>) -> Option<AfCliCapabilitySummary> {
        let summary = self.cached_capabilities().map(|caps| caps.summary());
        if summary.is_none() {
            self.spawn_refresh();
        }
        summary
    }

    fn allocate_generation(&self) -> u64 {
        self.next_refresh_gen.fetch_add(1, Ordering::SeqCst) + 1
    }

    pub fn spawn_refresh(self: &Arc<Self>) {
        let Some(data_dir) = self.data_dir.clone() else {
            return;
        };
        if tokio::runtime::Handle::try_current().is_err() {
            return;
        }
        if self
            .refreshing
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return;
        }
        let generation = self.allocate_generation();
        let guard = RefreshGuard(Arc::clone(&self.refreshing));
        let probe = Arc::clone(self);
        tokio::spawn(async move {
            let _guard = guard;
            probe
                .refresh_from_with_generation(&data_dir, generation)
                .await;
        });
    }

    pub async fn refresh(&self) {
        if let Some(data_dir) = self.data_dir.clone() {
            let generation = self.allocate_generation();
            self.refresh_from_with_generation(&data_dir, generation)
                .await;
        }
    }

    async fn refresh_from_with_generation(&self, data_dir: &Path, generation: u64) {
        let isolation_active = self.publish_isolation;
        match read_effective_af_env(data_dir, None) {
            Ok((af_bin_env, state_root_env)) => {
                self.refresh_from_with_env_and_generation(
                    data_dir,
                    af_bin_env.as_deref(),
                    state_root_env.as_deref(),
                    isolation_active,
                    generation,
                )
                .await;
            }
            Err(err) => {
                self.store_launch_unavailable(&err, generation);
            }
        }
    }

    #[cfg(test)]
    async fn refresh_from_with_env(
        &self,
        data_dir: &Path,
        af_bin_env: Option<&str>,
        state_root_env: Option<&str>,
        isolation_active: bool,
    ) {
        let generation = self.allocate_generation();
        self.refresh_from_with_env_and_generation(
            data_dir,
            af_bin_env,
            state_root_env,
            isolation_active,
            generation,
        )
        .await;
    }

    async fn refresh_from_with_env_and_generation(
        &self,
        data_dir: &Path,
        af_bin_env: Option<&str>,
        state_root_env: Option<&str>,
        isolation_active: bool,
        generation: u64,
    ) {
        match resolve_af_launch_for_probe_with_env(
            data_dir,
            data_dir,
            None,
            af_bin_env,
            state_root_env,
            isolation_active,
        )
        .await
        {
            Ok((exe_path, state_root)) => {
                let _ = self
                    .probe_resolved_executable(ResolvedProbe {
                        home_dir: data_dir,
                        cwd: data_dir,
                        exe_path: &exe_path,
                        state_root: state_root.clone(),
                        isolation_active,
                        force_refresh: false,
                        generation,
                    })
                    .await;
                let mut primary = self
                    .last_primary_key
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if generation >= primary.generation {
                    primary.key = Some(CacheKey {
                        executable_path: exe_path,
                        state_root,
                    });
                    primary.generation = generation;
                }
            }
            Err(err) => {
                self.store_launch_unavailable(&err, generation);
            }
        }
    }

    fn store_launch_unavailable(&self, err: &AfInvokeError, generation: u64) {
        let support = if matches!(
            err.code,
            "state_root_resolution_failed" | "af_invoke_failed"
        ) {
            FeatureSupport::ProbeFailed
        } else {
            FeatureSupport::MissingDependency
        };
        let caps = AfCliCapabilities::unavailable_all(
            PathBuf::new(),
            String::new(),
            String::new(),
            support,
        );
        let key = CacheKey {
            executable_path: PathBuf::new(),
            state_root: None,
        };
        self.store_cache(key, None, caps, generation);
    }

    #[cfg(test)]
    pub(crate) async fn probe_or_cached(
        &self,
        home_dir: &Path,
        cwd: &Path,
        isolation_active: bool,
    ) -> AfCliCapabilities {
        let af_bin_env = std::env::var("AF_BIN").ok();
        let state_root_env = std::env::var("AGENT_FLOW_STATE_ROOT").ok();
        let effective_state_root_env = if state_root_env.is_none()
            && af_bin_env.is_none()
            && std::fs::symlink_metadata(home_dir.join("tools.lock.json")).is_err()
        {
            let xdg = std::env::var("XDG_STATE_HOME").ok();
            let home = std::env::var("HOME").ok();
            default_xdg_af_state_root_if_locked_from(xdg.as_deref(), home.as_deref())
        } else {
            state_root_env
        };
        self.probe_or_cached_with_env(ProbeRequest {
            home_dir,
            cwd,
            state_root_hint: None,
            af_bin_env: af_bin_env.as_deref(),
            state_root_env: effective_state_root_env.as_deref(),
            isolation_active,
            force_refresh: false,
        })
        .await
    }

    pub(crate) async fn probe_or_cached_with_launch(
        &self,
        home_dir: &Path,
        cwd: &Path,
        exe_path: &Path,
        state_root: Option<&Path>,
        isolation_active: bool,
    ) -> AfCliCapabilities {
        let generation = self.allocate_generation();
        self.probe_resolved_executable(ResolvedProbe {
            home_dir,
            cwd,
            exe_path,
            state_root: state_root.map(Path::to_path_buf),
            isolation_active,
            force_refresh: false,
            generation,
        })
        .await
    }

    #[cfg(test)]
    pub(crate) async fn probe_or_cached_with_env(
        &self,
        req: ProbeRequest<'_>,
    ) -> AfCliCapabilities {
        let generation = self.allocate_generation();
        let exe_path = match resolve_af_executable_with_env(
            req.home_dir,
            req.state_root_hint,
            req.af_bin_env,
            req.state_root_env,
        ) {
            Ok(path) => path,
            Err(_) => {
                let caps = AfCliCapabilities::unavailable_all(
                    PathBuf::new(),
                    String::new(),
                    String::new(),
                    FeatureSupport::MissingDependency,
                );
                let key = CacheKey {
                    executable_path: PathBuf::new(),
                    state_root: req.state_root_hint.map(Path::to_path_buf),
                };
                self.store_cache(key, None, caps.clone(), generation);
                return caps;
            }
        };
        let state_root = req.state_root_hint.map(Path::to_path_buf).or_else(|| {
            req.state_root_env
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from)
        });
        self.probe_resolved_executable(ResolvedProbe {
            home_dir: req.home_dir,
            cwd: req.cwd,
            exe_path: &exe_path,
            state_root,
            isolation_active: req.isolation_active,
            force_refresh: req.force_refresh,
            generation,
        })
        .await
    }

    async fn probe_resolved_executable(&self, req: ResolvedProbe<'_>) -> AfCliCapabilities {
        let ResolvedProbe {
            home_dir,
            cwd,
            exe_path,
            state_root,
            isolation_active,
            force_refresh,
            generation,
        } = req;
        let cache_key = CacheKey {
            executable_path: exe_path.to_path_buf(),
            state_root: state_root.clone(),
        };
        if !force_refresh && let Some(cached) = self.lookup_fresh_by_stat(&cache_key) {
            return cached;
        }

        let home_owned = home_dir.to_path_buf();
        let exe_owned = exe_path.to_path_buf();
        let sr_owned = state_root.clone();
        let fp = match tokio::task::spawn_blocking(move || {
            compute_file_fingerprint(&home_owned, &exe_owned, sr_owned)
        })
        .await
        {
            Ok(Ok(fp)) => fp,
            Ok(Err(_)) | Err(_) => {
                let caps = AfCliCapabilities::unavailable_all(
                    exe_path.to_path_buf(),
                    String::new(),
                    String::new(),
                    FeatureSupport::MissingDependency,
                );
                self.store_cache(cache_key, None, caps.clone(), generation);
                return caps;
            }
        };

        if !force_refresh && let Some(cached) = self.lookup_fresh(&cache_key, &fp) {
            return cached;
        }

        let key = InFlightKey {
            executable_path: fp.executable_path.clone(),
            sha256: fp.sha256.clone(),
            lock_digest: fp.lock_digest.clone(),
            state_root: fp.state_root.clone(),
        };
        let gate = {
            let mut map = self.in_flight.lock().unwrap_or_else(|e| e.into_inner());
            Arc::clone(
                map.entry(key.clone())
                    .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
            )
        };
        let _guard = gate.lock().await;

        let result = if !force_refresh && let Some(cached) = self.lookup_fresh(&cache_key, &fp) {
            cached
        } else {
            let caps = self.execute_probe(&fp, cwd, isolation_active).await;
            self.store_cache(cache_key, Some(fp), caps.clone(), generation);
            caps
        };

        let mut map = self.in_flight.lock().unwrap_or_else(|e| e.into_inner());
        if map.get(&key).is_some_and(|existing| {
            Arc::ptr_eq(existing, &gate) && Arc::strong_count(existing) <= 2
        }) {
            map.remove(&key);
        }
        result
    }

    fn lookup_fresh_by_stat(&self, key: &CacheKey) -> Option<AfCliCapabilities> {
        let mut guard = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let entry = guard.get(key)?;
        if Instant::now() >= entry.expires_at {
            guard.remove(key);
            return None;
        }
        let fp = entry.fingerprint.as_ref()?;
        if !quick_stat_matches(fp) {
            guard.remove(key);
            return None;
        }
        Some(entry.caps.clone())
    }

    fn lookup_fresh(&self, key: &CacheKey, fp: &BinaryFingerprint) -> Option<AfCliCapabilities> {
        let guard = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        let entry = guard.get(key)?;
        if Instant::now() >= entry.expires_at {
            return None;
        }
        if entry.fingerprint.as_ref() != Some(fp) {
            return None;
        }
        Some(entry.caps.clone())
    }

    fn store_cache(
        &self,
        key: CacheKey,
        fingerprint: Option<BinaryFingerprint>,
        caps: AfCliCapabilities,
        generation: u64,
    ) {
        let ttl = if caps.has_probe_failure() {
            self.negative_ttl
        } else {
            self.positive_ttl
        };
        let now = Instant::now();
        let mut primary = self
            .last_primary_key
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if generation < primary.generation {
            return;
        }
        let mut guard = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        if !guard.contains_key(&key)
            && guard.len() >= MAX_CACHE_ENTRIES
            && let Some(oldest_key) = guard
                .iter()
                .min_by_key(|(_, entry)| entry.stored_at)
                .map(|(k, _)| k.clone())
        {
            guard.remove(&oldest_key);
        }
        guard.insert(
            key.clone(),
            CacheEntry {
                fingerprint,
                caps,
                expires_at: now + ttl,
                stored_at: now,
            },
        );
        drop(guard);
        primary.key = Some(key);
        primary.generation = generation;
    }

    async fn execute_probe(
        &self,
        fp: &BinaryFingerprint,
        cwd: &Path,
        isolation_active: bool,
    ) -> AfCliCapabilities {
        let version_out = match self
            .runner
            .run(
                &fp.executable_path,
                cwd,
                &["--version"],
                self.timeout,
                self.max_output_bytes,
                isolation_active,
            )
            .await
        {
            Ok(out) => out,
            Err(_) => {
                return AfCliCapabilities::unavailable_all(
                    fp.executable_path.clone(),
                    fp.sha256.clone(),
                    String::new(),
                    FeatureSupport::ProbeFailed,
                );
            }
        };
        if version_out.timed_out || version_out.truncated {
            return AfCliCapabilities::unavailable_all(
                fp.executable_path.clone(),
                fp.sha256.clone(),
                String::new(),
                FeatureSupport::ProbeFailed,
            );
        }
        let version = parse_version_string(&version_out);

        let caps_out = match self
            .runner
            .run(
                &fp.executable_path,
                cwd,
                &["capabilities", "--json"],
                self.timeout,
                self.max_output_bytes,
                isolation_active,
            )
            .await
        {
            Ok(out) => out,
            Err(_) => {
                return AfCliCapabilities::unavailable_all(
                    fp.executable_path.clone(),
                    fp.sha256.clone(),
                    version,
                    FeatureSupport::ProbeFailed,
                );
            }
        };
        if caps_out.timed_out || caps_out.truncated {
            return AfCliCapabilities::unavailable_all(
                fp.executable_path.clone(),
                fp.sha256.clone(),
                version,
                FeatureSupport::ProbeFailed,
            );
        }

        if caps_out.exit_code == Some(0) {
            match parse_capabilities_json(
                &caps_out.stdout,
                &fp.executable_path,
                &fp.sha256,
                &version,
            ) {
                JsonCapsOutcome::Parsed(caps) => return caps,
                JsonCapsOutcome::Invalid => {
                    return AfCliCapabilities::unavailable_all(
                        fp.executable_path.clone(),
                        fp.sha256.clone(),
                        version,
                        FeatureSupport::ProbeFailed,
                    );
                }
                JsonCapsOutcome::EmptyStub => {}
            }
        }

        self.probe_help_fallback(fp, cwd, version, isolation_active)
            .await
    }

    async fn probe_help_fallback(
        &self,
        fp: &BinaryFingerprint,
        cwd: &Path,
        version: String,
        isolation_active: bool,
    ) -> AfCliCapabilities {
        let top_help = match self
            .runner
            .run(
                &fp.executable_path,
                cwd,
                &["--help"],
                self.timeout,
                self.max_output_bytes,
                isolation_active,
            )
            .await
        {
            Ok(out) => out,
            Err(_) => {
                return AfCliCapabilities::unavailable_all(
                    fp.executable_path.clone(),
                    fp.sha256.clone(),
                    version,
                    FeatureSupport::ProbeFailed,
                );
            }
        };
        if top_help.timed_out || top_help.truncated {
            return AfCliCapabilities::unavailable_all(
                fp.executable_path.clone(),
                fp.sha256.clone(),
                version,
                FeatureSupport::ProbeFailed,
            );
        }
        if !matches!(top_help.exit_code, Some(0 | 2)) || help_text_for_usage(&top_help).is_empty() {
            return AfCliCapabilities::unavailable_all(
                fp.executable_path.clone(),
                fp.sha256.clone(),
                version,
                FeatureSupport::Unsupported,
            );
        }

        let top_parallel_review = parse_parallel_review_from_help(&top_help);
        let parallel_review = if top_parallel_review == FeatureSupport::Supported {
            top_parallel_review
        } else {
            match self
                .runner
                .run(
                    &fp.executable_path,
                    cwd,
                    &["review", "set", "--help"],
                    self.timeout,
                    self.max_output_bytes,
                    isolation_active,
                )
                .await
            {
                Ok(out) => parse_parallel_review_from_help(&out),
                Err(_) => FeatureSupport::ProbeFailed,
            }
        };

        let top_effort = parse_effort_max_from_help(&top_help);
        let (effort_max, effort_max_syntax) = if top_effort.0 == FeatureSupport::Supported {
            top_effort
        } else {
            match self
                .runner
                .run(
                    &fp.executable_path,
                    cwd,
                    &["start", "--help"],
                    self.timeout,
                    self.max_output_bytes,
                    isolation_active,
                )
                .await
            {
                Ok(out) => parse_effort_max_from_help(&out),
                Err(_) => (FeatureSupport::ProbeFailed, None),
            }
        };

        AfCliCapabilities {
            executable_path: fp.executable_path.clone(),
            executable_sha256: fp.sha256.clone(),
            version,
            stage_models: FeatureSupport::Unsupported,
            stage_model_syntax: None,
            parallel_review,
            effort_max,
            effort_max_syntax,
            managed_cost_observation: FeatureSupport::Unsupported,
            gc_run: parse_gc_run_from_help(&top_help),
        }
    }
}

enum JsonCapsOutcome {
    Parsed(AfCliCapabilities),
    EmptyStub,
    Invalid,
}

fn parse_version_string(out: &AfProbeOutput) -> String {
    if out.exit_code != Some(0) {
        return String::new();
    }
    let line = out.stdout.lines().next().unwrap_or("").trim();
    line.strip_prefix("af ").unwrap_or(line).trim().to_string()
}

fn parse_capabilities_json(
    raw: &str,
    executable_path: &Path,
    sha256: &str,
    fallback_version: &str,
) -> JsonCapsOutcome {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return JsonCapsOutcome::Invalid;
    }
    let Ok(val) = serde_json::from_str::<Value>(trimmed) else {
        return JsonCapsOutcome::Invalid;
    };
    let Some(obj) = val.as_object() else {
        return JsonCapsOutcome::Invalid;
    };
    if obj.is_empty() {
        return JsonCapsOutcome::EmptyStub;
    }
    if obj.get("schema").and_then(Value::as_i64) != Some(1) {
        return JsonCapsOutcome::Invalid;
    }
    let Some(caps_obj) = obj.get("capabilities").and_then(Value::as_object) else {
        return JsonCapsOutcome::Invalid;
    };
    let version = obj
        .get("version")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback_version)
        .to_string();

    let (stage_models, stage_model_syntax) = match caps_obj.get("stage_models") {
        None => (FeatureSupport::Unsupported, None),
        Some(Value::Object(entry)) => {
            let Some(supported) = entry.get("supported").and_then(Value::as_bool) else {
                return JsonCapsOutcome::Invalid;
            };
            if !supported {
                (FeatureSupport::Unsupported, None)
            } else {
                match entry.get("syntax").and_then(Value::as_str) {
                    Some("stage_model_flag") => (
                        FeatureSupport::Supported,
                        Some(StageModelSyntax::StageModelFlag),
                    ),
                    Some("model_role_prefix") => (
                        FeatureSupport::Supported,
                        Some(StageModelSyntax::ModelRolePrefix),
                    ),
                    _ => return JsonCapsOutcome::Invalid,
                }
            }
        }
        Some(_) => return JsonCapsOutcome::Invalid,
    };

    let parallel_review = match caps_obj.get("parallel_review") {
        None => FeatureSupport::Unsupported,
        Some(Value::Bool(b)) => {
            if *b {
                FeatureSupport::Supported
            } else {
                FeatureSupport::Unsupported
            }
        }
        Some(Value::Object(entry)) => {
            let Some(supported) = entry.get("supported").and_then(Value::as_bool) else {
                return JsonCapsOutcome::Invalid;
            };
            if !supported {
                FeatureSupport::Unsupported
            } else if let Some(kit_cap) = entry.get("kit_capability") {
                match kit_cap.as_str() {
                    Some(AFDESK_PARALLEL_REVIEW_KIT_CAP) => FeatureSupport::Supported,
                    Some(_) => FeatureSupport::Unsupported,
                    None => return JsonCapsOutcome::Invalid,
                }
            } else {
                FeatureSupport::Supported
            }
        }
        Some(_) => return JsonCapsOutcome::Invalid,
    };

    let (effort_max, effort_max_syntax) = match caps_obj.get("effort_max") {
        None => (FeatureSupport::Unsupported, None),
        Some(Value::Object(entry)) => {
            let Some(supported) = entry.get("supported").and_then(Value::as_bool) else {
                return JsonCapsOutcome::Invalid;
            };
            if !supported {
                (FeatureSupport::Unsupported, None)
            } else {
                match entry.get("syntax").and_then(Value::as_str) {
                    Some("role_prefixed") => (
                        FeatureSupport::Supported,
                        Some(EffortMaxSyntax::RolePrefixed),
                    ),
                    Some("plain") => (FeatureSupport::Supported, Some(EffortMaxSyntax::Plain)),
                    _ => return JsonCapsOutcome::Invalid,
                }
            }
        }
        Some(_) => return JsonCapsOutcome::Invalid,
    };

    let managed_cost_observation = match caps_obj.get("managed_cost_observation") {
        None => FeatureSupport::Unsupported,
        Some(Value::Object(entry)) => {
            let Some(supported) = entry.get("supported").and_then(Value::as_bool) else {
                return JsonCapsOutcome::Invalid;
            };
            if !supported {
                FeatureSupport::Unsupported
            } else if entry.get("codex_usage_observed").and_then(Value::as_bool) == Some(true) {
                FeatureSupport::Supported
            } else {
                FeatureSupport::Unsupported
            }
        }
        Some(_) => return JsonCapsOutcome::Invalid,
    };

    let gc_run = match caps_obj.get("gc_run") {
        None => FeatureSupport::Unsupported,
        Some(Value::Object(entry)) => match entry.get("supported").and_then(Value::as_bool) {
            Some(true) => FeatureSupport::Supported,
            Some(false) => FeatureSupport::Unsupported,
            None => return JsonCapsOutcome::Invalid,
        },
        Some(_) => return JsonCapsOutcome::Invalid,
    };

    JsonCapsOutcome::Parsed(AfCliCapabilities {
        executable_path: executable_path.to_path_buf(),
        executable_sha256: sha256.to_string(),
        version,
        stage_models,
        stage_model_syntax,
        parallel_review,
        effort_max,
        effort_max_syntax,
        managed_cost_observation,
        gc_run,
    })
}

fn usage_segments(help: &str, command: &str) -> Vec<String> {
    let usage = help
        .lines()
        .skip_while(|line| !line.starts_with("usage: af "))
        .take_while(|line| {
            !line.trim().is_empty() && (line.starts_with("usage: ") || line.starts_with(' '))
        })
        .map(str::trim)
        .collect::<Vec<_>>()
        .join(" ");
    if usage.is_empty() {
        return Vec::new();
    }
    let lower = usage.to_ascii_lowercase();
    if lower.contains("unknown or unsupported") || lower.contains("error:") {
        return Vec::new();
    }
    usage
        .trim_start_matches("usage: ")
        .split(" | af ")
        .enumerate()
        .filter_map(|(index, segment)| {
            let invocation = if index == 0 {
                segment.strip_prefix("af ")?
            } else {
                segment
            };
            invocation
                .strip_prefix(command)?
                .strip_prefix(' ')
                .map(ToString::to_string)
        })
        .collect()
}

fn help_text_for_usage(out: &AfProbeOutput) -> &str {
    if !out.stdout.is_empty() && out.stdout.contains("usage: af ") {
        &out.stdout
    } else if !out.stderr.is_empty() && out.stderr.contains("usage: af ") {
        &out.stderr
    } else {
        ""
    }
}

fn segment_has_exact_flag(segment: &str, flag: &str) -> bool {
    segment
        .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .any(|word| word == flag)
}

fn parse_gc_run_from_help(out: &AfProbeOutput) -> FeatureSupport {
    if out.timed_out || out.truncated {
        return FeatureSupport::ProbeFailed;
    }
    let listed = usage_segments(help_text_for_usage(out), "gc")
        .iter()
        .any(|segment| segment_has_exact_flag(segment, "--run"));
    if listed {
        FeatureSupport::Supported
    } else {
        FeatureSupport::Unsupported
    }
}

fn parse_parallel_review_from_help(out: &AfProbeOutput) -> FeatureSupport {
    if out.timed_out || out.truncated {
        return FeatureSupport::ProbeFailed;
    }
    if !matches!(out.exit_code, Some(0 | 2)) {
        return FeatureSupport::Unsupported;
    }
    let text = help_text_for_usage(out);
    let segments = usage_segments(text, "review set");
    if segments
        .iter()
        .any(|s| segment_has_exact_flag(s, "--policy-stdin"))
    {
        FeatureSupport::Supported
    } else {
        FeatureSupport::Unsupported
    }
}

fn parse_effort_max_from_help(out: &AfProbeOutput) -> (FeatureSupport, Option<EffortMaxSyntax>) {
    if out.timed_out || out.truncated {
        return (FeatureSupport::ProbeFailed, None);
    }
    if !matches!(out.exit_code, Some(0 | 2)) {
        return (FeatureSupport::Unsupported, None);
    }
    let text = help_text_for_usage(out);
    for segment in usage_segments(text, "start") {
        let tokens: Vec<&str> = segment.split_whitespace().collect();
        for pair in tokens.windows(2) {
            if pair[0].trim_start_matches('[') != "--effort" {
                continue;
            }
            let spec = pair[1].trim_end_matches(']');
            let (role_prefixed, values_part) = match spec.split_once('=') {
                Some(("worker", rest)) => (true, rest),
                Some(_) => continue,
                None => (false, spec),
            };
            let has_max = values_part
                .split(|c: char| !c.is_ascii_alphanumeric())
                .any(|tok| tok == "max");
            if has_max {
                let syntax = if role_prefixed {
                    EffortMaxSyntax::RolePrefixed
                } else {
                    EffortMaxSyntax::Plain
                };
                return (FeatureSupport::Supported, Some(syntax));
            }
        }
    }
    (FeatureSupport::Unsupported, None)
}

fn resolve_lock_stat(
    home_dir: &Path,
    state_root_hint: Option<&Path>,
) -> Option<(PathBuf, FileStatTuple)> {
    let home_lock = home_dir.join("tools.lock.json");
    if let Ok(stat) = file_stat_tuple(&home_lock) {
        return Some((home_lock, stat));
    }
    if let Some(root) = state_root_hint {
        let root_lock = root.join("tools.lock.json");
        if let Ok(stat) = file_stat_tuple(&root_lock) {
            return Some((root_lock, stat));
        }
    }
    None
}

fn file_stat_tuple(path: &Path) -> Result<FileStatTuple, String> {
    let meta = std::fs::metadata(path).map_err(|err| format!("metadata failed: {err}"))?;
    let mtime_nanos = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    #[cfg(unix)]
    let file_id = {
        use std::os::unix::fs::MetadataExt;
        (meta.dev(), meta.ino())
    };
    #[cfg(not(unix))]
    let file_id = (meta.len(), mtime_nanos as u64);
    Ok((file_id, meta.len(), mtime_nanos))
}

fn sha256_file_bounded(path: &Path, max_bytes: u64) -> Result<String, String> {
    let meta = std::fs::metadata(path).map_err(|err| format!("metadata failed: {err}"))?;
    if meta.len() > max_bytes {
        return Err("file exceeds digest size limit".to_string());
    }
    let bytes = std::fs::read(path).map_err(|err| format!("read failed: {err}"))?;
    Ok(format!("{:x}", Sha256::digest(bytes)))
}

fn compute_file_fingerprint(
    home_dir: &Path,
    exe_path: &Path,
    state_root: Option<PathBuf>,
) -> Result<BinaryFingerprint, String> {
    let (file_id, len, mtime_nanos) = file_stat_tuple(exe_path)?;
    let sha256 = sha256_file_bounded(exe_path, MAX_BINARY_DIGEST_BYTES)?;
    let lock_stat = resolve_lock_stat(home_dir, state_root.as_deref());
    let lock_digest = lock_stat
        .as_ref()
        .and_then(|(path, _)| sha256_file_bounded(path, MAX_LOCK_READ_BYTES).ok());
    Ok(BinaryFingerprint {
        home_dir: home_dir.to_path_buf(),
        executable_path: exe_path.to_path_buf(),
        file_id,
        len,
        mtime_nanos,
        sha256,
        lock_stat,
        lock_digest,
        state_root,
    })
}

fn quick_stat_matches(fp: &BinaryFingerprint) -> bool {
    let Ok((file_id, len, mtime_nanos)) = file_stat_tuple(&fp.executable_path) else {
        return false;
    };
    if file_id != fp.file_id || len != fp.len || mtime_nanos != fp.mtime_nanos {
        return false;
    }
    resolve_lock_stat(&fp.home_dir, fp.state_root.as_deref()) == fp.lock_stat
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use serde_json::json;

    use super::*;

    type RunnerHandler = Arc<dyn Fn(&[&str]) -> AfProbeOutput + Send + Sync>;

    struct FakeRunner {
        calls: Arc<AtomicUsize>,
        caps_calls: Arc<AtomicUsize>,
        caps_delay: Duration,
        handler: RunnerHandler,
    }

    impl AfProbeRunner for FakeRunner {
        fn run<'a>(
            &'a self,
            _executable: &'a Path,
            _cwd: &'a Path,
            args: &'a [&'a str],
            _timeout: Duration,
            _max_bytes: usize,
            _isolation_active: bool,
        ) -> AfProbeFuture<'a> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let is_caps = args == ["capabilities", "--json"];
            if is_caps {
                self.caps_calls.fetch_add(1, Ordering::SeqCst);
            }
            let delay = if is_caps {
                self.caps_delay
            } else {
                Duration::ZERO
            };
            let out = (self.handler)(args);
            Box::pin(async move {
                if !delay.is_zero() {
                    tokio::time::sleep(delay).await;
                }
                Ok(out)
            })
        }
    }

    fn temp_dir(label: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "af-cap-unit-{label}-{}-{nanos}",
            std::process::id()
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");
        dir
    }

    fn write_locked_fake_af(dir: &Path, content: &str) -> PathBuf {
        let exe = dir.join("af");
        std::fs::write(&exe, content).expect("write af");
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        std::fs::write(
            dir.join("tools.lock.json"),
            json!({ "schema": 1, "af": { "path": exe.display().to_string() } }).to_string(),
        )
        .expect("write lock");
        exe
    }

    fn ok_out(stdout: &str) -> AfProbeOutput {
        AfProbeOutput {
            exit_code: Some(0),
            stdout: stdout.to_string(),
            stderr: String::new(),
            timed_out: false,
            truncated: false,
        }
    }

    #[tokio::test]
    async fn refresh_answers_for_the_installed_core_after_another_project_was_probed() {
        let dir = temp_dir("refresh-installed");
        let af_script = format!(
            "#!/bin/sh\nif [ \"$1\" = \"state-root\" ]; then printf '{{\"resolved\":\"{}/state-root\"}}\\n'; exit 0; fi\necho ok\n",
            dir.display()
        );
        let _exe = write_locked_fake_af(&dir, &af_script);
        let other = temp_dir("refresh-other-project");
        let other_exe = write_locked_fake_af(&other, "#!/bin/sh\necho ok\n");
        let runner = Arc::new(FakeRunner {
            calls: Arc::new(AtomicUsize::new(0)),
            caps_calls: Arc::new(AtomicUsize::new(0)),
            caps_delay: Duration::ZERO,
            handler: Arc::new(|args| match args {
                ["--version"] => ok_out("af 2.9.0\n"),
                _ => ok_out(""),
            }),
        });
        let probe = AfCliCapabilityProbe::with_runner(Some(dir.clone()), runner);
        let current = || {
            probe
                .cached_capabilities()
                .expect("cached capabilities")
                .executable_path
        };

        probe.refresh().await;
        let installed = current();
        probe
            .probe_or_cached_with_launch(&other, &other, &other_exe, None, false)
            .await;
        assert_ne!(current(), installed);
        probe.refresh().await;
        assert_eq!(current(), installed);
        let _ = std::fs::remove_dir_all(&dir);
        let _ = std::fs::remove_dir_all(&other);
    }

    #[tokio::test]
    async fn help_fallback_never_activates_from_error_strings_and_requires_exact_usage() {
        let dir = temp_dir("help-fallback");
        let _exe = write_locked_fake_af(&dir, "#!/bin/sh\necho ok\n");
        let calls = Arc::new(AtomicUsize::new(0));
        let caps_calls = Arc::new(AtomicUsize::new(0));
        let runner = Arc::new(FakeRunner {
            calls,
            caps_calls,
            caps_delay: Duration::ZERO,
            handler: Arc::new(|args| match args {
                ["--version"] => ok_out("af 2.0.0-alpha.2\n"),
                ["capabilities", "--json"] => AfProbeOutput {
                    exit_code: Some(2),
                    stdout: String::new(),
                    stderr: "error: unknown command --effort max --policy-stdin".to_string(),
                    timed_out: false,
                    truncated: false,
                },
                ["--help"] => ok_out("usage: af status --board\n"),
                ["review", "set", "--help"] => AfProbeOutput {
                    exit_code: Some(2),
                    stdout: String::new(),
                    stderr: "error: unknown or unsupported command: review set --policy-stdin"
                        .to_string(),
                    timed_out: false,
                    truncated: false,
                },
                ["start", "--help"] => AfProbeOutput {
                    exit_code: Some(2),
                    stdout: String::new(),
                    stderr: "usage: af start [--effort worker=<low|medium|high|xhigh>]".to_string(),
                    timed_out: false,
                    truncated: false,
                },
                _ => ok_out(""),
            }),
        });
        let probe = AfCliCapabilityProbe::with_runner(Some(dir.clone()), runner);
        let caps = probe
            .probe_or_cached_with_env(ProbeRequest {
                home_dir: &dir,
                cwd: &dir,
                state_root_hint: None,
                af_bin_env: None,
                state_root_env: None,
                isolation_active: false,
                force_refresh: false,
            })
            .await;
        assert_eq!(caps.stage_models, FeatureSupport::Unsupported);
        assert_eq!(caps.parallel_review, FeatureSupport::Unsupported);
        assert_eq!(caps.effort_max, FeatureSupport::Unsupported);
        assert_eq!(caps.managed_cost_observation, FeatureSupport::Unsupported);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn help_fallback_parses_unambiguous_usage_for_parallel_review_and_effort_max() {
        let dir = temp_dir("help-usage");
        let _exe = write_locked_fake_af(&dir, "#!/bin/sh\necho ok\n");
        let runner = Arc::new(FakeRunner {
            calls: Arc::new(AtomicUsize::new(0)),
            caps_calls: Arc::new(AtomicUsize::new(0)),
            caps_delay: Duration::ZERO,
            handler: Arc::new(|args| match args {
                ["--version"] => ok_out("af 2.8.0\n"),
                ["capabilities", "--json"] => ok_out("{}"),
                ["--help"] => ok_out("usage: af status --board\n"),
                ["review", "set", "--help"] => AfProbeOutput {
                    exit_code: Some(0),
                    stdout: "usage: af review set --project <id> --policy-stdin\n".to_string(),
                    stderr: String::new(),
                    timed_out: false,
                    truncated: false,
                },
                ["start", "--help"] => AfProbeOutput {
                    exit_code: Some(0),
                    stdout: "usage: af start [--effort worker=<low|medium|high|xhigh|max>]\n"
                        .to_string(),
                    stderr: String::new(),
                    timed_out: false,
                    truncated: false,
                },
                _ => ok_out(""),
            }),
        });
        let probe = AfCliCapabilityProbe::with_runner(Some(dir.clone()), runner);
        let caps = probe
            .probe_or_cached_with_env(ProbeRequest {
                home_dir: &dir,
                cwd: &dir,
                state_root_hint: None,
                af_bin_env: None,
                state_root_env: None,
                isolation_active: false,
                force_refresh: false,
            })
            .await;
        assert_eq!(caps.stage_models, FeatureSupport::Unsupported);
        assert_eq!(caps.parallel_review, FeatureSupport::Supported);
        assert_eq!(caps.effort_max, FeatureSupport::Supported);
        assert_eq!(caps.effort_max_syntax, Some(EffortMaxSyntax::RolePrefixed));
        assert_eq!(caps.managed_cost_observation, FeatureSupport::Unsupported);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn truncated_and_invalid_json_fail_closed_and_invalidate_previous_success() {
        let dir = temp_dir("trunc");
        let _exe = write_locked_fake_af(&dir, "#!/bin/sh\necho ok\n");
        let mode = Arc::new(AtomicUsize::new(0));
        let mode_clone = Arc::clone(&mode);
        let runner = Arc::new(FakeRunner {
            calls: Arc::new(AtomicUsize::new(0)),
            caps_calls: Arc::new(AtomicUsize::new(0)),
            caps_delay: Duration::ZERO,
            handler: Arc::new(move |args| match args {
                ["--version"] => ok_out("af 2.9.0\n"),
                ["capabilities", "--json"] => match mode_clone.load(Ordering::SeqCst) {
                    0 => ok_out(
                        r#"{"schema":1,"version":"2.9.0","capabilities":{"effort_max":{"supported":true,"syntax":"plain"}}}"#,
                    ),
                    1 => AfProbeOutput {
                        exit_code: Some(0),
                        stdout: "x".repeat(PROBE_MAX_OUTPUT_BYTES),
                        stderr: String::new(),
                        timed_out: false,
                        truncated: true,
                    },
                    _ => {
                        ok_out(r#"{"schema":1,"capabilities":{"stage_models":{"supported":true}}}"#)
                    }
                },
                _ => ok_out(""),
            }),
        });
        let probe = AfCliCapabilityProbe::with_runner(Some(dir.clone()), runner).with_limits(
            Duration::from_secs(2),
            PROBE_MAX_OUTPUT_BYTES,
            Duration::from_secs(300),
            Duration::from_millis(20),
        );
        let req = ProbeRequest {
            home_dir: &dir,
            cwd: &dir,
            state_root_hint: None,
            af_bin_env: None,
            state_root_env: None,
            isolation_active: false,
            force_refresh: false,
        };
        assert_eq!(
            probe.probe_or_cached_with_env(req).await.effort_max,
            FeatureSupport::Supported
        );

        mode.store(1, Ordering::SeqCst);
        let _exe_v2 = write_locked_fake_af(&dir, "#!/bin/sh\necho truncated\n");
        let trunc_caps = probe
            .probe_or_cached_with_env(ProbeRequest {
                home_dir: &dir,
                cwd: &dir,
                state_root_hint: None,
                af_bin_env: None,
                state_root_env: None,
                isolation_active: false,
                force_refresh: false,
            })
            .await;
        assert_eq!(trunc_caps.effort_max, FeatureSupport::ProbeFailed);
        assert_eq!(
            probe
                .cached_capabilities()
                .expect("negative cache entry")
                .effort_max,
            FeatureSupport::ProbeFailed
        );

        mode.store(2, Ordering::SeqCst);
        let _exe_v3 = write_locked_fake_af(&dir, "#!/bin/sh\necho invalid-json-binary\n");
        let invalid_caps = probe
            .probe_or_cached_with_env(ProbeRequest {
                home_dir: &dir,
                cwd: &dir,
                state_root_hint: None,
                af_bin_env: None,
                state_root_env: None,
                isolation_active: false,
                force_refresh: false,
            })
            .await;
        assert_eq!(invalid_caps.stage_models, FeatureSupport::ProbeFailed);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn managed_cost_observation_requires_explicit_codex_usage_flag() {
        let dir = temp_dir("managed-cost");
        let _exe = write_locked_fake_af(&dir, "#!/bin/sh\necho ok\n");
        let mode = Arc::new(AtomicUsize::new(0));
        let mode_clone = Arc::clone(&mode);
        let runner = Arc::new(FakeRunner {
            calls: Arc::new(AtomicUsize::new(0)),
            caps_calls: Arc::new(AtomicUsize::new(0)),
            caps_delay: Duration::ZERO,
            handler: Arc::new(move |args| match args {
                ["--version"] => ok_out("af 2.9.0\n"),
                ["capabilities", "--json"] => match mode_clone.load(Ordering::SeqCst) {
                    0 => ok_out(
                        r#"{"schema":1,"version":"2.9.0","capabilities":{"managed_cost_observation":{"supported":true,"codex_usage_observed":true}}}"#,
                    ),
                    _ => ok_out(
                        r#"{"schema":1,"version":"2.9.0","capabilities":{"managed_cost_observation":{"supported":true,"codex_usage_observed":false}}}"#,
                    ),
                },
                _ => ok_out(""),
            }),
        });
        let probe = AfCliCapabilityProbe::with_runner(Some(dir.clone()), runner);
        assert_eq!(
            probe
                .probe_or_cached_with_env(ProbeRequest {
                    home_dir: &dir,
                    cwd: &dir,
                    state_root_hint: None,
                    af_bin_env: None,
                    state_root_env: None,
                    isolation_active: false,
                    force_refresh: false,
                })
                .await
                .managed_cost_observation,
            FeatureSupport::Supported
        );

        mode.store(1, Ordering::SeqCst);
        let _exe_v2 = write_locked_fake_af(&dir, "#!/bin/sh\necho no-codex-usage\n");
        assert_eq!(
            probe
                .probe_or_cached_with_env(ProbeRequest {
                    home_dir: &dir,
                    cwd: &dir,
                    state_root_hint: None,
                    af_bin_env: None,
                    state_root_env: None,
                    isolation_active: false,
                    force_refresh: false,
                })
                .await
                .managed_cost_observation,
            FeatureSupport::Unsupported
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn newly_created_lock_file_invalidates_quick_stat_cache() {
        let dir = temp_dir("new-lock");
        let exe = dir.join("af");
        std::fs::write(&exe, "#!/bin/sh\necho ok\n").expect("write af");
        std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let runner = Arc::new(FakeRunner {
            calls: Arc::new(AtomicUsize::new(0)),
            caps_calls: Arc::new(AtomicUsize::new(0)),
            caps_delay: Duration::ZERO,
            handler: Arc::new(|args| match args {
                ["--version"] => ok_out("af 2.9.0\n"),
                ["capabilities", "--json"] => ok_out(
                    r#"{"schema":1,"version":"2.9.0","capabilities":{"effort_max":{"supported":true,"syntax":"role_prefixed"}}}"#,
                ),
                _ => ok_out(""),
            }),
        });
        let probe = AfCliCapabilityProbe::with_runner(Some(dir.clone()), runner);
        let caps = probe
            .probe_or_cached_with_env(ProbeRequest {
                home_dir: &dir,
                cwd: &dir,
                state_root_hint: None,
                af_bin_env: Some(exe.to_str().expect("utf8")),
                state_root_env: None,
                isolation_active: false,
                force_refresh: false,
            })
            .await;
        assert_eq!(caps.effort_max, FeatureSupport::Supported);
        assert!(probe.cached_capabilities().is_some());

        std::fs::write(
            dir.join("tools.lock.json"),
            json!({ "schema": 1, "af": { "path": exe.display().to_string() } }).to_string(),
        )
        .expect("create lock");
        assert!(probe.cached_capabilities().is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn cached_summary_triggers_background_refresh_after_ttl_expiry() {
        let dir = temp_dir("ttl-refresh");
        let af_script = format!(
            "#!/bin/sh\nif [ \"$1\" = \"state-root\" ]; then printf '{{\"resolved\":\"{}/state-root\"}}\\n'; exit 0; fi\necho ok\n",
            dir.display()
        );
        let _exe = write_locked_fake_af(&dir, &af_script);
        let caps_calls = Arc::new(AtomicUsize::new(0));
        let runner = Arc::new(FakeRunner {
            calls: Arc::new(AtomicUsize::new(0)),
            caps_calls: Arc::clone(&caps_calls),
            caps_delay: Duration::ZERO,
            handler: Arc::new(|args| match args {
                ["--version"] => ok_out("af 2.9.0\n"),
                ["capabilities", "--json"] => ok_out(
                    r#"{"schema":1,"version":"2.9.0","capabilities":{"effort_max":{"supported":true,"syntax":"role_prefixed"}}}"#,
                ),
                _ => ok_out(""),
            }),
        });
        let probe = Arc::new(
            AfCliCapabilityProbe::with_runner(Some(dir.clone()), runner).with_limits(
                Duration::from_secs(2),
                PROBE_MAX_OUTPUT_BYTES,
                Duration::from_millis(120),
                Duration::from_millis(40),
            ),
        );
        let initial = probe.probe_or_cached(&dir, &dir, false).await;
        assert_eq!(initial.effort_max, FeatureSupport::Supported);
        assert_eq!(caps_calls.load(Ordering::SeqCst), 1);

        tokio::time::sleep(Duration::from_millis(150)).await;
        assert!(probe.cached_summary().is_none());
        let mut refreshed = false;
        for _ in 0..50 {
            if caps_calls.load(Ordering::SeqCst) >= 2 && probe.cached_capabilities().is_some() {
                refreshed = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        assert!(
            refreshed,
            "background refresh must repopulate cache after TTL expiry"
        );
        assert_eq!(
            probe
                .cached_summary()
                .expect("refreshed summary")
                .effort_max,
            FeatureSupport::Supported
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn lock_change_and_state_root_change_invalidate_cache_immediately() {
        let dir = temp_dir("lock-inval");
        let _exe = write_locked_fake_af(&dir, "#!/bin/sh\necho ok\n");
        let caps_calls = Arc::new(AtomicUsize::new(0));
        let runner = Arc::new(FakeRunner {
            calls: Arc::new(AtomicUsize::new(0)),
            caps_calls: Arc::clone(&caps_calls),
            caps_delay: Duration::ZERO,
            handler: Arc::new(|args| match args {
                ["--version"] => ok_out("af 2.9.0\n"),
                ["capabilities", "--json"] => ok_out(
                    r#"{"schema":1,"version":"2.9.0","capabilities":{"effort_max":{"supported":true,"syntax":"role_prefixed"}}}"#,
                ),
                _ => ok_out(""),
            }),
        });
        let probe = AfCliCapabilityProbe::with_runner(Some(dir.clone()), runner);
        let sr_a = dir.join("sr-a");
        let sr_b = dir.join("sr-b");
        std::fs::create_dir_all(&sr_a).expect("sr_a");
        std::fs::create_dir_all(&sr_b).expect("sr_b");

        let _ = probe
            .probe_or_cached_with_env(ProbeRequest {
                home_dir: &dir,
                cwd: &dir,
                state_root_hint: Some(&sr_a),
                af_bin_env: None,
                state_root_env: None,
                isolation_active: false,
                force_refresh: false,
            })
            .await;
        assert_eq!(caps_calls.load(Ordering::SeqCst), 1);

        let _ = probe
            .probe_or_cached_with_env(ProbeRequest {
                home_dir: &dir,
                cwd: &dir,
                state_root_hint: Some(&sr_b),
                af_bin_env: None,
                state_root_env: None,
                isolation_active: false,
                force_refresh: false,
            })
            .await;
        assert_eq!(caps_calls.load(Ordering::SeqCst), 2);

        let lock_path = dir.join("tools.lock.json");
        let mut lock_json: Value =
            serde_json::from_slice(&std::fs::read(&lock_path).expect("read lock")).expect("json");
        lock_json["af"]["version"] = json!("2.9.0-rev2");
        std::fs::write(&lock_path, lock_json.to_string()).expect("rewrite lock");
        assert!(probe.cached_capabilities().is_none());

        let _ = probe
            .probe_or_cached_with_env(ProbeRequest {
                home_dir: &dir,
                cwd: &dir,
                state_root_hint: Some(&sr_b),
                af_bin_env: None,
                state_root_env: None,
                isolation_active: false,
                force_refresh: false,
            })
            .await;
        assert_eq!(caps_calls.load(Ordering::SeqCst), 3);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn single_flight_coalesces_concurrent_probes_for_same_digest() {
        let dir = temp_dir("single-flight");
        let _exe = write_locked_fake_af(&dir, "#!/bin/sh\necho ok\n");
        let caps_calls = Arc::new(AtomicUsize::new(0));
        let runner = Arc::new(FakeRunner {
            calls: Arc::new(AtomicUsize::new(0)),
            caps_calls: Arc::clone(&caps_calls),
            caps_delay: Duration::from_millis(50),
            handler: Arc::new(|args| match args {
                ["--version"] => ok_out("af 2.9.0\n"),
                ["capabilities", "--json"] => ok_out(
                    r#"{"schema":1,"version":"2.9.0","capabilities":{"effort_max":{"supported":true,"syntax":"role_prefixed"}}}"#,
                ),
                _ => ok_out(""),
            }),
        });
        let probe = Arc::new(AfCliCapabilityProbe::with_runner(Some(dir.clone()), runner));
        let futs = (0..8).map(|_| {
            let p = Arc::clone(&probe);
            let d = dir.clone();
            tokio::spawn(async move {
                p.probe_or_cached_with_env(ProbeRequest {
                    home_dir: &d,
                    cwd: &d,
                    state_root_hint: None,
                    af_bin_env: None,
                    state_root_env: None,
                    isolation_active: false,
                    force_refresh: false,
                })
                .await
            })
        });
        let results = futures_util::future::join_all(futs).await;
        for res in results {
            assert_eq!(res.expect("join").effort_max, FeatureSupport::Supported);
        }
        assert_eq!(caps_calls.load(Ordering::SeqCst), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn gc_run_is_supported_only_when_the_usage_lists_the_run_flag() {
        let listed = ok_out("usage: af gc [--apply] | af gc --run <uuidv7> | af doctor");
        assert_eq!(parse_gc_run_from_help(&listed), FeatureSupport::Supported);
        let unlisted = ok_out("usage: af gc [--apply] | af start --run <uuidv7> | af doctor");
        assert_eq!(
            parse_gc_run_from_help(&unlisted),
            FeatureSupport::Unsupported
        );
        let cut = AfProbeOutput {
            truncated: true,
            ..ok_out("usage: af gc [--apply]")
        };
        assert_eq!(parse_gc_run_from_help(&cut), FeatureSupport::ProbeFailed);
    }

    #[tokio::test]
    async fn refresh_marks_capabilities_unavailable_without_running_unverified_binary() {
        let dir = temp_dir("refresh-fail-closed");
        let empty_home = dir.join("empty-home");
        let state_root = dir.join("state-root");
        std::fs::create_dir_all(&empty_home).expect("empty_home");
        std::fs::create_dir_all(&state_root).expect("state_root");

        let expected_af = dir.join("af-expected");
        std::fs::write(&expected_af, "#!/bin/sh\necho ok\n").expect("write expected af");
        std::fs::set_permissions(&expected_af, std::fs::Permissions::from_mode(0o755))
            .expect("chmod expected af");
        std::fs::write(
            state_root.join("tools.lock.json"),
            json!({ "schema": 1, "af": { "path": expected_af.display().to_string() } }).to_string(),
        )
        .expect("write state root lock");

        let failing_af = dir.join("af-state-root-fail");
        std::fs::write(&failing_af, "#!/bin/sh\nexit 1\n").expect("write failing af");
        std::fs::set_permissions(&failing_af, std::fs::Permissions::from_mode(0o755))
            .expect("chmod failing af");

        let mismatched_af = dir.join("af-lock-mismatch");
        std::fs::write(
            &mismatched_af,
            format!(
                "#!/bin/sh\nif [ \"$1\" = \"state-root\" ]; then printf '{{\"resolved\":\"{}\"}}\\n'; exit 0; fi\necho ok\n",
                state_root.display()
            ),
        )
        .expect("write mismatched af");
        std::fs::set_permissions(&mismatched_af, std::fs::Permissions::from_mode(0o755))
            .expect("chmod mismatched af");

        let calls = Arc::new(AtomicUsize::new(0));
        let runner = Arc::new(FakeRunner {
            calls: Arc::clone(&calls),
            caps_calls: Arc::new(AtomicUsize::new(0)),
            caps_delay: Duration::ZERO,
            handler: Arc::new(|args| match args {
                ["--version"] => ok_out("af 2.9.0\n"),
                ["capabilities", "--json"] => ok_out(
                    r#"{"schema":1,"version":"2.9.0","capabilities":{"effort_max":{"supported":true,"syntax":"role_prefixed"},"gc_run":{"supported":true}}}"#,
                ),
                _ => ok_out(""),
            }),
        });
        let probe = AfCliCapabilityProbe::with_runner(Some(empty_home.clone()), runner);

        let expected_af_str = expected_af.display().to_string();
        let state_root_str = state_root.display().to_string();
        probe
            .refresh_from_with_env(
                &empty_home,
                Some(&expected_af_str),
                Some(&state_root_str),
                false,
            )
            .await;
        assert_eq!(
            probe
                .cached_capabilities()
                .expect("warmed capabilities")
                .gc_run,
            FeatureSupport::Supported
        );
        calls.store(0, Ordering::SeqCst);

        let failing_af_str = failing_af.display().to_string();
        probe
            .refresh_from_with_env(&empty_home, Some(&failing_af_str), None, false)
            .await;
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        let after_state_root_err = probe
            .cached_capabilities()
            .expect("cached unavailable entry after state-root error");
        assert!(after_state_root_err.executable_path.as_os_str().is_empty());
        assert_eq!(after_state_root_err.gc_run, FeatureSupport::ProbeFailed);
        assert_eq!(after_state_root_err.effort_max, FeatureSupport::ProbeFailed);
        assert_eq!(
            after_state_root_err.stage_models,
            FeatureSupport::ProbeFailed
        );

        probe
            .refresh_from_with_env(
                &empty_home,
                Some(&expected_af_str),
                Some(&state_root_str),
                false,
            )
            .await;
        assert_eq!(
            probe
                .cached_capabilities()
                .expect("rewarmed capabilities")
                .gc_run,
            FeatureSupport::Supported
        );
        calls.store(0, Ordering::SeqCst);

        let mismatched_af_str = mismatched_af.display().to_string();
        probe
            .refresh_from_with_env(&empty_home, Some(&mismatched_af_str), None, false)
            .await;
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        let after_lock_err = probe
            .cached_capabilities()
            .expect("cached unavailable entry after lock mismatch");
        assert!(after_lock_err.executable_path.as_os_str().is_empty());
        assert_eq!(after_lock_err.gc_run, FeatureSupport::MissingDependency);
        assert_eq!(after_lock_err.effort_max, FeatureSupport::MissingDependency);
        assert_eq!(
            after_lock_err.stage_models,
            FeatureSupport::MissingDependency
        );

        probe
            .refresh_from_with_env(&empty_home, None, None, false)
            .await;
        assert_eq!(calls.load(Ordering::SeqCst), 0);
        let after_missing = probe
            .cached_capabilities()
            .expect("cached missing dependency entry");
        assert!(after_missing.executable_path.as_os_str().is_empty());
        assert_eq!(after_missing.gc_run, FeatureSupport::MissingDependency);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn stale_refresh_failure_does_not_overwrite_newer_success() {
        let dir = temp_dir("refresh-gen-order");
        let empty_home = dir.join("empty-home");
        let state_root = dir.join("state-root");
        std::fs::create_dir_all(&empty_home).expect("empty_home");
        std::fs::create_dir_all(&state_root).expect("state_root");

        let expected_af = dir.join("af-expected");
        std::fs::write(&expected_af, "#!/bin/sh\necho ok\n").expect("write expected af");
        std::fs::set_permissions(&expected_af, std::fs::Permissions::from_mode(0o755))
            .expect("chmod expected af");
        std::fs::write(
            state_root.join("tools.lock.json"),
            json!({ "schema": 1, "af": { "path": expected_af.display().to_string() } }).to_string(),
        )
        .expect("write state root lock");

        let runner = Arc::new(FakeRunner {
            calls: Arc::new(AtomicUsize::new(0)),
            caps_calls: Arc::new(AtomicUsize::new(0)),
            caps_delay: Duration::ZERO,
            handler: Arc::new(|args| match args {
                ["--version"] => ok_out("af 2.9.0\n"),
                ["capabilities", "--json"] => ok_out(
                    r#"{"schema":1,"version":"2.9.0","capabilities":{"effort_max":{"supported":true,"syntax":"role_prefixed"},"gc_run":{"supported":true}}}"#,
                ),
                _ => ok_out(""),
            }),
        });
        let probe = AfCliCapabilityProbe::with_runner(Some(empty_home.clone()), runner);

        let stale_gen = probe.allocate_generation();
        let newer_gen = probe.allocate_generation();
        let expected_af_str = expected_af.display().to_string();
        let state_root_str = state_root.display().to_string();
        probe
            .refresh_from_with_env_and_generation(
                &empty_home,
                Some(&expected_af_str),
                Some(&state_root_str),
                false,
                newer_gen,
            )
            .await;
        assert_eq!(
            probe.cached_capabilities().expect("newer success").gc_run,
            FeatureSupport::Supported
        );

        let stale_err = AfInvokeError {
            code: "state_root_resolution_failed",
            message: "stale failure".to_string(),
        };
        probe.store_launch_unavailable(&stale_err, stale_gen);
        let after_stale = probe
            .cached_capabilities()
            .expect("newer success must remain after stale failure");
        assert_eq!(after_stale.executable_path, expected_af);
        assert_eq!(after_stale.gc_run, FeatureSupport::Supported);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cached_version_rejects_unavailable_empty_and_probe_failure_entries() {
        let probe = AfCliCapabilityProbe::new(None);
        assert_eq!(probe.cached_version(), None);

        let gen1 = probe.allocate_generation();
        let err = AfInvokeError {
            code: "tools_lock_missing",
            message: "missing".to_string(),
        };
        probe.store_launch_unavailable(&err, gen1);
        assert_eq!(probe.cached_version(), None);

        let gen2 = probe.allocate_generation();
        let key = CacheKey {
            executable_path: PathBuf::from("/usr/local/bin/af"),
            state_root: None,
        };
        let empty_ver = AfCliCapabilities::unavailable_all(
            PathBuf::from("/usr/local/bin/af"),
            "abc".to_string(),
            "   ".to_string(),
            FeatureSupport::Unsupported,
        );
        probe.store_cache(key.clone(), None, empty_ver, gen2);
        assert_eq!(probe.cached_version(), None);

        let gen3 = probe.allocate_generation();
        let failed_ver = AfCliCapabilities::unavailable_all(
            PathBuf::from("/usr/local/bin/af"),
            "abc".to_string(),
            "2.9.0".to_string(),
            FeatureSupport::ProbeFailed,
        );
        probe.store_cache(key.clone(), None, failed_ver, gen3);
        assert_eq!(probe.cached_version(), None);

        let gen4 = probe.allocate_generation();
        let healthy = AfCliCapabilities::unavailable_all(
            PathBuf::from("/usr/local/bin/af"),
            "abc".to_string(),
            "2.9.0".to_string(),
            FeatureSupport::Unsupported,
        );
        probe.store_cache(key, None, healthy, gen4);
        assert_eq!(probe.cached_version().as_deref(), Some("2.9.0"));
    }
}
