use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration as StdDuration, Instant, SystemTime, UNIX_EPOCH};

use chrono::{Duration, Utc};
use clap::Parser;
use desk_protocol::{DeskClient, DeskConfig, HostMode, ProviderRegistry};
use gpui::{
    AnyWindowHandle, App, AppContext, Application, AsyncApp, Bounds, Entity, Keystroke,
    WindowBounds, WindowOptions, point, px, size,
};
use serde_json::Value;

use crate::backend::{BackendController, ConnectionMode};
use crate::bench::BenchTracker;
use crate::cli::Args;
use crate::icons::{DeskAssets, brand_logo_with_ring};
use crate::theme::{ThemeMode, ThemePalette};
use crate::ui_components::nara::{
    NaraDisplayLang, UsageOverlayRange, UsageOverlayTab, aggregate_usage_report,
    format_quota_window_accessibility_label, format_remaining_percent_label,
    format_used_percent_pair, group_limit_accounts, map_unavailable_status_label,
    primary_usable_account_index, render_usage_limit_bar, render_usage_limit_bar_with_state,
    render_usage_reset_badge, render_usage_stale_banner,
};
use crate::usage_overlay::{
    UsageFilterMenu, UsageReportCacheKey, current_usage_report_query,
    current_usage_report_query_scoped, previous_week_report_query_scoped,
};
use crate::{DeskApp, build_app_keybindings, platform_titlebar_options};

struct RealServer {
    child: Child,
    root: PathBuf,
    url: String,
    token: String,
}

impl Drop for RealServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

fn find_server_db(data_dir: &Path) -> PathBuf {
    let entries = std::fs::read_dir(data_dir).expect("read data dir");
    for entry in entries.flatten() {
        let path = entry.path();
        let is_sqlite = path
            .extension()
            .and_then(|e| e.to_str())
            .is_some_and(|e| matches!(e, "db" | "sqlite" | "sqlite3"));
        if !is_sqlite {
            continue;
        }
        let out = Command::new("/usr/bin/sqlite3")
            .arg(&path)
            .arg("SELECT name FROM sqlite_master WHERE type='table' AND name='usage_ledger';")
            .output()
            .expect("probe sqlite tables");
        if out.status.success() && String::from_utf8_lossy(&out.stdout).contains("usage_ledger") {
            return path;
        }
    }
    panic!(
        "could not locate server SQLite DB with usage_ledger in {}",
        data_dir.display()
    );
}

fn seed_sqlite(db_path: &Path, sql: &str) {
    let mut child = Command::new("/usr/bin/sqlite3")
        .arg(db_path)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn sqlite3");
    {
        use std::io::Write;
        let stdin = child.stdin.as_mut().expect("sqlite3 stdin");
        stdin.write_all(sql.as_bytes()).expect("write seed sql");
    }
    let output = child.wait_with_output().expect("wait sqlite3");
    assert!(
        output.status.success(),
        "sqlite3 seed failed: stdout={} stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn start_server() -> RealServer {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let root =
        std::env::temp_dir().join(format!("af-gpui-usage-ov-{}-{nanos}", std::process::id()));
    let (home, lock_dir, data_dir) = (root.join("home"), root.join("lock"), root.join("data"));
    for dir in [&home, &lock_dir, &data_dir] {
        std::fs::create_dir_all(dir).expect("mkdir");
    }
    let token = format!("gpui-usage-ov-token-{nanos}");
    let mut child = Command::new(crate::test_server_bin::af_desk_server_bin())
        .env("HOME", &home)
        .env("AFDESK_HOME", &home)
        .env("AFDESK_TEST", "1")
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .env("AFDESK_TOKEN", &token)
        .args(["--host", "127.0.0.1", "--port", "0"])
        .arg("--lock-home")
        .arg(&lock_dir)
        .arg("--data-dir")
        .arg(&data_dir)
        .arg("--migrations-dir")
        .arg(crate::test_server_bin::migrations_dir())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn af-desk-server");
    let mut reader = BufReader::new(child.stdout.take().expect("server stdout"));
    let mut url = None;
    let mut line = String::new();
    for _ in 0..40 {
        line.clear();
        if reader.read_line(&mut line).expect("read ready line") == 0 {
            break;
        }
        if let Ok(value) = serde_json::from_str::<Value>(line.trim())
            && value["ready"] == true
            && let Some(found) = value["url"].as_str()
        {
            url = Some(found.to_string());
            break;
        }
    }
    RealServer {
        child,
        root,
        url: url.expect("af-desk-server ready JSON"),
        token,
    }
}

async fn wait_until(
    cx: &mut AsyncApp,
    app: &Entity<DeskApp>,
    label: &str,
    pred: impl Fn(&DeskApp) -> bool,
) {
    let started = Instant::now();
    loop {
        let met = app
            .read_with(cx, |app, _| pred(app))
            .unwrap_or_else(|err| panic!("read app: {err}"));
        if met {
            return;
        }
        assert!(
            started.elapsed() < StdDuration::from_secs(20),
            "timed out waiting for {label}"
        );
        cx.background_executor()
            .timer(StdDuration::from_millis(25))
            .await;
    }
}

pub fn run() {
    let server = start_server();
    let db_path = find_server_db(&server.root.join("data"));
    let now = Utc::now();
    let now_rfc = now.to_rfc3339();
    let plus_2h_dt = now + Duration::hours(2);
    let plus_2h = plus_2h_dt.to_rfc3339();
    let plus_2h_local_hhmm = plus_2h_dt
        .with_timezone(&chrono::Local)
        .format("%H:%M")
        .to_string();
    let plus_3d = (now + Duration::days(3)).to_rfc3339();
    let plus_4d = (now + Duration::days(4)).to_rfc3339();
    let minus_1h = (now - Duration::hours(1)).to_rfc3339();

    let query = current_usage_report_query(UsageOverlayRange::Week);
    let filtered_query = current_usage_report_query_scoped(UsageOverlayRange::Week, Some("claude"));
    let prev_week_query = previous_week_report_query_scoped(None);
    let cur_from = query.from.clone().unwrap_or_default();
    let cur_to = query.to.clone().unwrap_or_default();
    let prev_from = prev_week_query.from.clone().unwrap_or_default();
    let prev_to = prev_week_query.to.clone().unwrap_or_default();
    let cur_ts = format!("{cur_to}T12:00:00Z");
    let prev_ts = format!("{prev_from}T12:00:00Z");
    let profile_dir = server.root.join("profiles");
    let sql = format!(
        "PRAGMA busy_timeout = 5000;
         PRAGMA foreign_keys = OFF;
         BEGIN;
         INSERT INTO provider_accounts (id, provider_kind, label, auth_mode, profile_isolation, profile_dir, enabled, priority, auth_generation, created_at, updated_at)
         VALUES ('acc-cl-1', 'claude', '내 계정', 'subscription_cli', 'isolated_dir', '{p}/cl1', 1, 0, 1, '{now_rfc}', '{now_rfc}');
         INSERT INTO provider_accounts (id, provider_kind, label, auth_mode, profile_isolation, profile_dir, enabled, priority, auth_generation, created_at, updated_at)
         VALUES ('acc-cl-2', 'claude', '회사 계정', 'subscription_cli', 'isolated_dir', '{p}/cl2', 1, 1, 1, '{now_rfc}', '{now_rfc}');
         INSERT INTO provider_accounts (id, provider_kind, label, auth_mode, profile_isolation, profile_dir, enabled, priority, auth_generation, created_at, updated_at)
         VALUES ('acc-cx-1', 'codex', 'default:codex', 'subscription_cli', 'isolated_dir', '{p}/cx1', 1, 0, 1, '{now_rfc}', '{now_rfc}');
         INSERT INTO rate_limit_windows (account_id, provider, auth_generation, window_id, status, used_percent, used_percent_at, resets_at, window_minutes, observed_at, session_id, observation_source)
         VALUES ('acc-cl-1', 'claude', 1, 'five_hour', 'ok', 20.0, '{now_rfc}', '{plus_2h}', 300, '{now_rfc}', NULL, 'official_cli');
         INSERT INTO rate_limit_windows (account_id, provider, auth_generation, window_id, status, used_percent, used_percent_at, resets_at, window_minutes, observed_at, session_id, observation_source)
         VALUES ('acc-cl-1', 'claude', 1, 'weekly', 'ok', 0.0, '{now_rfc}', '{plus_3d}', 10080, '{now_rfc}', NULL, 'official_cli');
         INSERT INTO rate_limit_windows (account_id, provider, auth_generation, window_id, status, used_percent, used_percent_at, resets_at, window_minutes, observed_at, session_id, observation_source)
         VALUES ('acc-cl-1', 'claude', 1, 'expired_win', 'ok', 100.0, '{now_rfc}', '{minus_1h}', 300, '{now_rfc}', NULL, 'official_cli');
         INSERT INTO rate_limit_windows (account_id, provider, auth_generation, window_id, status, used_percent, used_percent_at, resets_at, window_minutes, observed_at, session_id, observation_source)
         VALUES ('acc-cl-2', 'claude', 1, 'weekly', 'ok', 85.0, '{now_rfc}', '{plus_3d}', 10080, '{now_rfc}', NULL, 'official_cli');
         INSERT INTO rate_limit_windows (account_id, provider, auth_generation, window_id, status, used_percent, used_percent_at, resets_at, window_minutes, observed_at, session_id, observation_source)
         VALUES ('acc-cl-2', 'claude', 1, 'five_hour', 'limited', 100.0, '{now_rfc}', '{plus_2h}', 300, '{now_rfc}', NULL, 'official_cli');
         INSERT INTO rate_limit_windows (account_id, provider, auth_generation, window_id, status, used_percent, used_percent_at, resets_at, window_minutes, observed_at, session_id, observation_source)
         VALUES ('acc-cx-1', 'codex', 1, 'weekly', 'ok', 40.0, NULL, '{plus_4d}', NULL, '{now_rfc}', NULL, 'official_cli');
         INSERT INTO rate_limit_windows (account_id, provider, auth_generation, window_id, status, used_percent, used_percent_at, resets_at, window_minutes, observed_at, session_id, observation_source)
         VALUES ('acc-cx-1', 'codex', 1, 'unknown_win', 'unknown', NULL, NULL, NULL, NULL, '{now_rfc}', NULL, 'official_cli');
         INSERT INTO usage_ledger (session_id, turn_id, thread_id, project_id, provider, account_id, model, role, source, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, reported_cost_usd, ts, updated_at)
         VALUES ('sess-cl-1', 't-1', 'th-1', 'p-1', 'claude', 'acc-cl-1', 'claude-opus-4-6', 'agent', 'user', 1000, 400, 200, 0, 0, 2.50, '{cur_ts}', '{cur_ts}');
         INSERT INTO usage_ledger (session_id, turn_id, thread_id, project_id, provider, account_id, model, role, source, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, reported_cost_usd, ts, updated_at)
         VALUES ('sess-cl-2', 't-2', 'th-1', 'p-1', 'claude', 'acc-cl-1', 'unknown-local-claude', 'agent', 'user', 500, 200, 0, 0, 0, NULL, '{cur_ts}', '{cur_ts}');
         INSERT INTO usage_ledger (session_id, turn_id, thread_id, project_id, provider, account_id, model, role, source, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, reported_cost_usd, ts, updated_at)
         VALUES ('sess-cx-1', 't-3', 'th-2', 'p-1', 'codex', 'acc-cx-1', 'gpt-5', 'agent', 'user', 800, 300, 100, 0, 0, 1.25, '{cur_ts}', '{cur_ts}');
         INSERT INTO usage_ledger (session_id, turn_id, thread_id, project_id, provider, account_id, model, role, source, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, reported_cost_usd, ts, updated_at)
         VALUES ('sess-cl-prev', 't-p1', 'th-p1', 'p-1', 'claude', 'acc-cl-1', 'claude-opus-4-6', 'agent', 'user', 600, 200, 0, 0, 0, 1.00, '{prev_ts}', '{prev_ts}');
         COMMIT;",
        p = profile_dir.display(),
    );
    seed_sqlite(&db_path, &sql);
    let probes = ["acc-cl-1", "acc-cl-2", "acc-cx-1"].map(|id| {
        let org = format!("org-{id}");
        (
            id,
            serde_json::json!({
                "authState": "ready", "lastCheckedAt": now_rfc, "verificationState": "verified",
                "isolationStatus": "isolated_verified", "identitySource": "official_cli",
                "identitySubject": id, "boundSubject": id, "identityOrg": org, "boundOrg": org,
                "authGeneration": 1
            }),
        )
    });
    std::fs::write(
        server.root.join("data/provider-account-probes.json"),
        serde_json::to_vec(&std::collections::BTreeMap::from(probes)).expect("serialize probes"),
    )
    .expect("seed account probes");

    let runtime = Arc::new(
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .expect("tokio runtime"),
    );
    let config = DeskConfig::new(server.url.clone(), server.token.clone()).expect("desk config");
    let client = DeskClient::new(config).expect("desk client");
    runtime
        .block_on(client.complete_setup())
        .expect("complete setup");

    let (ui_tx, ui_rx) = async_channel::unbounded();
    let backend = Arc::new(BackendController::new(Arc::clone(&runtime), ui_tx));
    backend.connect_client(client);
    let bench = Arc::new(Mutex::new(BenchTracker::start_from(
        Instant::now(),
        None,
        None,
    )));
    let args = Args::parse_from(["desk-gpui"]);
    let server_slot = Arc::new(Mutex::new(Some(server)));
    let on_panic = Arc::clone(&server_slot);
    let report_hook = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        report_hook(info);
        if let Ok(mut slot) = on_panic.try_lock() {
            drop(slot.take());
        }
        std::process::exit(1);
    }));

    let filtered_from = filtered_query.from.clone().unwrap_or_default();
    let filtered_to = filtered_query.to.clone().unwrap_or_default();

    Application::new()
        .with_assets(DeskAssets)
        .run(move |cx: &mut App| {
            cx.bind_keys(build_app_keybindings());
            let app_slot: Arc<Mutex<Option<Entity<DeskApp>>>> = Arc::new(Mutex::new(None));
            let app_slot_init = Arc::clone(&app_slot);
            let backend_for_app = Arc::clone(&backend);
            let window = cx.open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(Bounds::new(
                        point(px(-20000.0), px(-20000.0)),
                        size(px(1280.0), px(800.0)),
                    ))),
                    titlebar: Some(platform_titlebar_options()),
                    show: false,
                    focus: false,
                    ..Default::default()
                },
                move |window, cx| {
                    let entity = cx.new(|cx| {
                        DeskApp::new(
                            window,
                            cx,
                            &args,
                            backend_for_app,
                            bench,
                            ui_rx,
                            None,
                            ConnectionMode::Local {
                                is_standalone: true,
                                identity: None,
                            },
                            Some(HostMode::Normal),
                            None,
                        )
                    });
                    if let Ok(mut slot) = app_slot_init.lock() {
                        *slot = Some(entity.clone());
                    }
                    entity
                },
            );
            let window: AnyWindowHandle = window.expect("open hidden window").into();
            let app = app_slot
                .lock()
                .ok()
                .and_then(|mut slot| slot.take())
                .expect("DeskApp entity");
            backend.refresh_snapshot();

            cx.spawn(async move |cx: &mut AsyncApp| {
                wait_until(cx, &app, "server connected", |app| {
                    app.surface_state.connection.connected
                })
                .await;

                cx.update_window(window, |_, window, cx| window.draw(cx).clear())
                    .expect("draw sidebar with usage button");

                app.update(cx, |app, cx| {
                    app.open_usage_overlay(cx);
                })
                .expect("open usage overlay via sidebar usage action");

                let host_id = app
                    .read_with(cx, |app, _| app.usage_overlay.active_host_id.clone())
                    .expect("read active host id");
                let cur_key = UsageReportCacheKey {
                    host_id: host_id.clone(),
                    from: cur_from.clone(),
                    to: cur_to.clone(),
                    provider_filter: None,
                };
                let prev_key = UsageReportCacheKey {
                    host_id: host_id.clone(),
                    from: prev_from.clone(),
                    to: prev_to.clone(),
                    provider_filter: None,
                };
                let cur_key_wait = cur_key.clone();
                let prev_key_wait = prev_key.clone();
                wait_until(cx, &app, "limits and week reports loaded", |app| {
                    app.usage_overlay.limits_by_host.contains_key(&host_id)
                        && app.usage_overlay.report_cache.contains_key(&cur_key_wait)
                        && app
                            .usage_overlay
                            .prior_week_cache
                            .contains_key(&prev_key_wait)
                        && !app.usage_overlay.loading_limits
                        && !app.usage_overlay.loading_report
                })
                .await;

                let (cost_text, prev_text, claude_accounts) = app
                    .read_with(cx, |app, _| {
                        let state = &app.usage_overlay;
                        let (_, raw_report) =
                            state.report_cache.get(&cur_key).expect("cached week report");
                        assert_eq!(
                            raw_report.totals.cost_status, "partial",
                            "mixed priced + unpriced turns must produce partial status"
                        );
                        assert_eq!(raw_report.totals.resolved_cost_usd, None);
                        assert!(
                            raw_report.totals.cost_usd > 3.7,
                            "known cost_usd must preserve priced sum, got {}",
                            raw_report.totals.cost_usd
                        );
                        assert!(
                            raw_report
                                .series
                                .get("model")
                                .is_some_and(|m| m.iter().any(|r| r.key == "claude-opus-4-6")
                                    && m.iter().any(|r| r.key == "gpt-5")),
                            "real server model series must contain raw model keys without provider/ prefix"
                        );

                        let hosts = state.host_options();
                        assert_eq!(hosts.len(), 1);
                        assert_eq!(hosts[0].id, host_id);

                        let registry = ProviderRegistry::default();
                        let (provider_order, accounts) =
                            state.build_limit_inputs(&registry, &[], NaraDisplayLang::Ko);
                        let groups = group_limit_accounts(
                            &provider_order,
                            &accounts,
                            Some(host_id.as_str()),
                            None,
                            state.warn_remaining_threshold(),
                            i64::try_from(crate::now_epoch_ms()).unwrap_or(i64::MAX),
                            NaraDisplayLang::Ko,
                        );
                        let claude_group = groups
                            .iter()
                            .find(|g| g.provider == "claude")
                            .expect("claude group must exist");
                        assert!(claude_group.accounts.len() >= 2);
                        let primary_idx = primary_usable_account_index(&claude_group.accounts);
                        let primary_acc = &claude_group.accounts[primary_idx];
                        assert_eq!(primary_acc.account_id, "acc-cl-1");
                        assert_eq!(primary_acc.lowest_remaining_percent, Some(80));
                        assert!(!primary_acc.is_exhausted);

                        let five_hour = primary_acc
                            .windows
                            .iter()
                            .find(|w| w.label == "5-hour window")
                            .expect("five_hour window on acc-cl-1");
                        assert_eq!(five_hour.remaining_percent, Some(80));
                        assert_eq!(five_hour.used_percent_display, Some(20));
                        assert_eq!(
                            format_remaining_percent_label(
                                five_hour.remaining_percent,
                                five_hour.is_sub_one_percent,
                                NaraDisplayLang::Ko
                            ),
                            "80% 남음"
                        );
                        assert_eq!(
                            format_used_percent_pair(
                                five_hour.remaining_percent,
                                five_hour.is_sub_one_percent,
                                NaraDisplayLang::Ko
                            )
                            .as_deref(),
                            Some("20% 사용")
                        );
                        assert!(
                            five_hour.pace_tick_ratio.is_some(),
                            "window_minutes + future resets_at must produce pace tick"
                        );
                        let reset_label = five_hour
                            .resets_at_label
                            .as_deref()
                            .expect("five_hour resets_at_label");
                        assert!(
                            reset_label.contains(&plus_2h_local_hhmm)
                                && reset_label.contains("UTC"),
                            "resets_at_label must include local clock and timezone: {reset_label}"
                        );
                        assert!(
                            five_hour
                                .measured_at_label
                                .as_deref()
                                .is_some_and(|m| m.contains("UTC")),
                            "measured_at_label must include timezone"
                        );
                        let five_hour_a11y = format_quota_window_accessibility_label(
                            five_hour,
                            NaraDisplayLang::Ko,
                        );
                        assert!(five_hour_a11y.contains("80% 남음(20% 사용)"));
                        assert!(five_hour_a11y.contains("막대 방향 남음"));
                        assert!(five_hour_a11y.contains("(호출량 아님)"));

                        let zero_used = primary_acc
                            .windows
                            .iter()
                            .find(|w| w.label == "Weekly")
                            .expect("real zero-used weekly window on acc-cl-1");
                        assert_eq!(zero_used.remaining_percent, Some(100));
                        assert_eq!(zero_used.used_percent_display, Some(0));
                        assert!(!zero_used.is_exhausted);
                        assert_eq!(zero_used.quota_origin, "measured");
                        assert_eq!(
                            format_used_percent_pair(
                                zero_used.remaining_percent,
                                zero_used.is_sub_one_percent,
                                NaraDisplayLang::Ko
                            )
                            .as_deref(),
                            Some("0% 사용")
                        );
                        let zero_used_a11y = format_quota_window_accessibility_label(
                            zero_used,
                            NaraDisplayLang::Ko,
                        );
                        assert!(zero_used_a11y.contains("100% 남음(0% 사용)"));

                        let expired = primary_acc
                            .windows
                            .iter()
                            .find(|w| w.label == "expired_win")
                            .expect("expired window on acc-cl-1");
                        assert!(expired.expired);
                        assert_eq!(expired.remaining_percent, None);
                        assert_eq!(expired.last_remaining_percent, Some(0));
                        assert_eq!(expired.last_used_percent, Some(100));
                        assert_eq!(expired.pace_tick_ratio, None);
                        assert!(!expired.is_exhausted);
                        let expired_a11y = format_quota_window_accessibility_label(
                            expired,
                            NaraDisplayLang::Ko,
                        );
                        assert!(
                            expired_a11y.contains("초기화 후 미확인"),
                            "expired window a11y must not look live: {expired_a11y}"
                        );

                        let second_acc = claude_group
                            .accounts
                            .iter()
                            .find(|a| a.account_id == "acc-cl-2")
                            .expect("acc-cl-2 must remain separated from acc-cl-1");
                        assert!(second_acc.is_exhausted);
                        assert_eq!(second_acc.lowest_remaining_percent, Some(0));
                        let exhausted = second_acc
                            .windows
                            .iter()
                            .find(|w| w.label == "5-hour window")
                            .expect("exhausted five_hour window on acc-cl-2");
                        assert_eq!(exhausted.remaining_percent, Some(0));
                        assert_eq!(exhausted.used_percent_display, Some(100));
                        assert!(exhausted.is_exhausted);
                        let exhausted_a11y = format_quota_window_accessibility_label(
                            exhausted,
                            NaraDisplayLang::Ko,
                        );
                        assert!(exhausted_a11y.contains("0% 남음(100% 사용, 소진됨)"));
                        assert!(exhausted_a11y.contains("막대 방향 남음"));

                        let codex_group = groups
                            .iter()
                            .find(|g| g.provider == "codex")
                            .expect("codex group must exist");
                        let codex_acc = &codex_group.accounts[0];
                        assert_eq!(codex_acc.account_label, "내 계정");
                        assert_eq!(codex_acc.lowest_remaining_percent, Some(60));
                        let codex_weekly = codex_acc
                            .windows
                            .iter()
                            .find(|w| w.label == "Weekly")
                            .expect("weekly window on acc-cx-1");
                        assert_eq!(codex_weekly.measured_at_label, None);
                        assert_eq!(codex_weekly.pace_tick_ratio, None);
                        assert!(
                            codex_weekly
                                .resets_at_label
                                .as_deref()
                                .is_some_and(|s| s.contains("UTC"))
                        );
                        let unknown_win = codex_acc
                            .windows
                            .iter()
                            .find(|w| w.label == "unknown_win")
                            .expect("unknown window on acc-cx-1");
                        assert_eq!(unknown_win.remaining_percent, None);
                        assert_eq!(unknown_win.used_percent_display, None);
                        assert_eq!(unknown_win.last_remaining_percent, None);
                        assert!(!unknown_win.is_exhausted);
                        assert_eq!(unknown_win.resets_at_label, None);
                        let unknown_a11y = format_quota_window_accessibility_label(
                            unknown_win,
                            NaraDisplayLang::Ko,
                        );
                        assert!(unknown_a11y.contains("확인 안 됨, 측정 기록 없음"));

                        assert_eq!(
                            map_unavailable_status_label(
                                Some("not_supported"),
                                "unmetered",
                                NaraDisplayLang::Ko
                            ),
                            "한도가 없어요. 쓴 만큼만 잡혀요."
                        );

                        let report_inputs = state.build_report_inputs(&registry);
                        let cost_view = aggregate_usage_report(
                            &report_inputs,
                            UsageOverlayTab::Cost,
                            UsageOverlayRange::Week,
                            Some(host_id.as_str()),
                            None,
                            NaraDisplayLang::Ko,
                        );
                        assert!(cost_view.has_records);
                        assert!(!cost_view.all_unpriced);
                        assert!(cost_view.has_unpriced);
                        assert_eq!(cost_view.total_text, "$3.75");
                        assert_eq!(cost_view.comparison_text.as_deref(), Some("지난주 $1.00"));
                        let claude_card = cost_view
                            .provider_cards
                            .iter()
                            .find(|c| c.provider == "claude")
                            .expect("claude card must exist");
                        assert!(
                            claude_card.models.iter().any(|m| m.key == "claude-opus-4-6"),
                            "claude card must contain claude-opus-4-6"
                        );
                        (
                            cost_view.total_text,
                            cost_view.comparison_text.unwrap_or_default(),
                            claude_group.accounts.len(),
                        )
                    })
                    .expect("assert loaded overlay state");

                for tab in UsageOverlayTab::ALL {
                    for mode in [
                        desk_ui_kit::nara::UsageGroupMode::Provider,
                        desk_ui_kit::nara::UsageGroupMode::Account,
                    ] {
                        app.update(cx, |app, cx| {
                            app.usage_overlay.active_tab = tab;
                            app.usage_overlay.group_mode = mode;
                            cx.notify();
                        })
                        .expect("switch tab and group mode");
                        cx.update_window(window, |_, window, cx| window.draw(cx).clear())
                            .expect("draw overlay tab and group mode");
                    }
                }

                app.update(cx, |app, _| {
                    let (_, raw_report) = app
                        .usage_overlay
                        .report_cache
                        .get(&cur_key)
                        .expect("cached week report");
                    assert!(
                        !raw_report.by_account.is_empty(),
                        "real server report must populate byAccount"
                    );
                    assert!(
                        !raw_report.daily_by_account.is_empty(),
                        "real server report must populate dailyByAccount"
                    );
                    let registry = ProviderRegistry::default();
                    let inputs = app.usage_overlay.build_report_inputs(&registry);
                    let acc_view = desk_ui_kit::nara::aggregate_usage_account_report(
                        &inputs,
                        UsageOverlayTab::Tokens,
                        UsageOverlayRange::Week,
                        Some(host_id.as_str()),
                        None,
                        NaraDisplayLang::Ko,
                    );
                    assert!(acc_view.has_attribution);
                    assert!(acc_view.cards.iter().any(|c| c.account_id == "acc-cl-1"));
                    app.usage_overlay.group_mode = desk_ui_kit::nara::UsageGroupMode::Provider;
                })
                .expect("verify #4342 account report wiring");

                let filtered_key = UsageReportCacheKey {
                    host_id: host_id.clone(),
                    from: filtered_from.clone(),
                    to: filtered_to.clone(),
                    provider_filter: Some("claude".to_string()),
                };
                app.update(cx, |app, cx| {
                    app.usage_overlay.provider_filter = Some("claude".to_string());
                    app.usage_overlay.refreshing = false;
                    app.refresh_usage_overlay(cx);
                })
                .expect("refresh filtered claude report");
                let filtered_key_wait = filtered_key.clone();
                wait_until(cx, &app, "filtered claude report loaded", |app| {
                    app.usage_overlay
                        .report_cache
                        .contains_key(&filtered_key_wait)
                })
                .await;

                app.update(cx, |app, _| {
                    let registry = ProviderRegistry::default();
                    let filtered_inputs = app.usage_overlay.build_report_inputs(&registry);
                    let filtered_tok = aggregate_usage_report(
                        &filtered_inputs,
                        UsageOverlayTab::Tokens,
                        UsageOverlayRange::Week,
                        None,
                        Some("claude"),
                        NaraDisplayLang::Ko,
                    );
                    assert_eq!(filtered_tok.token_parts[0].1, "1,500");
                    assert_eq!(filtered_tok.token_parts[1].1, "600");
                    assert_eq!(filtered_tok.token_parts[2].1, "200");
                    let claude_card = filtered_tok
                        .provider_cards
                        .iter()
                        .find(|c| c.provider == "claude")
                        .expect("filtered claude card must exist");
                    assert!(
                        claude_card.models.iter().any(|m| m.key == "claude-opus-4-6"),
                        "filtered claude card must contain claude-opus-4-6"
                    );
                    assert!(
                        !claude_card.models.iter().any(|m| m.key == "gpt-5"),
                        "filtered claude card must not contain gpt-5"
                    );
                    app.usage_overlay.provider_filter = None;

                    app.usage_overlay.apply_limits_result(
                        &host_id,
                        "로컬 · 이 Mac",
                        Err("simulated timeout".to_string()),
                    );
                    assert!(app.usage_overlay.limits_by_host.contains_key(&host_id));
                    for tab in UsageOverlayTab::ALL {
                        app.usage_overlay.active_tab = tab;
                        assert!(
                            app.usage_overlay
                                .stale_banner_message(NaraDisplayLang::Ko)
                                .is_some()
                        );
                    }
                    app.usage_overlay.open_filter_menu = Some(UsageFilterMenu::Provider);
                })
                .expect("verify filtered report and stale banner");

                for mode in [ThemeMode::Dark, ThemeMode::Light] {
                    let palette = ThemePalette::for_mode(mode);
                    let _banner = render_usage_stale_banner("갱신 실패".to_string(), palette);
                    let _badge = render_usage_reset_badge("2시간 뒤 초기화".to_string(), palette);
                    let _ring = brand_logo_with_ring(24.0, palette);
                    assert!(render_usage_limit_bar(Some(62), Some(0.4), palette).is_some());
                    assert!(render_usage_limit_bar(None, None, palette).is_none());
                    assert!(
                        render_usage_limit_bar_with_state(Some(80), false, false, Some(0.4), palette)
                            .is_some()
                    );
                    assert!(
                        render_usage_limit_bar_with_state(Some(0), true, false, Some(0.4), palette)
                            .is_some()
                    );
                    assert!(
                        render_usage_limit_bar_with_state(Some(0), false, true, Some(0.4), palette)
                            .is_some()
                    );
                    assert!(
                        render_usage_limit_bar_with_state(None, false, false, None, palette)
                            .is_none()
                    );
                }

                let focus_handle = app
                    .read_with(cx, |app, _| app.subscription_focus.usage.clone())
                    .expect("read usage focus handle");
                cx.update_window(window, |_, window, cx| {
                    window.focus(&focus_handle);
                    window.draw(cx).clear();
                    window.dispatch_keystroke(Keystroke::parse("escape").expect("escape"), cx);
                })
                .expect("dispatch first escape");
                app.read_with(cx, |app, _| {
                    assert!(app.usage_overlay.open);
                    assert_eq!(app.usage_overlay.open_filter_menu, None);
                })
                .expect("verify first escape closes filter menu");

                cx.update_window(window, |_, window, cx| {
                    window.draw(cx).clear();
                    window.dispatch_keystroke(Keystroke::parse("escape").expect("escape"), cx);
                })
                .expect("dispatch second escape");
                app.read_with(cx, |app, _| {
                    assert!(!app.usage_overlay.open);
                    assert_eq!(app.usage_overlay.refresh_error, None);
                    assert_eq!(app.usage_overlay.report_error, None);
                })
                .expect("verify second escape closes overlay");

                drop(server_slot.lock().ok().and_then(|mut slot| slot.take()));
                println!(
                    "PASS usage_overlay_real_server_journey cost={cost_text} prev={prev_text} claude_accounts={claude_accounts}"
                );
                std::process::exit(0);
            })
            .detach();
        });
}
