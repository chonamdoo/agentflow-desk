#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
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

#[tokio::test]
async fn real_server_and_desk_client_propagate_ios_touch_blocked_reason_and_501() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!("af-g56-e2e-{}-{nanos}", std::process::id()));
    let bin_dir = root.join("bin");
    let lock_home = root.join("lock-home");
    let data_dir = root.join("data");
    let fake_home = root.join("fake-home");
    fs::create_dir_all(&bin_dir).expect("create bin_dir");
    fs::create_dir_all(&lock_home).expect("create lock_home");
    fs::create_dir_all(&data_dir).expect("create data_dir");
    fs::create_dir_all(&fake_home).expect("create fake_home");
    let _tmp_guard = TempDirGuard(root.clone());

    let adb_log = root.join("adb.log");
    let xcrun_log = root.join("xcrun.log");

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
if [ "$1" = "simctl" ] && [ "$2" = "list" ]; then
  printf '{{"devices":{{"com.apple.CoreSimulator.SimRuntime.iOS-18-0":[{{"udid":"{udid}","name":"iPhone 18 Pro","state":"Booted","isAvailable":true}}]}}}}\n'
  exit 0
fi
exit 0
"#,
            log = xcrun_log.display(),
            udid = IOS_UDID,
        ),
    );

    let base_path = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".to_string());
    let server_path = format!("{}:{base_path}", bin_dir.display());
    let server_bin = resolve_server_binary();
    let migrations_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../server-rs/crates/af-desk-db/migrations");
    assert!(
        migrations_dir.is_dir(),
        "migrations_dir missing: {}",
        migrations_dir.display()
    );

    let mut child = Command::new(&server_bin)
        .args([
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
        .env("HOME", &fake_home)
        .env("AFDESK_DISABLE_ROUTINE_SCHEDULER", "1")
        .env_remove("AGY_HOME")
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn af-desk-server");

    let stdout = child.stdout.take().expect("capture af-desk-server stdout");
    let _server_guard = ChildGuard(Some(child));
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

    let inventory = client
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

    let android_device = inventory
        .devices
        .iter()
        .find(|d| d.platform == QaPlatform::Android && d.device_id == ANDROID_ID)
        .expect("Android emulator in inventory");
    assert!(android_device.can_touch);
    assert_eq!(android_device.touch_blocked_reason, None);

    let tap_req = QaMobileInput {
        kind: QaMobileInputKind::Tap,
        x: Some(120.0),
        y: Some(240.0),
        text: None,
    };
    let ios_tap_err = client
        .send_qa_mobile_input(QaPlatform::Ios, &ios_device.device_id, &tap_req)
        .await
        .expect_err("iOS tap must fail with 501");
    match ios_tap_err {
        DeskError::HttpStatus { status, message } => {
            assert_eq!(status, 501);
            let parsed: Value = serde_json::from_str(&message).expect("501 JSON error body");
            assert_eq!(parsed["error"]["code"], "capability_unavailable");
            assert_eq!(parsed["error"]["capability"], "qa.ios_simulator_input");
            assert_eq!(parsed["error"]["reason"], "not_built");
            assert_eq!(parsed["error"]["message"].as_str(), Some(ios_reason));
        }
        other => panic!("expected HttpStatus 501, got {other:?}"),
    }

    let text_req = QaMobileInput {
        kind: QaMobileInputKind::Text,
        x: None,
        y: None,
        text: Some("hello".to_string()),
    };
    let ios_text_err = client
        .send_qa_mobile_input(QaPlatform::Ios, &ios_device.device_id, &text_req)
        .await
        .expect_err("iOS text must fail with 501");
    match ios_text_err {
        DeskError::HttpStatus { status, message } => {
            assert_eq!(status, 501);
            assert!(message.contains(ios_reason));
        }
        other => panic!("expected HttpStatus 501, got {other:?}"),
    }

    let android_resp = client
        .send_qa_mobile_input(QaPlatform::Android, &android_device.device_id, &tap_req)
        .await
        .expect("Android tap succeeds");
    assert!(android_resp.ok);

    let adb_recorded = fs::read_to_string(&adb_log).expect("read adb.log");
    assert!(adb_recorded.contains(&format!("-s {ANDROID_ID} shell input tap 120 240")));
    let xcrun_recorded = fs::read_to_string(&xcrun_log).expect("read xcrun.log");
    assert!(xcrun_recorded.contains("simctl list devices -j"));
}
