use std::cell::RefCell;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use desk_protocol::{
    DeskClient, DeskConfig, MobileScope, NetworkAddressKind, NetworkListeningMode,
    TailscalePairRequest, TailscalePairResponse, TailscaleStatus,
};
use gpui::{
    App, AppContext, Application, AvailableSpace, Bounds, Context, IntoElement, Render, Styled,
    Window, WindowBounds, WindowOptions, canvas, point, px, size,
};

use crate::mobile_pairing_view::{
    IssuanceSource, MobilePairingCallbacks, MobilePairingMeasuredBounds, MobilePairingView,
    PairingIssuance, parse_rfc3339_unix_secs,
};
use crate::theme::{ThemeMode, ThemePalette};
use crate::ui_components::render_modal_scrim;

const FIXED_EXPIRES_AT: &str = "2026-11-30T23:59:59.000Z";

fn fixed_live_now_secs() -> i64 {
    parse_rfc3339_unix_secs(FIXED_EXPIRES_AT).expect("fixed expiry") - 60
}

fn noop_callbacks() -> MobilePairingCallbacks {
    MobilePairingCallbacks {
        on_refresh: Arc::new(|| {}),
        on_issue_mobile_pair: Arc::new(|_| {}),
        on_toggle_tailscale: Arc::new(|_| {}),
        on_issue_tailscale_pair: Arc::new(|_| {}),
        on_revoke_device: Arc::new(|_| {}),
        on_revoke_all_devices: Arc::new(|| {}),
        on_close: Arc::new(|| {}),
    }
}

fn finish_if_all_done(
    remaining_windows: &Rc<RefCell<usize>>,
    all_failures: &Rc<RefCell<Vec<String>>>,
) {
    let mut left = remaining_windows.borrow_mut();
    *left = left.saturating_sub(1);
    if *left == 0 {
        let failures = all_failures.borrow();
        if failures.is_empty() {
            println!(
                "mobile_pairing_layout: real-server simulator & Tailscale pairing journey and stale req_gen QR guard passed"
            );
            std::process::exit(0);
        } else {
            for failure in failures.iter() {
                eprintln!("FAIL: {failure}");
            }
            std::process::exit(1);
        }
    }
}

struct SimJourneyRoot {
    remaining_windows: Rc<RefCell<usize>>,
    all_failures: Rc<RefCell<Vec<String>>>,
}

impl Render for SimJourneyRoot {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let remaining = Rc::clone(&self.remaining_windows);
        let all_failures = Rc::clone(&self.all_failures);
        canvas(
            move |_bounds, window, cx| {
                let outcome = catch_unwind(AssertUnwindSafe(|| {
                    run_real_server_simulator_and_tailscale_journey(window, cx)
                }));
                match outcome {
                    Ok(None) => {}
                    Ok(Some(err)) => {
                        all_failures.borrow_mut().push(err);
                    }
                    Err(_) => {
                        all_failures.borrow_mut().push(
                            "panic during real-server simulator & tailscale journey".to_string(),
                        );
                    }
                }
                finish_if_all_done(&remaining, &all_failures);
            },
            |_, _, _, _| {},
        )
        .size_full()
    }
}

fn run_real_server_simulator_and_tailscale_journey(
    window: &mut Window,
    cx: &mut App,
) -> Option<String> {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "af-gpui-mobile-pair-e2e-{}-{nanos}",
        std::process::id()
    ));
    let _root_guard = TempDirGuard(root.clone());
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let home_dir = root.join("home");
    std::fs::create_dir_all(&data_dir).expect("mkdir data");
    std::fs::create_dir_all(&lock_dir).expect("mkdir lock");
    std::fs::create_dir_all(&home_dir).expect("mkdir home");
    let ts_state = root.join("ts-state.txt");
    let ts_stub = write_fake_tailscale_bin(&root, "gpui-e2e.tailnet.ts.net", &ts_state);
    let token = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    let (base_url, _server_guard) =
        start_isolated_desk_server(&root, &data_dir, &home_dir, &ts_stub, token);

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .expect("tokio rt");
    let client = DeskClient::new(DeskConfig::new(&base_url, token).expect("DeskConfig"))
        .expect("DeskClient");

    let (net_off, probe_off, fail_closed_err) = rt.block_on(async {
        let net = client
            .get_network_status()
            .await
            .expect("get_network_status initial");
        let probe = client
            .probe_tailscale_vpn()
            .await
            .expect("probe_tailscale_vpn");
        let fail = client
            .issue_mobile_pair(Some(MobileScope::MobileStandard))
            .await
            .expect_err("issue_mobile_pair without tailscale must fail closed");
        (net, probe, fail)
    });
    if net_off.remote || net_off.listening != NetworkListeningMode::Loopback {
        return Some(format!("unexpected initial network status: {net_off:?}"));
    }
    if net_off.addresses.len() != 1 || net_off.addresses[0].kind != NetworkAddressKind::Local {
        return Some(format!(
            "expected 1 local address when off, got {:?}",
            net_off.addresses
        ));
    }
    if !probe_off.https_serve_enabled
        || probe_off.dns_name.as_deref() != Some("gpui-e2e.tailnet.ts.net")
    {
        return Some(format!("unexpected fake-CLI probe: {probe_off:?}"));
    }
    if !fail_closed_err
        .to_string()
        .contains("tailscale_not_enabled")
    {
        return Some(format!(
            "expected tailscale_not_enabled fail-closed error, got {fail_closed_err}"
        ));
    }

    let toggle_calls: Arc<Mutex<Vec<(bool, MobileScope, u64)>>> = Arc::new(Mutex::new(Vec::new()));
    let toggle_calls_hook = Arc::clone(&toggle_calls);
    let sim_calls: Arc<Mutex<Vec<(MobileScope, bool, u64)>>> = Arc::new(Mutex::new(Vec::new()));
    let sim_calls_hook = Arc::clone(&sim_calls);
    let sim_measured: Rc<RefCell<Option<MobilePairingMeasuredBounds>>> =
        Rc::new(RefCell::new(None));
    let sim_measured_hook = Rc::clone(&sim_measured);

    let sim_view = cx.new(|cx| {
        let mut v = MobilePairingView::new(cx, noop_callbacks());
        v.now_override_secs = Some(fixed_live_now_secs());
        v.tailscale_request_gen = 1;
        v.layout_observer = Some(Rc::new(move |snap| {
            *sim_measured_hook.borrow_mut() = Some(snap);
        }));
        v.set_scoped_callbacks(
            Arc::new(move |enabled, scope, req_gen| {
                toggle_calls_hook
                    .lock()
                    .expect("lock")
                    .push((enabled, scope, req_gen));
            }),
            Arc::new(move |scope, allow_loopback, req_gen| {
                sim_calls_hook
                    .lock()
                    .expect("lock")
                    .push((scope, allow_loopback, req_gen));
            }),
            Arc::new(|_, _| {}),
        );
        v.apply_network_state(
            net_off.clone(),
            Some(TailscaleStatus {
                feature_enabled: true,
                available: Some(true),
                enabled: false,
                ..TailscaleStatus::default()
            }),
            None,
            Some(probe_off.clone()),
            cx,
        );
        v
    });

    let mut sim_root =
        render_modal_scrim(ThemePalette::for_mode(ThemeMode::Dark), sim_view.clone())
            .into_any_element();
    let sim_available = size(
        AvailableSpace::Definite(px(1024.0)),
        AvailableSpace::Definite(px(700.0)),
    );
    sim_root.prepaint_as_root(point(px(0.0), px(0.0)), sim_available, window, cx);

    let sim_snap = sim_measured
        .borrow()
        .clone()
        .expect("sim_view measured bounds");
    let sim_click = sim_snap
        .sim_link_click
        .expect("mobile-issue-sim-link click handler must be wired when !ts_enabled");
    sim_view.update(cx, |v, cx| sim_click(v, cx));

    let sim_req = sim_calls.lock().expect("sim_calls").last().copied();
    let Some((sim_scope, sim_allow_loopback, sim_gen)) = sim_req else {
        return Some("sim link button click did not trigger simulator pair callback".to_string());
    };
    if !sim_allow_loopback {
        return Some(
            "mobile-issue-sim-link button must emit allow_loopback=true to scoped callback"
                .to_string(),
        );
    }
    let sim_pair_res = rt
        .block_on(async {
            client
                .issue_mobile_pair_with_loopback(Some(sim_scope), sim_allow_loopback)
                .await
        })
        .map_err(|e| e.to_string());
    sim_view.update(cx, |v, cx| {
        v.apply_mobile_pair_with_gen(sim_gen, sim_scope, sim_pair_res, cx);
    });
    if !matches!(
        sim_view.read(cx).active_issuance,
        Some(PairingIssuance::LoopbackOnly(_))
    ) {
        return Some(format!(
            "expected LoopbackOnly issuance from real server allowLoopback=true, got {:?}",
            sim_view.read(cx).active_issuance
        ));
    }

    let toggle_click = sim_snap
        .tailscale_toggle_click
        .expect("tailscale-toggle-btn click handler must be wired when !ts_enabled");
    sim_view.update(cx, |v, cx| toggle_click(v, cx));

    let toggle_req = toggle_calls.lock().expect("toggle_calls").last().copied();
    let Some((enabled_arg, scope_arg, req_gen)) = toggle_req else {
        return Some("tailscale-toggle-btn click did not invoke toggle callback".to_string());
    };
    if !enabled_arg || scope_arg != MobileScope::MobileStandard || req_gen < 2 {
        return Some(format!(
            "unexpected tailscale-toggle-btn args: enabled={enabled_arg} scope={scope_arg:?} req_gen={req_gen}"
        ));
    }

    let stale_gen = req_gen.saturating_sub(1);
    sim_view.update(cx, |v, cx| {
        v.apply_tailscale_pair_with_gen(
            stale_gen,
            Ok(TailscalePairResponse {
                pair_id: "pair-stale".to_string(),
                code: "afp_stale".to_string(),
                pair_uri: Some(
                    "agentflow://pair?host=https%3A%2F%2Fstale.tailnet.ts.net&code=afp_stale&env=env-stale&version=0.1.0&scope=mobile%3Astandard&expiresAt=1796083199000"
                        .to_string(),
                ),
                scope: MobileScope::MobileStandard,
                host: "stale.tailnet.ts.net".to_string(),
                expires_at: FIXED_EXPIRES_AT.to_string(),
                ok: Some(true),
                enabled: Some(true),
                ..TailscalePairResponse::default()
            }),
            cx,
        );
    });
    if matches!(
        &sim_view.read(cx).active_issuance,
        Some(PairingIssuance::Scannable(active)) if active.source == IssuanceSource::Tailscale
    ) {
        return Some("stale req_gen Tailscale QR was not rejected".to_string());
    }

    let (ts_on, net_on, ts_pair) = rt.block_on(async {
        let ts = client
            .enable_tailscale(None)
            .await
            .expect("enable_tailscale");
        let net = client
            .get_network_status()
            .await
            .expect("get_network_status after enable");
        let pair = client
            .pair_tailscale(&TailscalePairRequest {
                label: None,
                scope: scope_arg,
            })
            .await
            .expect("pair_tailscale after enable");
        (ts, net, pair)
    });
    if !ts_on.enabled
        || net_on.listening != NetworkListeningMode::Network
        || net_on.addresses.len() != 2
        || net_on.addresses[1].kind != NetworkAddressKind::Vpn
    {
        return Some(format!(
            "expected Network listening + 2 addresses after tailscale enable, got ts={ts_on:?} net={net_on:?}"
        ));
    }
    let Some(expected_pair_uri) = ts_pair.pair_uri.clone() else {
        return Some("real server pair_tailscale response omitted pair_uri".to_string());
    };
    sim_view.update(cx, |v, cx| {
        v.apply_network_state(net_on, Some(ts_on.clone()), None, Some(probe_off), cx);
        v.apply_tailscale_status_with_gen(req_gen, true, Ok(ts_on), cx);
        v.apply_tailscale_pair_with_gen(req_gen, Ok(ts_pair), cx);
    });
    if sim_view.read(cx).network.addresses.len() != 2 {
        return Some("MobilePairingView did not retain live VPN address".to_string());
    }
    match &sim_view.read(cx).active_issuance {
        Some(PairingIssuance::Scannable(active))
            if active.source == IssuanceSource::Tailscale
                && active.pair_uri == expected_pair_uri => {}
        other => {
            return Some(format!(
                "current req_gen Tailscale QR was not accepted: {other:?}"
            ));
        }
    }

    None
}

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
            "AF_DESK_SERVER_BIN missing: {}",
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
    if candidate.is_file() {
        return candidate;
    }
    let status = Command::new("cargo")
        .args(["build", "--locked", "--manifest-path"])
        .arg(&server_manifest)
        .args(["-p", "af-desk-server", "--bin", "af-desk-server"])
        .env("CARGO_TARGET_DIR", &target_dir)
        .status()
        .expect("build af-desk-server");
    assert!(status.success(), "cargo build af-desk-server failed");
    candidate
}

fn write_fake_tailscale_bin(root: &Path, host: &str, state_file: &Path) -> PathBuf {
    let script_path = root.join("fake-tailscale");
    let status_json = format!(
        r#"{{"BackendState":"Running","Self":{{"DNSName":"{host}.","TailscaleIPs":["100.64.9.10"],"CapMap":{{"https":[]}}}}}}"#
    );
    let script = format!(
        "#!/bin/sh\n\
         if [ \"$1\" = \"status\" ] && [ \"$2\" = \"--json\" ]; then\n\
           printf '%s\\n' '{status_json}'\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"serve\" ] && [ \"$2\" = \"status\" ] && [ \"$3\" = \"--json\" ]; then\n\
           if [ -s \"{state}\" ]; then\n\
             IFS='|' read -r sp tgt < \"{state}\"\n\
             printf '{{\"Web\":{{\"{host}:%s\":{{\"Handlers\":{{\"/\":{{\"Proxy\":\"%s\"}}}}}}}}}}\\n' \"$sp\" \"$tgt\"\n\
           else\n\
             printf '{{}}\\n'\n\
           fi\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"serve\" ] && [ \"$2\" = \"--bg\" ]; then\n\
           sp=\"${{4#--https=}}\"\n\
           printf '%s|%s\\n' \"$sp\" \"$5\" > \"{state}\"\n\
           exit 0\n\
         fi\n\
         if [ \"$1\" = \"serve\" ]; then\n\
           rm -f \"{state}\"\n\
           exit 0\n\
         fi\n\
         exit 1\n",
        status_json = status_json,
        state = state_file.display(),
        host = host,
    );
    std::fs::write(&script_path, script).expect("write fake tailscale");
    let mut perms = std::fs::metadata(&script_path).expect("stat").permissions();
    perms.set_mode(0o755);
    std::fs::set_permissions(&script_path, perms).expect("chmod");
    script_path
}

fn start_isolated_desk_server(
    root: &Path,
    data_dir: &Path,
    fake_home: &Path,
    ts_stub: &Path,
    token: &str,
) -> (String, ChildGuard) {
    let bin = resolve_desk_server_bin();
    let lock_dir = root.join("lock");
    std::fs::create_dir_all(&lock_dir).expect("create lock_dir");
    let migrations_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../server-rs/crates/af-desk-db/migrations");
    let mut child = Command::new(bin)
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
        .env("HOME", fake_home)
        .env("AFDESK_TAILSCALE_BIN", ts_stub)
        .env_remove("AGY_HOME")
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn af-desk-server");
    let stdout = child.stdout.take().expect("capture stdout");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("read ready line");
    assert!(n > 0, "af-desk-server exited before ready");
    let ready: serde_json::Value = serde_json::from_str(line.trim()).expect("parse ready JSON");
    assert_eq!(ready["ready"], true, "unexpected ready JSON: {ready}");
    let url = ready["url"].as_str().expect("ready url").to_string();
    (url, ChildGuard(Some(child)))
}

pub fn run() {
    Application::new().run(|cx: &mut App| {
        let remaining_windows = Rc::new(RefCell::new(1));
        let all_failures = Rc::new(RefCell::new(Vec::new()));
        let sim_bounds = Bounds::new(point(px(0.0), px(0.0)), size(px(1024.0), px(700.0)));
        let remaining_sim = Rc::clone(&remaining_windows);
        let failures_sim = Rc::clone(&all_failures);
        if let Err(err) = cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(sim_bounds)),
                show: false,
                focus: false,
                ..Default::default()
            },
            move |_, cx| {
                cx.new(|_| SimJourneyRoot {
                    remaining_windows: remaining_sim,
                    all_failures: failures_sim,
                })
            },
        ) {
            eprintln!("FAIL: failed to open hidden sim journey window: {err}");
            std::process::exit(1);
        }
    });
}
