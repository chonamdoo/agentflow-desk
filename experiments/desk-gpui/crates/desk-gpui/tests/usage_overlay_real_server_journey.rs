use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::time::{SystemTime, UNIX_EPOCH};

use desk_protocol::{DeskClient, DeskConfig, ProviderRegistry};
use serde_json::Value;

use crate::theme::{ThemeMode, ThemePalette};
use crate::ui_components::nara::{
    NaraDisplayLang, UsageFilterOption, UsageOverlayRange, UsageOverlayTab, aggregate_usage_report,
    group_limit_accounts, render_usage_limit_bar, render_usage_stale_banner,
};
use crate::usage_overlay::{UsageOverlayState, current_usage_report_query};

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
    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio runtime");
    let client = DeskClient::new(DeskConfig::new(&server.url, &server.token).expect("desk config"))
        .expect("desk client");
    let query = current_usage_report_query(UsageOverlayRange::Week);

    let (limits, report) = rt.block_on(async {
        let limits = client
            .get_usage_limits()
            .await
            .expect("GET /api/usage/limits");
        let report = client
            .get_usage_report(&query)
            .await
            .expect("GET /api/usage/report");
        (limits, report)
    });

    assert!(
        limits.summary.is_some(),
        "server summary should deserialize"
    );
    let summary_entries = limits.summary.as_ref().unwrap().entries.len();

    let mut state = UsageOverlayState::default();
    state.open = true;
    state.set_connected_hosts(vec![UsageFilterOption {
        id: "local".to_string(),
        label: "로컬 · 이 Mac".to_string(),
    }]);
    state.apply_limits_result("local", "로컬 · 이 Mac", Ok(limits));
    state.apply_report_result(
        "local",
        "로컬 · 이 Mac",
        query.from.as_deref().unwrap_or(""),
        query.to.as_deref().unwrap_or(""),
        Ok(report),
    );

    let hosts = state.host_options();
    assert_eq!(hosts.len(), 1);
    assert_eq!(hosts[0].id, "local");

    let registry = ProviderRegistry::default();
    let (provider_order, accounts) = state.build_limit_inputs(&registry, NaraDisplayLang::Ko);
    assert!(
        accounts.len() >= summary_entries,
        "zero-window summary accounts must not be dropped"
    );
    let _groups = group_limit_accounts(
        &provider_order,
        &accounts,
        None,
        None,
        state.warn_remaining_threshold(),
        i64::try_from(crate::now_epoch_ms()).unwrap_or(i64::MAX),
        NaraDisplayLang::Ko,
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
    let token_view = aggregate_usage_report(
        &report_inputs,
        UsageOverlayTab::Tokens,
        UsageOverlayRange::Week,
        None,
        None,
        NaraDisplayLang::Ko,
    );
    assert!(!token_view.has_unpriced);
    if !cost_view.has_records {
        assert!(!token_view.has_records);
    }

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
        assert!(render_usage_limit_bar(Some(62), Some(0.4), palette).is_some());
        assert!(render_usage_limit_bar(None, None, palette).is_none());
    }

    state.close();
    assert!(!state.open);
    assert_eq!(state.refresh_error, None);
    assert_eq!(state.report_error, None);
    println!(
        "PASS usage_overlay_real_server_journey summary_entries={} hosts={}",
        summary_entries,
        hosts.len()
    );
}
