#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader};
#[cfg(target_os = "macos")]
use std::io::{Read, Write};
#[cfg(target_os = "macos")]
use std::net::TcpListener;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
#[cfg(target_os = "macos")]
use std::sync::{Arc, Mutex};
#[cfg(target_os = "macos")]
use std::time::{Duration, Instant};
use std::time::{SystemTime, UNIX_EPOCH};

use desk_protocol::qa_browser::{QaMobileInput, QaMobileInputKind};
use desk_protocol::{DeskClient, DeskConfig, DeskError, QaPlatform};
use serde_json::Value;

const TOKEN: &str = "g56-ios-sim-input-e2e-token-0123456789abcdef";
const IOS_UDID: &str = "8010C576-41B5-4C64-BA6C-8D3CE304109B";
const ANDROID_ID: &str = "emulator-5554";

struct ChildGuard(Option<Child>);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(target_os = "macos")]
struct SimShutdownGuard {
    udid: Option<String>,
}

#[cfg(target_os = "macos")]
impl Drop for SimShutdownGuard {
    fn drop(&mut self) {
        if let Some(udid) = self.udid.take() {
            let _ = Command::new("xcrun")
                .args(["simctl", "shutdown", &udid])
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        }
    }
}

fn write_executable(path: &Path, content: &str) {
    fs::write(path, content).expect("write stub executable");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod +x");
}

fn resolve_server_binary() -> PathBuf {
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
    let mut candidates = Vec::new();
    if let Some(target_dir) = std::env::var_os("CARGO_TARGET_DIR").filter(|v| !v.is_empty()) {
        candidates.push(PathBuf::from(target_dir).join("debug/af-desk-server"));
    }
    candidates.push(manifest_dir.join("../../../../server-rs/target/debug/af-desk-server"));
    for candidate in &candidates {
        if candidate.is_file() {
            return candidate.clone();
        }
    }
    panic!(
        "af-desk-server binary not found; set AF_DESK_SERVER_BIN or build server-rs af-desk-server"
    );
}

struct SpawnedServer {
    _tmp_guard: TempDirGuard,
    _server_guard: ChildGuard,
    client: DeskClient,
    adb_log: PathBuf,
    xcrun_log: PathBuf,
    axe_log: PathBuf,
}

async fn spawn_isolated_server(
    label: &str,
    with_synthetic_tools: bool,
    with_axe: bool,
) -> SpawnedServer {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("af-g56-{label}-{}-{nanos}", std::process::id()));
    let bin_dir = root.join("bin");
    let lock_home = root.join("lock-home");
    let data_dir = root.join("data");
    let fake_home = root.join("fake-home");
    fs::create_dir_all(&bin_dir).expect("create bin_dir");
    fs::create_dir_all(&lock_home).expect("create lock_home");
    fs::create_dir_all(&data_dir).expect("create data_dir");
    fs::create_dir_all(&fake_home).expect("create fake_home");
    let tmp_guard = TempDirGuard(root.clone());

    let adb_log = root.join("adb.log");
    let xcrun_log = root.join("xcrun.log");
    let axe_log = root.join("axe.log");

    if with_synthetic_tools {
        let fake_sim_bundle = root.join("FakePhone.simdevicetype");
        let fake_caps_dir = fake_sim_bundle.join("Contents/Resources");
        fs::create_dir_all(&fake_caps_dir).expect("create fake caps");
        fs::write(
            fake_caps_dir.join("capabilities.plist"),
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>capabilities</key><dict><key>displays</key><array><dict><key>scale</key><integer>3</integer></dict></array></dict></dict></plist>"#,
        )
        .expect("write capabilities plist");

        write_executable(
            &bin_dir.join("adb"),
            &format!(
                r#"#!/bin/sh
set -eu
printf '%s\n' "$*" >> "{log}"
if [ "$1" = "devices" ]; then
  printf 'List of devices attached\n{android} device product:sdk model:Pixel_8\n'
  exit 0
fi
if [ "$1" = "-s" ]; then
  shift 2
fi
case "$1" in
  emu)
    printf 'Medium_Phone\nOK\n'
    ;;
  shell)
    exit 0
    ;;
esac
"#,
                log = adb_log.display(),
                android = ANDROID_ID,
            ),
        );
        write_executable(
            &bin_dir.join("emulator"),
            "#!/bin/sh\nprintf 'Medium_Phone\\n'\n",
        );
        write_executable(
            &bin_dir.join("xcrun"),
            &format!(
                r#"#!/bin/sh
set -eu
printf '%s\n' "$*" >> "{log}"
if [ "$1" = "simctl" ] && [ "$2" = "list" ] && [ "${{3:-}}" = "devices" ]; then
  printf '{{"devices":{{"com.apple.CoreSimulator.SimRuntime.iOS-18-0":[{{"udid":"{udid}","name":"iPhone 18 Pro","state":"Booted","isAvailable":true,"deviceTypeIdentifier":"com.apple.CoreSimulator.SimDeviceType.iPhone-18-Pro"}}]}}}}\n'
  exit 0
fi
if [ "$1" = "simctl" ] && [ "$2" = "list" ] && [ "${{3:-}}" = "devicetypes" ]; then
  printf '{{"devicetypes":[{{"identifier":"com.apple.CoreSimulator.SimDeviceType.iPhone-18-Pro","bundlePath":"{bundle}"}}]}}\n'
  exit 0
fi
exit 0
"#,
                log = xcrun_log.display(),
                udid = IOS_UDID,
                bundle = fake_sim_bundle.display(),
            ),
        );
        if with_axe {
            write_executable(
                &bin_dir.join("axe"),
                &format!(
                    r#"#!/bin/sh
set -eu
if [ "${{1:-}}" = "type" ]; then
  STDIN_VAL="$(cat)"
  printf 'ARGS:%s|STDIN:%s\n' "$*" "$STDIN_VAL" >> "{log}"
else
  printf 'ARGS:%s\n' "$*" >> "{log}"
fi
"#,
                    log = axe_log.display(),
                ),
            );
        }
    }

    let base_path = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".to_string());
    let server_path = if with_synthetic_tools {
        if with_axe {
            format!("{}:{base_path}", bin_dir.display())
        } else {
            format!("{}:/usr/bin:/bin", bin_dir.display())
        }
    } else {
        base_path
    };
    let server_bin = resolve_server_binary();
    let migrations_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../server-rs/crates/af-desk-db/migrations");
    assert!(
        migrations_dir.is_dir(),
        "migrations_dir missing: {}",
        migrations_dir.display()
    );

    let mut cmd = Command::new(&server_bin);
    cmd.args([
        "--host",
        "127.0.0.1",
        "--port",
        "0",
        "--lock-home",
        lock_home.to_str().expect("lock_home utf8"),
        "--data-dir",
        data_dir.to_str().expect("data_dir utf8"),
        "--migrations-dir",
        migrations_dir.to_str().expect("migrations_dir utf8"),
    ])
    .env("PATH", &server_path)
    .env("AFDESK_TOKEN", TOKEN)
    .env("AFDESK_HOME", &root)
    .env("AF_DESK_HOME", &root)
    .env("AFDESK_DISABLE_ROUTINE_SCHEDULER", "1")
    .env_remove("AGY_HOME");
    if with_synthetic_tools {
        cmd.env("HOME", &fake_home);
    }
    if !with_axe {
        cmd.env("AFDESK_DISABLE_HOST_AXE", "1");
    }
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn af-desk-server");

    let stdout = child.stdout.take().expect("capture af-desk-server stdout");
    let server_guard = ChildGuard(Some(child));
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let read_bytes = reader.read_line(&mut line).expect("read server ready line");
    assert!(read_bytes > 0, "af-desk-server exited before ready line");
    let ready: Value = serde_json::from_str(line.trim()).expect("parse ready JSON");
    assert_eq!(ready["ready"], true, "unexpected ready JSON: {ready}");
    let base_url = ready["url"]
        .as_str()
        .expect("ready url missing")
        .to_string();

    let health = DeskClient::probe_health(&base_url)
        .await
        .expect("probe_health");
    assert!(health.ok, "server health not ok: {health:?}");

    let client =
        DeskClient::new(DeskConfig::new(base_url, TOKEN).expect("DeskConfig")).expect("DeskClient");

    SpawnedServer {
        _tmp_guard: tmp_guard,
        _server_guard: server_guard,
        client,
        adb_log,
        xcrun_log,
        axe_log,
    }
}

#[tokio::test]
async fn real_server_and_desk_client_execute_ios_sim_tap_and_text_end_to_end() {
    let srv = spawn_isolated_server("e2e-exec", true, true).await;
    let inventory = srv
        .client
        .list_qa_mobile_devices()
        .await
        .expect("list_qa_mobile_devices");
    let ios_device = inventory
        .devices
        .iter()
        .find(|d| d.platform == QaPlatform::Ios && d.device_id == IOS_UDID)
        .expect("iOS simulator in inventory");
    let expect_ios_touch = cfg!(target_os = "macos");
    assert_eq!(ios_device.can_touch, expect_ios_touch);
    if expect_ios_touch {
        assert_eq!(ios_device.touch_blocked_reason, None);
    }

    let android_device = inventory
        .devices
        .iter()
        .find(|d| d.platform == QaPlatform::Android && d.device_id == ANDROID_ID)
        .expect("Android emulator in inventory");
    assert!(android_device.can_touch);
    assert_eq!(android_device.touch_blocked_reason, None);

    let tap_req = QaMobileInput {
        kind: QaMobileInputKind::Tap,
        x: Some(300.0),
        y: Some(600.0),
        text: None,
    };
    let text_req = QaMobileInput {
        kind: QaMobileInputKind::Text,
        x: None,
        y: None,
        text: Some("-hi! 42".to_string()),
    };
    if cfg!(target_os = "macos") {
        let ios_tap_resp = srv
            .client
            .send_qa_mobile_input(QaPlatform::Ios, &ios_device.device_id, &tap_req)
            .await
            .expect("iOS tap succeeds");
        assert!(ios_tap_resp.ok);

        let ios_text_resp = srv
            .client
            .send_qa_mobile_input(QaPlatform::Ios, &ios_device.device_id, &text_req)
            .await
            .expect("iOS text succeeds");
        assert!(ios_text_resp.ok);

        let axe_recorded = fs::read_to_string(&srv.axe_log).expect("read axe.log");
        assert!(
            axe_recorded.contains(&format!("ARGS:tap -x 100 -y 200 --udid {IOS_UDID}")),
            "unexpected axe.log: {axe_recorded}"
        );
        assert!(
            axe_recorded.contains(&format!(
                "ARGS:type --stdin --udid {IOS_UDID}|STDIN:-hi! 42"
            )),
            "unexpected axe.log: {axe_recorded}"
        );
    }

    let android_resp = srv
        .client
        .send_qa_mobile_input(QaPlatform::Android, &android_device.device_id, &tap_req)
        .await
        .expect("Android tap succeeds");
    assert!(android_resp.ok);

    let adb_recorded = fs::read_to_string(&srv.adb_log).expect("read adb.log");
    assert!(adb_recorded.contains(&format!("-s {ANDROID_ID} shell input tap 300 600")));
    let xcrun_recorded = fs::read_to_string(&srv.xcrun_log).expect("read xcrun.log");
    assert!(xcrun_recorded.contains("simctl list devices -j"));
}

#[tokio::test]
async fn real_server_and_desk_client_propagate_ios_touch_blocked_reason_when_axe_missing() {
    let srv = spawn_isolated_server("e2e-missing", true, false).await;
    let inventory = srv
        .client
        .list_qa_mobile_devices()
        .await
        .expect("list_qa_mobile_devices");
    let ios_device = inventory
        .devices
        .iter()
        .find(|d| d.platform == QaPlatform::Ios && d.device_id == IOS_UDID)
        .expect("iOS simulator in inventory");
    assert!(!ios_device.can_touch);
    let ios_reason = ios_device
        .touch_blocked_reason
        .as_deref()
        .expect("iOS touch_blocked_reason populated");
    assert!(
        ios_reason.contains("터치"),
        "unexpected reason: {ios_reason}"
    );

    let tap_req = QaMobileInput {
        kind: QaMobileInputKind::Tap,
        x: Some(120.0),
        y: Some(240.0),
        text: None,
    };
    let ios_tap_err = srv
        .client
        .send_qa_mobile_input(QaPlatform::Ios, &ios_device.device_id, &tap_req)
        .await
        .expect_err("iOS tap must fail when axe is missing");
    let expected_status = if cfg!(target_os = "macos") { 503 } else { 501 };
    let expected_reason = if cfg!(target_os = "macos") {
        "missing_dependency"
    } else {
        "unsupported_platform"
    };
    match ios_tap_err {
        DeskError::HttpStatus { status, message } => {
            assert_eq!(status, expected_status);
            let parsed: Value = serde_json::from_str(&message).expect("JSON error body");
            assert_eq!(parsed["error"]["code"], "capability_unavailable");
            assert_eq!(parsed["error"]["capability"], "qa.ios_simulator_input");
            assert_eq!(parsed["error"]["reason"], expected_reason);
            assert_eq!(parsed["error"]["message"].as_str(), Some(ios_reason));
        }
        other => panic!("expected HttpStatus {expected_status}, got {other:?}"),
    }

    let text_req = QaMobileInput {
        kind: QaMobileInputKind::Text,
        x: None,
        y: None,
        text: Some("hello".to_string()),
    };
    let ios_text_err = srv
        .client
        .send_qa_mobile_input(QaPlatform::Ios, &ios_device.device_id, &text_req)
        .await
        .expect_err("iOS text must fail when axe is missing");
    match ios_text_err {
        DeskError::HttpStatus { status, message } => {
            assert_eq!(status, expected_status);
            assert!(message.contains(ios_reason));
        }
        other => panic!("expected HttpStatus {expected_status}, got {other:?}"),
    }
}

#[cfg(target_os = "macos")]
fn parse_png_dimensions(png: &[u8]) -> Option<(u32, u32)> {
    if png.len() < 24 || &png[0..8] != b"\x89PNG\r\n\x1a\n" || &png[12..16] != b"IHDR" {
        return None;
    }
    let width = u32::from_be_bytes([png[16], png[17], png[18], png[19]]);
    let height = u32::from_be_bytes([png[20], png[21], png[22], png[23]]);
    Some((width, height))
}

#[cfg(target_os = "macos")]
fn start_safari_event_server() -> (
    u16,
    Arc<Mutex<Vec<String>>>,
    std::sync::Arc<std::sync::atomic::AtomicBool>,
) {
    let listener = TcpListener::bind("127.0.0.1:0").expect("bind http probe");
    let port = listener.local_addr().expect("local addr").port();
    let events = Arc::new(Mutex::new(Vec::new()));
    let got_html = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let events_clone = Arc::clone(&events);
    let got_html_clone = Arc::clone(&got_html);
    let html = concat!(
        "<!doctype html><html><head><meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"></head>",
        "<body style=\"margin:0;padding:0;background:#fff;\">",
        "<input id=\"box\" type=\"text\" autocapitalize=\"none\" autocorrect=\"off\" ",
        "style=\"position:fixed;left:20px;top:140px;width:300px;height:60px;font-size:24px;border:2px solid #000;\" />",
        "<script>",
        "document.addEventListener('pointerdown', (e) => {",
        "fetch('/ev', {method:'POST', body: JSON.stringify({type:'pointerdown', x:e.clientX, y:e.clientY})});",
        "});",
        "document.getElementById('box').addEventListener('input', (e) => {",
        "fetch('/ev', {method:'POST', body: JSON.stringify({type:'input', val:e.target.value})});",
        "});",
        "</script></body></html>"
    );

    std::thread::spawn(move || {
        while let Ok((mut stream, _)) = listener.accept() {
            let mut raw = Vec::new();
            let mut buf = [0u8; 2048];
            let header_end = loop {
                match stream.read(&mut buf) {
                    Ok(0) | Err(_) => break None,
                    Ok(n) => {
                        raw.extend_from_slice(&buf[..n]);
                        if let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                            break Some(pos + 4);
                        }
                    }
                }
            };
            let Some(body_start) = header_end else {
                continue;
            };
            let headers = String::from_utf8_lossy(&raw[..body_start]).to_string();
            let content_len = headers
                .lines()
                .find_map(|line| {
                    let (k, v) = line.split_once(':')?;
                    k.trim()
                        .eq_ignore_ascii_case("content-length")
                        .then(|| v.trim().parse::<usize>().ok())
                        .flatten()
                })
                .unwrap_or(0);
            while raw.len() < body_start + content_len {
                match stream.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => raw.extend_from_slice(&buf[..n]),
                }
            }
            if headers.starts_with("POST /ev") {
                let body_end = (body_start + content_len).min(raw.len());
                let body = String::from_utf8_lossy(&raw[body_start..body_end]).to_string();
                if let Ok(mut guard) = events_clone.lock() {
                    guard.push(body);
                }
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                );
            } else {
                got_html_clone.store(true, std::sync::atomic::Ordering::SeqCst);
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{html}",
                    html.len()
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        }
    });
    (port, events, got_html)
}

#[cfg(target_os = "macos")]
#[tokio::test]
async fn real_ios_simulator_executes_tap_and_text_end_to_end_and_shuts_down() {
    let srv = spawn_isolated_server("real-sim", false, true).await;
    let initial_devices = srv
        .client
        .list_qa_mobile_devices()
        .await
        .expect("list real mobile devices");
    let target = initial_devices
        .devices
        .iter()
        .find(|d| d.platform == QaPlatform::Ios && d.name == "iPhone 18 Pro")
        .or_else(|| {
            initial_devices
                .devices
                .iter()
                .find(|d| d.platform == QaPlatform::Ios)
        })
        .expect("at least one available iOS simulator required on macOS")
        .clone();
    let udid = target.device_id.clone();
    let mut sim_guard = SimShutdownGuard {
        udid: Some(udid.clone()),
    };

    if target.state != "Booted" {
        let boot_resp = srv
            .client
            .boot_mobile_device(QaPlatform::Ios, &udid)
            .await
            .expect("boot_mobile_device");
        assert!(boot_resp.ok);
        let status = Command::new("xcrun")
            .args(["simctl", "bootstatus", &udid, "-b"])
            .status()
            .expect("simctl bootstatus");
        assert!(status.success(), "simctl bootstatus failed");
        tokio::time::sleep(Duration::from_millis(2500)).await;
    }

    let booted_devices = srv
        .client
        .list_qa_mobile_devices()
        .await
        .expect("list booted mobile devices");
    let booted_ios = booted_devices
        .devices
        .iter()
        .find(|d| d.platform == QaPlatform::Ios && d.device_id == udid)
        .expect("booted iOS simulator present");
    assert_eq!(booted_ios.state, "Booted");
    assert!(
        booted_ios.can_touch,
        "booted iOS simulator must allow touch"
    );
    assert_eq!(booted_ios.touch_blocked_reason, None);

    let png = srv
        .client
        .get_qa_mobile_screenshot(QaPlatform::Ios, &udid)
        .await
        .expect("get_qa_mobile_screenshot");
    let (px_w, _px_h) = parse_png_dimensions(&png).expect("valid simulator PNG");
    let scale = if px_w >= 1100 {
        3.0
    } else if px_w >= 700 {
        2.0
    } else {
        1.0
    };

    let (http_port, events, got_html) = start_safari_event_server();
    let probe_url = format!("http://127.0.0.1:{http_port}/");
    let mut opened = false;
    for attempt in 0..3 {
        let openurl_status = Command::new("xcrun")
            .args(["simctl", "openurl", &udid, &probe_url])
            .status()
            .expect("simctl openurl");
        if openurl_status.success() {
            opened = true;
            break;
        }
        if attempt < 2 {
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
    }
    assert!(opened, "simctl openurl failed after retries");

    let wait_start = Instant::now();
    while !got_html.load(std::sync::atomic::Ordering::SeqCst) {
        assert!(
            wait_start.elapsed() < Duration::from_secs(15),
            "Safari did not load probe URL in time"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    tokio::time::sleep(Duration::from_millis(1500)).await;

    let tap_resp = srv
        .client
        .send_qa_mobile_input(
            QaPlatform::Ios,
            &udid,
            &QaMobileInput {
                kind: QaMobileInputKind::Tap,
                x: Some(170.0 * scale),
                y: Some(260.0 * scale),
                text: None,
            },
        )
        .await
        .expect("send real iOS tap");
    assert!(tap_resp.ok);
    tokio::time::sleep(Duration::from_millis(500)).await;

    let text_resp = srv
        .client
        .send_qa_mobile_input(
            QaPlatform::Ios,
            &udid,
            &QaMobileInput {
                kind: QaMobileInputKind::Text,
                x: None,
                y: None,
                text: Some("g56_live".to_string()),
            },
        )
        .await
        .expect("send real iOS text");
    assert!(text_resp.ok);

    let ev_start = Instant::now();
    loop {
        let snapshot = events.lock().expect("events lock").clone();
        let has_tap = snapshot
            .iter()
            .any(|e| e.contains("\"pointerdown\"") && e.contains("\"x\":170"));
        let has_text = snapshot.iter().any(|e| e.contains("g56_live"));
        if has_tap && has_text {
            break;
        }
        assert!(
            ev_start.elapsed() < Duration::from_secs(10),
            "Timed out waiting for iOS Simulator tap/text events; got: {snapshot:?}"
        );
        tokio::time::sleep(Duration::from_millis(100)).await;
    }

    let shutdown_resp = srv
        .client
        .shutdown_mobile_device(QaPlatform::Ios, &udid)
        .await
        .expect("shutdown_mobile_device");
    assert!(shutdown_resp.ok);
    assert!(shutdown_resp.shutdown);
    sim_guard.udid = None;

    let out = Command::new("xcrun")
        .args(["simctl", "list", "devices", "booted", "-j"])
        .output()
        .expect("list booted devices");
    let booted_json: Value = serde_json::from_slice(&out.stdout).expect("parse booted json");
    let booted_count: usize = booted_json["devices"]
        .as_object()
        .map(|m| {
            m.values()
                .filter_map(|v| v.as_array())
                .map(|arr| arr.len())
                .sum()
        })
        .unwrap_or(0);
    assert_eq!(
        booted_count, 0,
        "expected 0 booted simulators after shutdown"
    );
}
