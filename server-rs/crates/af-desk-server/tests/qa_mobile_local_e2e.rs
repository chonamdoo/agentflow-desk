#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use uuid::Uuid;

const TOKEN: &str = "qa-mobile-local-token-0123456789abcdef";
const IOS_UDID: &str = "8010C576-41B5-4C64-BA6C-8D3CE304109B";
const ANDROID_ID: &str = "emulator-5554";
const PNG_MAGIC: &[u8] = b"\x89PNG\r\n\x1a\n";

struct ChildGuard(Child);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

struct LiveMobileFixture {
    root: PathBuf,
    state_dir: PathBuf,
    data_dir: PathBuf,
    adb_log: PathBuf,
    xcrun_log: PathBuf,
    axe_log: PathBuf,
    port: u16,
    _child: ChildGuard,
}

impl Drop for LiveMobileFixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl LiveMobileFixture {
    fn start() -> Self {
        Self::start_with_options(true)
    }

    fn start_with_options(with_axe: bool) -> Self {
        let root = std::env::temp_dir().join(format!("qa-mobile-e2e-{}", Uuid::new_v4()));
        let bin_dir = root.join("bin");
        let state_dir = root.join("mock-state");
        let lock_home = root.join("lock-home");
        let data_dir = root.join("data");
        let token_file = root.join("token");
        fs::create_dir_all(&bin_dir).unwrap();
        fs::create_dir_all(&state_dir).unwrap();
        fs::create_dir_all(&lock_home).unwrap();
        fs::create_dir_all(&data_dir).unwrap();
        fs::write(&token_file, TOKEN).unwrap();
        fs::set_permissions(&token_file, fs::Permissions::from_mode(0o600)).unwrap();

        let png_base = encode_rgba_png(
            2,
            2,
            &[
                [10, 20, 30, 255],
                [10, 20, 30, 255],
                [10, 20, 30, 255],
                [10, 20, 30, 255],
            ],
        );
        let png_changed = encode_rgba_png(
            2,
            2,
            &[
                [240, 20, 30, 255],
                [10, 20, 30, 255],
                [10, 20, 30, 255],
                [10, 20, 30, 255],
            ],
        );
        fs::write(state_dir.join("screen_base.png"), &png_base).unwrap();
        fs::write(state_dir.join("screen_changed.png"), &png_changed).unwrap();
        fs::write(state_dir.join("mode"), "base").unwrap();

        let adb_log = state_dir.join("adb.log");
        let xcrun_log = state_dir.join("xcrun.log");
        let axe_log = state_dir.join("axe.log");
        let fake_sim_bundle = state_dir.join("FakePhone.simdevicetype");
        let fake_caps_dir = fake_sim_bundle.join("Contents/Resources");
        fs::create_dir_all(&fake_caps_dir).unwrap();
        fs::write(
            fake_caps_dir.join("capabilities.plist"),
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict><key>capabilities</key><dict><key>displays</key><array><dict><key>scale</key><integer>3</integer></dict></array></dict></dict></plist>"#,
        )
        .unwrap();

        write_executable(
            &bin_dir.join("adb"),
            &format!(
                r#"#!/bin/sh
set -eu
STATE="{state}"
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
  exec-out)
    if [ "$2" = "screencap" ]; then
      MODE="$(cat "$STATE/mode")"
      if [ "$MODE" = "changed" ]; then
        cat "$STATE/screen_changed.png"
      else
        cat "$STATE/screen_base.png"
      fi
    elif [ "$2" = "uiautomator" ]; then
      MODE="$(cat "$STATE/mode")"
      if [ "$MODE" = "changed" ]; then
        cat <<'EOF'
UI hierchary dumped to: /dev/tty
<?xml version='1.0' encoding='UTF-8' standalone='yes' ?>
<hierarchy rotation="0">
  <node text="Search" resource-id="com.example.shop:id/search" class="android.widget.EditText" package="com.example.shop" content-desc="Search box" clickable="true" enabled="true" focused="true" scrollable="false" bounds="[20,100][500,200]" />
  <node text="Result Ready" resource-id="com.example.shop:id/result" class="android.widget.TextView" package="com.example.shop" content-desc="" clickable="false" enabled="true" focused="false" scrollable="false" bounds="[20,240][500,320]" />
</hierarchy>
EOF
      elif [ "$MODE" = "wait_flip" ]; then
        printf 'changed' > "$STATE/mode"
        cat <<'EOF'
<?xml version='1.0' encoding='UTF-8' standalone='yes' ?>
<hierarchy rotation="0">
  <node text="Loading" resource-id="com.example.shop:id/loading" class="android.widget.TextView" package="com.example.shop" content-desc="" clickable="false" enabled="true" focused="false" scrollable="false" bounds="[20,100][200,160]" />
</hierarchy>
EOF
      else
        cat <<'EOF'
UI hierchary dumped to: /dev/tty
<?xml version='1.0' encoding='UTF-8' standalone='yes' ?>
<hierarchy rotation="0">
  <node text="Search" resource-id="com.example.shop:id/search" class="android.widget.EditText" package="com.example.shop" content-desc="Search box" clickable="true" enabled="true" focused="false" scrollable="false" bounds="[20,100][500,200]" />
  <node text="Duplicate" resource-id="com.example.shop:id/dup_1" class="android.widget.Button" package="com.example.shop" content-desc="" clickable="true" enabled="true" focused="false" scrollable="false" bounds="[20,240][200,320]" />
  <node text="Duplicate" resource-id="com.example.shop:id/dup_2" class="android.widget.Button" package="com.example.shop" content-desc="" clickable="true" enabled="true" focused="false" scrollable="false" bounds="[220,240][400,320]" />
  <node text="secret-pw-123" password="true" resource-id="com.example.shop:id/pw" class="android.widget.EditText" package="com.example.shop" content-desc="" clickable="true" enabled="true" focused="false" scrollable="false" bounds="[20,360][400,440]" />
  <node text="Submit Disabled" resource-id="com.example.shop:id/disabled_btn" class="android.widget.Button" package="com.example.shop" content-desc="" clickable="true" enabled="false" focused="false" scrollable="false" bounds="[20,460][400,540]" />
</hierarchy>
EOF
      fi
    fi
    ;;
  shell)
    CMD="$2"
    case "$CMD" in
      dumpsys*)
        cat <<'EOF'
Applications Graphics Acceleration Info:
---PROFILEDATA---
Flags,IntendedVsync,Vsync,FrameCompleted,
0,1000000000,1000000000,1010000000,
0,2000000000,2000000000,2012000000,
0,3000000000,3000000000,3022000000,
1,4000000000,4000000000,4090000000,
---PROFILEDATA---
EOF
        ;;
      "wm")
        printf 'Physical size: 720x1280\n'
        ;;
      "input")
        if [ "${{3:-}}" = "swipe" ]; then
          printf 'changed' > "$STATE/mode"
        fi
        ;;
      "am start"*)
        if printf '%s' "$CMD" | grep -q 'BrokenActivity'; then
          printf 'Error type 3\nError: Activity class {{com.example.shop/.BrokenActivity}} does not exist.\n'
        fi
        ;;
    esac
    ;;
esac
"#,
                state = state_dir.display(),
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
  printf '{{"devices":{{"com.apple.CoreSimulator.SimRuntime.iOS-18-0":[{{"udid":"{udid}","name":"iPhone Test","state":"Booted","isAvailable":true,"deviceTypeIdentifier":"com.apple.CoreSimulator.SimDeviceType.iPhone-18-Pro"}}]}}}}
'
  exit 0
fi
if [ "$1" = "simctl" ] && [ "$2" = "list" ] && [ "${{3:-}}" = "devicetypes" ]; then
  printf '{{"devicetypes":[{{"identifier":"com.apple.CoreSimulator.SimDeviceType.iPhone-18-Pro","bundlePath":"{bundle}"}}]}}
'
  exit 0
fi
if [ "$1" = "simctl" ] && [ "$2" = "launch" ]; then
  printf '%s: 4242\n' "$4"
  exit 0
fi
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

        let server_path = if with_axe {
            let base_path = std::env::var("PATH").unwrap_or_else(|_| "/usr/bin:/bin".to_string());
            format!("{}:{base_path}", bin_dir.display())
        } else {
            format!("{}:/usr/bin:/bin", bin_dir.display())
        };
        let bin = env!("CARGO_BIN_EXE_af-desk-server");
        let migrations = af_desk_db::test_support::migrations_dir();

        let mut cmd = af_desk_server::git_env::command_std_without_git_env(bin);
        cmd.args([
            "--port",
            "0",
            "--token-file",
            &token_file.display().to_string(),
            "--lock-home",
            &lock_home.display().to_string(),
            "--data-dir",
            &data_dir.display().to_string(),
            "--migrations-dir",
            &migrations.display().to_string(),
        ])
        .env("PATH", &server_path)
        .env("AFDESK_DISABLE_ROUTINE_SCHEDULER", "1");
        if !with_axe {
            cmd.env("AFDESK_DISABLE_HOST_AXE", "1");
        }
        let mut child = cmd
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn af-desk-server");

        let stdout = child.stdout.take().expect("stdout");
        let stderr = child.stderr.take().expect("stderr");
        let guard = ChildGuard(child);
        let mut reader = BufReader::new(stdout);
        let mut ready_line = String::new();
        reader.read_line(&mut ready_line).expect("read ready line");
        let ready: Value = serde_json::from_str(ready_line.trim()).unwrap_or_else(|err| {
            let mut err_buf = String::new();
            let _ = std::io::Read::read_to_string(&mut BufReader::new(stderr), &mut err_buf);
            panic!("invalid ready line '{ready_line}': {err}; stderr={err_buf}")
        });
        let port = ready["port"].as_u64().expect("bound port") as u16;

        Self {
            root,
            state_dir,
            data_dir,
            adb_log,
            xcrun_log,
            axe_log,
            port,
            _child: guard,
        }
    }

    fn set_mode(&self, mode: &str) {
        fs::write(self.state_dir.join("mode"), mode).unwrap();
    }

    async fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        auth: bool,
    ) -> (StatusCode, Value) {
        let stream = TcpStream::connect(("127.0.0.1", self.port))
            .await
            .expect("connect");
        let (mut sender, connection) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .expect("handshake");
        tokio::spawn(connection);
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{}", self.port))
            .header("content-type", "application/json");
        if auth {
            builder = builder.header("authorization", format!("Bearer {TOKEN}"));
        }
        let payload = body.map_or_else(Bytes::new, |v| v.to_string().into());
        let resp = sender
            .send_request(builder.body(Full::new(payload)).unwrap())
            .await
            .expect("send request");
        let status = resp.status();
        let bytes = resp.into_body().collect().await.unwrap().to_bytes();
        let json = serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({}));
        (status, json)
    }
}

fn write_executable(path: &Path, content: &str) {
    fs::write(path, content).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in bytes {
        crc ^= u32::from(b);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

fn adler32(bytes: &[u8]) -> u32 {
    let mut s1 = 1u32;
    let mut s2 = 0u32;
    for &b in bytes {
        s1 = (s1 + u32::from(b)) % 65521;
        s2 = (s2 + s1) % 65521;
    }
    (s2 << 16) | s1
}

fn push_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(kind);
    out.extend_from_slice(data);
    let mut crc_buf = Vec::with_capacity(4 + data.len());
    crc_buf.extend_from_slice(kind);
    crc_buf.extend_from_slice(data);
    out.extend_from_slice(&crc32(&crc_buf).to_be_bytes());
}

fn encode_rgba_png(width: u32, height: u32, pixels: &[[u8; 4]]) -> Vec<u8> {
    let mut raw = Vec::new();
    for y in 0..height as usize {
        raw.push(0);
        for x in 0..width as usize {
            raw.extend_from_slice(&pixels[y * width as usize + x]);
        }
    }
    let mut zlib = vec![0x78, 0x01];
    zlib.push(1);
    let len = raw.len() as u16;
    zlib.extend_from_slice(&len.to_le_bytes());
    zlib.extend_from_slice(&(!len).to_le_bytes());
    zlib.extend_from_slice(&raw);
    zlib.extend_from_slice(&adler32(&raw).to_be_bytes());

    let mut png = PNG_MAGIC.to_vec();
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&width.to_be_bytes());
    ihdr.extend_from_slice(&height.to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    push_chunk(&mut png, b"IHDR", &ihdr);
    push_chunk(&mut png, b"IDAT", &zlib);
    push_chunk(&mut png, b"IEND", &[]);
    png
}

fn contains_png_file(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else {
        return false;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if path.is_dir() {
            if contains_png_file(&path) {
                return true;
            }
        } else if path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("png"))
        {
            return true;
        }
    }
    false
}

#[tokio::test]
async fn local_mobile_qa_endpoints_enforce_determinism_security_and_honest_ios_status() {
    let fixture = LiveMobileFixture::start();

    let (unauth_status, _) = fixture
        .request(
            Method::GET,
            &format!("/api/qa/mobile/devices/android/{ANDROID_ID}/hierarchy"),
            None,
            false,
        )
        .await;
    assert_eq!(unauth_status, StatusCode::UNAUTHORIZED);

    let (dev_status, devices) = fixture
        .request(Method::GET, "/api/qa/mobile/devices", None, true)
        .await;
    assert_eq!(dev_status, StatusCode::OK);
    let list = devices["devices"].as_array().expect("devices array");
    let ios_dev = list
        .iter()
        .find(|d| d["platform"] == "ios")
        .expect("ios device");
    let expect_ios_touch = cfg!(target_os = "macos");
    assert_eq!(ios_dev["canTouch"], expect_ios_touch);
    if expect_ios_touch {
        assert!(ios_dev.get("touchBlockedReason").is_none());
    } else {
        assert!(
            ios_dev["touchBlockedReason"]
                .as_str()
                .is_some_and(|s| s.contains("터치"))
        );
    }

    let (hier_status, hier) = fixture
        .request(
            Method::GET,
            &format!("/api/qa/mobile/devices/android/{ANDROID_ID}/hierarchy"),
            None,
            true,
        )
        .await;
    assert_eq!(hier_status, StatusCode::OK);
    assert_eq!(hier["nodeCount"], 5);
    assert_eq!(hier["isAfRunDone"], false);
    assert!(!hier.to_string().contains("secret-pw-123"));
    assert!(hier.to_string().contains("[REDACTED]"));

    let (dis_status, dis) = fixture
        .request(
            Method::POST,
            &format!("/api/qa/mobile/devices/android/{ANDROID_ID}/element-action"),
            Some(json!({"action": "tap", "resourceId": "com.example.shop:id/disabled_btn"})),
            true,
        )
        .await;
    assert_eq!(dis_status, StatusCode::CONFLICT);
    assert_eq!(dis["error"]["code"], "element_disabled");

    let (amb_status, amb) = fixture
        .request(
            Method::POST,
            &format!("/api/qa/mobile/devices/android/{ANDROID_ID}/element-action"),
            Some(json!({"action": "tap", "text": "Duplicate"})),
            true,
        )
        .await;
    assert_eq!(amb_status, StatusCode::CONFLICT);
    assert_eq!(amb["error"]["code"], "ambiguous_selector");

    let (miss_status, miss) = fixture
        .request(
            Method::POST,
            &format!("/api/qa/mobile/devices/android/{ANDROID_ID}/element-action"),
            Some(json!({"action": "tap", "text": "NonExistent"})),
            true,
        )
        .await;
    assert_eq!(miss_status, StatusCode::NOT_FOUND);
    assert_eq!(miss["error"]["code"], "element_not_found");

    let (tap_status, tap_body) = fixture
        .request(
            Method::POST,
            &format!("/api/qa/mobile/devices/android/{ANDROID_ID}/element-action"),
            Some(json!({"action": "tap", "resourceId": "com.example.shop:id/dup_2"})),
            true,
        )
        .await;
    assert_eq!(tap_status, StatusCode::OK);
    assert_eq!(tap_body["tapped"], json!({"x": 310, "y": 280}));
    assert_eq!(tap_body["isAfRunDone"], false);

    let (input_status, input_body) = fixture
        .request(
            Method::POST,
            &format!("/api/qa/mobile/devices/android/{ANDROID_ID}/element-action"),
            Some(json!({
                "action": "input",
                "selector": {"resourceId": "com.example.shop:id/search"},
                "text": "apple"
            })),
            true,
        )
        .await;
    assert_eq!(input_status, StatusCode::OK);
    assert_eq!(input_body["action"], "input");
    assert!(!input_body.to_string().contains("apple"));

    let (bad_pkg_status, _) = fixture
        .request(
            Method::POST,
            &format!("/api/qa/mobile/devices/android/{ANDROID_ID}/element-action"),
            Some(json!({"action": "launch_app", "package": "com.example;rm -rf /"})),
            true,
        )
        .await;
    assert_eq!(bad_pkg_status, StatusCode::BAD_REQUEST);

    let (launch_status, launch_body) = fixture
        .request(
            Method::POST,
            &format!("/api/qa/mobile/devices/android/{ANDROID_ID}/element-action"),
            Some(json!({
                "action": "launch_app",
                "package": "com.example.shop",
                "activity": "com.example.Main$Inner"
            })),
            true,
        )
        .await;
    assert_eq!(launch_status, StatusCode::OK);
    assert_eq!(launch_body["action"], "launch_app");
    assert_eq!(launch_body["isAfRunDone"], false);

    let (broken_launch_status, _) = fixture
        .request(
            Method::POST,
            &format!("/api/qa/mobile/devices/android/{ANDROID_ID}/element-action"),
            Some(json!({
                "action": "launch_app",
                "package": "com.example.shop",
                "activity": ".BrokenActivity"
            })),
            true,
        )
        .await;
    assert_eq!(broken_launch_status, StatusCode::BAD_GATEWAY);

    let (no_base_status, no_base) = fixture
        .request(
            Method::POST,
            &format!("/api/qa/mobile/devices/android/{ANDROID_ID}/compare"),
            Some(json!({})),
            true,
        )
        .await;
    assert_eq!(no_base_status, StatusCode::NOT_FOUND);
    assert_eq!(no_base["error"]["code"], "baseline_not_found");

    let (base_status, base_body) = fixture
        .request(
            Method::POST,
            &format!("/api/qa/mobile/devices/android/{ANDROID_ID}/baseline"),
            Some(json!({})),
            true,
        )
        .await;
    assert_eq!(base_status, StatusCode::OK);
    assert_eq!(base_body["nodeCount"], 5);
    assert_eq!(base_body["isAfRunDone"], false);
    assert!(!contains_png_file(&fixture.data_dir));

    fixture.set_mode("changed");
    let (cmp_status, cmp_body) = fixture
        .request(
            Method::POST,
            &format!("/api/qa/mobile/devices/android/{ANDROID_ID}/compare"),
            Some(json!({})),
            true,
        )
        .await;
    assert_eq!(cmp_status, StatusCode::OK);
    assert_eq!(cmp_body["changedPixels"], 1);
    assert_eq!(cmp_body["totalPixels"], 4);
    assert!((cmp_body["pixelChangeRatio"].as_f64().unwrap() - 0.25).abs() < 1e-9);
    assert_eq!(cmp_body["addedCount"], 1);
    assert_eq!(cmp_body["removedCount"], 4);
    assert_eq!(cmp_body["isAfRunDone"], false);
    assert!(cmp_body.get("verdict").is_none());
    assert!(cmp_body.get("passed").is_none());

    fixture.set_mode("wait_flip");
    let (wait_status, wait_body) = fixture
        .request(
            Method::POST,
            &format!("/api/qa/mobile/devices/android/{ANDROID_ID}/element-action"),
            Some(json!({
                "action": "wait",
                "text": "Result Ready",
                "timeoutMs": 2000,
                "pollIntervalMs": 50
            })),
            true,
        )
        .await;
    assert_eq!(wait_status, StatusCode::OK);
    assert_eq!(wait_body["attempts"], 2);

    fixture.set_mode("base");
    let (scroll_status, scroll_body) = fixture
        .request(
            Method::POST,
            &format!("/api/qa/mobile/devices/android/{ANDROID_ID}/element-action"),
            Some(json!({
                "action": "scroll",
                "text": "Result Ready",
                "direction": "down",
                "maxSwipes": 2
            })),
            true,
        )
        .await;
    assert_eq!(scroll_status, StatusCode::OK);
    assert_eq!(scroll_body["swipes"], 1);

    let (fs_status, fs_body) = fixture
        .request(
            Method::GET,
            &format!("/api/qa/mobile/devices/android/{ANDROID_ID}/framestats/com.example.shop"),
            None,
            true,
        )
        .await;
    assert_eq!(fs_status, StatusCode::OK);
    assert_eq!(fs_body["hasFrames"], true);
    assert_eq!(fs_body["status"], "collected");
    assert_eq!(fs_body["totalFrames"], 3);
    assert_eq!(fs_body["jankyFrames"], 1);
    assert!((fs_body["maxMs"].as_f64().unwrap() - 22.0).abs() < 1e-6);
    assert_eq!(fs_body["isAfRunDone"], false);

    let (fs_query_status, fs_query_body) = fixture
        .request(
            Method::GET,
            &format!(
                "/api/qa/mobile/devices/android/{ANDROID_ID}/framestats?package=com.example.shop"
            ),
            None,
            true,
        )
        .await;
    assert_eq!(fs_query_status, StatusCode::OK);
    assert_eq!(fs_query_body["totalFrames"], 3);

    let (fs_query_bad_status, _) = fixture
        .request(
            Method::GET,
            &format!("/api/qa/mobile/devices/android/{ANDROID_ID}/framestats?package=com.bad;id"),
            None,
            true,
        )
        .await;
    assert_eq!(fs_query_bad_status, StatusCode::BAD_REQUEST);

    let (fs_post_status, fs_post_body) = fixture
        .request(
            Method::POST,
            &format!("/api/qa/mobile/devices/android/{ANDROID_ID}/framestats"),
            Some(json!({"package": "com.example.shop"})),
            true,
        )
        .await;
    assert_eq!(fs_post_status, StatusCode::OK);
    assert_eq!(fs_post_body["totalFrames"], 3);

    let (fs_bad_status, _) = fixture
        .request(
            Method::POST,
            &format!("/api/qa/mobile/devices/android/{ANDROID_ID}/framestats"),
            Some(json!({"package": "com.example;id"})),
            true,
        )
        .await;
    assert_eq!(fs_bad_status, StatusCode::BAD_REQUEST);

    let (ios_launch_status, ios_launch) = fixture
        .request(
            Method::POST,
            &format!("/api/qa/mobile/devices/ios/{IOS_UDID}/launch"),
            Some(json!({"bundleId": "com.example.desk-app"})),
            true,
        )
        .await;
    assert_eq!(ios_launch_status, StatusCode::OK);
    assert_eq!(ios_launch["canTouch"], cfg!(target_os = "macos"));
    assert_eq!(ios_launch["isAfRunDone"], false);

    let (ios_bad_bundle, _) = fixture
        .request(
            Method::POST,
            &format!("/api/qa/mobile/devices/ios/{IOS_UDID}/launch"),
            Some(json!({"bundleId": "com.bad;whoami"})),
            true,
        )
        .await;
    assert_eq!(ios_bad_bundle, StatusCode::BAD_REQUEST);

    let (ios_input_status, ios_input) = fixture
        .request(
            Method::POST,
            &format!("/api/qa/mobile/devices/ios/{IOS_UDID}/input"),
            Some(json!({"kind": "tap", "x": 300.0, "y": 600.0})),
            true,
        )
        .await;
    if cfg!(target_os = "macos") {
        assert_eq!(ios_input_status, StatusCode::OK);
        assert_eq!(ios_input["ok"], true);
        assert_eq!(ios_input["isAfRunDone"], false);

        let (ios_text_status, ios_text) = fixture
            .request(
                Method::POST,
                &format!("/api/qa/mobile/devices/ios/{IOS_UDID}/input"),
                Some(json!({"kind": "text", "text": "-hello 123"})),
                true,
            )
            .await;
        assert_eq!(ios_text_status, StatusCode::OK);
        assert_eq!(ios_text["ok"], true);

        let (ios_non_ascii_status, _) = fixture
            .request(
                Method::POST,
                &format!("/api/qa/mobile/devices/ios/{IOS_UDID}/input"),
                Some(json!({"kind": "text", "text": "안녕"})),
                true,
            )
            .await;
        assert_eq!(ios_non_ascii_status, StatusCode::BAD_REQUEST);
    } else {
        assert_eq!(ios_input_status, StatusCode::NOT_IMPLEMENTED);
        assert_eq!(ios_input["error"]["code"], "capability_unavailable");
        assert_eq!(ios_input["error"]["capability"], "qa.ios_simulator_input");
        assert_eq!(ios_input["error"]["reason"], "unsupported_platform");
    }

    let (snap_status, snap) = fixture
        .request(Method::GET, "/api/snapshot", None, true)
        .await;
    assert_eq!(snap_status, StatusCode::OK);
    assert_eq!(snap["capabilities"]["schema"], 1);
    assert_eq!(
        snap["capabilities"]["items"]["qa.ios_simulator_advanced"],
        json!({ "state": "unavailable", "reason": "unsupported_platform" })
    );

    let ios_base = format!("/api/qa/mobile/devices/ios/{IOS_UDID}");
    for (method, suffix, body) in [
        (Method::GET, "hierarchy", None),
        (
            Method::POST,
            "element-action",
            Some(json!({"action": "tap", "text": "Login"})),
        ),
        (Method::POST, "baseline", Some(json!({}))),
        (Method::POST, "compare", Some(json!({}))),
        (Method::GET, "framestats?package=com.example.shop", None),
        (Method::GET, "framestats/com.example.shop", None),
        (
            Method::POST,
            "framestats",
            Some(json!({"package": "com.example.shop"})),
        ),
    ] {
        let path = format!("{ios_base}/{suffix}");
        let (status, resp) = fixture.request(method, &path, body, true).await;
        assert_eq!(
            status,
            StatusCode::NOT_IMPLEMENTED,
            "unexpected status for {path}"
        );
        assert_eq!(resp["error"]["code"], "capability_unavailable");
        assert_eq!(resp["error"]["capability"], "qa.ios_simulator_advanced");
        assert_eq!(resp["error"]["reason"], "unsupported_platform");
        if suffix == "element-action" {
            assert!(
                resp["error"]["message"]
                    .as_str()
                    .is_some_and(|m| m.contains("터치"))
            );
        }
    }

    let (ios_fs_missing_status, _) = fixture
        .request(Method::GET, &format!("{ios_base}/framestats"), None, true)
        .await;
    assert_eq!(ios_fs_missing_status, StatusCode::BAD_REQUEST);

    let adb_log = fs::read_to_string(&fixture.adb_log).unwrap();
    assert!(adb_log.contains(&format!("-s {ANDROID_ID} shell input tap 310 280")));
    assert!(adb_log.contains(&format!(
        "-s {ANDROID_ID} shell am start -n 'com.example.shop/com.example.Main$Inner'"
    )));
    assert!(adb_log.contains(&format!(
        "-s {ANDROID_ID} shell input swipe 360 960 360 320 300"
    )));
    assert!(adb_log.contains(&format!(
        "-s {ANDROID_ID} shell dumpsys gfxinfo 'com.example.shop' framestats"
    )));
    assert!(!adb_log.contains("rm -rf"));

    let xcrun_log = fs::read_to_string(&fixture.xcrun_log).unwrap();
    assert!(xcrun_log.contains(&format!("simctl launch {IOS_UDID} com.example.desk-app")));
    assert!(!xcrun_log.contains("whoami"));

    if cfg!(target_os = "macos") {
        let axe_log = fs::read_to_string(&fixture.axe_log).unwrap();
        assert!(
            axe_log.contains(&format!("ARGS:tap -x 100 -y 200 --udid {IOS_UDID}")),
            "unexpected axe log: {axe_log}"
        );
        assert!(
            axe_log.contains(&format!(
                "ARGS:type --stdin --udid {IOS_UDID}|STDIN:-hello 123"
            )),
            "unexpected axe log: {axe_log}"
        );
    }
}

#[tokio::test]
async fn ios_input_fails_closed_when_axe_tooling_is_missing() {
    let fixture = LiveMobileFixture::start_with_options(false);
    let (dev_status, devices) = fixture
        .request(Method::GET, "/api/qa/mobile/devices", None, true)
        .await;
    assert_eq!(dev_status, StatusCode::OK);
    let list = devices["devices"].as_array().expect("devices array");
    let ios_dev = list
        .iter()
        .find(|d| d["platform"] == "ios")
        .expect("ios device");
    assert_eq!(ios_dev["canTouch"], false);
    assert!(
        ios_dev["touchBlockedReason"]
            .as_str()
            .is_some_and(|s| s.contains("터치"))
    );

    let (input_status, input_body) = fixture
        .request(
            Method::POST,
            &format!("/api/qa/mobile/devices/ios/{IOS_UDID}/input"),
            Some(json!({"kind": "tap", "x": 100.0, "y": 200.0})),
            true,
        )
        .await;
    if cfg!(target_os = "macos") {
        assert_eq!(input_status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(input_body["error"]["reason"], "missing_dependency");
    } else {
        assert_eq!(input_status, StatusCode::NOT_IMPLEMENTED);
        assert_eq!(input_body["error"]["reason"], "unsupported_platform");
    }
    assert_eq!(input_body["error"]["code"], "capability_unavailable");
    assert_eq!(input_body["error"]["capability"], "qa.ios_simulator_input");
}
