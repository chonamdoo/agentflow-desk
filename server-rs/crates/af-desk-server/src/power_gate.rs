use std::fmt;
use std::process::{Child, Command as StdCommand, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use tokio::process::Command as TokioCommand;
use tokio::sync::{Mutex as AsyncMutex, watch};
pub use tokio::time::timeout;

#[cfg(target_os = "macos")]
const DEFAULT_SETTLE_COOLDOWN_MS: u64 = 10_000;
#[cfg(any(target_os = "macos", test))]
const DEFAULT_PROBE_TTL_MS: u64 = 1_000;
const MACOS_PROBE_TIMEOUT: Duration = Duration::from_secs(2);
#[cfg(target_os = "macos")]
const MACOS_POLL_INTERVAL: Duration = Duration::from_secs(5);

fn lock_unpoisoned<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PowerGateDeferReason {
    Unsettled,
    DarkWake,
    PowerEpochChanged,
    Released,
}

impl PowerGateDeferReason {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Unsettled => "unsettled",
            Self::DarkWake => "dark_wake",
            Self::PowerEpochChanged => "power_epoch_changed",
            Self::Released => "released",
        }
    }
}

impl fmt::Display for PowerGateDeferReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

pub struct AwakeHoldGuard {
    release: Option<Box<dyn FnOnce() + Send>>,
}

impl AwakeHoldGuard {
    pub fn noop() -> Self {
        Self { release: None }
    }

    pub fn new(release: impl FnOnce() + Send + 'static) -> Self {
        Self {
            release: Some(Box::new(release)),
        }
    }
}

impl Drop for AwakeHoldGuard {
    fn drop(&mut self) {
        if let Some(f) = self.release.take() {
            f();
        }
    }
}

struct TurnCountRollback {
    state: Option<Arc<TurnKeepAwake>>,
}

impl TurnCountRollback {
    fn disarm(&mut self) {
        self.state = None;
    }
}

impl Drop for TurnCountRollback {
    fn drop(&mut self) {
        if let Some(state) = self.state.take() {
            let dropped = {
                let mut inner = lock_unpoisoned(&state.inner);
                inner.active_turns = inner.active_turns.saturating_sub(1);
                (inner.active_turns == 0)
                    .then(|| inner.hold.take())
                    .flatten()
            };
            drop(dropped);
        }
    }
}

pub trait PowerStateProvider: Send + Sync {
    fn state(&self) -> (bool, bool, u64);
    fn hold_awake(&self, reason: &str) -> AwakeHoldGuard;
    fn awake_now_ms(&self) -> u64;
    fn wall_now_ms(&self) -> u64;

    fn is_hold_alive(&self) -> bool {
        true
    }

    fn is_dark_wake(&self) -> bool {
        self.state().0
    }
    fn is_settled(&self) -> bool {
        self.state().1
    }
    fn epoch(&self) -> u64 {
        self.state().2
    }
    fn state_snapshot(&self) -> PowerGateSnapshot {
        let (dark_wake, settled, epoch) = self.state();
        PowerGateSnapshot {
            settled,
            full_wake: settled && !dark_wake,
            epoch,
            awake_now: self.awake_now_ms(),
            wall_now: self.wall_now_ms(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PowerGateSnapshot {
    pub settled: bool,
    pub full_wake: bool,
    pub epoch: u64,
    pub awake_now: u64,
    pub wall_now: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PowerGateDecision {
    Allowed {
        epoch: u64,
        awake_elapsed_ms: u64,
        wall_elapsed_ms: u64,
    },
    Deferred {
        reason: PowerGateDeferReason,
        initial_epoch: u64,
        current_epoch: u64,
    },
}

pub struct BackgroundRunLease {
    provider: Arc<dyn PowerStateProvider>,
    initial_epoch: u64,
    start_awake_ms: u64,
    start_wall_ms: u64,
    hold: Mutex<Option<AwakeHoldGuard>>,
    released: AtomicBool,
}

impl BackgroundRunLease {
    pub fn awake_elapsed_ms(&self) -> u64 {
        self.provider
            .awake_now_ms()
            .saturating_sub(self.start_awake_ms)
    }

    pub fn wall_elapsed_ms(&self) -> u64 {
        self.provider
            .wall_now_ms()
            .saturating_sub(self.start_wall_ms)
    }

    pub fn before_delivery(&self) -> PowerGateDecision {
        let (dark_wake, settled, current_epoch) = self.provider.state();
        let reason = if self.released.load(Ordering::Acquire) {
            PowerGateDeferReason::Released
        } else if !settled {
            PowerGateDeferReason::Unsettled
        } else if dark_wake {
            PowerGateDeferReason::DarkWake
        } else if current_epoch != self.initial_epoch {
            PowerGateDeferReason::PowerEpochChanged
        } else {
            return PowerGateDecision::Allowed {
                epoch: current_epoch,
                awake_elapsed_ms: self.awake_elapsed_ms(),
                wall_elapsed_ms: self.wall_elapsed_ms(),
            };
        };
        PowerGateDecision::Deferred {
            reason,
            initial_epoch: self.initial_epoch,
            current_epoch,
        }
    }

    pub fn release(&self) {
        if !self.released.swap(true, Ordering::AcqRel) {
            drop(lock_unpoisoned(&self.hold).take());
        }
    }
}

impl Drop for BackgroundRunLease {
    fn drop(&mut self) {
        self.release();
    }
}

pub struct BeforeDeliveryGate {
    pub power_gate: Arc<PowerGate>,
    pub lease: BackgroundRunLease,
}

impl BeforeDeliveryGate {
    pub fn new(power_gate: Arc<PowerGate>, lease: BackgroundRunLease) -> Self {
        Self { power_gate, lease }
    }

    pub async fn revalidate(&self) -> Result<(), PowerGateDeferReason> {
        self.power_gate.refresh().await;
        match self.lease.before_delivery() {
            PowerGateDecision::Allowed { .. } => Ok(()),
            PowerGateDecision::Deferred { reason, .. } => Err(reason),
        }
    }
}

#[derive(Clone)]
pub struct BackgroundRunPower {
    provider: Arc<dyn PowerStateProvider>,
}

impl BackgroundRunPower {
    pub fn new(provider: Arc<dyn PowerStateProvider>) -> Self {
        Self { provider }
    }

    pub fn fail_closed() -> Self {
        Self::new(create_fail_closed())
    }

    pub fn check_full_wake(&self) -> bool {
        self.provider.is_settled() && !self.provider.is_dark_wake()
    }

    pub fn current_epoch(&self) -> u64 {
        self.provider.epoch()
    }

    pub fn snapshot(&self) -> PowerGateSnapshot {
        self.provider.state_snapshot()
    }

    pub fn hold_awake(&self, reason: &str) -> AwakeHoldGuard {
        self.provider.hold_awake(reason)
    }

    pub fn begin_run(&self, reason: &str) -> Result<BackgroundRunLease, PowerGateDeferReason> {
        let (dark_wake, settled, initial_epoch) = self.provider.state();
        if !settled {
            return Err(PowerGateDeferReason::Unsettled);
        }
        if dark_wake {
            return Err(PowerGateDeferReason::DarkWake);
        }
        Ok(BackgroundRunLease {
            start_awake_ms: self.provider.awake_now_ms(),
            start_wall_ms: self.provider.wall_now_ms(),
            hold: Mutex::new(Some(self.provider.hold_awake(reason))),
            provider: Arc::clone(&self.provider),
            initial_epoch,
            released: AtomicBool::new(false),
        })
    }
}

fn current_wall_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

struct FailClosedPowerStateProvider;

impl PowerStateProvider for FailClosedPowerStateProvider {
    fn state(&self) -> (bool, bool, u64) {
        (true, false, 0)
    }
    fn hold_awake(&self, _reason: &str) -> AwakeHoldGuard {
        AwakeHoldGuard::noop()
    }
    fn awake_now_ms(&self) -> u64 {
        0
    }
    fn wall_now_ms(&self) -> u64 {
        current_wall_ms()
    }
}

pub fn create_fail_closed() -> Arc<dyn PowerStateProvider> {
    Arc::new(FailClosedPowerStateProvider)
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PmsetSystemState {
    power_state: u32,
    has_graphics: bool,
}

impl PmsetSystemState {
    fn is_dark_wake(&self) -> bool {
        self.power_state < 4 || !self.has_graphics
    }
}

fn parse_pmset_systemstate(raw: &str) -> Option<PmsetSystemState> {
    let (mut has_caps, mut has_graphics, mut power_state) = (false, false, None);
    for line in raw.lines().map(str::trim) {
        if let Some(rest) = line.strip_prefix("Current System Capabilities are:") {
            has_caps = true;
            has_graphics = rest.split_whitespace().any(|tok| tok == "Graphics");
        } else if let Some(rest) = line.strip_prefix("Current Power State:") {
            power_state = rest.trim().parse::<u32>().ok();
        }
    }
    has_caps
        .then_some(power_state?)
        .map(|power_state| PmsetSystemState {
            power_state,
            has_graphics,
        })
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct IoregRootDomainState {
    sleep_wake_uuid: Option<String>,
    wake_type: Option<String>,
    system_capabilities: Option<u64>,
    current_power_state: Option<u32>,
}

impl IoregRootDomainState {
    fn is_dark_wake(&self) -> bool {
        self.wake_type.as_deref().is_some_and(|w| {
            let l = w.to_ascii_lowercase();
            l.contains("darkwake") || l.contains("maintenance") || l.contains("sleepservice")
        }) || self.system_capabilities.is_some_and(|c| (c & 0x02) == 0)
            || self.current_power_state.is_some_and(|s| s < 4)
    }

    fn derive_pmset_state(&self) -> Option<PmsetSystemState> {
        Some(PmsetSystemState {
            power_state: self.current_power_state?,
            has_graphics: (self.system_capabilities? & 0x02) != 0,
        })
    }
}

fn extract_ioreg_rhs<'a>(line: &'a str, key: &str) -> Option<&'a str> {
    Some(
        line.trim()
            .strip_prefix(&format!("\"{key}\""))?
            .trim_start()
            .strip_prefix('=')?
            .trim_start(),
    )
}

fn extract_quoted_value(line: &str, key: &str) -> Option<String> {
    let rest = extract_ioreg_rhs(line, key)?.strip_prefix('"')?;
    Some(rest[..rest.find('"')?].to_string())
}

fn extract_u64_value(line: &str, key: &str) -> Option<u64> {
    take_digits(extract_ioreg_rhs(line, key)?)?.parse().ok()
}

fn take_digits(s: &str) -> Option<&str> {
    let end = s.find(|c: char| !c.is_ascii_digit()).unwrap_or(s.len());
    (end > 0).then_some(&s[..end])
}

fn parse_ioreg_root_domain(raw: &str) -> Option<IoregRootDomainState> {
    if !raw.contains("IOPMrootDomain") {
        return None;
    }
    let (mut sleep_wake_uuid, mut wake_type, mut system_capabilities, mut current_power_state) =
        (None, None, None, None);
    for line in raw.lines() {
        sleep_wake_uuid = sleep_wake_uuid.or_else(|| extract_quoted_value(line, "SleepWakeUUID"));
        wake_type = wake_type.or_else(|| extract_quoted_value(line, "Wake Type"));
        system_capabilities =
            system_capabilities.or_else(|| extract_u64_value(line, "System Capabilities"));
        if current_power_state.is_none()
            && line.contains("\"IOPowerManagement\"")
            && let Some(pos) = line.find("\"CurrentPowerState\"=")
        {
            current_power_state = take_digits(&line[pos + "\"CurrentPowerState\"=".len()..])
                .and_then(|d| d.parse::<u32>().ok());
        }
    }
    if system_capabilities.is_none() && current_power_state.is_none() && sleep_wake_uuid.is_none() {
        return None;
    }
    Some(IoregRootDomainState {
        sleep_wake_uuid,
        wake_type,
        system_capabilities,
        current_power_state,
    })
}

fn parse_sysctl_field(raw: &str, name: &str) -> Option<u64> {
    let tail = raw[raw.find(name)? + name.len()..]
        .trim_start()
        .strip_prefix('=')?;
    take_digits(tail.trim_start())?.parse().ok()
}

fn parse_sysctl_waketime_ms(raw: &str) -> Option<u64> {
    let secs = parse_sysctl_field(raw, "sec")?;
    if secs == 0 {
        return Some(0);
    }
    let usec = parse_sysctl_field(raw, "usec").unwrap_or(0);
    Some(secs.saturating_mul(1000).saturating_add(usec / 1000))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct MacOsProbeSample {
    pmset: PmsetSystemState,
    ioreg: IoregRootDomainState,
    wake_time_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct WakeToken {
    sleep_wake_uuid: Option<String>,
    wake_time_ms: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct ProbeContext {
    require_pmset: bool,
    last_wake_token: Option<WakeToken>,
}

#[derive(Default)]
struct MacOsCachedState {
    awake_sample: bool,
    settled: bool,
    epoch: u64,
    last_wake_token: Option<WakeToken>,
    last_transition_awake_ms: Option<u64>,
    last_probe_awake_ms: Option<u64>,
    last_probe_wall_ms: Option<u64>,
}

type ChildSpawner = Box<dyn Fn() -> Option<Child> + Send + Sync>;

struct ProcessHoldPool {
    active_count: usize,
    child: Option<Child>,
    spawner: ChildSpawner,
}

struct ReapOnDrop(Option<Child>);

impl Drop for ReapOnDrop {
    fn drop(&mut self) {
        if let Some(child) = self.0.take() {
            reap_child_off_runtime(child);
        }
    }
}

impl ProcessHoldPool {
    fn new(spawner: impl Fn() -> Option<Child> + Send + Sync + 'static) -> Arc<Mutex<Self>> {
        Arc::new(Mutex::new(Self {
            active_count: 0,
            child: None,
            spawner: Box::new(spawner),
        }))
    }

    fn is_child_alive(pool: &Arc<Mutex<Self>>) -> bool {
        let mut guard = lock_unpoisoned(pool);
        guard
            .child
            .as_mut()
            .is_some_and(|c| matches!(c.try_wait(), Ok(None)))
    }

    fn hold(pool: &Arc<Mutex<Self>>) -> AwakeHoldGuard {
        let pool_ref = Arc::clone(pool);
        let stale_child = {
            let mut guard = lock_unpoisoned(pool);
            let stale = ReapOnDrop(
                guard
                    .child
                    .as_mut()
                    .is_some_and(|c| !matches!(c.try_wait(), Ok(None)))
                    .then(|| guard.child.take())
                    .flatten(),
            );
            if guard.child.is_none() {
                guard.child = (guard.spawner)();
            }
            guard.active_count = guard.active_count.saturating_add(1);
            stale
        };
        drop(stale_child);
        AwakeHoldGuard::new(move || {
            let child = {
                let mut guard = lock_unpoisoned(&pool_ref);
                guard.active_count = guard.active_count.saturating_sub(1);
                (guard.active_count == 0)
                    .then(|| guard.child.take())
                    .flatten()
            };
            if let Some(c) = child {
                reap_child_off_runtime(c);
            }
        })
    }
}

impl Drop for ProcessHoldPool {
    fn drop(&mut self) {
        if let Some(c) = self.child.take() {
            reap_child_off_runtime(c);
        }
    }
}

fn spawn_caffeinate_child() -> Option<Child> {
    let pid = std::process::id().to_string();
    let mut cmd = StdCommand::new("/usr/bin/caffeinate");
    crate::vault::scrub_std_command_env(&mut cmd);
    cmd.args(["-i", "-s", "-w", &pid])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .ok()
}

struct TurnKeepAwakeInner {
    enabled: bool,
    active_turns: usize,
    hold: Option<AwakeHoldGuard>,
}

struct TurnKeepAwake {
    transition_lock: Mutex<()>,
    inner: Mutex<TurnKeepAwakeInner>,
}

impl TurnKeepAwake {
    fn new(enabled: bool) -> Arc<Self> {
        Arc::new(Self {
            transition_lock: Mutex::new(()),
            inner: Mutex::new(TurnKeepAwakeInner {
                enabled,
                active_turns: 0,
                hold: None,
            }),
        })
    }
}

fn reap_child_off_runtime(mut child: Child) {
    let mut reap = move || {
        let _ = child.kill();
        let _ = child.wait();
    };
    if let Ok(h) = tokio::runtime::Handle::try_current() {
        drop(h.spawn_blocking(reap));
    } else {
        reap();
    }
}

pub struct MacOsPowerStateProvider {
    started_at: Instant,
    settle_cooldown_ms: u64,
    probe_ttl_ms: u64,
    state: Mutex<MacOsCachedState>,
    refresh_lock: AsyncMutex<()>,
    caffeinate_pool: Arc<Mutex<ProcessHoldPool>>,
}

impl MacOsPowerStateProvider {
    pub fn with_settle_and_ttl(settle_cooldown_ms: u64, probe_ttl_ms: u64) -> Self {
        Self {
            started_at: Instant::now(),
            settle_cooldown_ms,
            probe_ttl_ms,
            state: Mutex::new(MacOsCachedState::default()),
            refresh_lock: AsyncMutex::new(()),
            caffeinate_pool: ProcessHoldPool::new(spawn_caffeinate_child),
        }
    }

    fn is_probe_fresh(&self, now_awake_ms: u64, now_wall_ms: u64) -> bool {
        if self.probe_ttl_ms == 0 {
            return false;
        }
        let g = lock_unpoisoned(&self.state);
        g.last_probe_awake_ms
            .is_some_and(|t| now_awake_ms.saturating_sub(t) < self.probe_ttl_ms)
            && g.last_probe_wall_ms
                .is_some_and(|t| now_wall_ms.abs_diff(t) < self.probe_ttl_ms)
    }

    fn probe_context(&self) -> ProbeContext {
        let g = lock_unpoisoned(&self.state);
        ProbeContext {
            require_pmset: g.epoch == 0 || !g.settled || !g.awake_sample,
            last_wake_token: g.last_wake_token.clone(),
        }
    }

    fn apply_probe_sample(
        &self,
        sample: Option<MacOsProbeSample>,
        now_awake_ms: u64,
        now_wall_ms: u64,
    ) {
        let mut guard = lock_unpoisoned(&self.state);
        guard.last_probe_awake_ms = Some(now_awake_ms);
        guard.last_probe_wall_ms = Some(now_wall_ms);
        let Some(sample) = sample else {
            guard.awake_sample = false;
            guard.settled = false;
            return;
        };

        let dark_wake = sample.pmset.is_dark_wake() || sample.ioreg.is_dark_wake();
        let token = WakeToken {
            sleep_wake_uuid: sample.ioreg.sleep_wake_uuid,
            wake_time_ms: sample.wake_time_ms,
        };
        if guard.epoch == 0 {
            guard.epoch = 1;
            guard.last_wake_token = Some(token);
        } else if guard.last_wake_token.as_ref() != Some(&token)
            || (!guard.awake_sample && !dark_wake)
        {
            guard.epoch = guard.epoch.saturating_add(1);
            guard.last_wake_token = Some(token);
            guard.last_transition_awake_ms = Some(now_awake_ms);
        }

        let kernel_cooling = sample.wake_time_ms > 0
            && now_wall_ms.saturating_sub(sample.wake_time_ms) < self.settle_cooldown_ms;
        let transition_cooling = guard
            .last_transition_awake_ms
            .is_some_and(|t| now_awake_ms.saturating_sub(t) < self.settle_cooldown_ms);

        guard.awake_sample = !dark_wake;
        guard.settled = !dark_wake && !kernel_cooling && !transition_cooling;
    }

    async fn refresh_with_probe_and_clock<C, F, Fut>(&self, clock: C, probe: F)
    where
        C: Fn() -> (u64, u64),
        F: FnOnce(ProbeContext) -> Fut,
        Fut: std::future::Future<Output = Option<MacOsProbeSample>>,
    {
        let _refresh_guard = self.refresh_lock.lock().await;
        let (now_awake_ms, now_wall_ms) = clock();
        if self.is_probe_fresh(now_awake_ms, now_wall_ms) {
            return;
        }
        let ctx = self.probe_context();
        let sample = probe(ctx).await;
        let (post_awake_ms, post_wall_ms) = clock();
        self.apply_probe_sample(sample, post_awake_ms, post_wall_ms);
    }

    pub async fn refresh(&self) {
        self.refresh_with_probe_and_clock(
            || (self.awake_now_ms(), self.wall_now_ms()),
            run_macos_power_probe,
        )
        .await;
    }
}

impl Drop for MacOsPowerStateProvider {
    fn drop(&mut self) {
        if let Some(c) = lock_unpoisoned(&self.caffeinate_pool).child.take() {
            reap_child_off_runtime(c);
        }
    }
}

impl PowerStateProvider for MacOsPowerStateProvider {
    fn state(&self) -> (bool, bool, u64) {
        let g = lock_unpoisoned(&self.state);
        (!g.awake_sample, g.settled, g.epoch)
    }

    fn hold_awake(&self, _reason: &str) -> AwakeHoldGuard {
        ProcessHoldPool::hold(&self.caffeinate_pool)
    }

    fn is_hold_alive(&self) -> bool {
        ProcessHoldPool::is_child_alive(&self.caffeinate_pool)
    }

    fn awake_now_ms(&self) -> u64 {
        self.started_at.elapsed().as_millis() as u64
    }

    fn wall_now_ms(&self) -> u64 {
        current_wall_ms()
    }
}

async fn run_command_stdout(program: &str, args: &[&str]) -> Option<String> {
    let mut cmd = TokioCommand::new(program);
    crate::vault::scrub_child_command_env(&mut cmd);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let output = timeout(MACOS_PROBE_TIMEOUT, cmd.output())
        .await
        .ok()?
        .ok()?;
    if !output.status.success() {
        return None;
    }
    String::from_utf8(output.stdout).ok()
}

async fn probe_macos_power_with<PmsetFn, PmsetFut, IoregFn, IoregFut, SysctlFn, SysctlFut>(
    ctx: &ProbeContext,
    run_pmset: PmsetFn,
    run_ioreg: IoregFn,
    run_sysctl: SysctlFn,
) -> Option<MacOsProbeSample>
where
    PmsetFn: FnOnce() -> PmsetFut,
    PmsetFut: std::future::Future<Output = Option<String>>,
    IoregFn: FnOnce() -> IoregFut,
    IoregFut: std::future::Future<Output = Option<String>>,
    SysctlFn: FnOnce() -> SysctlFut,
    SysctlFut: std::future::Future<Output = Option<String>>,
{
    if ctx.require_pmset {
        let (pmset_out, ioreg_out, sysctl_out) =
            tokio::join!(run_pmset(), run_ioreg(), run_sysctl());
        return Some(MacOsProbeSample {
            pmset: parse_pmset_systemstate(&pmset_out?)?,
            ioreg: parse_ioreg_root_domain(&ioreg_out?)?,
            wake_time_ms: parse_sysctl_waketime_ms(&sysctl_out?)?,
        });
    }
    let (ioreg_out, sysctl_out) = tokio::join!(run_ioreg(), run_sysctl());
    let ioreg = parse_ioreg_root_domain(&ioreg_out?)?;
    let wake_time_ms = parse_sysctl_waketime_ms(&sysctl_out?)?;
    let token = WakeToken {
        sleep_wake_uuid: ioreg.sleep_wake_uuid.clone(),
        wake_time_ms,
    };
    let pmset = if ctx.last_wake_token.as_ref() != Some(&token) {
        parse_pmset_systemstate(&run_pmset().await?)?
    } else if let Some(derived) = ioreg.derive_pmset_state() {
        derived
    } else {
        parse_pmset_systemstate(&run_pmset().await?)?
    };
    Some(MacOsProbeSample {
        pmset,
        ioreg,
        wake_time_ms,
    })
}

async fn run_macos_power_probe(ctx: ProbeContext) -> Option<MacOsProbeSample> {
    probe_macos_power_with(
        &ctx,
        || run_command_stdout("/usr/bin/pmset", &["-g", "systemstate"]),
        || {
            run_command_stdout(
                "/usr/sbin/ioreg",
                &["-r", "-c", "IOPMrootDomain", "-d", "1"],
            )
        },
        || run_command_stdout("/usr/sbin/sysctl", &["-n", "kern.waketime"]),
    )
    .await
}

pub struct PowerGate {
    #[cfg(target_os = "macos")]
    macos_provider: Option<Arc<MacOsPowerStateProvider>>,
    default_provider: Arc<dyn PowerStateProvider>,
    #[cfg(any(test, feature = "test-support"))]
    test_provider: Mutex<Option<Arc<dyn PowerStateProvider>>>,
    turn_keep_awake: Arc<TurnKeepAwake>,
}

impl Default for PowerGate {
    fn default() -> Self {
        Self::new()
    }
}

pub(crate) fn resolve_test_power_state_file(
    test_flag: Option<&str>,
    raw_path: Option<std::ffi::OsString>,
) -> Option<std::path::PathBuf> {
    (test_flag.map(str::trim) == Some("1"))
        .then_some(raw_path)
        .flatten()
        .filter(|v| !v.is_empty())
        .map(std::path::PathBuf::from)
}

pub fn test_power_state_file_from_env() -> Option<std::path::PathBuf> {
    let flag = std::env::var(crate::providers::drivers::AFDESK_TEST_ENV_VAR).ok();
    resolve_test_power_state_file(
        flag.as_deref(),
        std::env::var_os("AFDESK_TEST_POWER_STATE_FILE"),
    )
}

struct FilePowerStateProvider(std::path::PathBuf);

impl PowerStateProvider for FilePowerStateProvider {
    fn state(&self) -> (bool, bool, u64) {
        std::fs::read_to_string(&self.0)
            .ok()
            .and_then(|raw| serde_json::from_str::<serde_json::Value>(&raw).ok())
            .map_or((true, false, 0), |v| {
                (
                    v["darkWake"].as_bool().unwrap_or(true),
                    v["settled"].as_bool().unwrap_or(false),
                    v["epoch"].as_u64().unwrap_or(0),
                )
            })
    }
    fn hold_awake(&self, _reason: &str) -> AwakeHoldGuard {
        AwakeHoldGuard::noop()
    }
    fn awake_now_ms(&self) -> u64 {
        0
    }
    fn wall_now_ms(&self) -> u64 {
        current_wall_ms()
    }
}

#[cfg(target_os = "macos")]
pub(crate) fn spawn_interval_loop<S, F, Fut>(
    period: Duration,
    mut state: S,
    mut shutdown_rx: watch::Receiver<bool>,
    mut on_tick: F,
) where
    S: Send + 'static,
    F: FnMut(S) -> Fut + Send + 'static,
    Fut: std::future::Future<Output = S> + Send,
{
    tokio::spawn(async move {
        let mut ticker = tokio::time::interval(period);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        ticker.tick().await;
        loop {
            tokio::select! {
                _ = ticker.tick() => {
                    if *shutdown_rx.borrow() {
                        break;
                    }
                    state = on_tick(state).await;
                }
                changed = shutdown_rx.changed() => {
                    if changed.is_err() || *shutdown_rx.borrow() {
                        break;
                    }
                }
            }
        }
    });
}

impl PowerGate {
    pub fn new() -> Self {
        if let Some(path) = test_power_state_file_from_env() {
            return Self::from_provider(Arc::new(FilePowerStateProvider(path)));
        }
        #[cfg(target_os = "macos")]
        {
            let macos = Arc::new(MacOsPowerStateProvider::with_settle_and_ttl(
                DEFAULT_SETTLE_COOLDOWN_MS,
                DEFAULT_PROBE_TTL_MS,
            ));
            Self {
                macos_provider: Some(Arc::clone(&macos)),
                default_provider: macos as Arc<dyn PowerStateProvider>,
                #[cfg(any(test, feature = "test-support"))]
                test_provider: Mutex::new(None),
                turn_keep_awake: TurnKeepAwake::new(true),
            }
        }
        #[cfg(not(target_os = "macos"))]
        Self::from_provider(create_fail_closed())
    }

    pub fn from_provider(provider: Arc<dyn PowerStateProvider>) -> Self {
        Self {
            #[cfg(target_os = "macos")]
            macos_provider: None,
            default_provider: provider,
            #[cfg(any(test, feature = "test-support"))]
            test_provider: Mutex::new(None),
            turn_keep_awake: TurnKeepAwake::new(true),
        }
    }

    fn ensure_hold_locked(&self, reason: &str) {
        let provider = self.active_provider();
        let has_hold = lock_unpoisoned(&self.turn_keep_awake.inner).hold.is_some();
        if !has_hold || !provider.is_hold_alive() {
            let new_guard = provider.hold_awake(reason);
            let old_guard = lock_unpoisoned(&self.turn_keep_awake.inner)
                .hold
                .replace(new_guard);
            drop(old_guard);
        }
    }

    fn apply_keep_awake_enabled_locked(&self, enabled: bool) {
        let (dropped, should_ensure) = {
            let mut inner = lock_unpoisoned(&self.turn_keep_awake.inner);
            inner.enabled = enabled;
            if !enabled {
                (inner.hold.take(), false)
            } else {
                (None, inner.active_turns > 0)
            }
        };
        drop(dropped);
        if should_ensure {
            self.ensure_hold_locked("active-turn");
        }
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_test_provider(&self, provider: Option<Arc<dyn PowerStateProvider>>) {
        let _tx = lock_unpoisoned(&self.turn_keep_awake.transition_lock);
        let dropped = lock_unpoisoned(&self.turn_keep_awake.inner).hold.take();
        drop(dropped);
        *lock_unpoisoned(&self.test_provider) = provider;
        let should_ensure = {
            let inner = lock_unpoisoned(&self.turn_keep_awake.inner);
            inner.enabled && inner.active_turns > 0
        };
        if should_ensure {
            self.ensure_hold_locked("active-turn");
        }
    }

    pub fn is_keep_awake_enabled(&self) -> bool {
        lock_unpoisoned(&self.turn_keep_awake.inner).enabled
    }

    pub fn active_turn_keep_awake_count(&self) -> usize {
        lock_unpoisoned(&self.turn_keep_awake.inner).active_turns
    }

    pub fn set_keep_awake_enabled(&self, enabled: bool) {
        let _tx = lock_unpoisoned(&self.turn_keep_awake.transition_lock);
        self.apply_keep_awake_enabled_locked(enabled);
    }

    pub fn sync_keep_awake_from_settings(&self, data_dir: &std::path::Path) -> bool {
        let _tx = lock_unpoisoned(&self.turn_keep_awake.transition_lock);
        let enabled =
            af_desk_db::read_desktop_keep_awake(&af_desk_db::read_settings_json(data_dir));
        self.apply_keep_awake_enabled_locked(enabled);
        enabled
    }

    fn register_turn_hold_locked(&self, reason: &str, setting_enabled: bool) -> TurnCountRollback {
        let state = Arc::clone(&self.turn_keep_awake);
        let should_hold = {
            let mut inner = lock_unpoisoned(&state.inner);
            inner.active_turns = inner.active_turns.saturating_add(1);
            inner.enabled && setting_enabled
        };
        let rollback = TurnCountRollback {
            state: Some(Arc::clone(&state)),
        };
        if should_hold {
            self.ensure_hold_locked(reason);
        }
        rollback
    }

    fn finish_turn_hold_guard(state: Arc<TurnKeepAwake>) -> AwakeHoldGuard {
        AwakeHoldGuard::new(move || {
            let _tx = lock_unpoisoned(&state.transition_lock);
            let dropped = {
                let mut inner = lock_unpoisoned(&state.inner);
                inner.active_turns = inner.active_turns.saturating_sub(1);
                (inner.active_turns == 0)
                    .then(|| inner.hold.take())
                    .flatten()
            };
            drop(dropped);
        })
    }

    pub fn hold_for_active_turn(&self, reason: &str, setting_enabled: bool) -> AwakeHoldGuard {
        let state = Arc::clone(&self.turn_keep_awake);
        let tx = lock_unpoisoned(&state.transition_lock);
        let mut rollback = self.register_turn_hold_locked(reason, setting_enabled);
        rollback.disarm();
        drop(tx);
        Self::finish_turn_hold_guard(state)
    }

    fn hold_for_active_turn_with_settings_with_reader<F>(
        &self,
        reason: &str,
        read_setting: F,
    ) -> AwakeHoldGuard
    where
        F: FnOnce() -> bool,
    {
        let state = Arc::clone(&self.turn_keep_awake);
        let tx = lock_unpoisoned(&state.transition_lock);
        let enabled = read_setting();
        let dropped = {
            let mut inner = lock_unpoisoned(&state.inner);
            inner.enabled = enabled;
            (!enabled).then(|| inner.hold.take()).flatten()
        };
        drop(dropped);
        let mut rollback = self.register_turn_hold_locked(reason, enabled);
        rollback.disarm();
        drop(tx);
        Self::finish_turn_hold_guard(state)
    }

    pub fn hold_for_active_turn_with_settings(
        &self,
        reason: &str,
        data_dir: &std::path::Path,
    ) -> AwakeHoldGuard {
        self.hold_for_active_turn_with_settings_with_reader(reason, || {
            af_desk_db::read_desktop_keep_awake(&af_desk_db::read_settings_json(data_dir))
        })
    }

    pub fn active_provider(&self) -> Arc<dyn PowerStateProvider> {
        #[cfg(any(test, feature = "test-support"))]
        if let Some(provider) = lock_unpoisoned(&self.test_provider).as_ref() {
            return Arc::clone(provider);
        }
        Arc::clone(&self.default_provider)
    }

    pub fn power(&self) -> BackgroundRunPower {
        BackgroundRunPower::new(self.active_provider())
    }

    pub async fn refresh(&self) {
        #[cfg(target_os = "macos")]
        {
            #[cfg(any(test, feature = "test-support"))]
            if lock_unpoisoned(&self.test_provider).is_some() {
                return;
            }
            if let Some(ref provider) = self.macos_provider {
                provider.refresh().await;
            }
        }
    }

    pub fn spawn_poller(self: &Arc<Self>, mut shutdown_rx: watch::Receiver<bool>) {
        #[cfg(target_os = "macos")]
        if self.macos_provider.is_some() {
            spawn_interval_loop(
                MACOS_POLL_INTERVAL,
                Arc::clone(self),
                shutdown_rx,
                |gate| async move {
                    gate.refresh().await;
                    gate
                },
            );
            return;
        }
        let _ = &mut shutdown_rx;
    }
}

#[derive(Debug, Clone, Default)]
pub struct FakePowerStats {
    pub active_holds: usize,
    pub total_holds_acquired: usize,
    pub total_holds_released: usize,
}

struct FakePowerStateInner {
    dark_wake: bool,
    settled: bool,
    epoch: u64,
    awake_ms: u64,
    wall_ms: u64,
    stats: FakePowerStats,
}

pub struct FakePowerStateProvider {
    inner: Arc<Mutex<FakePowerStateInner>>,
}

impl FakePowerStateProvider {
    pub fn new(dark_wake: bool, settled: bool, epoch: u64) -> Arc<Self> {
        Arc::new(Self {
            inner: Arc::new(Mutex::new(FakePowerStateInner {
                dark_wake,
                settled,
                epoch,
                awake_ms: 10_000,
                wall_ms: 1_700_000_000_000,
                stats: FakePowerStats::default(),
            })),
        })
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_dark_wake(&self, dark_wake: bool) {
        lock_unpoisoned(&self.inner).dark_wake = dark_wake;
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn set_settled(&self, settled: bool) {
        lock_unpoisoned(&self.inner).settled = settled;
    }

    pub fn bump_epoch(&self) {
        let mut guard = lock_unpoisoned(&self.inner);
        guard.epoch = guard.epoch.saturating_add(1);
    }

    #[cfg(any(test, feature = "test-support"))]
    pub fn advance_clock(&self, delta_awake_ms: u64, delta_wall_ms: u64) {
        let mut guard = lock_unpoisoned(&self.inner);
        guard.awake_ms = guard.awake_ms.saturating_add(delta_awake_ms);
        guard.wall_ms = guard.wall_ms.saturating_add(delta_wall_ms);
    }

    pub fn stats(&self) -> FakePowerStats {
        lock_unpoisoned(&self.inner).stats.clone()
    }
}

impl PowerStateProvider for FakePowerStateProvider {
    fn state(&self) -> (bool, bool, u64) {
        let g = lock_unpoisoned(&self.inner);
        (g.dark_wake, g.settled, g.epoch)
    }
    fn awake_now_ms(&self) -> u64 {
        lock_unpoisoned(&self.inner).awake_ms
    }
    fn wall_now_ms(&self) -> u64 {
        lock_unpoisoned(&self.inner).wall_ms
    }

    fn hold_awake(&self, _reason: &str) -> AwakeHoldGuard {
        let inner = Arc::clone(&self.inner);
        {
            let mut guard = lock_unpoisoned(&inner);
            guard.stats.active_holds += 1;
            guard.stats.total_holds_acquired += 1;
        }
        AwakeHoldGuard::new(move || {
            let mut guard = lock_unpoisoned(&inner);
            guard.stats.active_holds = guard.stats.active_holds.saturating_sub(1);
            guard.stats.total_holds_released += 1;
        })
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};

    use super::*;

    #[derive(Debug, Clone, PartialEq, Eq)]
    enum RunGateOutcome<T> {
        Delivered {
            value: T,
            epoch: u64,
            awake_elapsed_ms: u64,
            wall_elapsed_ms: u64,
        },
        Deferred {
            reason: PowerGateDeferReason,
            initial_epoch: u64,
            current_epoch: u64,
            awake_elapsed_ms: u64,
            wall_elapsed_ms: u64,
        },
    }

    async fn run_gate<TPrepared, TDelivered, E, PrepFn, PrepFut, DelivFn, DelivFut>(
        power: &BackgroundRunPower,
        reason: &str,
        prepare: PrepFn,
        deliver: DelivFn,
    ) -> Result<RunGateOutcome<TDelivered>, E>
    where
        PrepFn: FnOnce(&BackgroundRunLease) -> PrepFut,
        PrepFut: std::future::Future<Output = Result<TPrepared, E>>,
        DelivFn: FnOnce(TPrepared, &BackgroundRunLease) -> DelivFut,
        DelivFut: std::future::Future<Output = Result<TDelivered, E>>,
    {
        let lease = match power.begin_run(reason) {
            Ok(lease) => lease,
            Err(reason) => {
                let epoch = power.current_epoch();
                return Ok(RunGateOutcome::Deferred {
                    reason,
                    initial_epoch: epoch,
                    current_epoch: epoch,
                    awake_elapsed_ms: 0,
                    wall_elapsed_ms: 0,
                });
            }
        };

        let prepared = prepare(&lease).await?;
        match lease.before_delivery() {
            PowerGateDecision::Deferred {
                reason,
                initial_epoch,
                current_epoch,
            } => {
                let awake_elapsed_ms = lease.awake_elapsed_ms();
                let wall_elapsed_ms = lease.wall_elapsed_ms();
                lease.release();
                Ok(RunGateOutcome::Deferred {
                    reason,
                    initial_epoch,
                    current_epoch,
                    awake_elapsed_ms,
                    wall_elapsed_ms,
                })
            }
            PowerGateDecision::Allowed {
                epoch,
                awake_elapsed_ms,
                wall_elapsed_ms,
            } => {
                let value = deliver(prepared, &lease).await?;
                lease.release();
                Ok(RunGateOutcome::Delivered {
                    value,
                    epoch,
                    awake_elapsed_ms,
                    wall_elapsed_ms,
                })
            }
        }
    }

    #[tokio::test]
    async fn fail_closed_defers_without_delivering() {
        let power = BackgroundRunPower::fail_closed();
        assert!(!power.snapshot().settled);
        assert!(!power.check_full_wake());

        let gate_fail_closed = PowerGate::from_provider(create_fail_closed());
        gate_fail_closed.refresh().await;
        assert!(!gate_fail_closed.power().check_full_wake());
        assert!(gate_fail_closed.power().begin_run("fail-closed").is_err());

        let delivered = Arc::new(AtomicUsize::new(0));
        let d_flag = Arc::clone(&delivered);
        let outcome = run_gate(
            &power,
            "fail-closed-check",
            |_| async { Ok::<_, ()>("prepared") },
            |_, _| async move {
                d_flag.fetch_add(1, Ordering::SeqCst);
                Ok("never")
            },
        )
        .await
        .expect("run_gate");

        assert_eq!(
            outcome,
            RunGateOutcome::Deferred {
                reason: PowerGateDeferReason::Unsettled,
                initial_epoch: 0,
                current_epoch: 0,
                awake_elapsed_ms: 0,
                wall_elapsed_ms: 0,
            }
        );
        assert_eq!(delivered.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn defers_immediately_during_dark_wake_or_unsettled_without_hold_awake() {
        let dark_fake = FakePowerStateProvider::new(true, true, 3);
        let dark_power =
            BackgroundRunPower::new(Arc::clone(&dark_fake) as Arc<dyn PowerStateProvider>);
        assert!(dark_power.snapshot().settled);
        assert!(!dark_power.check_full_wake());

        let prepared = Arc::new(AtomicUsize::new(0));
        let delivered = Arc::new(AtomicUsize::new(0));
        let p_flag = Arc::clone(&prepared);
        let d_flag = Arc::clone(&delivered);
        let dark_outcome = run_gate(
            &dark_power,
            "scheduled-check",
            |_| async move {
                p_flag.fetch_add(1, Ordering::SeqCst);
                Ok::<_, ()>("prepared")
            },
            |_, _| async move {
                d_flag.fetch_add(1, Ordering::SeqCst);
                Ok("delivered")
            },
        )
        .await
        .expect("dark_outcome");

        assert_eq!(
            dark_outcome,
            RunGateOutcome::Deferred {
                reason: PowerGateDeferReason::DarkWake,
                initial_epoch: 3,
                current_epoch: 3,
                awake_elapsed_ms: 0,
                wall_elapsed_ms: 0,
            }
        );
        assert_eq!(prepared.load(Ordering::SeqCst), 0);
        assert_eq!(delivered.load(Ordering::SeqCst), 0);
        assert_eq!(dark_fake.stats().total_holds_acquired, 0);

        let unsettled_fake = FakePowerStateProvider::new(false, false, 4);
        let unsettled_power =
            BackgroundRunPower::new(Arc::clone(&unsettled_fake) as Arc<dyn PowerStateProvider>);
        let unsettled_outcome = run_gate(
            &unsettled_power,
            "scheduled-check",
            |_| async { Ok::<_, ()>("prepared") },
            |_, _| async { Ok("delivered") },
        )
        .await
        .expect("unsettled_outcome");

        assert_eq!(
            unsettled_outcome,
            RunGateOutcome::Deferred {
                reason: PowerGateDeferReason::Unsettled,
                initial_epoch: 4,
                current_epoch: 4,
                awake_elapsed_ms: 0,
                wall_elapsed_ms: 0,
            }
        );
        assert_eq!(unsettled_fake.stats().total_holds_acquired, 0);
    }

    #[tokio::test]
    async fn defers_when_lease_released_or_power_epoch_flips_mid_prepare_and_releases_hold() {
        let fake = FakePowerStateProvider::new(false, true, 7);
        let power = BackgroundRunPower::new(Arc::clone(&fake) as Arc<dyn PowerStateProvider>);

        let direct = power.begin_run("release-check").expect("begin_run");
        assert_eq!(fake.stats().active_holds, 1);
        direct.release();
        assert_eq!(fake.stats().active_holds, 0);
        assert_eq!(
            direct.before_delivery(),
            PowerGateDecision::Deferred {
                reason: PowerGateDeferReason::Released,
                initial_epoch: 7,
                current_epoch: 7,
            }
        );

        let delivered = Arc::new(AtomicUsize::new(0));
        let d_flag = Arc::clone(&delivered);
        let fake_ref = Arc::clone(&fake);
        let outcome = run_gate(
            &power,
            "automation-precheck",
            |_| async move {
                assert_eq!(fake_ref.stats().active_holds, 1);
                fake_ref.advance_clock(250, 3_600_250);
                fake_ref.bump_epoch();
                Ok::<_, ()>("ready-payload")
            },
            |_, _| async move {
                d_flag.fetch_add(1, Ordering::SeqCst);
                Ok("af-start-called")
            },
        )
        .await
        .expect("run_gate");

        assert_eq!(
            outcome,
            RunGateOutcome::Deferred {
                reason: PowerGateDeferReason::PowerEpochChanged,
                initial_epoch: 7,
                current_epoch: 8,
                awake_elapsed_ms: 250,
                wall_elapsed_ms: 3_600_250,
            }
        );
        assert_eq!(delivered.load(Ordering::SeqCst), 0);
        assert_eq!(fake.stats().active_holds, 0);
        assert_eq!(fake.stats().total_holds_acquired, 2);
        assert_eq!(fake.stats().total_holds_released, 2);
    }

    #[tokio::test]
    async fn tracks_awake_separately_from_wall_and_releases_raii_guard_on_drop_or_error() {
        let fake = FakePowerStateProvider::new(false, true, 10);
        let power = BackgroundRunPower::new(Arc::clone(&fake) as Arc<dyn PowerStateProvider>);

        let fake_ref = Arc::clone(&fake);
        let outcome = run_gate(
            &power,
            "healthy-run",
            |_| async move {
                fake_ref.advance_clock(400, 120_400);
                Ok::<_, &'static str>("payload-1")
            },
            |prepared, _| async move { Ok(format!("delivered:{prepared}")) },
        )
        .await
        .expect("healthy outcome");

        assert_eq!(
            outcome,
            RunGateOutcome::Delivered {
                value: "delivered:payload-1".to_string(),
                epoch: 10,
                awake_elapsed_ms: 400,
                wall_elapsed_ms: 120_400,
            }
        );
        assert_eq!(fake.stats().active_holds, 0);

        let fake_err = Arc::clone(&fake);
        let err = run_gate(
            &power,
            "failing-prepare",
            |_| async move {
                assert_eq!(fake_err.stats().active_holds, 1);
                Err::<&'static str, &'static str>("boom")
            },
            |_, _| async move { Ok("never") },
        )
        .await
        .expect_err("expected error");

        assert_eq!(err, "boom");
        assert_eq!(fake.stats().active_holds, 0);
        assert_eq!(fake.stats().total_holds_acquired, 2);
        assert_eq!(fake.stats().total_holds_released, 2);

        {
            let guard = fake.hold_awake("raii-drop-check");
            assert_eq!(fake.stats().active_holds, 1);
            drop(guard);
            assert_eq!(fake.stats().active_holds, 0);
        }
        assert_eq!(fake.stats().total_holds_released, 3);
    }

    #[tokio::test]
    async fn before_delivery_gate_revalidates_across_dark_wake_and_epoch_changes() {
        let fake = FakePowerStateProvider::new(false, true, 1);
        let pg = Arc::new(PowerGate::from_provider(
            Arc::clone(&fake) as Arc<dyn PowerStateProvider>
        ));
        let lease = pg.power().begin_run("before-delivery-ok").expect("lease");
        let gate = BeforeDeliveryGate::new(Arc::clone(&pg), lease);
        assert_eq!(gate.revalidate().await, Ok(()));

        fake.set_dark_wake(true);
        assert_eq!(gate.revalidate().await, Err(PowerGateDeferReason::DarkWake));

        fake.set_dark_wake(false);
        fake.bump_epoch();
        assert_eq!(
            gate.revalidate().await,
            Err(PowerGateDeferReason::PowerEpochChanged)
        );
        drop(gate);
        assert_eq!(fake.stats().active_holds, 0);
    }

    #[test]
    fn parses_pmset_systemstate_variants_fail_closed() {
        let full = "Current System Capabilities are: CPU Graphics Audio Network \nCurrent Power State: 4\n";
        let parsed = parse_pmset_systemstate(full).expect("full wake");
        assert!(!parsed.is_dark_wake());

        let dark_no_gfx = "Current System Capabilities are: CPU Network \nCurrent Power State: 4\n";
        assert!(
            parse_pmset_systemstate(dark_no_gfx)
                .expect("dark wake no graphics")
                .is_dark_wake()
        );

        let dark_state_3 = "Current System Capabilities are: CPU Graphics Audio Network \nCurrent Power State: 3\n";
        assert!(
            parse_pmset_systemstate(dark_state_3)
                .expect("dark wake state 3")
                .is_dark_wake()
        );

        assert!(parse_pmset_systemstate("").is_none());
        assert!(parse_pmset_systemstate("unexpected output").is_none());
    }

    #[test]
    fn parses_ioreg_and_sysctl_waketime_and_tracks_epochs_fail_closed() {
        let ioreg_full = r#"
+-o IOPMrootDomain  <class IOPMrootDomain, id 0x100000387, registered, matched, active>
      "Wake Type" = "UserActivity Assertion"
      "IOPowerManagement" = {"ChildrenPowerState"=0,"DevicePowerState"=4,"CurrentPowerState"=4,"CapabilityFlags"=2,"MaxPowerState"=4}
      "System Capabilities" = 15
      "SleepWakeUUID" = "FD8095BB-D671-48AD-8454-692DB1C55F24"
"#;
        let parsed_ioreg = parse_ioreg_root_domain(ioreg_full).expect("ioreg full");
        assert!(!parsed_ioreg.is_dark_wake());
        assert_eq!(
            parsed_ioreg.sleep_wake_uuid.as_deref(),
            Some("FD8095BB-D671-48AD-8454-692DB1C55F24")
        );

        let ioreg_dark = r#"
+-o IOPMrootDomain  <class IOPMrootDomain, id 0x100000387>
      "Wake Type" = "DarkWake from Deep Idle"
      "IOPowerManagement" = {"CurrentPowerState"=3}
      "System Capabilities" = 9
      "SleepWakeUUID" = "AAAA-BBBB"
"#;
        assert!(
            parse_ioreg_root_domain(ioreg_dark)
                .expect("ioreg dark")
                .is_dark_wake()
        );
        assert!(parse_ioreg_root_domain("no root domain").is_none());

        assert_eq!(
            parse_sysctl_waketime_ms("{ sec = 0, usec = 0 } Thu Jan  1 09:00:00 1970"),
            Some(0)
        );
        assert_eq!(
            parse_sysctl_waketime_ms(
                "{ sec = 1796374556, usec = 409088 } Fri Dec  4 17:55:56 2026"
            ),
            Some(1_796_374_556_409)
        );
        assert_eq!(parse_sysctl_waketime_ms("invalid"), None);

        let provider = MacOsPowerStateProvider::with_settle_and_ttl(10_000, DEFAULT_PROBE_TTL_MS);
        assert!(provider.is_dark_wake());
        assert!(!provider.is_settled());
        assert_eq!(provider.epoch(), 0);

        let pmset_full = parse_pmset_systemstate(
            "Current System Capabilities are: CPU Graphics Audio Network \nCurrent Power State: 4\n",
        )
        .expect("pmset");
        provider.apply_probe_sample(
            Some(MacOsProbeSample {
                pmset: pmset_full.clone(),
                ioreg: parsed_ioreg.clone(),
                wake_time_ms: 0,
            }),
            1_000,
            1_700_000_000_000,
        );
        assert!(!provider.is_dark_wake());
        assert!(provider.is_settled());
        assert_eq!(provider.epoch(), 1);

        let mut ioreg_new_wake = parsed_ioreg;
        ioreg_new_wake.sleep_wake_uuid = Some("NEW-UUID-2".to_string());
        provider.apply_probe_sample(
            Some(MacOsProbeSample {
                pmset: pmset_full.clone(),
                ioreg: ioreg_new_wake.clone(),
                wake_time_ms: 1_700_000_005_000,
            }),
            5_000,
            1_700_000_008_000,
        );
        assert!(!provider.is_dark_wake());
        assert!(!provider.is_settled());
        assert_eq!(provider.epoch(), 2);

        provider.apply_probe_sample(
            Some(MacOsProbeSample {
                pmset: pmset_full,
                ioreg: ioreg_new_wake,
                wake_time_ms: 1_700_000_005_000,
            }),
            16_000,
            1_700_000_019_000,
        );
        assert!(!provider.is_dark_wake());
        assert!(provider.is_settled());
        assert_eq!(provider.epoch(), 2);

        provider.apply_probe_sample(None, 20_000, 1_700_000_023_000);
        assert!(provider.is_dark_wake());
        assert!(!provider.is_settled());
    }

    #[tokio::test]
    async fn refresh_serializes_concurrent_probes_and_coalesces_within_ttl() {
        let provider = Arc::new(MacOsPowerStateProvider::with_settle_and_ttl(10_000, 5_000));
        let calls = Arc::new(AtomicUsize::new(0));
        let active_probes = Arc::new(AtomicUsize::new(0));
        let max_concurrent_probes = Arc::new(AtomicUsize::new(0));

        let mut handles = Vec::new();
        for idx in 0..5 {
            let prov = Arc::clone(&provider);
            let calls_ref = Arc::clone(&calls);
            let active_ref = Arc::clone(&active_probes);
            let max_ref = Arc::clone(&max_concurrent_probes);
            handles.push(tokio::spawn(async move {
                prov.refresh_with_probe_and_clock(
                    || (prov.awake_now_ms(), prov.wall_now_ms()),
                    |_ctx| async move {
                        let concurrent = active_ref.fetch_add(1, Ordering::SeqCst) + 1;
                        max_ref.fetch_max(concurrent, Ordering::SeqCst);
                        calls_ref.fetch_add(1, Ordering::SeqCst);
                        tokio::time::sleep(Duration::from_millis(25)).await;
                        active_ref.fetch_sub(1, Ordering::SeqCst);
                        Some(MacOsProbeSample {
                            pmset: PmsetSystemState {
                                power_state: 4,
                                has_graphics: true,
                            },
                            ioreg: IoregRootDomainState {
                                sleep_wake_uuid: Some(format!("UUID-{idx}")),
                                wake_type: Some("UserActivity Assertion".to_string()),
                                system_capabilities: Some(15),
                                current_power_state: Some(4),
                            },
                            wake_time_ms: 0,
                        })
                    },
                )
                .await;
            }));
        }

        for h in handles {
            h.await.expect("join refresh task");
        }

        assert_eq!(max_concurrent_probes.load(Ordering::SeqCst), 1);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(provider.epoch(), 1);
        assert!(!provider.is_dark_wake());
        assert!(provider.is_settled());

        let uncached = Arc::new(MacOsPowerStateProvider::with_settle_and_ttl(0, 0));
        let uncached_calls = Arc::new(AtomicUsize::new(0));
        let uncached_active = Arc::new(AtomicUsize::new(0));
        let uncached_max = Arc::new(AtomicUsize::new(0));
        let mut h2 = Vec::new();
        for _ in 0..3 {
            let prov = Arc::clone(&uncached);
            let calls_ref = Arc::clone(&uncached_calls);
            let active_ref = Arc::clone(&uncached_active);
            let max_ref = Arc::clone(&uncached_max);
            h2.push(tokio::spawn(async move {
                prov.refresh_with_probe_and_clock(
                    || (prov.awake_now_ms(), prov.wall_now_ms()),
                    |_ctx| async move {
                        let concurrent = active_ref.fetch_add(1, Ordering::SeqCst) + 1;
                        max_ref.fetch_max(concurrent, Ordering::SeqCst);
                        calls_ref.fetch_add(1, Ordering::SeqCst);
                        tokio::time::sleep(Duration::from_millis(15)).await;
                        active_ref.fetch_sub(1, Ordering::SeqCst);
                        Some(MacOsProbeSample {
                            pmset: PmsetSystemState {
                                power_state: 4,
                                has_graphics: true,
                            },
                            ioreg: IoregRootDomainState {
                                sleep_wake_uuid: Some("STABLE-UUID".to_string()),
                                wake_type: Some("UserActivity Assertion".to_string()),
                                system_capabilities: Some(15),
                                current_power_state: Some(4),
                            },
                            wake_time_ms: 0,
                        })
                    },
                )
                .await;
            }));
        }
        for h in h2 {
            h.await.expect("join uncached refresh task");
        }
        assert_eq!(uncached_max.load(Ordering::SeqCst), 1);
        assert_eq!(uncached_calls.load(Ordering::SeqCst), 3);
        assert_eq!(uncached.epoch(), 1);
    }

    #[tokio::test]
    async fn wall_clock_sleep_jump_invalidates_probe_ttl_even_when_awake_clock_pauses() {
        let provider = MacOsPowerStateProvider::with_settle_and_ttl(10_000, 5_000);
        let probe_calls = Arc::new(AtomicUsize::new(0));

        let full_sample = Some(MacOsProbeSample {
            pmset: PmsetSystemState {
                power_state: 4,
                has_graphics: true,
            },
            ioreg: IoregRootDomainState {
                sleep_wake_uuid: Some("WAKE-1".to_string()),
                wake_type: Some("UserActivity Assertion".to_string()),
                system_capabilities: Some(15),
                current_power_state: Some(4),
            },
            wake_time_ms: 0,
        });

        let c1 = Arc::clone(&probe_calls);
        provider
            .refresh_with_probe_and_clock(
                || (1_000, 1_700_000_000_000),
                |_ctx| async move {
                    c1.fetch_add(1, Ordering::SeqCst);
                    full_sample
                },
            )
            .await;
        assert_eq!(probe_calls.load(Ordering::SeqCst), 1);
        assert!(!provider.is_dark_wake());
        assert!(provider.is_settled());
        assert_eq!(provider.epoch(), 1);

        let c2 = Arc::clone(&probe_calls);
        provider
            .refresh_with_probe_and_clock(
                || (1_050, 1_700_000_000_050),
                |_ctx| async move {
                    c2.fetch_add(1, Ordering::SeqCst);
                    None
                },
            )
            .await;
        assert_eq!(
            probe_calls.load(Ordering::SeqCst),
            1,
            "both awake and wall clocks within TTL should coalesce"
        );

        let dark_after_sleep = Some(MacOsProbeSample {
            pmset: PmsetSystemState {
                power_state: 3,
                has_graphics: false,
            },
            ioreg: IoregRootDomainState {
                sleep_wake_uuid: Some("DARK-2".to_string()),
                wake_type: Some("DarkWake from Deep Idle".to_string()),
                system_capabilities: Some(9),
                current_power_state: Some(3),
            },
            wake_time_ms: 1_700_003_600_000,
        });
        let c3 = Arc::clone(&probe_calls);
        provider
            .refresh_with_probe_and_clock(
                || (1_100, 1_700_003_600_050),
                |_ctx| async move {
                    c3.fetch_add(1, Ordering::SeqCst);
                    dark_after_sleep
                },
            )
            .await;
        assert_eq!(
            probe_calls.load(Ordering::SeqCst),
            2,
            "wall-clock sleep jump must invalidate TTL even when awake_now_ms barely moved"
        );
        assert!(provider.is_dark_wake());
        assert!(!provider.is_settled());
        assert_eq!(provider.epoch(), 2);
    }

    #[cfg(target_os = "macos")]
    #[tokio::test]
    async fn macos_host_wake_probe_and_caffeinate_hold_leave_zero_leaks() {
        let gate = PowerGate::new();
        gate.refresh().await;
        let snap = gate.power().snapshot();
        assert!(
            snap.epoch >= 1,
            "macOS probe must initialize epoch: {snap:?}"
        );

        let child_pid = {
            let _hold = gate.power().hold_awake("macos-host-probe-test");
            let pool = gate
                .macos_provider
                .as_ref()
                .expect("macos provider")
                .caffeinate_pool
                .lock()
                .expect("pool lock");
            assert_eq!(pool.active_count, 1);
            pool.child.as_ref().expect("caffeinate child").id()
        };

        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        loop {
            let status = StdCommand::new("/bin/kill")
                .args(["-0", &child_pid.to_string()])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status()
                .expect("kill -0");
            if !status.success() {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "caffeinate child {child_pid} leaked after AwakeHoldGuard drop"
            );
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
    }

    #[test]
    fn file_power_state_provider_and_env_resolution_fail_closed() {
        assert_eq!(
            resolve_test_power_state_file(None, Some("/tmp/p.json".into())),
            None
        );
        assert_eq!(
            resolve_test_power_state_file(Some("0"), Some("/tmp/p.json".into())),
            None
        );
        assert_eq!(
            resolve_test_power_state_file(Some("1"), Some("".into())),
            None
        );
        assert_eq!(
            resolve_test_power_state_file(Some("1"), Some("/tmp/p.json".into())),
            Some(std::path::PathBuf::from("/tmp/p.json"))
        );

        let dir = std::env::temp_dir().join(format!("pg-file-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("mkdir");
        let path = dir.join("power.json");
        let provider = FilePowerStateProvider(path.clone());
        assert_eq!(provider.state(), (true, false, 0));

        std::fs::write(&path, "{broken json").expect("write broken");
        assert_eq!(provider.state(), (true, false, 0));

        std::fs::write(&path, r#"{"darkWake":false,"settled":true,"epoch":4}"#).expect("write ok");
        assert_eq!(provider.state(), (false, true, 4));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn steady_state_skips_pmset_and_transitions_or_missing_fields_cross_check() {
        let pmset_full = "Current System Capabilities are: CPU Graphics Audio Network \nCurrent Power State: 4\n";
        let ioreg_full = r#"
+-o IOPMrootDomain  <class IOPMrootDomain, id 0x100000387>
      "Wake Type" = "UserActivity Assertion"
      "IOPowerManagement" = {"CurrentPowerState"=4}
      "System Capabilities" = 15
      "SleepWakeUUID" = "WAKE-A"
"#;
        let ioreg_no_caps = r#"
+-o IOPMrootDomain  <class IOPMrootDomain, id 0x100000387>
      "Wake Type" = "UserActivity Assertion"
      "IOPowerManagement" = {"CurrentPowerState"=4}
      "SleepWakeUUID" = "WAKE-A"
"#;
        let ioreg_dark_no_gfx = r#"
+-o IOPMrootDomain  <class IOPMrootDomain, id 0x100000387>
      "Wake Type" = "UserActivity Assertion"
      "IOPowerManagement" = {"CurrentPowerState"=4}
      "System Capabilities" = 9
      "SleepWakeUUID" = "WAKE-A"
"#;
        let ioreg_new_uuid = r#"
+-o IOPMrootDomain  <class IOPMrootDomain, id 0x100000387>
      "Wake Type" = "UserActivity Assertion"
      "IOPowerManagement" = {"CurrentPowerState"=4}
      "System Capabilities" = 15
      "SleepWakeUUID" = "WAKE-B"
"#;
        let sysctl_wake = "{ sec = 1796374556, usec = 409088 } Fri Dec  4 17:55:56 2026";
        let sysctl_wake_2 = "{ sec = 1796374600, usec = 0 } Fri Dec  4 17:56:40 2026";

        let provider = MacOsPowerStateProvider::with_settle_and_ttl(10_000, 0);
        let init_ctx = provider.probe_context();
        assert!(init_ctx.require_pmset);

        let pmset_calls = Arc::new(AtomicUsize::new(0));
        let p = Arc::clone(&pmset_calls);
        let init_sample = probe_macos_power_with(
            &init_ctx,
            || async move {
                p.fetch_add(1, Ordering::SeqCst);
                Some(pmset_full.to_string())
            },
            || async { Some(ioreg_full.to_string()) },
            || async { Some(sysctl_wake.to_string()) },
        )
        .await;
        assert_eq!(pmset_calls.load(Ordering::SeqCst), 1);
        provider.apply_probe_sample(init_sample, 20_000, 1_796_374_600_000);
        assert!(!provider.is_dark_wake());
        assert!(provider.is_settled());

        let steady_ctx = provider.probe_context();
        assert!(!steady_ctx.require_pmset);
        let p = Arc::clone(&pmset_calls);
        let steady_sample = probe_macos_power_with(
            &steady_ctx,
            || async move {
                p.fetch_add(1, Ordering::SeqCst);
                Some(pmset_full.to_string())
            },
            || async { Some(ioreg_full.to_string()) },
            || async { Some(sysctl_wake.to_string()) },
        )
        .await;
        assert_eq!(pmset_calls.load(Ordering::SeqCst), 1);
        assert!(steady_sample.is_some());
        assert!(!steady_sample.as_ref().expect("sample").pmset.is_dark_wake());

        let p = Arc::clone(&pmset_calls);
        let missing_caps_sample = probe_macos_power_with(
            &steady_ctx,
            || async move {
                p.fetch_add(1, Ordering::SeqCst);
                Some(pmset_full.to_string())
            },
            || async { Some(ioreg_no_caps.to_string()) },
            || async { Some(sysctl_wake.to_string()) },
        )
        .await;
        assert_eq!(pmset_calls.load(Ordering::SeqCst), 2);
        assert!(missing_caps_sample.is_some());

        let p = Arc::clone(&pmset_calls);
        let wake_time_changed = probe_macos_power_with(
            &steady_ctx,
            || async move {
                p.fetch_add(1, Ordering::SeqCst);
                Some(pmset_full.to_string())
            },
            || async { Some(ioreg_full.to_string()) },
            || async { Some(sysctl_wake_2.to_string()) },
        )
        .await;
        assert_eq!(pmset_calls.load(Ordering::SeqCst), 3);
        assert!(wake_time_changed.is_some());

        let p = Arc::clone(&pmset_calls);
        let uuid_changed = probe_macos_power_with(
            &steady_ctx,
            || async move {
                p.fetch_add(1, Ordering::SeqCst);
                None
            },
            || async { Some(ioreg_new_uuid.to_string()) },
            || async { Some(sysctl_wake.to_string()) },
        )
        .await;
        assert_eq!(pmset_calls.load(Ordering::SeqCst), 4);
        assert!(uuid_changed.is_none());

        let p = Arc::clone(&pmset_calls);
        let dark_sample = probe_macos_power_with(
            &steady_ctx,
            || async move {
                p.fetch_add(1, Ordering::SeqCst);
                Some(pmset_full.to_string())
            },
            || async { Some(ioreg_dark_no_gfx.to_string()) },
            || async { Some(sysctl_wake.to_string()) },
        )
        .await;
        assert_eq!(pmset_calls.load(Ordering::SeqCst), 4);
        provider.apply_probe_sample(dark_sample, 25_000, 1_796_374_605_000);
        assert!(provider.is_dark_wake());
        assert!(!provider.is_settled());
        assert!(provider.probe_context().require_pmset);

        provider.apply_probe_sample(None, 30_000, 1_796_374_610_000);
        assert!(provider.probe_context().require_pmset);
    }

    #[cfg(unix)]
    fn child_alive(pid: u32) -> bool {
        StdCommand::new("/bin/kill")
            .args(["-0", &pid.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .is_ok_and(|s| s.success())
    }

    #[cfg(unix)]
    async fn wait_child_exited(pid: u32) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        while child_alive(pid) {
            assert!(
                tokio::time::Instant::now() < deadline,
                "child {pid} leaked after AwakeHoldGuard drop"
            );
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn process_hold_pool_refcounts_single_child_and_reaps_on_last_drop_or_panic() {
        let spawns = Arc::new(AtomicUsize::new(0));
        let spawns_ref = Arc::clone(&spawns);
        let pool = ProcessHoldPool::new(move || {
            spawns_ref.fetch_add(1, Ordering::SeqCst);
            StdCommand::new("/bin/sleep")
                .arg("60")
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .ok()
        });

        let g1 = ProcessHoldPool::hold(&pool);
        let g2 = ProcessHoldPool::hold(&pool);
        assert_eq!(spawns.load(Ordering::SeqCst), 1);
        let pid1 = {
            let guard = lock_unpoisoned(&pool);
            assert_eq!(guard.active_count, 2);
            guard.child.as_ref().expect("spawned child").id()
        };
        assert!(child_alive(pid1));

        drop(g1);
        assert_eq!(lock_unpoisoned(&pool).active_count, 1);
        assert!(child_alive(pid1));

        drop(g2);
        assert_eq!(lock_unpoisoned(&pool).active_count, 0);
        assert!(lock_unpoisoned(&pool).child.is_none());
        wait_child_exited(pid1).await;

        let pool_for_panic = Arc::clone(&pool);
        let pid_panic = Arc::new(Mutex::new(None));
        let pid_slot = Arc::clone(&pid_panic);
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(move || {
            let _guard = ProcessHoldPool::hold(&pool_for_panic);
            *lock_unpoisoned(&pid_slot) = lock_unpoisoned(&pool_for_panic)
                .child
                .as_ref()
                .map(Child::id);
            panic!("simulated turn panic");
        }));
        assert!(panicked.is_err());
        assert_eq!(spawns.load(Ordering::SeqCst), 2);
        assert_eq!(lock_unpoisoned(&pool).active_count, 0);
        assert!(lock_unpoisoned(&pool).child.is_none());
        let pid2 = lock_unpoisoned(&pid_panic).expect("panic child pid");
        wait_child_exited(pid2).await;
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn process_hold_pool_replaces_stale_exited_child_cleanly() {
        let spawns = Arc::new(AtomicUsize::new(0));
        let spawns_ref = Arc::clone(&spawns);
        let pool = ProcessHoldPool::new(move || {
            let n = spawns_ref.fetch_add(1, Ordering::SeqCst);
            let secs = if n == 0 { "0" } else { "60" };
            StdCommand::new("/bin/sleep")
                .arg(secs)
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .spawn()
                .ok()
        });

        let g1 = ProcessHoldPool::hold(&pool);
        let first_pid = lock_unpoisoned(&pool).child.as_ref().expect("first").id();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        loop {
            let exited = lock_unpoisoned(&pool)
                .child
                .as_mut()
                .is_some_and(|c| matches!(c.try_wait(), Ok(Some(_))));
            if exited {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "first child {first_pid} did not exit"
            );
            tokio::time::sleep(Duration::from_millis(15)).await;
        }

        let g2 = ProcessHoldPool::hold(&pool);
        assert_eq!(spawns.load(Ordering::SeqCst), 2);
        let second_pid = {
            let guard = lock_unpoisoned(&pool);
            assert_eq!(guard.active_count, 2);
            guard.child.as_ref().expect("replacement").id()
        };
        assert_ne!(first_pid, second_pid);
        assert!(child_alive(second_pid));

        drop(g1);
        assert!(child_alive(second_pid));
        drop(g2);
        wait_child_exited(second_pid).await;
    }

    #[test]
    fn turn_keep_awake_refcounts_live_toggles_and_guards_races_and_panics() {
        let fake = FakePowerStateProvider::new(false, true, 1);
        let gate = PowerGate::from_provider(Arc::clone(&fake) as Arc<dyn PowerStateProvider>);

        let off_guard = gate.hold_for_active_turn("disk-off", false);
        assert_eq!(gate.active_turn_keep_awake_count(), 1);
        assert_eq!(fake.stats().active_holds, 0);
        assert_eq!(fake.stats().total_holds_acquired, 0);
        gate.set_keep_awake_enabled(true);
        assert_eq!(fake.stats().active_holds, 1);
        assert_eq!(fake.stats().total_holds_acquired, 1);
        drop(off_guard);
        assert_eq!(gate.active_turn_keep_awake_count(), 0);
        assert_eq!(fake.stats().active_holds, 0);
        assert_eq!(fake.stats().total_holds_released, 1);

        let g1 = gate.hold_for_active_turn("turn-1", true);
        let g2 = gate.hold_for_active_turn("turn-2", true);
        assert_eq!(gate.active_turn_keep_awake_count(), 2);
        assert_eq!(fake.stats().active_holds, 1);
        assert_eq!(fake.stats().total_holds_acquired, 2);

        drop(g1);
        assert_eq!(gate.active_turn_keep_awake_count(), 1);
        assert_eq!(fake.stats().active_holds, 1);
        assert_eq!(fake.stats().total_holds_released, 1);

        drop(g2);
        assert_eq!(gate.active_turn_keep_awake_count(), 0);
        assert_eq!(fake.stats().active_holds, 0);
        assert_eq!(fake.stats().total_holds_released, 2);

        let live = gate.hold_for_active_turn("live-turn", true);
        assert_eq!(fake.stats().active_holds, 1);
        gate.set_keep_awake_enabled(false);
        assert!(!gate.is_keep_awake_enabled());
        assert_eq!(fake.stats().active_holds, 0);
        assert_eq!(fake.stats().total_holds_released, 3);

        let stale_read = gate.hold_for_active_turn("stale-true", true);
        assert_eq!(gate.active_turn_keep_awake_count(), 2);
        assert_eq!(fake.stats().active_holds, 0);

        gate.set_keep_awake_enabled(true);
        assert_eq!(fake.stats().active_holds, 1);
        assert_eq!(fake.stats().total_holds_acquired, 4);

        drop(stale_read);
        assert_eq!(fake.stats().active_holds, 1);
        drop(live);
        assert_eq!(fake.stats().active_holds, 0);
        assert_eq!(fake.stats().total_holds_released, 4);

        gate.set_keep_awake_enabled(false);
        gate.set_keep_awake_enabled(true);
        assert_eq!(fake.stats().active_holds, 0);
        assert_eq!(fake.stats().total_holds_acquired, 4);

        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _g = gate.hold_for_active_turn("panic-turn", true);
            assert_eq!(fake.stats().active_holds, 1);
            panic!("boom");
        }));
        assert!(panicked.is_err());
        assert_eq!(gate.active_turn_keep_awake_count(), 0);
        assert_eq!(fake.stats().active_holds, 0);
        assert_eq!(fake.stats().total_holds_released, 5);

        let replacement = FakePowerStateProvider::new(false, true, 2);
        let held = gate.hold_for_active_turn("swap-provider", true);
        assert_eq!(fake.stats().active_holds, 1);
        gate.set_test_provider(Some(Arc::clone(&replacement) as Arc<dyn PowerStateProvider>));
        assert_eq!(fake.stats().active_holds, 0);
        assert_eq!(replacement.stats().active_holds, 1);
        drop(held);
        assert_eq!(replacement.stats().active_holds, 0);

        let dir = std::env::temp_dir().join(format!(
            "af-ka-sync-{}",
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("time")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");
        std::fs::write(
            dir.join("settings.json"),
            r#"{"desktop":{"keepAwake":false}}"#,
        )
        .expect("write false");
        let sync_hold = gate.hold_for_active_turn("sync-check", true);
        assert_eq!(replacement.stats().active_holds, 1);
        assert!(!gate.sync_keep_awake_from_settings(&dir));
        assert!(!gate.is_keep_awake_enabled());
        assert_eq!(replacement.stats().active_holds, 0);
        std::fs::write(
            dir.join("settings.json"),
            r#"{"desktop":{"keepAwake":true}}"#,
        )
        .expect("write true");
        assert!(gate.sync_keep_awake_from_settings(&dir));
        assert!(gate.is_keep_awake_enabled());
        assert_eq!(replacement.stats().active_holds, 1);
        drop(sync_hold);
        assert_eq!(replacement.stats().active_holds, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn turn_keep_awake_recovers_failed_spawn_and_exited_child_on_overlap() {
        struct PoolProvider {
            pool: Arc<Mutex<ProcessHoldPool>>,
        }

        impl PowerStateProvider for PoolProvider {
            fn state(&self) -> (bool, bool, u64) {
                (false, true, 1)
            }
            fn hold_awake(&self, _reason: &str) -> AwakeHoldGuard {
                ProcessHoldPool::hold(&self.pool)
            }
            fn is_hold_alive(&self) -> bool {
                ProcessHoldPool::is_child_alive(&self.pool)
            }
            fn awake_now_ms(&self) -> u64 {
                0
            }
            fn wall_now_ms(&self) -> u64 {
                current_wall_ms()
            }
        }

        let attempts = Arc::new(AtomicUsize::new(0));
        let attempts_ref = Arc::clone(&attempts);
        let pool =
            ProcessHoldPool::new(move || match attempts_ref.fetch_add(1, Ordering::SeqCst) {
                0 => None,
                1 => StdCommand::new("/bin/sleep")
                    .arg("0")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .ok(),
                _ => StdCommand::new("/bin/sleep")
                    .arg("60")
                    .stdin(Stdio::null())
                    .stdout(Stdio::null())
                    .stderr(Stdio::null())
                    .spawn()
                    .ok(),
            });
        let gate = PowerGate::from_provider(Arc::new(PoolProvider {
            pool: Arc::clone(&pool),
        }));

        let g1 = gate.hold_for_active_turn("fail-spawn", true);
        assert_eq!(attempts.load(Ordering::SeqCst), 1);
        assert!(lock_unpoisoned(&pool).child.is_none());

        let g2 = gate.hold_for_active_turn("short-child", true);
        assert_eq!(attempts.load(Ordering::SeqCst), 2);
        let dead_pid = lock_unpoisoned(&pool).child.as_ref().expect("short").id();
        let deadline = tokio::time::Instant::now() + Duration::from_secs(3);
        loop {
            let exited = lock_unpoisoned(&pool)
                .child
                .as_mut()
                .is_some_and(|c| matches!(c.try_wait(), Ok(Some(_))));
            if exited {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "short child {dead_pid} did not exit"
            );
            tokio::time::sleep(Duration::from_millis(15)).await;
        }

        let g3 = gate.hold_for_active_turn("recover-live", true);
        assert_eq!(attempts.load(Ordering::SeqCst), 3);
        let live_pid = lock_unpoisoned(&pool).child.as_ref().expect("live").id();
        assert_ne!(dead_pid, live_pid);
        assert!(child_alive(live_pid));

        drop(g1);
        drop(g2);
        assert!(child_alive(live_pid));
        drop(g3);
        assert_eq!(gate.active_turn_keep_awake_count(), 0);
        assert_eq!(lock_unpoisoned(&pool).active_count, 0);
        wait_child_exited(live_pid).await;
    }

    #[test]
    fn acquire_panic_rolls_back_refcounts_without_leak_or_deadlock() {
        let should_panic = Arc::new(AtomicBool::new(true));
        let sp_flag = Arc::clone(&should_panic);
        let pool = ProcessHoldPool::new(move || {
            if sp_flag.load(Ordering::SeqCst) {
                panic!("spawner boom");
            }
            None
        });
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _g = ProcessHoldPool::hold(&pool);
        }));
        assert!(res.is_err());
        assert_eq!(lock_unpoisoned(&pool).active_count, 0);
        assert!(lock_unpoisoned(&pool).child.is_none());

        struct PanickingProvider {
            panic_on_hold: AtomicBool,
            active_holds: AtomicUsize,
        }

        impl PowerStateProvider for PanickingProvider {
            fn state(&self) -> (bool, bool, u64) {
                (false, true, 1)
            }
            fn hold_awake(&self, _reason: &str) -> AwakeHoldGuard {
                if self.panic_on_hold.load(Ordering::SeqCst) {
                    panic!("provider hold boom");
                }
                self.active_holds.fetch_add(1, Ordering::SeqCst);
                AwakeHoldGuard::new(|| {})
            }
            fn awake_now_ms(&self) -> u64 {
                0
            }
            fn wall_now_ms(&self) -> u64 {
                current_wall_ms()
            }
        }

        let prov = Arc::new(PanickingProvider {
            panic_on_hold: AtomicBool::new(true),
            active_holds: AtomicUsize::new(0),
        });
        let gate = PowerGate::from_provider(Arc::clone(&prov) as Arc<dyn PowerStateProvider>);
        let res = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _g = gate.hold_for_active_turn("boom", true);
        }));
        assert!(res.is_err());
        assert_eq!(gate.active_turn_keep_awake_count(), 0);
        assert_eq!(prov.active_holds.load(Ordering::SeqCst), 0);

        prov.panic_on_hold.store(false, Ordering::SeqCst);
        let recovered = gate.hold_for_active_turn("ok", true);
        assert_eq!(gate.active_turn_keep_awake_count(), 1);
        assert_eq!(prov.active_holds.load(Ordering::SeqCst), 1);
        drop(recovered);
        assert_eq!(gate.active_turn_keep_awake_count(), 0);
    }

    #[test]
    fn hold_for_active_turn_with_settings_reads_inside_transition_lock() {
        let dir = std::env::temp_dir().join(format!(
            "af-ka-lock-read-{}",
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .expect("time")
                .as_nanos()
        ));
        std::fs::create_dir_all(&dir).expect("mkdir");
        std::fs::write(
            dir.join("settings.json"),
            r#"{"desktop":{"keepAwake":false}}"#,
        )
        .expect("write false");

        let fake = FakePowerStateProvider::new(false, true, 1);
        let gate = Arc::new(PowerGate::from_provider(
            Arc::clone(&fake) as Arc<dyn PowerStateProvider>
        ));
        gate.set_keep_awake_enabled(false);

        let tx_guard = lock_unpoisoned(&gate.turn_keep_awake.transition_lock);
        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (acquired_tx, acquired_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let observed_locked = Arc::new(AtomicBool::new(false));
        let observed_enabled = Arc::new(AtomicBool::new(false));
        let observed_locked_thread = Arc::clone(&observed_locked);
        let observed_enabled_thread = Arc::clone(&observed_enabled);
        let gate_thread = Arc::clone(&gate);
        let dir_thread = dir.clone();
        let handle = std::thread::spawn(move || {
            let _ = entered_tx.send(());
            let gate_reader = Arc::clone(&gate_thread);
            let guard = gate_thread.hold_for_active_turn_with_settings_with_reader(
                "race-turn",
                move || {
                    assert!(
                        gate_reader
                            .turn_keep_awake
                            .transition_lock
                            .try_lock()
                            .is_err(),
                        "settings.json must be read while transition_lock is held"
                    );
                    observed_locked_thread.store(true, Ordering::SeqCst);
                    let enabled = af_desk_db::read_desktop_keep_awake(
                        &af_desk_db::read_settings_json(&dir_thread),
                    );
                    observed_enabled_thread.store(enabled, Ordering::SeqCst);
                    enabled
                },
            );
            let _ = acquired_tx.send(());
            let _ = release_rx.recv();
            drop(guard);
        });

        entered_rx.recv().expect("thread started");
        assert_eq!(fake.stats().active_holds, 0);
        assert!(!observed_locked.load(Ordering::SeqCst));
        std::fs::write(
            dir.join("settings.json"),
            r#"{"desktop":{"keepAwake":true}}"#,
        )
        .expect("write true");
        gate.apply_keep_awake_enabled_locked(true);
        assert_eq!(gate.active_turn_keep_awake_count(), 0);
        assert_eq!(fake.stats().active_holds, 0);
        drop(tx_guard);

        acquired_rx.recv().expect("turn acquired hold");
        assert!(observed_locked.load(Ordering::SeqCst));
        assert!(observed_enabled.load(Ordering::SeqCst));
        assert_eq!(gate.active_turn_keep_awake_count(), 1);
        assert!(gate.is_keep_awake_enabled());
        assert_eq!(fake.stats().active_holds, 1);
        assert_eq!(fake.stats().total_holds_acquired, 1);

        let _ = release_tx.send(());
        handle.join().expect("join thread");
        assert_eq!(gate.active_turn_keep_awake_count(), 0);
        assert_eq!(fake.stats().active_holds, 0);
        assert_eq!(fake.stats().total_holds_released, 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn hold_for_active_turn_with_settings_holds_transition_lock_during_reader() {
        let fake = FakePowerStateProvider::new(false, true, 1);
        let gate = PowerGate::from_provider(Arc::clone(&fake) as Arc<dyn PowerStateProvider>);
        let guard =
            gate.hold_for_active_turn_with_settings_with_reader("single-thread-turn", || {
                assert!(gate.turn_keep_awake.transition_lock.try_lock().is_err());
                true
            });
        assert_eq!(gate.active_turn_keep_awake_count(), 1);
        assert_eq!(fake.stats().active_holds, 1);
        drop(guard);
        assert_eq!(gate.active_turn_keep_awake_count(), 0);
        assert_eq!(fake.stats().active_holds, 0);
    }
}
