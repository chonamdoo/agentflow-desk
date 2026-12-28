use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{Duration, Utc};
use desk_protocol::{DeskClient, DeskConfig, ProviderRegistry};
use serde_json::Value;

use crate::theme::{ThemeMode, ThemePalette};
use crate::ui_components::nara::{
    NaraDisplayLang, UsageOverlayRange, UsageOverlayTab, aggregate_usage_report,
    group_limit_accounts, map_unavailable_status_label, primary_usable_account_index,
    render_usage_limit_bar, render_usage_reset_badge, render_usage_stale_banner,
};
use crate::usage_overlay::{
    UsageOverlayState, current_usage_report_query, current_usage_report_query_scoped,
    previous_week_report_query_scoped,
};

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
        stdin
            .write_all(sql.as_bytes())
            .expect("write seed sql");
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

pub fn run() {
    let server = start_server();
    let db_path = find_server_db(&server.root.join("data"));
    let now = Utc::now();
    let now_rfc = now.to_rfc3339();
    let plus_2h = (now + Duration::hours(2)).to_rfc3339();
    let plus_3d = (now + Duration::days(3)).to_rfc3339();
    let plus_4d = (now + Duration::days(4)).to_rfc3339();
    let minus_1h = (now - Duration::hours(1)).to_rfc3339();

    let query = current_usage_report_query(UsageOverlayRange::Week);
    let filtered_query = current_usage_report_query_scoped(UsageOverlayRange::Week, Some("claude"));
    let prev_week_query = previous_week_report_query_scoped(None);
    let cur_ts = format!("{}T12:00:00Z", query.to.as_deref().unwrap_or("2026-12-28"));
    let prev_ts = format!(
        "{}T12:00:00Z",
        prev_week_query.from.as_deref().unwrap_or("2026-12-21")
    );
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
         VALUES ('acc-cl-1', 'claude', 1, 'five_hour', 'ok', 28.0, '{now_rfc}', '{plus_2h}', 300, '{now_rfc}', NULL, 'official_cli');
         INSERT INTO rate_limit_windows (account_id, provider, auth_generation, window_id, status, used_percent, used_percent_at, resets_at, window_minutes, observed_at, session_id, observation_source)
         VALUES ('acc-cl-1', 'claude', 1, 'expired_win', 'ok', 100.0, '{now_rfc}', '{minus_1h}', 300, '{now_rfc}', NULL, 'official_cli');
         INSERT INTO rate_limit_windows (account_id, provider, auth_generation, window_id, status, used_percent, used_percent_at, resets_at, window_minutes, observed_at, session_id, observation_source)
         VALUES ('acc-cl-2', 'claude', 1, 'weekly', 'ok', 85.0, '{now_rfc}', '{plus_3d}', 10080, '{now_rfc}', NULL, 'official_cli');
         INSERT INTO rate_limit_windows (account_id, provider, auth_generation, window_id, status, used_percent, used_percent_at, resets_at, window_minutes, observed_at, session_id, observation_source)
         VALUES ('acc-cx-1', 'codex', 1, 'weekly', 'ok', 40.0, NULL, '{plus_4d}', NULL, '{now_rfc}', NULL, 'official_cli');
         INSERT INTO usage_ledger (session_id, turn_id, thread_id, project_id, provider, account_id, model, role, source, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, reported_cost_usd, ts, updated_at)
         VALUES ('sess-cl-1', 't-1', 'th-1', 'p-1', 'claude', 'acc-cl-1', 'claude-opus-4-6', 'agent', 'user', 1000, 400, 200, 0, 0, 2.50, '{cur_ts}', '{cur_ts}');
         INSERT INTO usage_ledger (session_id, turn_id, thread_id, project_id, provider, account_id, model, role, source, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, reported_cost_usd, ts, updated_at)
         VALUES ('sess-cl-1', 't-2', 'th-1', 'p-1', 'claude', 'acc-cl-1', 'unknown-local-claude', 'agent', 'user', 500, 200, 0, 0, 0, NULL, '{cur_ts}', '{cur_ts}');
         INSERT INTO usage_ledger (session_id, turn_id, thread_id, project_id, provider, account_id, model, role, source, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, reported_cost_usd, ts, updated_at)
         VALUES ('sess-cx-1', 't-3', 'th-2', 'p-1', 'codex', 'acc-cx-1', 'gpt-5', 'agent', 'user', 800, 300, 100, 0, 0, 1.25, '{cur_ts}', '{cur_ts}');
         INSERT INTO usage_ledger (session_id, turn_id, thread_id, project_id, provider, account_id, model, role, source, input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens, reported_cost_usd, ts, updated_at)
         VALUES ('sess-cl-prev', 't-p1', 'th-p1', 'p-1', 'claude', 'acc-cl-1', 'claude-opus-4-6', 'agent', 'user', 600, 200, 0, 0, 0, 1.00, '{prev_ts}', '{prev_ts}');
         COMMIT;",
        p = profile_dir.display(),
    );
    seed_sqlite(&db_path, &sql);

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let client = DeskClient::new(DeskConfig::new(&server.url, &server.token).expect("desk config"))
        .expect("desk client");

    let (limits, report, filtered_report, prev_week_report) = rt.block_on(async {
        let limits = client
            .get_usage_limits()
            .await
            .expect("GET /api/usage/limits");
        let report = client
            .get_usage_report(&query)
            .await
            .expect("GET /api/usage/report");
        let filtered_report = client
            .get_usage_report(&filtered_query)
            .await
            .expect("GET /api/usage/report?provider=claude");
        let prev_week_report = client
            .get_usage_report(&prev_week_query)
            .await
            .expect("GET /api/usage/report (previous week)");
        (limits, report, filtered_report, prev_week_report)
    });

    assert!(
        limits.summary.is_some(),
        "server summary should deserialize"
    );
    assert_eq!(
        report.totals.cost_status, "partial",
        "mixed priced + unpriced turns must produce partial status"
    );
    assert_eq!(report.totals.resolved_cost_usd, None);
    assert!(
        report.totals.cost_usd > 3.7,
        "known cost_usd must preserve priced sum, got {}",
        report.totals.cost_usd
    );
    assert!(
        report
            .series
            .get("model")
            .is_some_and(|m| m.iter().any(|r| r.key == "claude-opus-4-6")
                && m.iter().any(|r| r.key == "gpt-5")),
        "real server model series must contain raw model keys without provider/ prefix"
    );

    let mut state = UsageOverlayState::default();
    state.open = true;
    state.active_range = UsageOverlayRange::Week;
    state.sync_host_context("local", "로컬 · 이 Mac", 1);
    state.apply_limits_result("local", "로컬 · 이 Mac", Ok(limits));
    state.apply_report_result(
        "local",
        "로컬 · 이 Mac",
        query.from.as_deref().unwrap_or(""),
        query.to.as_deref().unwrap_or(""),
        Ok(report),
    );
    state.apply_report_result_scoped(
        "local",
        "로컬 · 이 Mac",
        filtered_query.from.as_deref().unwrap_or(""),
        filtered_query.to.as_deref().unwrap_or(""),
        Some("claude"),
        Ok(filtered_report),
    );
    state.apply_prior_week_report_result(
        "local",
        prev_week_query.from.as_deref().unwrap_or(""),
        prev_week_query.to.as_deref().unwrap_or(""),
        None,
        prev_week_report,
    );

    let hosts = state.host_options();
    assert_eq!(hosts.len(), 1);
    assert_eq!(hosts[0].id, "local");

    let registry = ProviderRegistry::default();
    let (provider_order, accounts) = state.build_limit_inputs(&registry, &[], NaraDisplayLang::Ko);
    let groups = group_limit_accounts(
        &provider_order,
        &accounts,
        None,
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
    assert_eq!(primary_acc.lowest_remaining_percent, Some(72));
    assert!(
        primary_acc.windows.iter().any(|w| w.pace_tick_ratio.is_some()),
        "window_minutes + future resets_at must produce pace tick"
    );

    let codex_group = groups
        .iter()
        .find(|g| g.provider == "codex")
        .expect("codex group must exist");
    let codex_acc = &codex_group.accounts[0];
    assert_eq!(codex_acc.account_label, "내 계정");
    assert_eq!(codex_acc.windows[0].measured_at_label, None);
    assert_eq!(codex_acc.windows[0].pace_tick_ratio, None);

    assert_eq!(
        map_unavailable_status_label(Some("not_supported"), "unmetered", NaraDisplayLang::Ko),
        "한도가 없어요. 쓴 만큼만 잡혀요."
    );

    let report_inputs = state.build_report_inputs(&registry);
    let cost_view = aggregate_usage_report(
        &report_inputs,
        UsageOverlayTab::Cost,
        UsageOverlayRange::Week,
        None,
        None,
        NaraDisplayLang::Ko,
    );
    assert!(cost_view.has_records);
    assert!(!cost_view.all_unpriced);
    assert!(cost_view.has_unpriced);
    assert_eq!(cost_view.total_text, "$3.75");
    assert_eq!(cost_view.comparison_text.as_deref(), Some("지난주 $1.00"));
    assert!(
        cost_view
            .provider_cards
            .iter()
            .any(|c| c.models.iter().any(|m| m.key == "claude-opus-4-6"))
    );

    state.provider_filter = Some("claude".to_string());
    let filtered_inputs = state.build_report_inputs(&registry);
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
    state.provider_filter = None;

    state.apply_limits_result(
        "local",
        "로컬 · 이 Mac",
        Err("simulated timeout".to_string()),
    );
    assert!(state.limits_by_host.contains_key("local"));
    for tab in UsageOverlayTab::ALL {
        state.active_tab = tab;
        assert!(state.stale_banner_message(NaraDisplayLang::Ko).is_some());
    }

    for mode in [ThemeMode::Dark, ThemeMode::Light] {
        let palette = ThemePalette::for_mode(mode);
        let _banner = render_usage_stale_banner("갱신 실패".to_string(), palette);
        let _badge = render_usage_reset_badge("2시간 뒤 초기화".to_string(), palette);
        assert!(render_usage_limit_bar(Some(62), Some(0.4), palette).is_some());
        assert!(render_usage_limit_bar(None, None, palette).is_none());
    }

    assert!(state.handle_escape());
    assert!(!state.open);
    assert_eq!(state.refresh_error, None);
    assert_eq!(state.report_error, None);
    println!(
        "PASS usage_overlay_real_server_journey cost={} prev={} claude_accounts={}",
        cost_view.total_text,
        cost_view.comparison_text.as_deref().unwrap_or("none"),
        claude_group.accounts.len()
    );
}
