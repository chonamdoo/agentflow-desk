use crate::DeskApp;
use std::cell::RefCell;
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader};
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use crate::backend::{BackendController, BackendMsg};
use crate::failover_toast::{FailoverToastState, render_failover_toast};
use crate::provider_accounts_view::{
    ProviderAccountsViewState, render_provider_accounts_settings_observed,
};
use crate::settings_pane::{
    NotificationCategoryKey, PermissionScopeEvalState, PermissionScopeSessionContext,
    PermissionScopeTarget, SettingsLayoutProbe, SettingsPane, SettingsPaneCallbacks, SettingsTab,
};
use crate::theme::{ThemeMode, ThemePalette};
use crate::ui_components::factory_stop::FactoryStopControl;
use desk_protocol::{
    CapabilityId, CreateProviderAccountRequest, DeskClient, DeskConfig, PolicyAutonomyLevel,
    PolicyAutonomySource, ProviderAccountAuthMode, RawEventEnvelope, Snapshot, StartSessionOutcome,
    StartSessionRequest, is_capability_available, parse_provider_failover_event,
};
use gpui::{
    App, AppContext, Application, AvailableSpace, Bounds, Context, IntoElement, ParentElement,
    Pixels, Render, Styled, Window, WindowBounds, WindowOptions, canvas, div, point, px, size,
};
use serde_json::{Value, json};

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct ChildGuard(Option<Child>);

impl ChildGuard {
    fn shutdown(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

impl Drop for ChildGuard {
    fn drop(&mut self) {
        self.shutdown();
    }
}

fn resolve_desk_server_bin() -> PathBuf {
    if let Some(bin) = std::env::var_os("AF_DESK_SERVER_BIN").filter(|v| !v.is_empty()) {
        let path = PathBuf::from(bin);
        assert!(
            path.is_file(),
            "AF_DESK_SERVER_BIN does not point to an existing file: {}",
            path.display()
        );
        return path;
    }

    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let server_manifest = manifest_dir.join("../../../../server-rs/Cargo.toml");
    let target_dir = std::env::var_os("CARGO_TARGET_DIR")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| manifest_dir.join("../../../../server-rs/target"));
    let candidate = target_dir.join("debug/af-desk-server");

    let status = Command::new("cargo")
        .args(["build", "--locked", "--manifest-path"])
        .arg(&server_manifest)
        .args(["-p", "af-desk-server", "--bin", "af-desk-server"])
        .env("CARGO_TARGET_DIR", &target_dir)
        .status()
        .expect("invoke cargo build for af-desk-server");
    assert!(status.success(), "cargo build af-desk-server failed");
    assert!(
        candidate.is_file(),
        "af-desk-server binary missing after build: {}",
        candidate.display()
    );
    candidate
}

fn start_isolated_desk_server(
    root: &Path,
    data_dir: &Path,
    fake_host_home: &Path,
    token: &str,
) -> (String, ChildGuard) {
    let bin = resolve_desk_server_bin();
    let lock_dir = root.join("lock");
    std::fs::create_dir_all(&lock_dir).expect("create lock_dir");
    let migrations_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../server-rs/crates/af-desk-db/migrations");
    assert!(
        migrations_dir.is_dir(),
        "migrations_dir missing: {}",
        migrations_dir.display()
    );
    let empty_bin = root.join("empty-bin");
    let xdg_config = fake_host_home.join(".config");
    let xdg_state = fake_host_home.join(".local/state");
    let xdg_data = fake_host_home.join(".local/share");
    let xdg_cache = fake_host_home.join(".cache");
    std::fs::create_dir_all(&empty_bin).expect("create empty_bin");
    std::fs::create_dir_all(&xdg_config).expect("create xdg_config");
    std::fs::create_dir_all(&xdg_state).expect("create xdg_state");
    std::fs::create_dir_all(&xdg_data).expect("create xdg_data");
    std::fs::create_dir_all(&xdg_cache).expect("create xdg_cache");
    let mut cmd = Command::new(bin);
    cmd.env_clear()
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--lock-home",
            lock_dir.to_str().expect("lock_dir utf8"),
            "--data-dir",
            data_dir.to_str().expect("data_dir utf8"),
            "--migrations-dir",
            migrations_dir.to_str().expect("migrations_dir utf8"),
        ])
        .env("PATH", &empty_bin)
        .env("HOME", fake_host_home)
        .env("XDG_CONFIG_HOME", &xdg_config)
        .env("XDG_STATE_HOME", &xdg_state)
        .env("XDG_DATA_HOME", &xdg_data)
        .env("XDG_CACHE_HOME", &xdg_cache)
        .env("AFDESK_TOKEN", token)
        .env("AFDESK_HOME", root)
        .env("AF_DESK_HOME", root)
        .env("AFDESK_TEST", "1")
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .env("AFDESK_DISABLE_ROUTINE_SCHEDULER", "1")
        .env("AFDESK_DISABLE_STORAGE_MAINTENANCE", "1")
        .env("NO_PROXY", "127.0.0.1,localhost,::1")
        .env("no_proxy", "127.0.0.1,localhost,::1")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit());
    for key in ["TMPDIR", "LANG", "LC_ALL"] {
        if let Ok(val) = std::env::var(key) {
            cmd.env(key, val);
        }
    }
    let child = cmd.spawn().expect("spawn af-desk-server");
    let mut guard = ChildGuard(Some(child));
    let stdout = guard
        .0
        .as_mut()
        .and_then(|c| c.stdout.take())
        .expect("capture af-desk-server stdout");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader
        .read_line(&mut line)
        .expect("read af-desk-server ready line");
    assert!(
        n > 0,
        "af-desk-server exited before emitting ready JSON line"
    );
    let ready: Value = serde_json::from_str(line.trim()).expect("parse ready JSON line");
    assert_eq!(ready["ready"], true, "unexpected ready JSON: {ready}");
    let url = ready["url"]
        .as_str()
        .expect("ready url missing")
        .to_string();
    (url, guard)
}

#[derive(Default)]
struct BackendPumpCounters {
    snapshots: usize,
    settings_loads_ok: usize,
    settings_loads_err: usize,
    settings_patches_ok: usize,
    settings_patches_err: usize,
    provider_accounts_ok: usize,
    provider_accounts_err: usize,
    usage_limits_ok: usize,
    provider_actions_ok: usize,
    provider_actions_err: usize,
}

struct BackendPump<'a> {
    rx: &'a async_channel::Receiver<BackendMsg>,
    pane: &'a gpui::Entity<SettingsPane>,
    accounts_state: &'a mut ProviderAccountsViewState,
    counters: BackendPumpCounters,
    last_snapshot_settings: Option<Value>,
}

impl<'a> BackendPump<'a> {
    fn new(
        rx: &'a async_channel::Receiver<BackendMsg>,
        pane: &'a gpui::Entity<SettingsPane>,
        accounts_state: &'a mut ProviderAccountsViewState,
    ) -> Self {
        Self {
            rx,
            pane,
            accounts_state,
            counters: BackendPumpCounters::default(),
            last_snapshot_settings: None,
        }
    }

    fn sync_snapshot(&mut self, snap: &Snapshot, cx: &mut App) {
        self.last_snapshot_settings = Some(snap.settings.clone());
        self.pane.update(cx, |p, cx| {
            p.sync_from_snapshot(
                &snap.settings,
                &snap.runner.providers,
                &snap.projects,
                snap.af.as_ref(),
                &snap.server_version,
                cx,
            );
        });
        self.accounts_state.sync_from_snapshot(snap);
    }

    fn apply_msg(&mut self, msg: BackendMsg, cx: &mut App) {
        match msg {
            BackendMsg::ConnectionSnapshotUpdated(_, state) => {
                if let Some(snap) = &state.snapshot {
                    self.counters.snapshots += 1;
                    self.last_snapshot_settings = Some(snap.settings.clone());
                    self.pane.update(cx, |p, cx| {
                        p.sync_from_snapshot(
                            &snap.settings,
                            &snap.runner.providers,
                            &snap.projects,
                            snap.af.as_ref(),
                            &snap.server_version,
                            cx,
                        );
                    });
                    self.accounts_state.sync_from_snapshot(snap);
                }
            }
            BackendMsg::SettingsDocumentLoaded {
                from_patch, result, ..
            } => {
                match (&result, from_patch) {
                    (Ok(_), true) => self.counters.settings_patches_ok += 1,
                    (Err(_), true) => self.counters.settings_patches_err += 1,
                    (Ok(_), false) => self.counters.settings_loads_ok += 1,
                    (Err(_), false) => self.counters.settings_loads_err += 1,
                }
                self.pane.update(cx, |p, cx| match result {
                    Ok(doc) => p.apply_settings_document(*doc, from_patch, cx),
                    Err(err) => p.apply_settings_error(err, from_patch, cx),
                });
            }
            BackendMsg::ProviderAccountsLoaded(_, _, Ok(list)) => {
                self.counters.provider_accounts_ok += 1;
                self.accounts_state.host_kind = list.host_kind;
                self.accounts_state.is_b_off = list.is_b_off;
                self.accounts_state.accounts = list.accounts;
            }
            BackendMsg::ProviderAccountsLoaded(_, _, Err(err)) => {
                self.counters.provider_accounts_err += 1;
                self.accounts_state.error_message = Some(err);
            }
            BackendMsg::UsageLimitsLoaded(_, _, Ok(limits)) => {
                self.counters.usage_limits_ok += 1;
                self.accounts_state.windows = limits.windows;
            }
            BackendMsg::ProviderAccountActionResult(_, _, res) => {
                match &res {
                    Ok(()) => self.counters.provider_actions_ok += 1,
                    Err(_) => self.counters.provider_actions_err += 1,
                }
                self.accounts_state.error_message = res.err();
            }
            BackendMsg::PolicyEvaluated {
                connection,
                seq,
                target,
                result,
            } => {
                self.pane.update(cx, |p, cx| {
                    p.apply_policy_evaluation(connection, seq, target, result, cx);
                });
            }
            BackendMsg::PermissionScopeSessionLoaded {
                connection,
                seq,
                target,
                session_id,
                result,
            } => {
                self.pane.update(cx, |p, cx| {
                    p.apply_conversation_permission_scope(
                        connection,
                        seq,
                        target,
                        &session_id,
                        result,
                        cx,
                    );
                });
            }
            _ => {}
        }
    }

    fn drain(&mut self, phase: &str, cx: &mut App) -> Result<(), String> {
        loop {
            match self.rx.try_recv() {
                Ok(msg) => self.apply_msg(msg, cx),
                Err(async_channel::TryRecvError::Empty) => return Ok(()),
                Err(async_channel::TryRecvError::Closed) => {
                    return Err(format!("{phase}: backend ui_rx closed unexpectedly"));
                }
            }
        }
    }

    fn wait_until(
        &mut self,
        phase: &str,
        cx: &mut App,
        timeout: Duration,
        mut done: impl FnMut(&SettingsPane, &ProviderAccountsViewState, &BackendPumpCounters) -> bool,
    ) -> Result<(), String> {
        let started = Instant::now();
        while !self
            .pane
            .read_with(cx, |p, _| done(p, self.accounts_state, &self.counters))
        {
            if started.elapsed() > timeout {
                return Err(format!(
                    "{phase}: timed out waiting for backend message settlement (snapshots={}, settings_ok={}, settings_err={}, patch_ok={}, patch_err={}, accounts_ok={}, accounts_err={}, usage_ok={}, action_ok={}, action_err={})",
                    self.counters.snapshots,
                    self.counters.settings_loads_ok,
                    self.counters.settings_loads_err,
                    self.counters.settings_patches_ok,
                    self.counters.settings_patches_err,
                    self.counters.provider_accounts_ok,
                    self.counters.provider_accounts_err,
                    self.counters.usage_limits_ok,
                    self.counters.provider_actions_ok,
                    self.counters.provider_actions_err,
                ));
            }
            match self.rx.try_recv() {
                Ok(msg) => self.apply_msg(msg, cx),
                Err(async_channel::TryRecvError::Empty) => {
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(async_channel::TryRecvError::Closed) => {
                    return Err(format!("{phase}: backend ui_rx closed unexpectedly"));
                }
            }
        }
        Ok(())
    }
}

fn legacy_failover_patch(
    provider: &str,
    auto_switch_on_limit: Option<bool>,
    backup_account_ids: Option<&[String]>,
) -> Value {
    let mut entry = serde_json::Map::new();
    if let Some(enabled) = auto_switch_on_limit {
        entry.insert("autoSwitchOnLimit".to_string(), Value::Bool(enabled));
    }
    if let Some(ids) = backup_account_ids {
        entry.insert("backupAccountIds".to_string(), json!(ids));
    }
    json!({
        "providers": {
            "accountFailover": {
                provider: Value::Object(entry)
            }
        }
    })
}

fn assert_failover_json_disabled(phase: &str, settings: &Value) -> Result<(), String> {
    let providers = settings
        .get("providers")
        .and_then(Value::as_object)
        .ok_or_else(|| format!("{phase}: settings.providers missing"))?;
    if let Some(legacy) = providers.get("autoSwitchOnLimit")
        && legacy != &Value::Bool(false)
    {
        return Err(format!(
            "{phase}: providers.autoSwitchOnLimit must be false"
        ));
    }
    let failover = providers
        .get("accountFailover")
        .and_then(Value::as_object)
        .ok_or_else(|| format!("{phase}: providers.accountFailover missing"))?;
    for provider in ["claude", "codex", "agy"] {
        let entry = failover
            .get(provider)
            .and_then(Value::as_object)
            .ok_or_else(|| format!("{phase}: accountFailover.{provider} missing"))?;
        if entry.get("autoSwitchOnLimit") != Some(&Value::Bool(false)) {
            return Err(format!(
                "{phase}: accountFailover.{provider}.autoSwitchOnLimit must be false"
            ));
        }
        if entry
            .get("backupAccountIds")
            .and_then(Value::as_array)
            .is_none_or(|ids| !ids.is_empty())
        {
            return Err(format!(
                "{phase}: accountFailover.{provider}.backupAccountIds must be empty"
            ));
        }
        if let Some(downgrade) = entry.get("autoDowngradeModelOnLimit")
            && downgrade != &Value::Bool(false)
        {
            return Err(format!(
                "{phase}: accountFailover.{provider}.autoDowngradeModelOnLimit must be false"
            ));
        }
    }
    Ok(())
}

fn assert_ui_failover_disabled(
    phase: &str,
    pane: &gpui::Entity<SettingsPane>,
    snapshot_settings: Option<&Value>,
    cx: &App,
) -> Result<(), String> {
    pane.read_with(cx, |p, _| {
        if p.settings.providers.auto_switch_on_limit {
            return Err(format!(
                "{phase}: pane.settings.providers.auto_switch_on_limit must be false"
            ));
        }
        Ok(())
    })?;
    let settings =
        snapshot_settings.ok_or_else(|| format!("{phase}: missing synced snapshot settings"))?;
    assert_failover_json_disabled(phase, settings)?;
    Ok(())
}

fn assert_provider_actions_zero(phase: &str, counters: &BackendPumpCounters) -> Result<(), String> {
    if counters.provider_actions_ok != 0 || counters.provider_actions_err != 0 {
        return Err(format!(
            "{phase}: expected 0 provider actions, got ok={} err={}",
            counters.provider_actions_ok, counters.provider_actions_err
        ));
    }
    Ok(())
}

fn fetch_fresh_snapshot(
    runtime: &tokio::runtime::Runtime,
    client: &DeskClient,
    phase: &str,
) -> Result<Snapshot, String> {
    runtime
        .block_on(client.get_snapshot())
        .map_err(|err| format!("{phase}: fresh GET /api/snapshot failed: {err}"))
}

fn verify_fresh_post_write_and_reconcile_ui(
    phase: &str,
    runtime: &tokio::runtime::Runtime,
    check_client: &DeskClient,
    backend: &BackendController,
    pump: &mut BackendPump<'_>,
    cx: &mut App,
) -> Result<Snapshot, String> {
    pump.drain(phase, cx)?;
    let fresh_snap = fetch_fresh_snapshot(runtime, check_client, phase)?;
    assert_failover_json_disabled(phase, &fresh_snap.settings)?;

    let expected_loads_ok = pump.counters.settings_loads_ok + 1;
    let expected_loads_err = pump.counters.settings_loads_err;
    backend.refresh_settings_document();
    pump.wait_until(phase, cx, Duration::from_secs(10), |_, _, c| {
        c.settings_loads_ok >= expected_loads_ok || c.settings_loads_err > expected_loads_err
    })?;
    if pump.counters.settings_loads_err != expected_loads_err {
        return Err(format!(
            "{phase}: post-write GET /api/settings returned error"
        ));
    }

    pump.sync_snapshot(&fresh_snap, cx);
    assert_ui_failover_disabled(phase, pump.pane, Some(&fresh_snap.settings), cx)?;
    assert_provider_actions_zero(phase, &pump.counters)?;
    Ok(fresh_snap)
}

fn is_forbidden_failover_probe_tag(tag: &str) -> bool {
    let lower = tag.to_ascii_lowercase();
    lower.contains("failover")
        || lower.contains("auto-switch")
        || lower.contains("auto_switch")
        || lower.contains("backup")
}

#[cfg(feature = "gallery-observe")]
const ALLOWED_NO_AUTO_SWITCH_GUIDE: &str = "다른 계정으로 자동 전환하지 않습니다";

#[cfg(feature = "gallery-observe")]
const ALLOWED_OWNER_ROTATE_TERMS_NOTICE: &str =
    "구독 약관 허용 범위 내에서 소유자 본인 계정만 자동 전환합니다";

#[cfg(feature = "gallery-observe")]
const ALLOWED_BILLING_INACTIVE_DETAIL_ON: &str = "자동 전환에서 제외됨 · 남은 계정으로 실행";

#[cfg(feature = "gallery-observe")]
const ALLOWED_BILLING_INACTIVE_DETAIL_OFF: &str = "자동 전환 꺼짐 · 다른 계정을 직접 선택하세요";

#[cfg(feature = "gallery-observe")]
const ALLOWED_BILLING_INACTIVE_DETAIL_ZERO: &str = "자동 전환에서 제외됨 · 사용 가능한 계정 없음";

#[cfg(feature = "gallery-observe")]
const ALLOWED_LIMIT_EXHAUSTED_DETAIL_ON: &str = "한도 도달 시 남은 계정으로 자동 전환됩니다";

#[cfg(feature = "gallery-observe")]
const ALLOWED_OWNER_ROTATE_UNSUPPORTED: &str =
    "이 제공자는 공식 격리 다중 프로필·신원 확인을 아직 지원하지 않습니다";

#[cfg(feature = "gallery-observe")]
fn contains_raw_forbidden_failover_text(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    text.contains("자동 전환")
        || text.contains("자동전환")
        || text.contains("백업 후보")
        || text.contains("백업 계정")
        || text.contains("대체 후보")
        || text.contains("대체 계정")
        || text.contains("전환 후보")
        || lower.contains("auto-switch")
        || lower.contains("auto switch")
        || lower.contains("auto_switch")
        || lower.contains("failover")
        || lower.contains("backup candidate")
        || lower.contains("backup-candidate")
        || lower.contains("backup account")
        || lower.contains("backup-account")
        || lower.contains("backup_account")
}

#[cfg(feature = "gallery-observe")]
fn is_forbidden_failover_text(text: &str) -> bool {
    let scrubbed = text
        .replace(ALLOWED_NO_AUTO_SWITCH_GUIDE, "")
        .replace(ALLOWED_OWNER_ROTATE_TERMS_NOTICE, "")
        .replace(ALLOWED_BILLING_INACTIVE_DETAIL_ON, "")
        .replace(ALLOWED_BILLING_INACTIVE_DETAIL_OFF, "")
        .replace(ALLOWED_BILLING_INACTIVE_DETAIL_ZERO, "")
        .replace(ALLOWED_LIMIT_EXHAUSTED_DETAIL_ON, "")
        .replace(ALLOWED_OWNER_ROTATE_UNSUPPORTED, "");
    contains_raw_forbidden_failover_text(&scrubbed)
}

#[cfg(feature = "gallery-observe")]
fn assert_observed_no_failover_controls(
    surface: &str,
    nodes: &[gpui::observe::ObservedNode],
    required_texts: &[&str],
) -> Result<(), String> {
    if nodes.is_empty() {
        return Err(format!("{surface}: gallery-observe captured 0 nodes"));
    }
    let mut rendered_texts: Vec<(&str, &str)> = Vec::new();
    for node in nodes {
        if let Some(id) = node.id.as_deref()
            && is_forbidden_failover_probe_tag(id)
        {
            return Err(format!(
                "{surface}: rendered forbidden failover element id '{id}'"
            ));
        }
        if let Some(text) = node.text.as_ref() {
            if text.text.contains(ALLOWED_NO_AUTO_SWITCH_GUIDE)
                && !text.shown.contains(ALLOWED_NO_AUTO_SWITCH_GUIDE)
            {
                return Err(format!(
                    "{surface}: allowed negative guide truncated in shown text '{}'",
                    text.shown
                ));
            }
            for candidate in [text.text.as_str(), text.shown.as_str()] {
                if is_forbidden_failover_text(candidate) {
                    return Err(format!(
                        "{surface}: rendered forbidden failover text '{candidate}'"
                    ));
                }
            }
            rendered_texts.push((text.text.as_str(), text.shown.as_str()));
        }
    }
    if rendered_texts.is_empty() {
        return Err(format!("{surface}: gallery-observe captured 0 text nodes"));
    }
    for required in required_texts {
        if !rendered_texts
            .iter()
            .any(|(full, shown)| full.contains(required) && shown.contains(required))
        {
            return Err(format!(
                "{surface}: gallery-observe missing expected visible text '{required}' (captured {} text nodes)",
                rendered_texts.len()
            ));
        }
    }
    Ok(())
}

#[cfg(feature = "gallery-observe")]
fn observe_synthetic_text_element(
    text: &str,
    width: f32,
    truncate: bool,
    window: &mut Window,
    cx: &mut App,
) -> Vec<gpui::observe::ObservedNode> {
    let mut el = div().w(px(width)).text_size(px(14.0));
    if truncate {
        el = el.truncate();
    }
    let mut root = el.child(text.to_string()).into_any_element();
    window.observe_begin();
    root.prepaint_as_root(
        point(px(0.0), px(0.0)),
        size(
            AvailableSpace::Definite(px(width)),
            AvailableSpace::MinContent,
        ),
        window,
        cx,
    );
    window.observe_take()
}

#[cfg(feature = "gallery-observe")]
fn verify_failover_text_observer_controls(window: &mut Window, cx: &mut App) -> Result<(), String> {
    match assert_observed_no_failover_controls(
        "synthetic-empty-observation",
        &[],
        &[ALLOWED_NO_AUTO_SWITCH_GUIDE],
    ) {
        Err(err) if err.contains("captured 0 nodes") => {}
        other => {
            return Err(format!(
                "synthetic empty observation control: expected 0-node failure, got {other:?}"
            ));
        }
    }

    let synthetic_marker = "합성 관찰 마커 · 자동 전환";
    let marker_nodes = observe_synthetic_text_element(synthetic_marker, 360.0, false, window, cx);
    let marker_observed = marker_nodes.iter().any(|node| {
        node.text.as_ref().is_some_and(|text| {
            text.text.contains(synthetic_marker) && text.shown.contains(synthetic_marker)
        })
    });
    if !marker_observed {
        return Err(format!(
            "synthetic failover marker: gallery-observe did not capture '{synthetic_marker}' (nodes={})",
            marker_nodes.len()
        ));
    }
    match assert_observed_no_failover_controls(
        "synthetic-failover-marker",
        &marker_nodes,
        &[synthetic_marker],
    ) {
        Ok(()) => {
            return Err(
                "synthetic failover marker: forbidden text unexpectedly passed".to_string(),
            );
        }
        Err(err) if err.contains("rendered forbidden failover text") => {}
        Err(err) => {
            return Err(format!(
                "synthetic failover marker: unexpected rejection reason: {err}"
            ));
        }
    }

    for (label, sample) in [
        (
            "extra-forbidden",
            format!("{ALLOWED_NO_AUTO_SWITCH_GUIDE} · 백업 계정"),
        ),
        (
            "adjoining-suffix-ko",
            format!("{ALLOWED_NO_AUTO_SWITCH_GUIDE}자동 전환"),
        ),
        (
            "adjoining-prefix-ko",
            format!("자동 전환{ALLOWED_NO_AUTO_SWITCH_GUIDE}"),
        ),
        (
            "adjoining-prefix-en",
            format!("failover{ALLOWED_NO_AUTO_SWITCH_GUIDE}"),
        ),
        (
            "adjoining-suffix-en",
            format!("{ALLOWED_NO_AUTO_SWITCH_GUIDE}failover"),
        ),
    ] {
        let nodes = observe_synthetic_text_element(&sample, 520.0, false, window, cx);
        let observed = nodes.iter().any(|node| {
            node.text
                .as_ref()
                .is_some_and(|text| text.text.contains(&sample) && text.shown.contains(&sample))
        });
        if !observed {
            return Err(format!(
                "synthetic {label}: gallery-observe did not capture '{sample}' (nodes={})",
                nodes.len()
            ));
        }
        match assert_observed_no_failover_controls(
            &format!("synthetic-{label}"),
            &nodes,
            &[sample.as_str()],
        ) {
            Ok(()) => {
                return Err(format!(
                    "synthetic {label}: forbidden text alongside allowed guide unexpectedly passed"
                ));
            }
            Err(err) if err.contains("rendered forbidden failover text") => {}
            Err(err) => {
                return Err(format!(
                    "synthetic {label}: unexpected rejection reason: {err}"
                ));
            }
        }
    }

    let truncated_nodes =
        observe_synthetic_text_element(ALLOWED_NO_AUTO_SWITCH_GUIDE, 64.0, true, window, cx);
    let truncation_observed = truncated_nodes.iter().any(|node| {
        node.text.as_ref().is_some_and(|text| {
            text.text.contains(ALLOWED_NO_AUTO_SWITCH_GUIDE)
                && !text.shown.contains(ALLOWED_NO_AUTO_SWITCH_GUIDE)
        })
    });
    if !truncation_observed {
        return Err(format!(
            "synthetic truncated guide: gallery-observe did not capture truncated negative guide (nodes={})",
            truncated_nodes.len()
        ));
    }
    match assert_observed_no_failover_controls(
        "synthetic-truncated-guide",
        &truncated_nodes,
        &[ALLOWED_NO_AUTO_SWITCH_GUIDE],
    ) {
        Ok(()) => {
            return Err(
                "synthetic truncated guide: truncated negative guide unexpectedly passed"
                    .to_string(),
            );
        }
        Err(err)
            if err.contains("allowed negative guide truncated")
                || err.contains("rendered forbidden failover text") => {}
        Err(err) => {
            return Err(format!(
                "synthetic truncated guide: unexpected rejection reason: {err}"
            ));
        }
    }

    Ok(())
}

#[cfg(feature = "gallery-observe")]
fn settings_subtree<'a>(
    nodes: &'a [gpui::observe::ObservedNode],
    id: &str,
) -> Result<&'a [gpui::observe::ObservedNode], String> {
    let start = nodes
        .iter()
        .position(|node| node.id.as_deref() == Some(id))
        .ok_or_else(|| format!("missing '{id}'"))?;
    let descendants = nodes[start + 1..]
        .iter()
        .take_while(|node| node.depth > nodes[start].depth)
        .count();
    Ok(&nodes[start..=start + descendants])
}

const GENERAL_SECTIONS: &[&str] = &[
    "외관 · 언어",
    "응답 말투",
    "컴퓨터 제어 · 권한",
    "개인정보 · 사용 통계",
    "후속 제안 · 세션 동작",
    "기억과 스킬 자동 사용",
    "토큰 절약 모드",
    "백그라운드 · 작업 폴더 · 업데이트",
    "Nara 데이터 폴더",
];

#[cfg(feature = "gallery-observe")]
fn settings_node_reachable(node: &gpui::observe::ObservedNode, area: Bounds<Pixels>) -> bool {
    !node.bounds.is_empty()
        && node.bounds.left() >= node.clip.left() - px(0.5)
        && node.bounds.right() <= node.clip.right() + px(0.5)
        && node.bounds.is_contained_within(&area.dilate(px(0.5)))
}

#[cfg(feature = "gallery-observe")]
fn settings_label_fits(
    node: &gpui::observe::ObservedNode,
    expected: &str,
    area: Bounds<Pixels>,
) -> bool {
    settings_node_reachable(node, area)
        && node.text.as_ref().is_some_and(|text| {
            text.text == expected
                && text.shown == expected
                && text.lines == 1
                && text.width > 0.0
                && text.height > 0.0
                && px(text.width) <= node.bounds.size.width + px(0.5)
        })
}

#[cfg(feature = "gallery-observe")]
fn check_settings_button(
    nodes: &[gpui::observe::ObservedNode],
    id: &str,
    container: Bounds<Pixels>,
) -> Result<(), String> {
    let button = &settings_subtree(nodes, id)?[0];
    if !settings_node_reachable(button, container)
        || !button.style.as_ref().is_some_and(|style| style.interactive)
    {
        return Err(format!(
            "unreachable or inactive '{id}': {:?}",
            button.bounds
        ));
    }
    Ok(())
}

#[cfg(feature = "gallery-observe")]
fn check_settings_accounts(
    body: &[gpui::observe::ObservedNode],
    content: Bounds<Pixels>,
    accounts: &[desk_protocol::ProviderAccountWithStatus],
    expanded: bool,
) -> Result<(), String> {
    let summary = format!("계정 {}개", accounts.len());
    if !body.iter().any(|node| {
        node.text
            .as_ref()
            .is_some_and(|text| text.text.starts_with(&summary) && text.shown.starts_with(&summary))
            && settings_node_reachable(node, content)
    }) {
        return Err(format!("missing account summary '{summary}'"));
    }
    check_settings_button(body, "account-list-toggle", content)?;
    check_settings_button(body, "settings-add-account-btn", content)?;
    let rows = body
        .iter()
        .filter_map(|node| node.id.as_deref())
        .filter(|id| id.starts_with("provider-acct-row-"))
        .count();
    let expected = if expanded { accounts.len() } else { 0 };
    if rows != expected {
        return Err(format!("expected {expected} account rows, got {rows}"));
    }
    let search = body
        .iter()
        .any(|node| node.id.as_deref() == Some("provider-account-search-input-host"));
    if search != expanded {
        return Err(format!("unexpected account search visibility: {search}"));
    }
    if !expanded {
        return Ok(());
    }
    for (index, item) in accounts.iter().enumerate() {
        let row = settings_subtree(body, &format!("provider-acct-row-{index}"))?;
        let bounds = row[0].bounds;
        if !settings_node_reachable(&row[0], content)
            || !row
                .iter()
                .any(|node| settings_label_fits(node, &item.account.label, bounds))
        {
            return Err(format!("missing or clipped account label in row {index}"));
        }
        check_settings_button(row, &format!("acct-toggle-{index}"), bounds)?;
    }
    Ok(())
}

#[cfg(feature = "gallery-observe")]
fn measure_settings_detail(
    nodes: &[gpui::observe::ObservedNode],
    tab: SettingsTab,
    scroll_bounds: Bounds<Pixels>,
    content: Bounds<Pixels>,
    accounts: &[desk_protocol::ProviderAccountWithStatus],
    expanded: bool,
) -> Result<Bounds<Pixels>, String> {
    let (title, first_section, required_texts): (&str, &str, &[&str]) = match tab {
        SettingsTab::Models => (
            "프로바이더와 계정",
            "역할별 기본 모델",
            &[
                "모바일 계정 전환 허용",
                "모바일 계정 관리 허용",
                "사용자 지정 모델",
            ],
        ),
        SettingsTab::General => ("일반", GENERAL_SECTIONS[0], GENERAL_SECTIONS),
        _ => return Err(format!("unexpected live settings tab {tab:?}")),
    };
    let modal = settings_subtree(nodes, "settings-overlay-modal")?;
    let detail = settings_subtree(modal, "settings-detail-pane")?;
    let header = settings_subtree(detail, "settings-modal-header")?;
    let body = settings_subtree(detail, "settings-body-scroll")?;
    let pane = settings_subtree(body, "settings-pane-root")?;
    for (region, expected) in [(header, title), (body, first_section)] {
        let container = &region[0];
        let id = container.id.as_deref().unwrap_or_default();
        let bounds = container.bounds;
        if bounds.is_empty() || !bounds.is_contained_within(&container.clip.dilate(px(0.5))) {
            return Err(format!(
                "'{id}' collapsed or clipped: {bounds:?} in {:?}",
                container.clip
            ));
        }
        let visible = region
            .iter()
            .any(|node| settings_label_fits(node, expected, bounds.intersect(&node.clip)));
        if !visible {
            return Err(format!("missing visible '{expected}' in '{id}'"));
        }
    }
    let header_bounds = header[0].bounds;
    let viewport = body[0].bounds;
    let outer = pane[0].bounds;
    if header_bounds.bottom() > viewport.top()
        || viewport != scroll_bounds
        || !body[0]
            .style
            .as_ref()
            .is_some_and(|style| style.overflow.1 == "Scroll")
        || outer.is_empty()
        || !outer.is_contained_within(&content.dilate(px(0.5)))
    {
        return Err(format!(
            "invalid settings layout: header={header_bounds:?} body={viewport:?} pane={outer:?} content={content:?}"
        ));
    }
    if tab == SettingsTab::Models {
        check_settings_accounts(body, content, accounts, expanded)?;
        check_settings_button(pane, "settings-mobile-account-switch", outer)?;
        check_settings_button(pane, "settings-mobile-account-management", outer)?;
    } else {
        check_settings_button(body, "settings-copy-info", content)?;
        check_settings_button(pane, "settings-worktree-cleanup", outer)?;
        assert_observed_no_failover_controls(
            "settings worktrees",
            pane,
            &[
                "대화를 보관하거나 영구 삭제할 때",
                "보관한 작업 폴더 다시 정리",
                "기간 정리 기준",
            ],
        )?;
    }
    assert_observed_no_failover_controls("settings overlay", nodes, &[title])?;
    assert_observed_no_failover_controls("settings body", pane, required_texts)?;
    Ok(outer)
}

fn measure_rendered_live_settings_pane(
    pump: &BackendPump<'_>,
    window: &mut Window,
    cx: &mut App,
) -> Result<(), String> {
    let app = new_local_desk_app(window, cx)?;
    let pane = pump.pane;
    let (mode, tab, grouped_navigation, probe) = pane.update(cx, |p, _| {
        (
            p.theme_mode,
            p.active_tab,
            p.grouped_navigation,
            p.layout_probe.take(),
        )
    });
    app.update(cx, |app, cx| {
        let grouped_navigation = app.settings_pane.read(cx).grouped_navigation;
        pane.update(cx, |p, _| p.grouped_navigation = grouped_navigation);
        app.settings_pane = pane.clone();
        app.provider_accounts_state = pump.accounts_state.clone();
        app.display_lang = pane.read(cx).display_lang;
    });
    let expected_models_cards = pane.read_with(cx, |p, _| {
        if is_capability_available(p.capabilities.as_ref(), CapabilityId::SettingsUtilityModel) {
            5
        } else {
            4
        }
    });
    let outcome = (|| -> Result<(), String> {
        let mut measured = 0;
        for mode in [ThemeMode::Dark, ThemeMode::Light] {
            let palette = ThemePalette::for_mode(mode);
            for (tab, expected_cards, expanded) in [
                (SettingsTab::Models, expected_models_cards, false),
                (SettingsTab::Models, expected_models_cards, true),
                (SettingsTab::General, GENERAL_SECTIONS.len(), false),
            ] {
                for width in [640.0_f32, 1020.0] {
                    let height = 800.0;
                    let surface =
                        format!("live settings pane {tab:?}/{mode:?}@{width} expanded={expanded}");
                    let probe_slot: SettingsLayoutProbe = Rc::new(RefCell::new(Vec::new()));
                    pane.update(cx, |p, _| {
                        p.theme_mode = mode;
                        p.layout_probe = Some(Rc::clone(&probe_slot));
                    });
                    let overlay = app
                        .update(cx, |app, cx| {
                            app.theme_mode = mode;
                            app.open_settings_overlay(Some(crate::SettingsPage::Native(tab)), cx);
                            if expanded {
                                app.provider_accounts_state.accounts_collapsed = false;
                            }
                            app.render_settings_overlay(palette, width, height, window, cx)
                        })
                        .ok_or_else(|| format!("{surface}: missing settings overlay"))?;
                    let mut root = div()
                        .relative()
                        .w(px(width))
                        .h(px(height))
                        .overflow_hidden()
                        .child(overlay)
                        .into_any_element();
                    #[cfg(feature = "gallery-observe")]
                    window.observe_begin();
                    root.prepaint_as_root(
                        point(px(0.0), px(0.0)),
                        size(
                            AvailableSpace::Definite(px(width)),
                            AvailableSpace::Definite(px(height)),
                        ),
                        window,
                        cx,
                    );
                    let scroll = &app.read(cx).settings_scroll;
                    let mut reachable = scroll.bounds();
                    reachable.size.height += scroll.max_offset().height;
                    let content = scroll
                        .bounds_for_item(0)
                        .ok_or_else(|| format!("{surface}: missing scroll content"))?;
                    if content.is_empty()
                        || !content.is_contained_within(&reachable.dilate(px(0.5)))
                    {
                        return Err(format!(
                            "{surface}: content {content:?} outside {reachable:?}"
                        ));
                    }
                    #[cfg(feature = "gallery-observe")]
                    let outer = measure_settings_detail(
                        &window.observe_take(),
                        tab,
                        scroll.bounds(),
                        content,
                        &pump.accounts_state.accounts,
                        expanded,
                    )
                    .map_err(|err| format!("{surface}: {err}"))?;
                    let probed = probe_slot.borrow();
                    let body_cards_count = probed
                        .iter()
                        .filter(|(tag, _)| tag.starts_with("settings-body["))
                        .count();
                    if body_cards_count != expected_cards {
                        return Err(format!(
                            "{surface}: expected {expected_cards} body cards, got {body_cards_count}"
                        ));
                    }
                    for (tag, bounds) in probed.iter() {
                        if is_forbidden_failover_probe_tag(tag) {
                            return Err(format!(
                                "{surface}: rendered forbidden failover probe '{tag}'"
                            ));
                        }
                        if bounds.is_empty()
                            || !bounds.is_contained_within(&reachable.dilate(px(0.5)))
                        {
                            return Err(format!(
                                "{surface}: collapsed or overflowing probe '{tag}': {bounds:?}"
                            ));
                        }
                        #[cfg(feature = "gallery-observe")]
                        if !bounds.is_contained_within(&outer.dilate(px(0.5))) {
                            return Err(format!(
                                "{surface}: probe '{tag}' outside pane: {bounds:?} in {outer:?}"
                            ));
                        }
                    }
                    measured += 1;
                }
            }
        }
        eprintln!(
            "live settings pane: PASSED overlays={measured} accounts={}",
            pump.accounts_state.accounts.len()
        );
        Ok(())
    })();

    pane.update(cx, |p, _| {
        p.layout_probe = probe;
        p.theme_mode = mode;
        p.active_tab = tab;
        p.grouped_navigation = grouped_navigation;
    });
    outcome
}

fn measure_rendered_accounts_and_toast(
    accounts_state: &ProviderAccountsViewState,
    window: &mut Window,
    cx: &mut App,
) -> Result<(), String> {
    let raw_event = RawEventEnvelope {
        seq: 1,
        event_type: "provider.failover".to_string(),
        session_id: Some("sess-e2e".to_string()),
        payload: json!({
            "scope": "session",
            "reason": "usage_limit",
            "from": {
                "provider": "claude",
                "accountId": accounts_state.accounts.first().map(|a| a.account.id.clone()),
                "accountLabel": "Claude Main",
                "model": "claude-sonnet-4-5"
            },
            "to": {
                "provider": "claude",
                "accountId": accounts_state.accounts.get(1).map(|a| a.account.id.clone()),
                "accountLabel": "Claude Backup",
                "model": "claude-sonnet-4-5"
            },
            "resetsAt": "2026-12-07T02:00:00Z",
            "targetId": "sess-e2e",
            "projectId": null
        }),
        ts: "2026-12-07T01:00:00Z".to_string(),
    };
    let parsed_event = parse_provider_failover_event(&raw_event)
        .ok_or_else(|| "failed to parse provider.failover event".to_string())?;
    let toast = FailoverToastState::from_event(parsed_event, 1_000);
    if !toast.detail.contains("Claude Main → Claude Backup") {
        return Err(format!("unexpected FailoverToast detail: {}", toast.detail));
    }

    #[cfg(feature = "gallery-observe")]
    verify_failover_text_observer_controls(window, cx)?;

    let mut limit_accounts_state = accounts_state.clone();
    let first_account = limit_accounts_state
        .accounts
        .first_mut()
        .ok_or_else(|| "provider accounts limit state: missing account".to_string())?;
    first_account.status.failure_class = Some("subscription_limit_exhausted".to_string());

    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        let palette = ThemePalette::for_mode(mode);
        for (surface_prefix, state) in [
            ("provider accounts", accounts_state),
            ("provider accounts limit state", &limit_accounts_state),
        ] {
            for width in [380.0_f32, 760.0] {
                let probe = Arc::new(Mutex::new(BTreeMap::new()));
                let outer_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
                let outer_cap = Rc::clone(&outer_slot);
                let sections_slot: Rc<RefCell<Vec<Bounds<Pixels>>>> =
                    Rc::new(RefCell::new(Vec::new()));
                let sections_cap = Rc::clone(&sections_slot);
                let card = render_provider_accounts_settings_observed(
                    state,
                    palette,
                    |_| {},
                    Some(Arc::clone(&probe)),
                )
                .on_children_prepainted(move |children, _, _| {
                    *sections_cap.borrow_mut() = children;
                });
                let mut root = div()
                    .w(px(width))
                    .on_children_prepainted(move |children, _, _| {
                        if let Some(first) = children.first().copied() {
                            *outer_cap.borrow_mut() = Some(first);
                        }
                    })
                    .child(card)
                    .into_any_element();
                #[cfg(feature = "gallery-observe")]
                window.observe_begin();
                root.prepaint_as_root(
                    point(px(0.0), px(0.0)),
                    size(
                        AvailableSpace::Definite(px(width)),
                        AvailableSpace::MinContent,
                    ),
                    window,
                    cx,
                );
                #[cfg(feature = "gallery-observe")]
                let observed_nodes = window.observe_take();
                let outer = outer_slot
                    .borrow()
                    .ok_or_else(|| format!("missing {surface_prefix} bounds {mode:?}@{width}"))?;
                if f32::from(outer.size.width) <= 0.0
                    || f32::from(outer.size.height) <= 0.0
                    || f32::from(outer.right()) > width + 1.0
                {
                    return Err(format!(
                        "{surface_prefix} bounds invalid at {mode:?}@{width}: {outer:?}"
                    ));
                }
                let sections = sections_slot.borrow();
                if sections.len() != 3 {
                    return Err(format!(
                        "{surface_prefix} expected 3 top-level sections at {mode:?}@{width}, got {}",
                        sections.len()
                    ));
                }
                for (ix, sb) in sections.iter().enumerate() {
                    if f32::from(sb.size.width) <= 0.0
                        || f32::from(sb.size.height) <= 0.0
                        || f32::from(sb.right()) > f32::from(outer.right()) + 1.0
                    {
                        return Err(format!(
                            "{surface_prefix} section #{ix} invalid at {mode:?}@{width}: {sb:?}"
                        ));
                    }
                }
                let probe_map = probe.lock().expect("provider accounts probe");
                for required_key in [
                    "accounts-card-first",
                    "accounts-card-last",
                    "acct-row-0-info",
                    "acct-row-0-actions",
                ] {
                    let pb = probe_map.get(required_key).copied().ok_or_else(|| {
                        format!(
                            "missing {surface_prefix} probe key '{required_key}' at {mode:?}@{width}"
                        )
                    })?;
                    if f32::from(pb.size.width) <= 0.0
                        || f32::from(pb.size.height) <= 0.0
                        || f32::from(pb.right()) > f32::from(outer.right()) + 1.0
                    {
                        return Err(format!(
                            "invalid {surface_prefix} probe '{required_key}' at {mode:?}@{width}: {pb:?}"
                        ));
                    }
                }
                if probe_map.keys().any(|k| is_forbidden_failover_probe_tag(k)) {
                    return Err(format!(
                        "unexpected failover control probe key at {surface_prefix} {mode:?}@{width}: {:?}",
                        probe_map.keys().collect::<Vec<_>>()
                    ));
                }
                #[cfg(feature = "gallery-observe")]
                {
                    let mut required_texts = vec![
                        "프로바이더와 계정",
                        "Claude Main",
                        "Claude Backup",
                        "Codex Main",
                    ];
                    if surface_prefix == "provider accounts limit state" {
                        required_texts.push(ALLOWED_NO_AUTO_SWITCH_GUIDE);
                    }
                    assert_observed_no_failover_controls(
                        &format!("{surface_prefix} {mode:?}@{width}"),
                        &observed_nodes,
                        &required_texts,
                    )?;
                }
            }
        }

        let toast_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
        let toast_cap = Rc::clone(&toast_slot);
        let mut toast_root = div()
            .w(px(420.0))
            .on_children_prepainted(move |children, _, _| {
                if let Some(first) = children.first().copied() {
                    *toast_cap.borrow_mut() = Some(first);
                }
            })
            .child(render_failover_toast(
                &toast,
                palette,
                || {},
                || {},
                |_, _| {},
            ))
            .into_any_element();
        toast_root.prepaint_as_root(
            point(px(0.0), px(0.0)),
            size(
                AvailableSpace::Definite(px(420.0)),
                AvailableSpace::MinContent,
            ),
            window,
            cx,
        );
        let tb = toast_slot
            .borrow()
            .ok_or_else(|| format!("missing failover toast bounds {mode:?}"))?;
        if f32::from(tb.size.width) <= 0.0 || f32::from(tb.size.height) <= 0.0 {
            return Err(format!("collapsed failover toast bounds {mode:?}: {tb:?}"));
        }
    }
    Ok(())
}

fn verify_account_failover_real_server_e2e(
    window: &mut Window,
    cx: &mut App,
) -> Result<(), String> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("af-s26-7-gpui-e2e-{}-{nanos}", std::process::id()));
    let data_dir = root.join("data");
    let fake_host_home = root.join("fake-host-home");
    std::fs::create_dir_all(&data_dir).map_err(|e| format!("mkdir data_dir: {e}"))?;
    std::fs::create_dir_all(&fake_host_home).map_err(|e| format!("mkdir fake_host_home: {e}"))?;
    let _tmp_guard = TempDirGuard(root.clone());

    let token = "s26-7-gpui-e2e-synthetic-token-0123456789abcdef";
    let (base_url_1, mut server_1) =
        start_isolated_desk_server(&root, &data_dir, &fake_host_home, token);
    let runtime =
        Arc::new(tokio::runtime::Runtime::new().map_err(|e| format!("tokio runtime: {e}"))?);

    let (c1_id, c2_id, x1_id) =
        runtime.block_on(async {
            let client = DeskClient::new(DeskConfig::new(&base_url_1, token).expect("DeskConfig"))
                .expect("DeskClient");
            let health = DeskClient::probe_health(&base_url_1)
                .await
                .expect("probe_health");
            assert!(health.ok, "af-desk-server health not ok: {health:?}");

            let c1 = client
                .create_provider_account(&CreateProviderAccountRequest {
                    provider_kind: "claude".to_string(),
                    label: Some("Claude Main".to_string()),
                    display_alias: None,
                    auth_mode: ProviderAccountAuthMode::SubscriptionCli,
                    profile_isolation: Some("isolated_dir".to_string()),
                    api_key: None,
                    endpoint_url: None,
                    default_model: None,
                    default_effort: None,
                })
                .await
                .expect("create c1");
            let c2 = client
                .create_provider_account(&CreateProviderAccountRequest {
                    provider_kind: "claude".to_string(),
                    label: Some("Claude Backup".to_string()),
                    display_alias: None,
                    auth_mode: ProviderAccountAuthMode::SubscriptionCli,
                    profile_isolation: Some("isolated_dir".to_string()),
                    api_key: None,
                    endpoint_url: None,
                    default_model: None,
                    default_effort: None,
                })
                .await
                .expect("create c2");
            let x1 = client
                .create_provider_account(&CreateProviderAccountRequest {
                    provider_kind: "codex".to_string(),
                    label: Some("Codex Main".to_string()),
                    display_alias: None,
                    auth_mode: ProviderAccountAuthMode::SubscriptionCli,
                    profile_isolation: Some("isolated_dir".to_string()),
                    api_key: None,
                    endpoint_url: None,
                    default_model: None,
                    default_effort: None,
                })
                .await
                .expect("create x1");

            client
                .patch_settings(&json!({ "providers": { "agent": { "provider": "claude" } } }))
                .await
                .map_err(|_| "permission-scope: configure the fixture provider".to_string())?;
            let legacy_resp = client
                .patch_settings(&json!({ "providers": { "autoSwitchOnLimit": true } }))
                .await
                .map_err(|_| "legacy-global-patch: PATCH /api/settings failed".to_string())?;
            assert_failover_json_disabled("legacy-global-patch", &legacy_resp)?;
            if legacy_resp["providers"]["autoSwitchOnLimit"] != Value::Bool(false) {
                return Err(
                    "legacy-global-patch: expected autoSwitchOnLimit=false in response".to_string(),
                );
            }
            let legacy_snap = client.get_snapshot().await.map_err(|_| {
                "legacy-global-patch: post-write GET /api/snapshot failed".to_string()
            })?;
            assert_failover_json_disabled("legacy-global-patch", &legacy_snap.settings)?;
            let legacy_doc = client.get_settings_document().await.map_err(|_| {
                "legacy-global-patch: post-write GET /api/settings failed".to_string()
            })?;
            if legacy_doc.providers.auto_switch_on_limit {
                return Err(
                    "legacy-global-patch: GET /api/settings auto_switch_on_limit must be false"
                        .to_string(),
                );
            }

            Ok::<_, String>((c1.account.id, c2.account.id, x1.account.id))
        })?;

    let check_client = DeskClient::new(DeskConfig::new(&base_url_1, token).expect("DeskConfig"))
        .expect("DeskClient");

    let (ui_tx, ui_rx) = async_channel::unbounded();
    let backend = Arc::new(BackendController::new(Arc::clone(&runtime), ui_tx));
    let client_1 = DeskClient::new(DeskConfig::new(&base_url_1, token).expect("DeskConfig"))
        .expect("DeskClient");
    backend.connect_client(client_1);
    backend.refresh_provider_accounts();
    backend.refresh_settings_document();
    backend.refresh_usage_limits();

    let factory_stop = cx.new(|_| FactoryStopControl::new(|_| false));
    let backend_for_pane = Arc::clone(&backend);
    let backend_for_policy = Arc::clone(&backend);
    let backend_for_policy_session = Arc::clone(&backend);
    let pane = cx.new(|cx| {
        let mut p = SettingsPane::new(
            cx,
            factory_stop,
            SettingsPaneCallbacks {
                on_patch_settings: Arc::new(move |patch| {
                    let conn = backend_for_pane.connection_generation();
                    backend_for_pane.patch_settings_document(conn, patch);
                    true
                }),
                on_evaluate_policy: Arc::new(move |conn, seq, target, req| {
                    backend_for_policy.evaluate_policy(conn, seq, target, req);
                }),
                on_load_permission_scope_session: Arc::new(move |conn, seq, target, sid| {
                    backend_for_policy_session
                        .load_permission_scope_session(conn, seq, target, sid);
                }),
                ..SettingsPaneCallbacks::default()
            },
        );
        p.active_tab = SettingsTab::Models;
        p
    });
    let mut accounts_state = ProviderAccountsViewState::default();
    let mut pump = BackendPump::new(&ui_rx, &pane, &mut accounts_state);

    pump.wait_until("initial-load", cx, Duration::from_secs(10), |_, a, c| {
        c.snapshots >= 1
            && c.settings_loads_ok >= 1
            && c.provider_accounts_ok >= 1
            && c.usage_limits_ok >= 1
            && a.accounts.iter().any(|item| item.account.id == c1_id)
            && a.accounts.iter().any(|item| item.account.id == c2_id)
            && a.accounts.iter().any(|item| item.account.id == x1_id)
    })?;
    if pump.counters.settings_loads_err != 0 || pump.counters.provider_accounts_err != 0 {
        return Err("initial-load: unexpected backend load error".to_string());
    }
    pane.read_with(cx, |p, _| {
        if p.settings.mobile.allow_conversation_account_switch {
            return Err(
                "initial-load: mobile.allow_conversation_account_switch must default to false"
                    .to_string(),
            );
        }
        Ok(())
    })?;
    assert_ui_failover_disabled(
        "initial-load",
        &pane,
        pump.last_snapshot_settings.as_ref(),
        cx,
    )?;
    assert_provider_actions_zero("initial-load", &pump.counters)?;
    let initial_fresh_snap = fetch_fresh_snapshot(&runtime, &check_client, "initial-load")?;
    assert_failover_json_disabled("initial-load", &initial_fresh_snap.settings)?;

    let conn_gen = backend.connection_generation();
    for (phase, provider, enable) in [
        ("codex-enable-patch", "codex", true),
        ("agy-enable-patch", "agy", true),
        ("agy-disable-patch", "agy", false),
    ] {
        pump.drain(phase, cx)?;
        pump.last_snapshot_settings = None;
        let expected_ok = pump.counters.settings_patches_ok + 1;
        let expected_err = pump.counters.settings_patches_err;
        backend.patch_settings_document(
            conn_gen,
            legacy_failover_patch(provider, Some(enable), None),
        );
        pump.wait_until(phase, cx, Duration::from_secs(10), |_, _, c| {
            c.settings_patches_ok >= expected_ok || c.settings_patches_err > expected_err
        })?;
        if pump.counters.settings_patches_err != expected_err {
            return Err(format!("{phase}: PATCH /api/settings returned error"));
        }
        verify_fresh_post_write_and_reconcile_ui(
            phase,
            &runtime,
            &check_client,
            &backend,
            &mut pump,
            cx,
        )?;
    }

    runtime.block_on(async {
        let cross_provider_err = check_client
            .patch_settings(&legacy_failover_patch(
                "claude",
                Some(true),
                Some(std::slice::from_ref(&x1_id)),
            ))
            .await;
        if cross_provider_err.is_ok() {
            return Err(
                "cross-provider-backup-reject: expected server to reject cross-provider backup account id"
                    .to_string(),
            );
        }
        Ok::<_, String>(())
    })?;
    verify_fresh_post_write_and_reconcile_ui(
        "cross-provider-backup-reject",
        &runtime,
        &check_client,
        &backend,
        &mut pump,
        cx,
    )?;

    pump.drain("claude-add-first-backup", cx)?;
    pump.last_snapshot_settings = None;
    let expected_ok = pump.counters.settings_patches_ok + 1;
    let expected_err = pump.counters.settings_patches_err;
    backend.patch_settings_document(
        conn_gen,
        legacy_failover_patch("claude", Some(true), Some(std::slice::from_ref(&c2_id))),
    );
    pump.wait_until(
        "claude-add-first-backup",
        cx,
        Duration::from_secs(10),
        |_, _, c| c.settings_patches_ok >= expected_ok || c.settings_patches_err > expected_err,
    )?;
    if pump.counters.settings_patches_err != expected_err {
        return Err("claude-add-first-backup: PATCH /api/settings returned error".to_string());
    }
    verify_fresh_post_write_and_reconcile_ui(
        "claude-add-first-backup",
        &runtime,
        &check_client,
        &backend,
        &mut pump,
        cx,
    )?;

    for (phase, ids) in [
        (
            "claude-add-second-backup",
            vec![c2_id.clone(), c1_id.clone()],
        ),
        ("claude-reorder-backup", vec![c1_id.clone(), c2_id.clone()]),
        ("claude-remove-backup", vec![c1_id.clone()]),
        ("claude-readd-backup", vec![c1_id.clone(), c2_id.clone()]),
    ] {
        let resp = runtime
            .block_on(check_client.patch_settings(&legacy_failover_patch(
                "claude",
                Some(true),
                Some(&ids),
            )))
            .map_err(|_| format!("{phase}: PATCH /api/settings failed"))?;
        assert_failover_json_disabled(phase, &resp)?;
        verify_fresh_post_write_and_reconcile_ui(
            phase,
            &runtime,
            &check_client,
            &backend,
            &mut pump,
            cx,
        )?;
    }

    let combined_resp = runtime
        .block_on(check_client.patch_settings(&json!({
            "worktrees": { "afterDays": 14 },
            "providers": {
                "autoSwitchOnLimit": true,
                "accountFailover": {
                    "claude": {
                        "autoSwitchOnLimit": true,
                        "backupAccountIds": [c1_id.clone(), c2_id.clone()]
                    },
                    "codex": {
                        "autoSwitchOnLimit": true,
                        "backupAccountIds": [x1_id.clone()]
                    }
                }
            }
        })))
        .map_err(|_| "legacy-combined-with-unrelated: PATCH /api/settings failed".to_string())?;
    assert_failover_json_disabled("legacy-combined-with-unrelated", &combined_resp)?;
    if combined_resp["worktrees"]["afterDays"] != json!(14) {
        return Err(
            "legacy-combined-with-unrelated: unrelated worktrees.afterDays not saved".to_string(),
        );
    }
    let combined_snap = verify_fresh_post_write_and_reconcile_ui(
        "legacy-combined-with-unrelated",
        &runtime,
        &check_client,
        &backend,
        &mut pump,
        cx,
    )?;
    if combined_snap.settings["worktrees"]["afterDays"] != json!(14) {
        return Err(
            "legacy-combined-with-unrelated: post-write GET missing worktrees.afterDays=14"
                .to_string(),
        );
    }
    pane.read_with(cx, |p, _| {
        if p.settings.worktrees.after_days != 14 {
            return Err(
                "legacy-combined-with-unrelated: reconciled pane worktrees.after_days != 14"
                    .to_string(),
            );
        }
        Ok(())
    })?;

    let reordered = runtime
        .block_on(check_client.reorder_provider_accounts(&[
            c2_id.clone(),
            c1_id.clone(),
            x1_id.clone(),
        ]))
        .map_err(|_| "manual-account-reorder: POST reorder failed".to_string())?;
    if reordered.first().map(|a| a.account.id.as_str()) != Some(c2_id.as_str()) {
        return Err("manual-account-reorder: expected c2 first after reorder".to_string());
    }
    pump.drain("manual-account-reorder", cx)?;
    let expected_accounts_ok = pump.counters.provider_accounts_ok + 1;
    let expected_accounts_err = pump.counters.provider_accounts_err;
    backend.refresh_provider_accounts();
    pump.wait_until(
        "manual-account-reorder",
        cx,
        Duration::from_secs(10),
        |_, _, c| {
            c.provider_accounts_ok >= expected_accounts_ok
                || c.provider_accounts_err > expected_accounts_err
        },
    )?;
    if pump.counters.provider_accounts_err != expected_accounts_err {
        return Err("manual-account-reorder: GET /api/provider-accounts failed".to_string());
    }
    if pump
        .accounts_state
        .accounts
        .first()
        .map(|a| a.account.id.as_str())
        != Some(c2_id.as_str())
    {
        return Err(
            "manual-account-reorder: reconciled accounts_state missing c2 first".to_string(),
        );
    }
    verify_fresh_post_write_and_reconcile_ui(
        "manual-account-reorder",
        &runtime,
        &check_client,
        &backend,
        &mut pump,
        cx,
    )?;

    pump.drain("unrelated-mobile-setting-patch", cx)?;
    pump.last_snapshot_settings = None;
    let expected_patch_ok = pump.counters.settings_patches_ok + 1;
    let expected_patch_err = pump.counters.settings_patches_err;
    backend.patch_settings_document(
        conn_gen,
        json!({ "mobile": { "allowConversationAccountSwitch": true } }),
    );
    pump.wait_until(
        "unrelated-mobile-setting-patch",
        cx,
        Duration::from_secs(10),
        |_, _, c| {
            c.settings_patches_ok >= expected_patch_ok
                || c.settings_patches_err > expected_patch_err
        },
    )?;
    if pump.counters.settings_patches_err != expected_patch_err {
        return Err("unrelated-mobile-setting-patch: PATCH failed".to_string());
    }
    let mobile_snap = verify_fresh_post_write_and_reconcile_ui(
        "unrelated-mobile-setting-patch",
        &runtime,
        &check_client,
        &backend,
        &mut pump,
        cx,
    )?;
    if mobile_snap.settings["worktrees"]["afterDays"] != json!(14) {
        return Err(
            "unrelated-mobile-setting-patch: post-write GET worktrees.afterDays != 14".to_string(),
        );
    }
    if mobile_snap.settings["mobile"]["allowConversationAccountSwitch"] != Value::Bool(true) {
        return Err(
            "unrelated-mobile-setting-patch: post-write GET mobile.allowConversationAccountSwitch != true"
                .to_string(),
        );
    }
    pane.read_with(cx, |p, _| {
        if p.settings.worktrees.after_days != 14 {
            return Err("unrelated-mobile-setting-patch: worktrees.after_days != 14".to_string());
        }
        if !p.settings.mobile.allow_conversation_account_switch {
            return Err(
                "unrelated-mobile-setting-patch: mobile.allow_conversation_account_switch != true"
                    .to_string(),
            );
        }
        Ok(())
    })?;

    measure_rendered_accounts_and_toast(pump.accounts_state, window, cx)?;
    measure_rendered_live_settings_pane(&pump, window, cx)?;
    let (old_lang, old_mode, old_tab, old_host_mode, old_estop, old_active_session) =
        pane.update(cx, |p, cx| {
            let previous = (
                p.display_lang,
                p.theme_mode,
                p.active_tab,
                p.permission_scope.host_mode,
                p.permission_scope.estop_active,
                p.permission_scope.active_session.clone(),
            );
            p.set_permission_scope_connection(backend.connection_generation(), true, cx);
            p.active_tab = SettingsTab::Environment;
            p.select_permission_scope_target(PermissionScopeTarget::GlobalDefault, cx);
            previous
        });
    pump.wait_until(
        "permission-scope-real-server",
        cx,
        Duration::from_secs(10),
        |p, _, _| {
            !matches!(
                &p.permission_scope.eval_state,
                PermissionScopeEvalState::Loading
            )
        },
    )?;
    pane.read_with(cx, |p, _| match &p.permission_scope.eval_state {
        PermissionScopeEvalState::Evaluated { response }
            if response.requested_autonomy_source == Some(PolicyAutonomySource::GlobalDefault)
                && response.requested_autonomy.is_some()
                && response.autonomy_restrictions.is_some() =>
        {
            Ok(())
        }
        state => Err(format!(
            "permission-scope-real-server: expected a global policy decision, got {state:?}"
        )),
    })?;
    measure_and_assert_text(
        "permission-scope-real-server",
        &pane,
        crate::ui_components::nara::NaraDisplayLang::Ko,
        ThemeMode::Dark,
        900.0,
        &["· 전체 기본"],
        window,
        cx,
    )?;
    let (host_status, bots_status, initial_perm_snap, conv_session_id) =
        runtime.block_on(async {
            let host_status = check_client
                .get_host_status()
                .await
                .map_err(|err| format!("permission-scope-conversation: get_host_status: {err}"))?;
            let bots_status = check_client
                .get_bots_status()
                .await
                .map_err(|err| format!("permission-scope-conversation: get_bots_status: {err}"))?;
            let snap = check_client
                .get_snapshot()
                .await
                .map_err(|err| format!("permission-scope-conversation: get_snapshot: {err}"))?;
            let outcome = check_client
                .start_session(&StartSessionRequest {
                    provider: Some("claude".to_string()),
                    autonomy: Some("auto".to_string()),
                    title: Some("permission-scope-e2e".to_string()),
                    ..Default::default()
                })
                .await
                .map_err(|err| format!("permission-scope-conversation: start_session: {err}"))?;
            let session_id = match outcome {
                StartSessionOutcome::Started { session_id, .. } => session_id,
                other => {
                    return Err(format!(
                        "permission-scope-conversation: expected Started outcome, got {other:?}"
                    ));
                }
            };
            Ok::<_, String>((host_status, bots_status, snap, session_id))
        })?;
    let prev_owner_cap = initial_perm_snap
        .settings
        .pointer("/autonomy/ownerCap")
        .cloned()
        .unwrap_or(Value::Null);
    let conv_result = (|| -> Result<(), String> {
        pump.sync_snapshot(&initial_perm_snap, cx);
        pane.update(cx, |p, cx| {
            p.set_permission_scope_runtime_safety(
                Some(host_status.mode),
                Some(bots_status.legacy_stop_active()),
                cx,
            );
            p.set_permission_scope_session_context(
                Some(PermissionScopeSessionContext {
                    session_id: conv_session_id.clone(),
                    title: Some("permission-scope-e2e".to_string()),
                    project_id: None,
                }),
                cx,
            );
            p.active_tab = SettingsTab::Environment;
            p.select_permission_scope_target(PermissionScopeTarget::Conversation, cx);
        });
        pump.wait_until(
            "permission-scope-conversation-initial",
            cx,
            Duration::from_secs(10),
            |p, _, _| {
                p.permission_scope.active_request_seq.is_none()
                    && !matches!(
                        &p.permission_scope.eval_state,
                        PermissionScopeEvalState::Loading | PermissionScopeEvalState::Idle
                    )
            },
        )?;
        let (seq_before, initial_level) =
            pane.read_with(cx, |p, _| match &p.permission_scope.eval_state {
                PermissionScopeEvalState::ConversationEvaluated {
                    session_id: sid,
                    effective_autonomy,
                } if sid == &conv_session_id
                    && *effective_autonomy == PolicyAutonomyLevel::Auto =>
                {
                    Ok((p.permission_scope.request_seq, *effective_autonomy))
                }
                state => Err(format!(
                    "permission-scope-conversation-initial: expected Auto decision, got {state:?}"
                )),
            })?;
        measure_and_assert_text(
            "permission-scope-conversation-initial",
            &pane,
            crate::ui_components::nara::NaraDisplayLang::Ko,
            ThemeMode::Dark,
            900.0,
            &["현재 대화 적용값", "자동"],
            window,
            cx,
        )?;
        runtime.block_on(async {
            check_client
                .patch_settings(&json!({ "autonomy": { "ownerCap": "read_only" } }))
                .await
                .map_err(|err| {
                    format!("permission-scope-conversation-cap: PATCH ownerCap failed: {err}")
                })
        })?;
        let capped_snap = verify_fresh_post_write_and_reconcile_ui(
            "permission-scope-conversation-cap",
            &runtime,
            &check_client,
            &backend,
            &mut pump,
            cx,
        )?;
        if capped_snap.settings.pointer("/autonomy/ownerCap") != Some(&json!("read_only")) {
            return Err(
                "permission-scope-conversation-cap: server ownerCap did not update to read_only"
                    .to_string(),
            );
        }
        pump.wait_until(
            "permission-scope-conversation-cap",
            cx,
            Duration::from_secs(10),
            |p, _, _| {
                p.permission_scope.active_request_seq.is_none()
                    && !matches!(
                        &p.permission_scope.eval_state,
                        PermissionScopeEvalState::Loading | PermissionScopeEvalState::Idle
                    )
            },
        )?;
        pane.read_with(cx, |p, _| {
            if p.permission_scope.request_seq <= seq_before {
                return Err(format!(
                    "permission-scope-conversation-cap: stale conversation display reused after settings update (seq {seq_before} -> {})",
                    p.permission_scope.request_seq
                ));
            }
            match &p.permission_scope.eval_state {
                PermissionScopeEvalState::ConversationEvaluated {
                    session_id: sid,
                    effective_autonomy,
                } if sid == &conv_session_id
                    && *effective_autonomy == PolicyAutonomyLevel::ReadOnly
                    && *effective_autonomy != initial_level =>
                {
                    Ok(())
                }
                state => Err(format!(
                    "permission-scope-conversation-cap: expected ReadOnly after ownerCap lowering, got {state:?}"
                )),
            }
        })?;
        measure_and_assert_text(
            "permission-scope-conversation-cap",
            &pane,
            crate::ui_components::nara::NaraDisplayLang::Ko,
            ThemeMode::Dark,
            900.0,
            &["현재 대화 적용값", "읽기 전용"],
            window,
            cx,
        )?;
        Ok(())
    })();
    let restore_cap_res = runtime
        .block_on(
            check_client.patch_settings(&json!({ "autonomy": { "ownerCap": prev_owner_cap } })),
        )
        .map_err(|err| format!("permission-scope-conversation-restore: PATCH failed: {err}"));
    let reconcile_res = verify_fresh_post_write_and_reconcile_ui(
        "permission-scope-conversation-restore",
        &runtime,
        &check_client,
        &backend,
        &mut pump,
        cx,
    );
    pane.update(cx, |p, cx| {
        p.set_permission_scope_connection(backend.connection_generation(), true, cx);
        p.prepare_permission_scope_for_open(true, old_host_mode, old_estop, old_active_session);
        p.preserve_display_lang(old_lang);
        p.theme_mode = old_mode;
        p.active_tab = old_tab;
        p.layout_probe = None;
    });
    let archive_res = runtime
        .block_on(check_client.archive_session(&conv_session_id, false))
        .map_err(|err| format!("permission-scope-conversation-restore: archive failed: {err}"));
    let _ = pump.drain("permission-scope-conversation-restore-drain", cx);
    conv_result?;
    restore_cap_res?;
    reconcile_res?;
    archive_res?;
    eprintln!("permission-scope-real-server: PASSED");

    pump.drain("offline-pre-shutdown-drain", cx)?;
    let confirmed_compaction_before = pane.read_with(cx, |p, _| p.confirmed_compaction_threshold());
    let compaction_input_before = pane.read_with(cx, |p, _| {
        p.global_compaction_threshold_input.text().to_string()
    });
    let optimistic_compaction_pct = if confirmed_compaction_before == Some(75) {
        40
    } else {
        75
    };
    let ok_before_shutdown = pump.counters.settings_patches_ok;
    let err_before_shutdown = pump.counters.settings_patches_err;
    server_1.shutdown();

    pane.update(cx, |p, cx| {
        p.apply_global_compaction_threshold(optimistic_compaction_pct, cx);
    });
    pane.read_with(cx, |p, _| {
        if p.settings.effective_auto_compact_threshold_percent() != Some(optimistic_compaction_pct)
        {
            return Err(format!(
                "offline-pane-rollback: expected optimistic compaction threshold {optimistic_compaction_pct}, got {:?}",
                p.settings.effective_auto_compact_threshold_percent()
            ));
        }
        if p.confirmed_compaction_threshold() != confirmed_compaction_before {
            return Err(format!(
                "offline-pane-rollback: confirmed compaction mutated before ack: {:?}",
                p.confirmed_compaction_threshold()
            ));
        }
        if p.global_compaction_threshold_input.text()
            != optimistic_compaction_pct.to_string().as_str()
        {
            return Err(format!(
                "offline-pane-rollback: expected optimistic compaction input {optimistic_compaction_pct}, got {}",
                p.global_compaction_threshold_input.text()
            ));
        }
        Ok(())
    })?;
    pump.wait_until(
        "offline-pane-rollback",
        cx,
        Duration::from_secs(10),
        |_, _, c| {
            c.settings_patches_err > err_before_shutdown
                || c.settings_patches_ok > ok_before_shutdown
        },
    )?;
    if pump.counters.settings_patches_ok != ok_before_shutdown {
        return Err(
            "offline-pane-rollback: unexpected successful settings patch after shutdown"
                .to_string(),
        );
    }
    if pump.counters.settings_patches_err != err_before_shutdown + 1 {
        return Err("offline-pane-rollback: missing expected patch error".to_string());
    }
    pane.read_with(cx, |p, _| {
        if p.settings.effective_auto_compact_threshold_percent() != confirmed_compaction_before {
            return Err(format!(
                "offline-pane-rollback: compaction threshold did not roll back to {:?}, got {:?}",
                confirmed_compaction_before,
                p.settings.effective_auto_compact_threshold_percent()
            ));
        }
        if p.confirmed_compaction_threshold() != confirmed_compaction_before {
            return Err(format!(
                "offline-pane-rollback: confirmed compaction mutated on failure: {:?}",
                p.confirmed_compaction_threshold()
            ));
        }
        if p.global_compaction_threshold_input.text() != compaction_input_before.as_str() {
            return Err(format!(
                "offline-pane-rollback: compaction input did not roll back to '{compaction_input_before}', got '{}'",
                p.global_compaction_threshold_input.text()
            ));
        }
        if p.settings.worktrees.after_days != 14 {
            return Err(
                "offline-pane-rollback: worktrees.after_days mutated on failure".to_string(),
            );
        }
        if !p.settings.mobile.allow_conversation_account_switch {
            return Err("offline-pane-rollback: mobile switch mutated on failure".to_string());
        }
        if !p
            .notice
            .as_ref()
            .is_some_and(|(msg, is_err)| *is_err && !msg.trim().is_empty())
        {
            return Err("offline-pane-rollback: expected error notice on pane".to_string());
        }
        Ok(())
    })?;
    assert_ui_failover_disabled(
        "offline-pane-rollback",
        &pane,
        pump.last_snapshot_settings.as_ref(),
        cx,
    )?;
    assert_provider_actions_zero("offline-pane-rollback", &pump.counters)?;

    pump.drain("offline-patch-error-pre", cx)?;
    pane.update(cx, |p, _| {
        p.notice = None;
    });
    pane.read_with(cx, |p, _| {
        if p.notice.is_some() {
            return Err("offline-patch-error: failed to clear prior error notice".to_string());
        }
        Ok(())
    })?;

    let ok_before_direct_offline = pump.counters.settings_patches_ok;
    let err_before_direct_offline = pump.counters.settings_patches_err;
    backend.patch_settings_document(conn_gen, json!({ "worktrees": { "afterDays": 21 } }));
    pump.wait_until(
        "offline-patch-error",
        cx,
        Duration::from_secs(10),
        |_, _, c| {
            c.settings_patches_err > err_before_direct_offline
                || c.settings_patches_ok > ok_before_direct_offline
        },
    )?;
    if pump.counters.settings_patches_ok != ok_before_direct_offline {
        return Err(
            "offline-patch-error: unexpected successful settings patch after shutdown".to_string(),
        );
    }
    if pump.counters.settings_patches_err != err_before_direct_offline + 1 {
        return Err("offline-patch-error: missing expected patch error".to_string());
    }
    pane.read_with(cx, |p, _| {
        if p.settings.worktrees.after_days != 14 {
            return Err("offline-patch-error: worktrees.after_days mutated on failure".to_string());
        }
        if !p.settings.mobile.allow_conversation_account_switch {
            return Err("offline-patch-error: mobile switch mutated on failure".to_string());
        }
        if p.settings.effective_auto_compact_threshold_percent() != confirmed_compaction_before {
            return Err("offline-patch-error: compaction threshold mutated on failure".to_string());
        }
        if !p
            .notice
            .as_ref()
            .is_some_and(|(msg, is_err)| *is_err && !msg.trim().is_empty())
        {
            return Err("offline-patch-error: expected fresh error notice on pane".to_string());
        }
        Ok(())
    })?;
    assert_ui_failover_disabled(
        "offline-patch-error",
        &pane,
        pump.last_snapshot_settings.as_ref(),
        cx,
    )?;
    assert_provider_actions_zero("offline-patch-error", &pump.counters)?;

    drop(backend);

    let (base_url_2, mut server_2) =
        start_isolated_desk_server(&root, &data_dir, &fake_host_home, token);
    let client_2_check = DeskClient::new(DeskConfig::new(&base_url_2, token).expect("DeskConfig"))
        .expect("DeskClient");
    runtime.block_on(async {
        let snap_2 = client_2_check
            .get_snapshot()
            .await
            .map_err(|_| "restart-api-check: GET /api/snapshot failed".to_string())?;
        assert_failover_json_disabled("restart-api-check", &snap_2.settings)?;
        let doc_2 = client_2_check
            .get_settings_document()
            .await
            .map_err(|_| "restart-api-check: GET /api/settings failed".to_string())?;
        if doc_2.providers.auto_switch_on_limit {
            return Err("restart-api-check: auto_switch_on_limit must be false".to_string());
        }
        if doc_2.worktrees.after_days != 14 {
            return Err("restart-api-check: worktrees.after_days not persisted".to_string());
        }
        if !doc_2.mobile.allow_conversation_account_switch {
            return Err(
                "restart-api-check: mobile.allow_conversation_account_switch not persisted"
                    .to_string(),
            );
        }
        if doc_2.effective_auto_compact_threshold_percent() != confirmed_compaction_before {
            return Err(format!(
                "restart-api-check: offline compaction threshold unexpectedly persisted: {:?}",
                doc_2.effective_auto_compact_threshold_percent()
            ));
        }
        let accounts_2 = client_2_check
            .list_provider_accounts()
            .await
            .map_err(|_| "restart-api-check: GET /api/provider-accounts failed".to_string())?;
        if accounts_2.accounts.len() != 3 {
            return Err(format!(
                "restart-api-check: expected 3 accounts after restart, got {}",
                accounts_2.accounts.len()
            ));
        }
        if accounts_2.accounts.first().map(|a| a.account.id.as_str()) != Some(c2_id.as_str()) {
            return Err("restart-api-check: expected c2 first after restart".to_string());
        }
        Ok::<_, String>(())
    })?;

    let (ui_tx_2, ui_rx_2) = async_channel::unbounded();
    let backend_2 = Arc::new(BackendController::new(Arc::clone(&runtime), ui_tx_2));
    let client_2 = DeskClient::new(DeskConfig::new(&base_url_2, token).expect("DeskConfig"))
        .expect("DeskClient");
    backend_2.connect_client(client_2);
    backend_2.refresh_provider_accounts();
    backend_2.refresh_settings_document();

    let factory_stop_2 = cx.new(|_| FactoryStopControl::new(|_| false));
    let pane_2 =
        cx.new(|cx| SettingsPane::new(cx, factory_stop_2, SettingsPaneCallbacks::default()));
    let mut accounts_state_2 = ProviderAccountsViewState::default();
    let mut pump_2 = BackendPump::new(&ui_rx_2, &pane_2, &mut accounts_state_2);

    pump_2.wait_until("restart-reload", cx, Duration::from_secs(10), |_, a, c| {
        c.snapshots >= 1
            && c.settings_loads_ok >= 1
            && c.provider_accounts_ok >= 1
            && a.accounts.len() == 3
    })?;
    if pump_2.counters.settings_loads_err != 0 || pump_2.counters.provider_accounts_err != 0 {
        return Err("restart-reload: unexpected backend load error".to_string());
    }
    pane_2.read_with(cx, |p, _| {
        if p.settings.worktrees.after_days != 14 {
            return Err("restart-reload: pane_2 worktrees.after_days != 14".to_string());
        }
        if !p.settings.mobile.allow_conversation_account_switch {
            return Err(
                "restart-reload: pane_2 mobile.allow_conversation_account_switch != true"
                    .to_string(),
            );
        }
        if p.settings.effective_auto_compact_threshold_percent() != confirmed_compaction_before {
            return Err(
                "restart-reload: pane_2 compaction threshold unexpectedly mutated".to_string(),
            );
        }
        Ok(())
    })?;
    assert_ui_failover_disabled(
        "restart-reload",
        &pane_2,
        pump_2.last_snapshot_settings.as_ref(),
        cx,
    )?;
    assert_provider_actions_zero("restart-reload", &pump_2.counters)?;
    verify_fresh_post_write_and_reconcile_ui(
        "restart-reload",
        &runtime,
        &client_2_check,
        &backend_2,
        &mut pump_2,
        cx,
    )?;
    measure_rendered_accounts_and_toast(pump_2.accounts_state, window, cx)?;
    measure_rendered_live_settings_pane(&pump_2, window, cx)?;

    drop(backend_2);
    server_2.shutdown();
    println!(
        "account_failover_real_server_e2e: PASSED effective_auto_switch=false backup_ids=[] worktrees.afterDays=14 mobile.allowConversationAccountSwitch=true accounts=3"
    );
    Ok(())
}

fn new_local_desk_app(window: &mut Window, cx: &mut App) -> Result<gpui::Entity<DeskApp>, String> {
    use crate::backend::ConnectionMode;
    use crate::bench::BenchTracker;
    use crate::cli::Args;
    use clap::Parser;

    let rt = Arc::new(
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("tokio runtime: {e}"))?,
    );
    let (ui_tx, ui_rx) = async_channel::unbounded();
    let backend = Arc::new(BackendController::new(rt, ui_tx));
    let bench = Arc::new(Mutex::new(BenchTracker::new(None, None)));
    let args = Args::parse_from(["desk-gpui"]);
    Ok(cx.new(|cx| {
        DeskApp::new(
            window,
            cx,
            &args,
            backend,
            bench,
            ui_rx,
            None,
            ConnectionMode::Local {
                is_standalone: false,
                identity: None,
            },
            None,
            None,
        )
    }))
}

fn verify_adr35_pr10_reconnect_capability_lifecycle(
    window: &mut Window,
    cx: &mut App,
) -> Result<(), String> {
    use desk_protocol::{
        CAPABILITIES_SCHEMA, Capabilities, CapabilityId, CapabilityState, ConnectionState,
        DeskState, Snapshot,
    };

    let app = new_local_desk_app(window, cx)?;
    let backend = app.read(cx).backend.clone();
    let session_slot = Arc::new(Mutex::new(None::<String>));

    let available_caps = Capabilities {
        schema: CAPABILITIES_SCHEMA,
        items: CapabilityId::ALL
            .iter()
            .map(|id| (id.id().to_string(), CapabilityState::Available))
            .collect(),
        ..Default::default()
    };
    let snap: Snapshot = serde_json::from_value(json!({
        "seq": 1,
        "serverVersion": "0.9.1",
        "generatedAt": "2026-12-10T00:00:00Z",
        "settings": {},
        "projects": [],
        "sessions": [],
        "inbox": [],
        "runner": { "state": "connected", "providers": [] },
        "capabilities": available_caps,
    }))
    .map_err(|e| format!("snapshot json: {e}"))?;
    let desk_state = DeskState {
        snapshot: Some(snap),
        inbox: Vec::new(),
        last_seq: 1,
        connection: ConnectionState::Open,
        resync_count: 0,
        last_error: None,
    };

    let assert_all_available = |cx: &App, phase: &str| -> Result<(), String> {
        let a = app.read(cx);
        if a.capabilities.as_ref() != Some(&available_caps) {
            return Err(format!("{phase}: DeskApp.capabilities not Available"));
        }
        if a.settings_pane.read(cx).capabilities.as_ref() != Some(&available_caps) {
            return Err(format!("{phase}: settings_pane capabilities not Available"));
        }
        if a.health_studio_pane.read(cx).capabilities.as_ref() != Some(&available_caps) {
            return Err(format!(
                "{phase}: health_studio_pane capabilities not Available"
            ));
        }
        if a.task_pane.read(cx).capabilities.as_ref() != Some(&available_caps) {
            return Err(format!("{phase}: task_pane capabilities not Available"));
        }
        if a.workflow_modal.read(cx).state.capabilities.as_ref() != Some(&available_caps) {
            return Err(format!(
                "{phase}: workflow_modal capabilities not Available"
            ));
        }
        if a.af_workflow_modal.read(cx).state.capabilities.as_ref() != Some(&available_caps) {
            return Err(format!(
                "{phase}: af_workflow_modal capabilities not Available"
            ));
        }
        if a.af_start_modal.read(cx).state.capabilities.as_ref() != Some(&available_caps) {
            return Err(format!(
                "{phase}: af_start_modal capabilities not Available"
            ));
        }
        Ok(())
    };

    let assert_all_cleared = |cx: &App, phase: &str| -> Result<(), String> {
        let a = app.read(cx);
        if a.capabilities.is_some() {
            return Err(format!("{phase}: DeskApp.capabilities must be None"));
        }
        if a.settings_pane.read(cx).capabilities.is_some() {
            return Err(format!("{phase}: settings_pane capabilities must be None"));
        }
        if a.health_studio_pane.read(cx).capabilities.is_some() {
            return Err(format!(
                "{phase}: health_studio_pane capabilities must be None"
            ));
        }
        if a.task_pane.read(cx).capabilities.is_some() {
            return Err(format!("{phase}: task_pane capabilities must be None"));
        }
        if a.workflow_modal.read(cx).state.capabilities.is_some() {
            return Err(format!("{phase}: workflow_modal capabilities must be None"));
        }
        if a.af_workflow_modal.read(cx).state.capabilities.is_some() {
            return Err(format!(
                "{phase}: af_workflow_modal capabilities must be None"
            ));
        }
        if a.af_start_modal.read(cx).state.capabilities.is_some() {
            return Err(format!("{phase}: af_start_modal capabilities must be None"));
        }
        Ok(())
    };

    let gen0 = backend.connection_generation();
    app.update(cx, |a, cx| {
        a.handle_backend_msg(
            BackendMsg::ConnectionSnapshotUpdated(gen0, Box::new(desk_state.clone())),
            &session_slot,
            cx,
        );
    });
    assert_all_available(cx, "initial-enabled")?;

    let gen1 = backend.realtime_gen.fetch_add(1, Ordering::AcqRel) + 1;
    app.update(cx, |a, cx| {
        a.handle_backend_msg(BackendMsg::ConnectionGenerationChanged, &session_slot, cx);
    });
    assert_all_cleared(cx, "after-reconnect-gen1")?;

    app.update(cx, |a, cx| {
        a.handle_backend_msg(
            BackendMsg::ConnectionSnapshotUpdated(gen1, Box::new(desk_state)),
            &session_slot,
            cx,
        );
    });
    assert_all_available(cx, "after-snapshot-recovery-gen1")?;

    let gen2 = backend.realtime_gen.fetch_add(1, Ordering::AcqRel) + 1;
    app.update(cx, |a, cx| {
        a.handle_backend_msg(BackendMsg::ConnectionGenerationChanged, &session_slot, cx);
    });
    assert_all_cleared(cx, "after-reconnect-gen2")?;

    app.update(cx, |a, cx| {
        a.handle_backend_msg(
            BackendMsg::StateError("snapshot failed: 503".to_string()),
            &session_slot,
            cx,
        );
    });
    assert_all_cleared(cx, "after-recovery-failure-gen2")?;

    let (kept_profile, auth_notice) = app.update(cx, |a, cx| {
        a.turn_bookmarks
            .set_active_profile_id(Some("p-role-defaults".to_string()));
        a.handle_backend_msg(
            BackendMsg::RoleDefaultsFailed("http error 401: unauthorized".to_string()),
            &session_slot,
            cx,
        );
        (
            a.turn_bookmarks.set_active_profile_id(None),
            a.action_notice.clone(),
        )
    });
    if kept_profile {
        return Err("a 401 on a home model edit must lock the turn bookmarks".to_string());
    }
    if !auth_notice.as_ref().is_some_and(|(msg, is_err)| {
        *is_err
            && msg.starts_with("기본 모델을 저장하지 못했습니다. ")
            && msg.contains("인증")
            && !msg.contains("http error")
            && !msg.contains("unauthorized")
    }) {
        return Err(format!(
            "unexpected 401 role defaults notice: {auth_notice:?}"
        ));
    }

    let other_notice = Some(("다른 알림".to_string(), true));
    let invalid_raw = r#"http error 400: {"error":{"code":"invalid_provider_id","message":"providers.disabled must be an array of known provider IDs"}}"#;
    let role_notice = app.update(cx, |a, cx| {
        a.handle_backend_msg(
            BackendMsg::RoleDefaultsFailed(invalid_raw.to_string()),
            &session_slot,
            cx,
        );
        a.action_notice.clone()
    });
    if !role_notice.as_ref().is_some_and(|(msg, is_err)| {
        *is_err && msg == "기본 모델을 저장하지 못했습니다. 설정값을 다시 선택해 주세요."
    }) {
        return Err(format!(
            "unexpected 400 role defaults notice: {role_notice:?}"
        ));
    }

    let after_save = app.update(cx, |a, cx| {
        a.handle_backend_msg(BackendMsg::RoleDefaultsSaved, &session_slot, cx);
        a.action_notice.clone()
    });
    if after_save.is_some() {
        return Err(format!(
            "RoleDefaultsSaved must clear its error: {after_save:?}"
        ));
    }

    let kept_after_save = app.update(cx, |a, cx| {
        a.action_notice = other_notice.clone();
        a.handle_backend_msg(BackendMsg::RoleDefaultsSaved, &session_slot, cx);
        a.action_notice.clone()
    });
    if kept_after_save != other_notice {
        return Err(format!(
            "RoleDefaultsSaved must preserve other notice: {kept_after_save:?}"
        ));
    }

    backend.realtime_gen.fetch_add(1, Ordering::AcqRel);
    let kept_after_switch = app.update(cx, |a, cx| {
        a.handle_backend_msg(BackendMsg::ConnectionGenerationChanged, &session_slot, cx);
        a.action_notice.clone()
    });
    if kept_after_switch != other_notice {
        return Err(format!(
            "server switch must preserve other notice: {kept_after_switch:?}"
        ));
    }

    let cleared_after_switch = app.update(cx, |a, cx| {
        a.handle_backend_msg(
            BackendMsg::RoleDefaultsFailed(invalid_raw.to_string()),
            &session_slot,
            cx,
        );
        backend.realtime_gen.fetch_add(1, Ordering::AcqRel);
        a.handle_backend_msg(BackendMsg::ConnectionGenerationChanged, &session_slot, cx);
        a.action_notice.clone()
    });
    if cleared_after_switch.is_some() {
        return Err(format!(
            "server switch must clear role defaults error: {cleared_after_switch:?}"
        ));
    }

    let (kept_after_stale_save, kept_after_stale_fail, kept_profile_after_stale_401) =
        app.update(cx, |a, cx| {
            a.handle_backend_msg(
                BackendMsg::RoleDefaultsFailed(invalid_raw.to_string()),
                &session_slot,
                cx,
            );
            let current_err = a.action_notice.clone();
            a.handle_backend_msg(
                BackendMsg::Scoped {
                    connection: gen2,
                    msg: Box::new(BackendMsg::RoleDefaultsSaved),
                },
                &session_slot,
                cx,
            );
            let after_stale_save = a.action_notice == current_err;
            a.action_notice = other_notice.clone();
            a.turn_bookmarks
                .set_active_profile_id(Some("p-current-server".to_string()));
            a.handle_backend_msg(
                BackendMsg::Scoped {
                    connection: gen2,
                    msg: Box::new(BackendMsg::RoleDefaultsFailed(
                        "http error 401: unauthorized".to_string(),
                    )),
                },
                &session_slot,
                cx,
            );
            (
                after_stale_save,
                a.action_notice == other_notice,
                a.turn_bookmarks.set_active_profile_id(None),
            )
        });
    if !kept_after_stale_save || !kept_after_stale_fail || !kept_profile_after_stale_401 {
        return Err(format!(
            "stale server role defaults response leaked: save={kept_after_stale_save} fail={kept_after_stale_fail} profile={kept_profile_after_stale_401}"
        ));
    }

    println!(
        "adr35_pr10_reconnect_capability_lifecycle: PASSED (enabled -> reconnect hidden -> recovered enabled; recovery failure stays hidden)"
    );
    Ok(())
}

#[path = "support/mobile_account_management_real_server_journey.rs"]
mod mobile_account_management_real_server_journey;

fn check_notification_settings(
    phase: &str,
    doc: &desk_protocol::SettingsDocument,
    expected_categories: [bool; 4],
) -> Result<(), String> {
    let actual_categories = [
        doc.notifications.categories.needs_you,
        doc.notifications.categories.failure,
        doc.notifications.categories.factory,
        doc.notifications.categories.automation,
    ];
    if actual_categories != expected_categories {
        return Err(format!(
            "{phase}: categories={actual_categories:?} expected={expected_categories:?}"
        ));
    }
    if !doc.notifications.toasts || !doc.notifications.browser || doc.notifications.sound {
        return Err(format!(
            "{phase}: notification channels changed unexpectedly: toasts={} browser={} sound={}",
            doc.notifications.toasts, doc.notifications.browser, doc.notifications.sound
        ));
    }
    if doc.automations.enabled {
        return Err(format!(
            "{phase}: unrelated automations.enabled changed to true"
        ));
    }
    Ok(())
}

fn verify_notification_category_single_key_real_server_e2e(cx: &mut App) -> Result<(), String> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_err(|e| e.to_string())?
        .as_nanos();
    let root = std::env::temp_dir().join(format!("af-notif-cat-{}-{nanos}", std::process::id()));
    let data = root.join("data");
    let home = root.join("home");
    let _guard = TempDirGuard(root.clone());
    std::fs::create_dir_all(&data).map_err(|e| e.to_string())?;
    let token = "notif-cat-gpui-e2e-synthetic-token-0123456789abcdef";
    let start = || start_isolated_desk_server(&root, &data, &home, token);
    let client = |url: &str| {
        DeskClient::new(DeskConfig::new(url, token).expect("DeskConfig")).expect("DeskClient")
    };
    let (url, mut server) = start();
    let runtime = Arc::new(tokio::runtime::Runtime::new().map_err(|e| e.to_string())?);
    let other = client(&url);
    let write = |patch: Value| {
        runtime
            .block_on(other.patch_settings_document(&patch))
            .map_err(|e| e.to_string())
    };
    let seeded = write(json!({
        "notifications": {"browser":true, "sound":false, "toasts":true,
            "categories":{"needs_you":true, "failure":true, "factory":false, "automation":true}},
        "automations":{"enabled":false}
    }))?;
    let (tx, rx) = async_channel::unbounded();
    let backend = Arc::new(BackendController::new(Arc::clone(&runtime), tx));
    backend.connect_client(client(&url));
    backend.refresh_settings_document();
    let stop = cx.new(|_| FactoryStopControl::new(|_| false));
    let controller = Arc::clone(&backend);
    let (sent, received) = std::sync::mpsc::channel();
    let pane = cx.new(|cx| {
        SettingsPane::new(
            cx,
            stop,
            SettingsPaneCallbacks {
                on_patch_settings: Arc::new(move |patch| {
                    sent.send(patch.clone()).expect("record settings request");
                    controller.patch_settings_document(controller.connection_generation(), patch);
                    true
                }),
                ..SettingsPaneCallbacks::default()
            },
        )
    });
    pane.update(cx, |p, cx| {
        assert!(!p.toggle_notification_category(NotificationCategoryKey::Failure, cx));
    });
    assert!(received.try_recv().is_err());
    let mut accounts = ProviderAccountsViewState::default();
    let mut pump = BackendPump::new(&rx, &pane, &mut accounts);
    let timeout = Duration::from_secs(10);
    pump.wait_until("notification seed", cx, timeout, |_, _, c| {
        c.snapshots > 0 && c.settings_loads_ok > 0
    })?;
    write(json!({"notifications":{"categories":{"failure":false}}}))?;
    assert_eq!(pane.read(cx).settings.notifications, seeded.notifications);
    for (key, expected, count) in [
        (
            NotificationCategoryKey::NeedsYou,
            json!({"needs_you":false}),
            1,
        ),
        (NotificationCategoryKey::Factory, json!({"factory":true}), 2),
    ] {
        pane.update(cx, |p, cx| {
            assert!(p.toggle_notification_category(key, cx));
            assert!(!p.toggle_notification_category(key, cx));
        });
        assert_eq!(
            received.try_recv().expect("Mac request"),
            json!({"notifications":{"categories":expected}})
        );
        pump.wait_until("notification save", cx, timeout, |_, _, c| {
            c.settings_patches_ok == count || c.settings_patches_err > 0
        })?;
        assert_eq!(pump.counters.settings_patches_err, 0);
        let categories = &pane.read(cx).settings.notifications.categories;
        assert!(!categories.needs_you && !categories.failure);
        assert_eq!(categories.factory, count == 2);
    }
    let final_doc = write(json!({"notifications":{"categories":{"automation":false}}}))?;
    check_notification_settings("second editor", &final_doc, [false, false, true, false])?;
    let loads = pump.counters.settings_loads_ok;
    backend.refresh_settings_document();
    pump.wait_until("notification reload", cx, timeout, |_, _, c| {
        c.settings_loads_ok > loads
    })?;
    assert_eq!(
        pane.read(cx).settings.notifications,
        final_doc.notifications
    );
    server.shutdown();
    pane.update(cx, |p, cx| {
        p.notice = None;
        assert!(p.toggle_notification_category(NotificationCategoryKey::Failure, cx));
        assert!(p.settings.notifications.categories.failure);
    });
    assert_eq!(
        received.try_recv().expect("offline request"),
        json!({"notifications":{"categories":{"failure":true}}})
    );
    pump.wait_until("notification rollback", cx, timeout, |_, _, c| {
        c.settings_patches_err > 0
    })?;
    let p = pane.read(cx);
    assert_eq!(p.settings.notifications, final_doc.notifications);
    assert!(
        p.notice
            .as_ref()
            .is_some_and(|(msg, error)| *error && !msg.trim().is_empty())
    );
    pane.update(cx, |p, cx| {
        assert!(p.toggle_notification_category(NotificationCategoryKey::Failure, cx));
    });
    pump.wait_until("notification retry", cx, timeout, |_, _, c| {
        c.settings_patches_err == 2
    })?;
    assert_eq!(
        pane.read(cx).settings.notifications,
        final_doc.notifications
    );
    let (url, mut restarted) = start();
    let saved = runtime
        .block_on(client(&url).get_settings_document())
        .map_err(|e| e.to_string())?;
    restarted.shutdown();
    check_notification_settings("server restart", &saved, [false, false, true, false])?;
    println!(
        "Notification categories: two edit orders, one-key requests, offline rollback, restart passed"
    );
    Ok(())
}

fn measure_and_assert_text(
    phase: &str,
    pane: &gpui::Entity<SettingsPane>,
    lang: crate::ui_components::nara::NaraDisplayLang,
    mode: ThemeMode,
    width: f32,
    required_texts: &[&str],
    window: &mut Window,
    cx: &mut App,
) -> Result<(), String> {
    let probe: SettingsLayoutProbe = Rc::new(RefCell::new(Vec::new()));
    let content = pane.update(cx, |p, cx| {
        p.preserve_display_lang(lang);
        p.theme_mode = mode;
        p.active_tab = SettingsTab::Environment;
        p.layout_probe = Some(Rc::clone(&probe));
        p.render_pane_content(ThemePalette::for_mode(mode), true, true, cx)
    });
    let mut root = div().w(px(width)).child(content).into_any_element();
    #[cfg(feature = "gallery-observe")]
    window.observe_begin();
    root.prepaint_as_root(
        point(px(0.0), px(0.0)),
        size(
            AvailableSpace::Definite(px(width)),
            AvailableSpace::MinContent,
        ),
        window,
        cx,
    );
    #[cfg(feature = "gallery-observe")]
    let observed = window.observe_take();
    pane.update(cx, |p, _| p.layout_probe = None);

    let probed = probe.borrow();
    for req_tag in ["perm-scope-policy", "perm-scope-table"] {
        if !probed.iter().any(|(tag, _)| tag.starts_with(req_tag)) {
            return Err(format!(
                "{phase}: missing required probe '{req_tag}' at {width} ({lang:?}/{mode:?})"
            ));
        }
    }
    for (tag, bounds) in probed.iter() {
        let pw = f32::from(bounds.size.width);
        let ph = f32::from(bounds.size.height);
        let pl = f32::from(bounds.left());
        let pr = f32::from(bounds.right());
        if pw <= 0.0 || ph <= 0.0 {
            return Err(format!("{phase}: zero-size probe {tag}: {pw}x{ph}"));
        }
        if pw < 28.0 && ph > 44.0 {
            return Err(format!("{phase}: vertical crush probe {tag}: {pw}x{ph}"));
        }
        if pl < -0.5 || pr > width + 0.5 {
            return Err(format!(
                "{phase}: horizontal overflow probe {tag}: [{pl}..{pr}] outside [0..{width}]"
            ));
        }
    }
    #[cfg(feature = "gallery-observe")]
    {
        let texts: Vec<&str> = observed
            .iter()
            .filter_map(|n| n.text.as_ref().map(|t| t.text.as_str()))
            .collect();
        for want in required_texts {
            if !texts.iter().any(|t| t.contains(want)) {
                return Err(format!(
                    "{phase}: missing expected visible text '{want}' at {width} ({lang:?}/{mode:?})"
                ));
            }
        }
    }
    #[cfg(not(feature = "gallery-observe"))]
    let _ = required_texts;
    Ok(())
}

struct ProbeRoot(Rc<RefCell<bool>>);

impl Render for ProbeRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let ran = Rc::clone(&self.0);
        canvas(
            move |_, window, cx| {
                if ran.replace(true) {
                    return;
                }
                let outcome = catch_unwind(AssertUnwindSafe(|| {
                    verify_account_failover_real_server_e2e(window, cx)?;
                    mobile_account_management_real_server_journey::verify_mobile_allow_account_management_real_server_e2e(window, cx)?;
                    verify_notification_category_single_key_real_server_e2e(cx)?;
                    verify_adr35_pr10_reconnect_capability_lifecycle(window, cx)?;
                    Ok::<_, String>(())
                }));
                match outcome {
                    Ok(Ok(())) => {
                        println!(
                            "settings_pane_layout: real-server E2E and capability lifecycle checks passed"
                        );
                        std::process::exit(0);
                    }
                    Ok(Err(err)) => {
                        eprintln!("FAIL: {err}");
                        std::process::exit(1);
                    }
                    Err(_) => {
                        eprintln!("FAIL: unexpected panic during settings_pane_layout");
                        std::process::exit(1);
                    }
                }
            },
            |_, _, _, _| {},
        )
        .size_full()
    }
}

pub fn run() {
    if !cfg!(feature = "gallery-observe") {
        eprintln!(
            "FAIL: settings_pane_layout requires --features gallery-observe to verify rendered UI; build on Mac with: python3 tools/dev-check.py --force gpui -p desk-gpui --test settings_pane_layout --no-run"
        );
        std::process::exit(1);
    }
    Application::new().run(move |cx: &mut App| {
        let win_bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(1280.0), px(800.0)));
        if let Err(err) = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(win_bounds)),
                show: false,
                focus: false,
                ..Default::default()
            },
            |_, cx| cx.new(|_| ProbeRoot(Rc::new(RefCell::new(false)))),
        ) {
            eprintln!("FAIL: failed to open hidden layout window: {err}");
            std::process::exit(1);
        }
    });
}
