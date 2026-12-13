use crate::DeskApp;
use std::cell::{Cell, RefCell};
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
    AccountFailoverSettings, ProviderAccountsViewState, ProviderSettingsAction,
    render_provider_accounts_settings_observed,
};
use crate::settings_pane::{
    SettingsPane, SettingsPaneCallbacks, SettingsTab, measure_settings_pane_layout_in_window,
};
use crate::theme::{ThemeMode, ThemePalette};
use crate::ui_components::factory_stop::{
    FactoryCommand, FactoryRequest, FactoryStopControl, StopState,
};
use desk_protocol::{
    CreateProviderAccountRequest, DeskClient, DeskConfig, KillSwitchResponse,
    ProviderAccountAuthMode, RawEventEnvelope, parse_provider_failover_event,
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
    let child = Command::new(bin)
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
        .env("AFDESK_TOKEN", token)
        .env("AFDESK_HOME", root)
        .env("AF_DESK_HOME", root)
        .env("HOME", fake_host_home)
        .env_remove("AGY_HOME")
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn af-desk-server");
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

fn measure_factory_stop_row(window: &mut Window, cx: &mut App) -> Result<(), String> {
    let last = Rc::new(Cell::new(None::<FactoryRequest>));
    let sink = last.clone();
    let control = cx.new(|_| {
        FactoryStopControl::new(move |request| {
            sink.set(Some(request));
            true
        })
    });
    let intersects = |a: &Bounds<Pixels>, b: &Bounds<Pixels>| {
        a.left() < b.right() && b.left() < a.right() && a.top() < b.bottom() && b.top() < a.bottom()
    };
    for expected in [
        StopState::Reading,
        StopState::Unknown,
        StopState::Stopping,
        StopState::On(7),
        StopState::Resuming,
        StopState::Off,
    ] {
        control.update(cx, |c, cx| match expected {
            StopState::Reading => c.bind(Some(1), cx),
            StopState::Unknown => c.apply(last.get().unwrap(), None, cx),
            StopState::Stopping => c.issue(1, FactoryCommand::Stop, cx),
            StopState::On(_) | StopState::Off => c.apply(
                last.get().unwrap(),
                Some(KillSwitchResponse {
                    ok: true,
                    kill_switch: matches!(expected, StopState::On(_)),
                    revision: 7,
                }),
                cx,
            ),
            StopState::Resuming => c.issue(1, FactoryCommand::Resume(7), cx),
        });
        assert_eq!(control.read(cx).state(), expected);
        for mode in [ThemeMode::Light, ThemeMode::Dark] {
            for width in [360.0_f32, 1080.0] {
                let items = Rc::new(RefCell::new(Vec::new()));
                let cells = Rc::new(RefCell::new(Vec::new()));
                let capture = items.clone();
                let buttons = control.update(cx, |c, cx| {
                    c.theme_mode = mode;
                    c.controls(cx)
                        .on_children_prepainted(move |children, _, _| {
                            *capture.borrow_mut() = children
                        })
                });
                let capture = cells.clone();
                let row = SettingsPane::factory_stop_row(ThemePalette::for_mode(mode), buttons)
                    .on_children_prepainted(move |children, _, _| *capture.borrow_mut() = children);
                let mut root = div()
                    .w(px(width))
                    .max_w(px(760.))
                    .px(px(40.))
                    .child(row)
                    .into_any_element();
                root.prepaint_as_root(
                    point(px(0.), px(0.)),
                    size(
                        AvailableSpace::Definite(px(width)),
                        AvailableSpace::MinContent,
                    ),
                    window,
                    cx,
                );
                let cells = cells.borrow();
                let items = items.borrow();
                let expected_items = if matches!(expected, StopState::Unknown | StopState::On(_)) {
                    3
                } else {
                    2
                };
                let [description, group] = cells.as_slice() else {
                    return Err(format!("factory stop row missing: {cells:?}"));
                };
                if items.len() != expected_items
                    || intersects(description, group)
                    || description.left() < px(39.5)
                    || description.right() > px(width.min(760.) - 39.5)
                    || description.size.width < px(180.)
                    || description.size.height < px(12.)
                    || group.left() < px(39.5)
                    || group.right() > px(width.min(760.) - 39.5)
                {
                    return Err(format!(
                        "factory stop {expected:?}/{mode:?}@{width}: invalid row {cells:?}, controls {items:?}"
                    ));
                }
                for (i, item) in items.iter().enumerate() {
                    if item.left() < group.left() - px(0.5)
                        || item.right() > group.right() + px(0.5)
                        || item.top() < group.top() - px(0.5)
                        || item.bottom() > group.bottom() + px(0.5)
                        || item.size.width < px(if i == 0 { 60. } else { 42. })
                        || item.size.height < px(12.)
                        || item.size.height > px(44.)
                        || items[..i].iter().any(|other| intersects(other, item))
                    {
                        return Err(format!(
                            "factory stop {expected:?}/{mode:?}@{width}: clipped or overlapping control #{i}: {item:?} in {group:?}"
                        ));
                    }
                }
                println!(
                    "factory_stop_layout {expected:?}/{mode:?}@{width}: description={description:?} group={group:?} text/actions={items:?}"
                );
            }
        }
    }
    Ok(())
}

fn pump_backend_until(
    rx: &async_channel::Receiver<BackendMsg>,
    settings_pane: &gpui::Entity<SettingsPane>,
    accounts_state: &mut ProviderAccountsViewState,
    cx: &mut App,
    timeout: Duration,
    mut done: impl FnMut(&SettingsPane, &ProviderAccountsViewState) -> bool,
) -> Result<(), String> {
    let started = Instant::now();
    while !settings_pane.read_with(cx, |p, _| done(p, accounts_state)) {
        if started.elapsed() > timeout {
            return Err("timed out waiting for backend message settlement".to_string());
        }
        match rx.try_recv() {
            Ok(msg) => match msg {
                BackendMsg::ConnectionSnapshotUpdated(_, state) => {
                    if let Some(snap) = &state.snapshot {
                        settings_pane.update(cx, |p, cx| {
                            p.sync_from_snapshot(
                                &snap.settings,
                                &snap.runner.providers,
                                &snap.projects,
                                snap.af.as_ref(),
                                &snap.server_version,
                                cx,
                            );
                        });
                        accounts_state.sync_from_snapshot(snap);
                    }
                }
                BackendMsg::SettingsDocumentLoaded {
                    from_patch, result, ..
                } => {
                    settings_pane.update(cx, |p, cx| match result {
                        Ok(doc) => p.apply_settings_document(*doc, from_patch, cx),
                        Err(err) => p.apply_settings_error(err, from_patch, cx),
                    });
                }
                BackendMsg::ProviderAccountsLoaded(_, _, Ok(list)) => {
                    accounts_state.host_kind = list.host_kind;
                    accounts_state.is_b_off = list.is_b_off;
                    accounts_state.accounts = list.accounts;
                }
                BackendMsg::ProviderAccountsLoaded(_, _, Err(err)) => {
                    accounts_state.error_message = Some(err);
                }
                BackendMsg::UsageLimitsLoaded(_, _, Ok(limits)) => {
                    accounts_state.windows = limits.windows;
                }
                BackendMsg::ProviderAccountActionResult(_, _, res) => {
                    accounts_state.error_message = res.err();
                }
                _ => {}
            },
            Err(async_channel::TryRecvError::Empty) => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(async_channel::TryRecvError::Closed) => {
                return Err("backend ui_rx closed unexpectedly".to_string());
            }
        }
    }
    Ok(())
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

    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        let palette = ThemePalette::for_mode(mode);
        for width in [380.0_f32, 760.0] {
            let probe = Arc::new(Mutex::new(BTreeMap::new()));
            let outer_slot: Rc<RefCell<Option<Bounds<Pixels>>>> = Rc::new(RefCell::new(None));
            let outer_cap = Rc::clone(&outer_slot);
            let card = render_provider_accounts_settings_observed(
                accounts_state,
                palette,
                |_| {},
                Some(Arc::clone(&probe)),
            );
            let mut root = div()
                .w(px(width))
                .on_children_prepainted(move |children, _, _| {
                    if let Some(first) = children.first().copied() {
                        *outer_cap.borrow_mut() = Some(first);
                    }
                })
                .child(card)
                .into_any_element();
            root.prepaint_as_root(
                point(px(0.0), px(0.0)),
                size(
                    AvailableSpace::Definite(px(width)),
                    AvailableSpace::MinContent,
                ),
                window,
                cx,
            );
            let outer = outer_slot
                .borrow()
                .ok_or_else(|| format!("missing provider accounts bounds {mode:?}@{width}"))?;
            if f32::from(outer.size.width) <= 0.0
                || f32::from(outer.size.height) <= 0.0
                || f32::from(outer.right()) > width + 1.0
            {
                return Err(format!(
                    "provider accounts bounds invalid at {mode:?}@{width}: {outer:?}"
                ));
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

    let (c1_id, c2_id, x1_id) = runtime.block_on(async {
        let client = DeskClient::new(DeskConfig::new(&base_url_1, token).expect("DeskConfig"))
            .expect("DeskClient");
        let health = DeskClient::probe_health(&base_url_1)
            .await
            .expect("probe_health");
        assert!(health.ok, "af-desk-server health not ok: {health:?}");

        let c1 = client
            .create_provider_account(&CreateProviderAccountRequest {
                provider_kind: "claude".to_string(),
                label: "Claude Main".to_string(),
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
                label: "Claude Backup".to_string(),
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
                label: "Codex Main".to_string(),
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
            .patch_settings(&json!({ "providers": { "autoSwitchOnLimit": true } }))
            .await
            .expect("patch legacy autoSwitchOnLimit");

        (c1.account.id, c2.account.id, x1.account.id)
    });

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
                ..SettingsPaneCallbacks::default()
            },
        );
        p.active_tab = SettingsTab::Models;
        p
    });
    let mut accounts_state = ProviderAccountsViewState::default();

    pump_backend_until(
        &ui_rx,
        &pane,
        &mut accounts_state,
        cx,
        Duration::from_secs(10),
        |p, a| {
            a.accounts.iter().any(|item| item.account.id == c1_id)
                && a.accounts.iter().any(|item| item.account.id == c2_id)
                && a.accounts.iter().any(|item| item.account.id == x1_id)
                && p.settings.providers.auto_switch_on_limit
        },
    )?;

    pane.read_with(cx, |p, _| {
        assert!(!p.account_failover.is_enabled("claude"));
        assert!(!p.account_failover.is_enabled("codex"));
        assert!(!p.account_failover.is_enabled("agy"));
    });
    assert!(
        !accounts_state
            .account_failover
            .is_auto_switch_enabled("claude")
    );
    assert!(
        !accounts_state
            .account_failover
            .is_auto_switch_enabled("codex")
    );
    assert!(
        !accounts_state
            .account_failover
            .is_auto_switch_enabled("agy")
    );

    pane.update(cx, |p, cx| p.toggle_account_failover("codex", cx));
    pump_backend_until(
        &ui_rx,
        &pane,
        &mut accounts_state,
        cx,
        Duration::from_secs(10),
        |p, a| {
            p.account_failover.is_enabled("codex")
                && a.account_failover.is_auto_switch_enabled("codex")
        },
    )?;

    pane.update(cx, |p, cx| p.toggle_account_failover("agy", cx));
    pump_backend_until(
        &ui_rx,
        &pane,
        &mut accounts_state,
        cx,
        Duration::from_secs(10),
        |p, a| {
            p.account_failover.is_enabled("agy") && a.account_failover.is_auto_switch_enabled("agy")
        },
    )?;

    pane.update(cx, |p, cx| p.toggle_account_failover("agy", cx));
    pump_backend_until(
        &ui_rx,
        &pane,
        &mut accounts_state,
        cx,
        Duration::from_secs(10),
        |p, a| {
            !p.account_failover.is_enabled("agy")
                && !a.account_failover.is_auto_switch_enabled("agy")
        },
    )?;

    assert!(
        accounts_state
            .append_backup_account("claude", &x1_id)
            .is_none()
    );
    runtime.block_on(async {
        let check_client =
            DeskClient::new(DeskConfig::new(&base_url_1, token).expect("DeskConfig"))
                .expect("DeskClient");
        let cross_provider_err = check_client
            .patch_settings(&AccountFailoverSettings::patch_for_provider(
                "claude",
                Some(true),
                Some(std::slice::from_ref(&x1_id)),
            ))
            .await;
        assert!(
            cross_provider_err.is_err(),
            "expected server to reject cross-provider backup account id"
        );
    });

    let conn_gen = backend.connection_generation();
    let added_1 = accounts_state
        .append_backup_account("claude", &c2_id)
        .ok_or_else(|| "append_backup_account c2 returned None".to_string())?;
    let add_patch_1 =
        AccountFailoverSettings::patch_for_provider("claude", Some(true), Some(&added_1));
    let action = ProviderSettingsAction::PatchFailoverSettings(add_patch_1);
    if let ProviderSettingsAction::PatchFailoverSettings(patch) = action {
        backend.patch_provider_settings(conn_gen, patch);
    }
    pump_backend_until(
        &ui_rx,
        &pane,
        &mut accounts_state,
        cx,
        Duration::from_secs(10),
        |p, a| {
            p.account_failover.is_enabled("claude")
                && a.account_failover.is_auto_switch_enabled("claude")
                && a.account_failover.claude.backup_account_ids == vec![c2_id.clone()]
        },
    )?;

    let added_2 = accounts_state
        .append_backup_account("claude", &c1_id)
        .ok_or_else(|| "append_backup_account c1 returned None".to_string())?;
    assert_eq!(added_2, vec![c2_id.clone(), c1_id.clone()]);
    backend.patch_provider_settings(
        conn_gen,
        AccountFailoverSettings::patch_for_provider("claude", None, Some(&added_2)),
    );
    pump_backend_until(
        &ui_rx,
        &pane,
        &mut accounts_state,
        cx,
        Duration::from_secs(10),
        |_, a| a.account_failover.claude.backup_account_ids == vec![c2_id.clone(), c1_id.clone()],
    )?;

    let reordered = accounts_state
        .move_backup_account("claude", 0, 1)
        .ok_or_else(|| "move_backup_account returned None".to_string())?;
    assert_eq!(reordered, vec![c1_id.clone(), c2_id.clone()]);
    backend.patch_provider_settings(
        conn_gen,
        AccountFailoverSettings::patch_for_provider("claude", None, Some(&reordered)),
    );
    pump_backend_until(
        &ui_rx,
        &pane,
        &mut accounts_state,
        cx,
        Duration::from_secs(10),
        |_, a| a.account_failover.claude.backup_account_ids == vec![c1_id.clone(), c2_id.clone()],
    )?;

    let removed_1 = accounts_state
        .remove_backup_account("claude", 1)
        .ok_or_else(|| "remove_backup_account returned None".to_string())?;
    assert_eq!(removed_1, vec![c1_id.clone()]);
    backend.patch_provider_settings(
        conn_gen,
        AccountFailoverSettings::patch_for_provider("claude", None, Some(&removed_1)),
    );
    pump_backend_until(
        &ui_rx,
        &pane,
        &mut accounts_state,
        cx,
        Duration::from_secs(10),
        |_, a| a.account_failover.claude.backup_account_ids == vec![c1_id.clone()],
    )?;

    let re_added = accounts_state
        .append_backup_account("claude", &c2_id)
        .ok_or_else(|| "re-append c2 returned None".to_string())?;
    assert_eq!(re_added, vec![c1_id.clone(), c2_id.clone()]);
    backend.patch_provider_settings(
        conn_gen,
        AccountFailoverSettings::patch_for_provider("claude", None, Some(&re_added)),
    );
    pump_backend_until(
        &ui_rx,
        &pane,
        &mut accounts_state,
        cx,
        Duration::from_secs(10),
        |_, a| a.account_failover.claude.backup_account_ids == vec![c1_id.clone(), c2_id.clone()],
    )?;

    measure_rendered_accounts_and_toast(&accounts_state, window, cx)?;

    server_1.shutdown();
    pane.update(cx, |p, cx| {
        p.toggle_account_failover("agy", cx);
        assert!(p.account_failover.is_enabled("agy"));
    });
    let rollback_deadline = Instant::now();
    let mut saw_patch_err = false;
    while rollback_deadline.elapsed() < Duration::from_secs(10) {
        match ui_rx.try_recv() {
            Ok(BackendMsg::SettingsDocumentLoaded {
                from_patch: true,
                result: Err(err),
                ..
            }) => {
                pane.update(cx, |p, cx| {
                    p.apply_settings_error(err, true, cx);
                    assert!(
                        !p.account_failover.is_enabled("agy"),
                        "apply_settings_error must immediately roll back optimistic agy toggle"
                    );
                });
                saw_patch_err = true;
                break;
            }
            Ok(_) => {}
            Err(async_channel::TryRecvError::Empty) => {
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(async_channel::TryRecvError::Closed) => {
                return Err("backend ui_rx closed while awaiting patch rollback".to_string());
            }
        }
    }
    if !saw_patch_err {
        return Err("timed out waiting for patch error rollback".to_string());
    }
    pane.read_with(cx, |p, _| {
        assert!(p.account_failover.is_enabled("claude"));
        assert!(p.account_failover.is_enabled("codex"));
        assert!(!p.account_failover.is_enabled("agy"));
    });

    drop(backend);

    let (base_url_2, mut server_2) =
        start_isolated_desk_server(&root, &data_dir, &fake_host_home, token);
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

    pump_backend_until(
        &ui_rx_2,
        &pane_2,
        &mut accounts_state_2,
        cx,
        Duration::from_secs(10),
        |p, a| {
            p.account_failover.is_enabled("claude")
                && p.account_failover.is_enabled("codex")
                && !p.account_failover.is_enabled("agy")
                && a.account_failover.is_auto_switch_enabled("claude")
                && a.account_failover.is_auto_switch_enabled("codex")
                && !a.account_failover.is_auto_switch_enabled("agy")
                && a.account_failover.claude.backup_account_ids
                    == vec![c1_id.clone(), c2_id.clone()]
                && a.accounts.len() == 3
        },
    )?;

    drop(backend_2);
    server_2.shutdown();
    println!(
        "account_failover_real_server_e2e: PASSED persisted claude=[{c1_id},{c2_id}] codex=true agy=false"
    );
    Ok(())
}

fn verify_adr35_pr10_reconnect_capability_lifecycle(
    window: &mut Window,
    cx: &mut App,
) -> Result<(), String> {
    use crate::backend::ConnectionMode;
    use crate::bench::BenchTracker;
    use crate::cli::Args;
    use clap::Parser;
    use desk_protocol::{
        CAPABILITIES_SCHEMA, Capabilities, CapabilityId, CapabilityState, ConnectionState,
        DeskState, Snapshot,
    };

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
    let app = cx.new(|cx| {
        DeskApp::new(
            window,
            cx,
            &args,
            backend.clone(),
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
    });
    let session_slot = Arc::new(Mutex::new(None::<String>));

    let available_caps = Capabilities {
        schema: CAPABILITIES_SCHEMA,
        items: CapabilityId::ALL
            .iter()
            .map(|id| (id.id().to_string(), CapabilityState::Available))
            .collect(),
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

    let _gen2 = backend.realtime_gen.fetch_add(1, Ordering::AcqRel) + 1;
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

    println!(
        "adr35_pr10_reconnect_capability_lifecycle: PASSED (enabled -> reconnect hidden -> recovered enabled; recovery failure stays hidden)"
    );
    Ok(())
}

fn verify_mac_app_update_layout_and_flows(window: &mut Window, cx: &mut App) -> Result<(), String> {
    use crate::app_updates::{
        AppUpdateLayoutProbe, InstalledBuildSource, InstalledMacAppBuild, MacAppUpdatePhase,
    };
    use crate::task_pane::{SidebarCallbacks, TaskListPane};
    use crate::thread_pane::ThreadPane;
    use desk_protocol::{UpdateNotesResponse, UpdateStatusResponse};

    let installed = |ver: &str| InstalledMacAppBuild {
        version: ver.to_string(),
        build_number: Some("20261213".to_string()),
        source: InstalledBuildSource::MacAppBundle,
    };
    let desktop_status = |latest: &str, avail: bool| UpdateStatusResponse {
        current: Some("1.0.0".to_string()),
        latest: Some(latest.to_string()),
        update_available: Some(avail),
        enabled: Some(true),
        checked_at: Some("2026-12-13T03:00:00Z".to_string()),
        source: Some("desktop".to_string()),
        ..Default::default()
    };

    for theme in [ThemeMode::Dark, ThemeMode::Light] {
        let theme_tag = match theme {
            ThemeMode::Dark => "dark",
            ThemeMode::Light => "light",
        };
        let sidebar_probe: AppUpdateLayoutProbe = Arc::new(Mutex::new(BTreeMap::new()));
        let sidebar = cx.new(|cx| {
            let mut pane = TaskListPane::new(
                cx,
                SidebarCallbacks {
                    on_select_session: Arc::new(|_| {}),
                    on_new_session: Arc::new(|| {}),
                    on_select_project: Arc::new(|_| {}),
                    on_select_project_task: Arc::new(|_, _| {}),
                    on_new_task_for_project: Arc::new(|_| {}),
                    on_delete_project: Arc::new(|_| {}),
                    on_delete_project_task: Arc::new(|_, _| {}),
                    on_discard_draft: Arc::new(|_| {}),
                    on_add_project: Arc::new(|| {}),
                    on_select_bot: Arc::new(|_| {}),
                    on_delete_bot: Arc::new(|_| {}),
                    on_select_room: Arc::new(|_| {}),
                    on_create_room: Arc::new(|| {}),
                    on_add_bot: Arc::new(|| {}),
                    on_select_home: Arc::new(|| {}),
                    on_select_confirm: Arc::new(|| {}),
                    on_select_connections: Arc::new(|| {}),
                    on_open_workflows: Arc::new(|| {}),
                    on_select_schedule: Arc::new(|| {}),
                    on_select_settings: Arc::new(|| {}),
                    on_open_web: Arc::new(|| {}),
                    on_toggle_theme: Arc::new(|| {}),
                    on_open_task_qa: Arc::new(|_| {}),
                },
            );
            pane.theme_mode = theme;
            pane.update_notice_version = Some("1.1.0".to_string());
            pane.layout_probe = Some(Arc::clone(&sidebar_probe));
            pane
        });
        let mut sidebar_el = div()
            .w(px(crate::SIDEBAR_WIDTH_PX))
            .h(px(900.0))
            .child(sidebar.clone())
            .into_any_element();
        sidebar_el.prepaint_as_root(
            point(px(0.0), px(0.0)),
            size(
                AvailableSpace::Definite(px(crate::SIDEBAR_WIDTH_PX)),
                AvailableSpace::Definite(px(900.0)),
            ),
            window,
            cx,
        );
        let notice_bounds = sidebar_probe
            .lock()
            .expect("sidebar probe")
            .get("sidebar-update-notice")
            .copied()
            .ok_or_else(|| {
                format!("1440-{theme_tag}-notice: sidebar-update-notice not measured")
            })?;
        let nh = f32::from(notice_bounds.size.height);
        let nw = f32::from(notice_bounds.size.width);
        println!(
            "GPUI_MEASURE|1440-{theme_tag}-notice|sidebar-update-notice|x={:.2}|y={:.2}|w={:.2}|h={:.2}",
            f32::from(notice_bounds.origin.x),
            f32::from(notice_bounds.origin.y),
            nw,
            nh
        );
        if nh < 44.0 - 0.5 {
            return Err(format!(
                "1440-{theme_tag}-notice: sidebar-update-notice height {nh:.1} < 44.0"
            ));
        }

        let cases = ["updates", "release", "install", "current", "updateerror"];
        for state_name in cases {
            let probe: AppUpdateLayoutProbe = Arc::new(Mutex::new(BTreeMap::new()));
            let factory_stop = cx.new(|_| FactoryStopControl::new(|_| false));
            let pane = cx.new(|cx| {
                let mut pane =
                    SettingsPane::new(cx, factory_stop, SettingsPaneCallbacks::default());
                pane.theme_mode = theme;
                pane.active_tab = SettingsTab::UpdatesNetwork;
                pane.grouped_navigation = true;
                pane.render_inline_guide_modal = true;
                pane.app_update_layout_probe = Some(Arc::clone(&probe));
                pane.sync_from_snapshot(
                    &json!({ "updates": { "mode": "notify" } }),
                    &[],
                    &[],
                    None,
                    "1.0.0",
                    cx,
                );
                match state_name {
                    "updates" | "release" | "install" => {
                        pane.app_update.reverify_installed_build(installed("1.0.0"));
                        let seq = pane.app_update.begin_check(0).expect("seq");
                        pane.app_update.apply_status_response(
                            0,
                            Some(seq),
                            Ok(desktop_status("1.1.0", true)),
                        );
                        pane.updates = Some(desktop_status("1.1.0", true));
                        if state_name == "release" {
                            pane.app_update.notes_expanded = true;
                            pane.update_notes = Some(UpdateNotesResponse {
                                version: Some("1.1.0".to_string()),
                                body: Some("- 답장 입력창 바깥 테두리만 강조\n- 사이드바 업데이트 알림 추가".to_string()),
                                url: Some("https://github.com/chonamdoo/agentflow-desk/releases/tag/v1.1.0".to_string()),
                                notes: Vec::new(),
                            });
                        }
                        if state_name == "install" {
                            pane.app_update.guide_open = true;
                            pane.update_notes = Some(UpdateNotesResponse {
                                version: Some("1.1.0".to_string()),
                                body: None,
                                url: Some("https://github.com/chonamdoo/agentflow-desk/releases/tag/v1.1.0".to_string()),
                                notes: Vec::new(),
                            });
                        }
                    }
                    "current" => {
                        pane.app_update.reverify_installed_build(installed("1.1.0"));
                        let seq = pane.app_update.begin_check(0).expect("seq");
                        pane.app_update.apply_status_response(
                            0,
                            Some(seq),
                            Ok(desktop_status("1.1.0", false)),
                        );
                        pane.updates = Some(desktop_status("1.1.0", false));
                    }
                    "updateerror" => {
                        pane.app_update.reverify_installed_build(installed("1.0.0"));
                        let seq = pane.app_update.begin_check(0).expect("seq");
                        pane.app_update.apply_status_response(
                            0,
                            Some(seq),
                            Err("연결을 확인하고 다시 시도하세요.".to_string()),
                        );
                    }
                    _ => {}
                }
                pane
            });

            let mut root_el = div()
                .w(px(1440.0))
                .h(px(900.0))
                .flex()
                .justify_center()
                .child(pane.clone())
                .into_any_element();
            root_el.prepaint_as_root(
                point(px(0.0), px(0.0)),
                size(
                    AvailableSpace::Definite(px(1440.0)),
                    AvailableSpace::Definite(px(900.0)),
                ),
                window,
                cx,
            );
            let map = probe.lock().expect("app update probe").clone();
            for (k, b) in &map {
                println!(
                    "GPUI_MEASURE|1440-{theme_tag}-{state_name}|{k}|x={:.2}|y={:.2}|w={:.2}|h={:.2}",
                    f32::from(b.origin.x),
                    f32::from(b.origin.y),
                    f32::from(b.size.width),
                    f32::from(b.size.height)
                );
            }
            let mark = map
                .get("mac-update-mark")
                .copied()
                .ok_or_else(|| format!("1440-{theme_tag}-{state_name}: mac-update-mark missing"))?;
            if (f32::from(mark.size.width) - 46.0).abs() > 0.5
                || (f32::from(mark.size.height) - 46.0).abs() > 0.5
            {
                return Err(format!(
                    "1440-{theme_tag}-{state_name}: mac-update-mark {:?} != 46x46",
                    mark.size
                ));
            }
            let primary = map
                .get("mac-update-primary-btn")
                .copied()
                .ok_or_else(|| format!("1440-{theme_tag}-{state_name}: primary btn missing"))?;
            if f32::from(primary.size.height) < 44.0 - 0.5 {
                return Err(format!(
                    "1440-{theme_tag}-{state_name}: primary btn height {:.1} < 44",
                    f32::from(primary.size.height)
                ));
            }
            if state_name == "current" && map.contains_key("mac-update-secondary-btn") {
                return Err(format!(
                    "1440-{theme_tag}-current: unexpected secondary/apply button in current state"
                ));
            }
            if state_name == "install" {
                let modal = map
                    .get("mac-update-guide-modal")
                    .copied()
                    .ok_or_else(|| format!("1440-{theme_tag}-install: guide modal missing"))?;
                if (f32::from(modal.size.width) - 590.0).abs() > 1.0 {
                    return Err(format!(
                        "1440-{theme_tag}-install: guide modal width {:.1} != 590.0",
                        f32::from(modal.size.width)
                    ));
                }
            }
        }
    }

    let thread =
        cx.new(|cx| ThreadPane::new(cx, Arc::new(|_| {}), Arc::new(|| {}), Arc::new(|| {})));
    thread.update(cx, |tp, _| {
        tp.composer
            .replace_text_in_range(None, "업데이트 확인 전 작성 초안");
    });
    let factory_stop = cx.new(|_| FactoryStopControl::new(|_| false));
    let pane = cx.new(|cx| {
        let mut p = SettingsPane::new(cx, factory_stop, SettingsPaneCallbacks::default());
        p.app_update.reverify_installed_build(installed("1.0.0"));
        p
    });
    pane.update(cx, |p, cx| {
        assert!(p.trigger_app_update_check(true, cx));
        assert!(!p.trigger_app_update_check(true, cx));
        assert!(matches!(p.app_update.phase(), MacAppUpdatePhase::Checking));
        p.apply_app_update_status(0, Some(1), Ok(desktop_status("1.1.0", true)), cx);
        assert_eq!(p.current_sidebar_update_notice().as_deref(), Some("1.1.0"));
        assert!(p.app_update.toggle_defer_notice());
        assert_eq!(p.current_sidebar_update_notice(), None);
        assert!(!p.app_update.toggle_defer_notice());
        assert_eq!(p.current_sidebar_update_notice().as_deref(), Some("1.1.0"));
    });
    assert_eq!(
        thread.read(cx).composer.text(),
        "업데이트 확인 전 작성 초안"
    );
    println!("verify_mac_app_update_layout_and_flows: PASSED (12 states x dark/light + checks)");
    Ok(())
}

fn verify_mac_app_update_real_server_journey(
    window: &mut Window,
    cx: &mut App,
) -> Result<(), String> {
    use crate::app_updates::{InstalledBuildSource, InstalledMacAppBuild, MacAppUpdatePhase};
    use crate::backend::ConnectionMode;
    use crate::bench::BenchTracker;
    use crate::cli::Args;
    use clap::Parser;
    use desk_protocol::{UpdateMode, UpdateStatusResponse};

    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let root = PathBuf::from(format!("/tmp/af-1046-e2e-{}-{nonce}", std::process::id()));
    let _guard = TempDirGuard(root.clone());
    let data_dir = root.join("data");
    let fake_home = root.join("home");
    std::fs::create_dir_all(&data_dir).map_err(|e| format!("create data_dir: {e}"))?;
    std::fs::create_dir_all(&fake_home).map_err(|e| format!("create fake_home: {e}"))?;
    let token = "tok-1046-e2e-update-journey-token-01";
    let (base_url, mut server) = start_isolated_desk_server(&root, &data_dir, &fake_home, token);

    let rt = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|e| format!("tokio runtime: {e}"))?,
    );
    let (ui_tx, ui_rx) = async_channel::unbounded();
    let backend = Arc::new(BackendController::new(rt.clone(), ui_tx));
    let client = DeskClient::new(DeskConfig::new(&base_url, token).expect("DeskConfig"))
        .expect("DeskClient");
    *backend.client_slot.lock().expect("client_slot") = Some(client);

    let bench = Arc::new(Mutex::new(BenchTracker::new(None, None)));
    let args = Args::parse_from(["desk-gpui"]);
    let app = cx.new(|cx| {
        DeskApp::new(
            window,
            cx,
            &args,
            backend.clone(),
            bench,
            ui_rx.clone(),
            None,
            ConnectionMode::Local {
                is_standalone: false,
                identity: None,
            },
            None,
            None,
        )
    });
    let session_slot = Arc::new(Mutex::new(None::<String>));
    let gen0 = backend.connection_generation();

    app.update(cx, |a, cx| {
        a.settings_pane.update(cx, |p, _| {
            p.app_update.reverify_installed_build(InstalledMacAppBuild {
                version: "1.0.0".to_string(),
                build_number: Some("20261213".to_string()),
                source: InstalledBuildSource::MacAppBundle,
            });
        });
        a.thread_pane.update(cx, |tp, _| {
            tp.composer
                .replace_text_in_range(None, "실서버 업데이트 전환 중 보존할 초안");
        });
        a.handle_backend_msg(
            BackendMsg::ServerReady {
                generation: gen0,
                auto_discovered: false,
                connection_mode: ConnectionMode::Local {
                    is_standalone: false,
                    identity: None,
                },
                initial_host_mode: None,
            },
            &session_slot,
            cx,
        );
    });

    let pump_until = |cx: &mut App,
                      timeout: Duration,
                      pred: &dyn Fn(&DeskApp, &App) -> bool|
     -> Result<(), String> {
        let deadline = Instant::now() + timeout;
        loop {
            while let Ok(msg) = ui_rx.try_recv() {
                app.update(cx, |a, cx| {
                    a.handle_backend_msg(msg, &session_slot, cx);
                });
            }
            if pred(app.read(cx), cx) {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err("timed out waiting for real-server DeskApp update state".to_string());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
    };

    pump_until(cx, Duration::from_secs(10), &|a, cx| {
        let sp = a.settings_pane.read(cx);
        sp.updates.is_some() && !sp.app_update.checking
    })?;
    {
        let a = app.read(cx);
        let sp = a.settings_pane.read(cx);
        if !matches!(sp.app_update.phase(), MacAppUpdatePhase::Error { .. }) {
            return Err(format!(
                "real server without desktop feed must fail closed, got {:?}",
                sp.app_update.phase()
            ));
        }
        if a.task_pane.read(cx).update_notice_version.is_some() {
            return Err("sidebar notice must stay hidden for non-desktop source".to_string());
        }
    }

    let next_seq = app.update(cx, |a, cx| {
        a.settings_pane.update(cx, |p, cx| {
            let started = p.trigger_app_update_check(true, cx);
            assert!(started, "manual check should start");
            assert!(
                !p.trigger_app_update_check(true, cx),
                "duplicate manual check while checking must be blocked"
            );
            p.app_update.request_seq
        })
    });
    app.update(cx, |a, cx| {
        a.handle_backend_msg(
            BackendMsg::UpdatesStatusLoaded(Err("unsequenced stale".to_string())),
            &session_slot,
            cx,
        );
        assert!(
            a.settings_pane.read(cx).app_update.checking,
            "unsequenced UpdatesStatusLoaded must be ignored while sequenced check is active"
        );
        a.handle_backend_msg(
            BackendMsg::UpdatesStatusLoadedWithSeq {
                connection: gen0,
                seq: next_seq.saturating_sub(1),
                result: Err("older seq".to_string()),
            },
            &session_slot,
            cx,
        );
        assert!(
            a.settings_pane.read(cx).app_update.checking,
            "older seq must be dropped"
        );
    });
    pump_until(cx, Duration::from_secs(10), &|a, cx| {
        !a.settings_pane.read(cx).app_update.checking
    })?;

    let desktop_status = UpdateStatusResponse {
        current: Some("1.0.0".to_string()),
        latest: Some("9.9.0".to_string()),
        update_available: Some(true),
        enabled: Some(true),
        checked_at: Some("2026-12-13T05:00:00Z".to_string()),
        source: Some("desktop".to_string()),
        ..Default::default()
    };
    let seq_avail = app.update(cx, |a, cx| {
        a.settings_pane.update(cx, |p, _| {
            p.app_update.begin_check(gen0).expect("seq_avail")
        })
    });
    app.update(cx, |a, cx| {
        a.handle_backend_msg(
            BackendMsg::UpdatesStatusLoadedWithSeq {
                connection: gen0,
                seq: seq_avail,
                result: Ok(desktop_status.clone()),
            },
            &session_slot,
            cx,
        );
    });
    pump_until(cx, Duration::from_secs(5), &|a, cx| {
        a.task_pane.read(cx).update_notice_version.as_deref() == Some("9.9.0")
    })?;

    app.update(cx, |a, cx| {
        a.handle_backend_msg(BackendMsg::NavigateSettingsUpdates, &session_slot, cx);
    });
    pump_until(cx, Duration::from_secs(10), &|a, cx| {
        !a.settings_pane.read(cx).app_update.checking
    })?;
    {
        let a = app.read(cx);
        if a.settings_pane.read(cx).active_tab != SettingsTab::UpdatesNetwork {
            return Err("NavigateSettingsUpdates did not select UpdatesNetwork tab".to_string());
        }
        if a.thread_pane.read(cx).composer.text() != "실서버 업데이트 전환 중 보존할 초안"
        {
            return Err("NavigateSettingsUpdates lost thread composer draft".to_string());
        }
    }

    let seq_after_nav = app.update(cx, |a, cx| {
        a.settings_pane.update(cx, |p, _| {
            p.app_update.begin_check(gen0).expect("seq_after_nav")
        })
    });
    app.update(cx, |a, cx| {
        a.handle_backend_msg(
            BackendMsg::UpdatesStatusLoadedWithSeq {
                connection: gen0,
                seq: seq_after_nav,
                result: Ok(desktop_status.clone()),
            },
            &session_slot,
            cx,
        );
    });
    pump_until(cx, Duration::from_secs(5), &|a, cx| {
        a.task_pane.read(cx).update_notice_version.as_deref() == Some("9.9.0")
    })?;

    app.update(cx, |a, cx| {
        a.settings_pane.update(cx, |p, cx| {
            assert!(p.app_update.toggle_defer_notice());
            p.notify_sidebar_update_notice();
            cx.notify();
        });
    });
    pump_until(cx, Duration::from_secs(5), &|a, cx| {
        a.task_pane.read(cx).update_notice_version.is_none()
    })?;

    app.update(cx, |a, cx| {
        a.settings_pane.update(cx, |p, cx| {
            assert!(!p.app_update.toggle_defer_notice());
            p.notify_sidebar_update_notice();
            assert!(p.app_update.open_install_guide());
            cx.notify();
        });
        a.backend.fetch_update_notes(Some("9.9.0".to_string()));
    });
    pump_until(cx, Duration::from_secs(10), &|a, cx| {
        a.task_pane.read(cx).update_notice_version.as_deref() == Some("9.9.0")
            && a.settings_pane.read(cx).update_notes.is_some()
            && a.settings_pane.read(cx).app_update.guide_open
    })?;

    app.update(cx, |a, cx| {
        a.handle_backend_msg(BackendMsg::NavigateSettingsGeneral, &session_slot, cx);
    });
    if app.read(cx).settings_pane.read(cx).app_update.guide_open {
        return Err(
            "NavigateSettingsGeneral / choose_settings_page must close guide_open".to_string(),
        );
    }

    app.update(cx, |a, cx| {
        a.settings_pane.update(cx, |p, cx| {
            p.settings.updates.mode = UpdateMode::Off;
            p.notify_sidebar_update_notice();
            p.apply_settings_error("patch failed".to_string(), true, cx);
        });
    });
    pump_until(cx, Duration::from_secs(5), &|a, cx| {
        a.task_pane.read(cx).update_notice_version.as_deref() == Some("9.9.0")
    })?;

    let _gen1 = backend.realtime_gen.fetch_add(1, Ordering::AcqRel) + 1;
    app.update(cx, |a, cx| {
        a.handle_backend_msg(BackendMsg::ConnectionGenerationChanged, &session_slot, cx);
    });
    if app
        .read(cx)
        .task_pane
        .read(cx)
        .update_notice_version
        .is_some()
    {
        return Err(
            "reconnect generation change must clear stale sidebar update notice".to_string(),
        );
    }

    drop(backend);
    server.shutdown();
    println!(
        "verify_mac_app_update_real_server_journey: PASSED (real af-desk-server + DeskApp launch auto-check, fail-closed, sequencing, sidebar->settings draft preservation, defer/cancel, notes fetch, rollback sync, reconnect clear)"
    );
    Ok(())
}

struct ProbeRoot;

impl Render for ProbeRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        canvas(
            move |_, window, cx| {
                let outcome = catch_unwind(AssertUnwindSafe(|| {
                    measure_factory_stop_row(window, cx)?;
                    verify_mac_app_update_layout_and_flows(window, cx)?;
                    verify_mac_app_update_real_server_journey(window, cx)?;
                    let rows = measure_settings_pane_layout_in_window(window, cx)?;
                    verify_account_failover_real_server_e2e(window, cx)?;
                    verify_adr35_pr10_reconnect_capability_lifecycle(window, cx)?;
                    Ok::<_, String>(rows)
                }));
                match outcome {
                    Ok(Ok(rows)) => {
                        for row in &rows {
                            println!(
                                "settings_pane_layout {:?}/{:?}@{}x{}: root=[{:.1}..{:.1}] ({:.1}x{:.1}) outer=[{:.1}..{:.1}]",
                                row.tab,
                                row.theme,
                                row.window_width,
                                row.window_height,
                                row.root_left,
                                row.root_right,
                                row.root_width,
                                row.root_height,
                                row.outer_left,
                                row.outer_right
                            );
                        }
                        println!(
                            "settings_pane_layout: all {} CoreText/Taffy checks passed",
                            rows.len()
                        );
                        std::process::exit(0);
                    }
                    Ok(Err(err)) => {
                        eprintln!("FAIL: {err}");
                        std::process::exit(1);
                    }
                    Err(_) => {
                        eprintln!("FAIL: unexpected panic during settings_pane layout measurement");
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
    Application::new().run(move |cx: &mut App| {
        let win_bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(1280.0), px(800.0)));
        if let Err(err) = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(win_bounds)),
                show: false,
                focus: false,
                ..Default::default()
            },
            |_, cx| cx.new(|_| ProbeRoot),
        ) {
            eprintln!("FAIL: failed to open hidden layout window: {err}");
            std::process::exit(1);
        }
    });
}
