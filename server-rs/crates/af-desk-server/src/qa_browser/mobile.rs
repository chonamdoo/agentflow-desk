use std::collections::HashSet;
use std::env;
use std::path::PathBuf;
use std::process::Stdio;
use std::time::Duration;

use serde_json::{Value, json};
use tokio::process::Command;
use uuid::Uuid;

use super::policy::PNG_MAGIC;
use super::process::PrivateDirectory;
use super::{QaError, QaResult};

const COMMAND_TIMEOUT: Duration = Duration::from_secs(15);
const MAX_INPUT_TEXT_BYTES: usize = 4096;

#[derive(Clone, Copy, Eq, PartialEq)]
pub(crate) enum Platform {
    Android,
    Ios,
}

impl Platform {
    pub fn parse(platform: &str) -> QaResult<Self> {
        match platform {
            "android" => Ok(Self::Android),
            "ios" => Ok(Self::Ios),
            _ => Err(QaError::invalid("Unknown mobile platform")),
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Android => "android",
            Self::Ios => "ios",
        }
    }
}

struct Device {
    platform: Platform,
    id: String,
    name: String,
    state: String,
    can_touch: bool,
}

impl Device {
    fn json(&self) -> Value {
        json!({
            "platform": self.platform.name(), "deviceId": self.id, "name": self.name,
            "state": self.state, "canTouch": self.can_touch,
        })
    }
}

pub(crate) async fn devices() -> Value {
    let (android, ios) = tokio::join!(android_devices(), ios_devices());
    let mut all: Vec<Device> = android.into_iter().chain(ios).collect();
    sort_devices(&mut all);
    json!({"devices": all.iter().map(Device::json).collect::<Vec<_>>()})
}

fn is_running_state(state: &str) -> bool {
    matches!(
        state.trim().to_ascii_lowercase().as_str(),
        "device" | "booted" | "ready"
    )
}

fn sort_devices(devices: &mut [Device]) {
    devices.sort_by_key(|device| !is_running_state(&device.state));
}

async fn android_devices() -> Vec<Device> {
    let (adb, avds) = tokio::join!(
        tool("adb", &["devices", "-l"]),
        tool("emulator", &["-list-avds"]),
    );
    let mut devices = adb.map_or_else(
        |_| Vec::new(),
        |bytes| parse_adb(&String::from_utf8_lossy(&bytes)),
    );
    let avds = avds.map_or_else(
        |_| Vec::new(),
        |bytes| parse_avds(&String::from_utf8_lossy(&bytes)),
    );
    let names = futures_util::future::join_all(devices.iter().map(avd_name)).await;
    let mut running = HashSet::new();
    for (device, name) in devices.iter_mut().zip(names) {
        if let Some(name) = name {
            running.insert(name.clone());
            device.name = name;
        }
    }
    devices.extend(
        avds.into_iter()
            .filter(|name| !running.contains(name))
            .map(|name| Device {
                platform: Platform::Android,
                id: format!("avd:{name}"),
                name,
                state: "stopped".into(),
                can_touch: false,
            }),
    );
    devices
}

async fn avd_name(device: &Device) -> Option<String> {
    if !device.can_touch || !device.id.starts_with("emulator-") {
        return None;
    }
    let output = tool("adb", &["-s", &device.id, "emu", "avd", "name"])
        .await
        .ok()?;
    let text = std::str::from_utf8(&output).ok()?;
    let (name, status) = text.trim().split_once('\n')?;
    (status.trim() == "OK" && valid_id(name.trim())).then(|| name.trim().to_owned())
}

async fn ios_devices() -> Vec<Device> {
    tool("xcrun", &["simctl", "list", "devices", "-j"])
        .await
        .map_or_else(|_| Vec::new(), |bytes| parse_simctl(&bytes))
}

fn parse_adb(raw: &str) -> Vec<Device> {
    raw.lines()
        .skip_while(|line| !line.starts_with("List of devices attached"))
        .skip(1)
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let id = parts.next().filter(|id| valid_id(id))?;
            let state = parts.next()?;
            let name = parts
                .find_map(|part| part.strip_prefix("model:"))
                .unwrap_or(id)
                .replace('_', " ");
            Some(Device {
                platform: Platform::Android,
                id: id.into(),
                name,
                state: state.into(),
                can_touch: state == "device",
            })
        })
        .collect()
}

fn parse_avds(raw: &str) -> Vec<String> {
    raw.lines()
        .map(str::trim)
        .filter(|name| valid_id(name))
        .map(str::to_owned)
        .collect()
}

fn parse_simctl(raw: &[u8]) -> Vec<Device> {
    let Some(runtimes) = serde_json::from_slice::<Value>(raw)
        .ok()
        .and_then(|value| value["devices"].as_object().cloned())
    else {
        return Vec::new();
    };
    runtimes
        .iter()
        .filter(|(runtime, _)| runtime.starts_with("com.apple.CoreSimulator.SimRuntime.iOS-"))
        .filter_map(|(_, devices)| devices.as_array())
        .flatten()
        .filter_map(|device| {
            if device["isAvailable"].as_bool() == Some(false) {
                return None;
            }
            let id = device["udid"]
                .as_str()
                .filter(|id| Uuid::parse_str(id).is_ok())?;
            Some(Device {
                platform: Platform::Ios,
                id: id.into(),
                name: device["name"].as_str()?.into(),
                state: device["state"].as_str()?.into(),
                can_touch: false,
            })
        })
        .collect()
}

pub(crate) async fn screenshot(platform: Platform, id: &str) -> QaResult<Vec<u8>> {
    check_id(platform, id)?;
    let png = match platform {
        Platform::Android => tool("adb", &["-s", id, "exec-out", "screencap", "-p"]).await?,
        Platform::Ios => ios_screenshot(id).await?,
    };
    if !png.starts_with(PNG_MAGIC) {
        return Err(QaError::browser("Device returned an invalid PNG"));
    }
    Ok(png)
}

async fn ios_screenshot(id: &str) -> QaResult<Vec<u8>> {
    let dir = PrivateDirectory::create(
        std::env::temp_dir().join(format!("qa-mobile-{}", Uuid::new_v4())),
    )
    .map_err(|_| QaError::browser("Could not create mobile screenshot directory"))?;
    let path = dir.path().join("screenshot.png");
    let argument = path
        .to_str()
        .ok_or_else(|| QaError::browser("Invalid mobile screenshot path"))?;
    tool(
        "xcrun",
        &["simctl", "io", id, "screenshot", "--type=png", argument],
    )
    .await?;
    tokio::fs::read(path)
        .await
        .map_err(|_| QaError::browser("Could not read simulator screenshot"))
}

pub(super) async fn tap(id: &str, x: f64, y: f64) -> QaResult<()> {
    let x = coordinate(x)?.to_string();
    let y = coordinate(y)?.to_string();
    tool("adb", &["-s", id, "shell", "input", "tap", &x, &y]).await?;
    Ok(())
}

pub(super) async fn text(id: &str, text: &str) -> QaResult<()> {
    let command = text_command(text)?;
    tool("adb", &["-s", id, "shell", &command]).await?;
    Ok(())
}

fn text_command(text: &str) -> QaResult<String> {
    if text.is_empty()
        || text.len() > MAX_INPUT_TEXT_BYTES
        || !text.bytes().all(|byte| (b' '..=b'~').contains(&byte))
    {
        return Err(QaError::invalid(
            "Android input text requires 1 to 4096 printable ASCII bytes",
        ));
    }
    let mut command = String::new();
    let mut remaining = text;
    while let Some(index) = remaining.find("%s") {
        let (chunk, rest) = remaining.split_at(index + 1);
        append_text_command(&mut command, chunk);
        command.push_str(" && ");
        remaining = rest;
    }
    append_text_command(&mut command, remaining);
    Ok(command)
}

fn append_text_command(command: &mut String, text: &str) {
    command.push_str("input text '");
    command.push_str(&text.replace('\'', "'\\''"));
    command.push('\'');
}

#[derive(Debug, Clone, Copy, Eq, PartialEq)]
enum BootTarget<'a> {
    AndroidAvd(&'a str),
    IosSimulator(&'a str),
}

pub(crate) async fn boot(platform: Platform, id: &str) -> QaResult<()> {
    match parse_boot_target(platform, id)? {
        BootTarget::AndroidAvd(avd) => boot_android_avd(avd).await,
        BootTarget::IosSimulator(udid) => boot_ios_simulator(udid).await,
    }
}

fn parse_boot_target(platform: Platform, id: &str) -> QaResult<BootTarget<'_>> {
    match platform {
        Platform::Android => {
            let avd = id
                .strip_prefix("avd:")
                .filter(|name| valid_avd_name(name))
                .ok_or_else(|| QaError::invalid("Invalid Android AVD device ID"))?;
            Ok(BootTarget::AndroidAvd(avd))
        }
        Platform::Ios => {
            check_id(Platform::Ios, id)?;
            Ok(BootTarget::IosSimulator(id))
        }
    }
}

fn valid_avd_name(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 128
        && name
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphanumeric)
        && name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte))
}

async fn boot_ios_simulator(udid: &str) -> QaResult<()> {
    let output = tool_output("xcrun", &["simctl", "boot", udid]).await?;
    if output.status.success()
        || String::from_utf8_lossy(&output.stderr)
            .contains("Unable to boot device in current state: Booted")
    {
        return Ok(());
    }
    Err(QaError::browser("Could not boot iOS simulator"))
}

async fn boot_android_avd(avd: &str) -> QaResult<()> {
    let executable = tool_path("emulator");
    let mut cmd = Command::new(executable);
    crate::publish_credential::strip_publish_credential_env(&mut cmd);
    cmd.args(["-avd", avd])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(false);
    #[cfg(unix)]
    cmd.process_group(0);
    let _child = cmd.spawn().map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            QaError::unavailable("Mobile device tooling is unavailable")
        } else {
            QaError::browser("Could not launch Android emulator")
        }
    })?;
    Ok(())
}

pub(crate) fn check_id(platform: Platform, id: &str) -> QaResult<()> {
    if platform == Platform::Android && id.starts_with("avd:") {
        return Err(QaError::unavailable(
            "Android virtual device is not running",
        ));
    }
    let valid = match platform {
        Platform::Android => valid_id(id),
        Platform::Ios => Uuid::parse_str(id)
            .is_ok_and(|parsed| parsed.hyphenated().to_string().eq_ignore_ascii_case(id)),
    };
    if !valid {
        return Err(QaError::invalid("Invalid mobile device ID"));
    }
    Ok(())
}

fn valid_id(id: &str) -> bool {
    id.len() <= 128
        && id.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && id
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || b"-_.:[]".contains(&byte))
}

fn coordinate(value: f64) -> QaResult<i32> {
    if !(0.0..=f64::from(i32::MAX)).contains(&value) {
        return Err(QaError::invalid("Invalid tap coordinates"));
    }
    Ok(value.round() as i32)
}

async fn tool_output(program: &str, args: &[&str]) -> QaResult<std::process::Output> {
    let executable = tool_path(program);
    let mut cmd = Command::new(executable);
    crate::publish_credential::strip_publish_credential_env(&mut cmd);
    tokio::time::timeout(
        COMMAND_TIMEOUT,
        cmd.args(args)
            .stdin(Stdio::null())
            .kill_on_drop(true)
            .output(),
    )
    .await
    .map_err(|_| QaError::timeout("Mobile device command timed out"))?
    .map_err(|err| {
        if err.kind() == std::io::ErrorKind::NotFound {
            QaError::unavailable("Mobile device tooling is unavailable")
        } else {
            QaError::browser("Could not run mobile device command")
        }
    })
}

async fn tool(program: &str, args: &[&str]) -> QaResult<Vec<u8>> {
    let output = tool_output(program, args).await?;
    if !output.status.success() {
        return Err(QaError::browser("Mobile device command failed"));
    }
    Ok(output.stdout)
}

fn tool_path(program: &str) -> PathBuf {
    let on_path = env::var_os("PATH").and_then(|path| {
        env::split_paths(&path)
            .filter(|dir| dir.is_absolute())
            .map(|dir| dir.join(program))
            .find(|path| path.is_file())
    });
    let sdk_tool = match program {
        "adb" => "platform-tools/adb",
        "emulator" => "emulator/emulator",
        _ => return on_path.unwrap_or_else(|| PathBuf::from(program)),
    };
    on_path
        .or_else(|| {
            let configured = ["ANDROID_HOME", "ANDROID_SDK_ROOT"]
                .into_iter()
                .filter_map(env::var_os)
                .map(PathBuf::from);
            let defaults = env::home_dir()
                .into_iter()
                .flat_map(|home| [home.join("Library/Android/sdk"), home.join("Android/Sdk")]);
            configured
                .chain(defaults)
                .filter(|dir| dir.is_absolute())
                .map(|dir| dir.join(sdk_tool))
                .find(|path| path.is_file())
        })
        .unwrap_or_else(|| PathBuf::from(program))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adb_devices_include_state_and_touch_capability() {
        let devices = parse_adb(
            "* daemon started successfully\nList of devices attached\nemulator-5554 device product:test model:Pixel_8\nusb-1 offline\nusb-2 unauthorized\n",
        );
        assert_eq!(
            devices.iter().map(Device::json).collect::<Vec<_>>(),
            [
                json!({"platform": "android", "deviceId": "emulator-5554", "name": "Pixel 8", "state": "device", "canTouch": true}),
                json!({"platform": "android", "deviceId": "usb-1", "name": "usb-1", "state": "offline", "canTouch": false}),
                json!({"platform": "android", "deviceId": "usb-2", "name": "usb-2", "state": "unauthorized", "canTouch": false}),
            ]
        );
        assert_eq!(
            parse_avds("Pixel_API_35\n\nTablet\ninvalid name\n"),
            ["Pixel_API_35", "Tablet"]
        );
    }

    #[test]
    fn simctl_only_lists_available_ios_simulators() {
        let input = json!({"devices": {
            "com.apple.CoreSimulator.SimRuntime.iOS-18-0": [
                {"udid": "8010C576-41B5-4C64-BA6C-8D3CE304109B", "name": "Phone", "state": "Booted", "isAvailable": true},
                {"udid": "7224A642-4489-4042-9E66-212682FBA799", "name": "Old", "state": "Shutdown", "isAvailable": false},
            ],
            "com.apple.CoreSimulator.SimRuntime.tvOS-18-0": [
                {"udid": "AD11C77F-0104-49B6-8A29-FA9B025D5AB7", "name": "TV", "state": "Shutdown"}
            ],
        }});
        let devices = parse_simctl(&serde_json::to_vec(&input).unwrap());
        assert_eq!(
            devices.iter().map(Device::json).collect::<Vec<_>>(),
            [
                json!({"platform": "ios", "deviceId": "8010C576-41B5-4C64-BA6C-8D3CE304109B", "name": "Phone", "state": "Booted", "canTouch": false})
            ]
        );
    }

    #[test]
    fn mobile_arguments_reject_flags_metacharacters_and_invalid_coordinates() {
        for id in ["-e", "id;command", "../device", "device name"] {
            assert!(check_id(Platform::Android, id).is_err());
        }
        assert!(check_id(Platform::Android, "127.0.0.1:5555").is_ok());
        assert!(coordinate(-1.0).is_err());
        assert!(coordinate(f64::NAN).is_err());
        assert_eq!(coordinate(3.6).unwrap(), 4);
    }

    #[test]
    fn android_text_quotes_shell_characters_and_preserves_literal_percent_s() {
        assert_eq!(
            text_command("a';$(cmd) %s%s").unwrap(),
            "input text 'a'\\'';$(cmd) %' && input text 's%' && input text 's'"
        );
        assert!(text_command("line\nbreak").is_err());
        assert!(text_command(&"a".repeat(MAX_INPUT_TEXT_BYTES + 1)).is_err());
    }

    #[test]
    fn running_and_booted_devices_sort_before_stopped_devices() {
        let mut devices = vec![
            Device {
                platform: Platform::Android,
                id: "avd:Medium_Phone".into(),
                name: "Medium_Phone".into(),
                state: "stopped".into(),
                can_touch: false,
            },
            Device {
                platform: Platform::Ios,
                id: "7224A642-4489-4042-9E66-212682FBA799".into(),
                name: "Shutdown Sim".into(),
                state: "Shutdown".into(),
                can_touch: false,
            },
            Device {
                platform: Platform::Android,
                id: "emulator-5554".into(),
                name: "Pixel 8".into(),
                state: "device".into(),
                can_touch: true,
            },
            Device {
                platform: Platform::Ios,
                id: "8010C576-41B5-4C64-BA6C-8D3CE304109B".into(),
                name: "iPhone 18 Pro".into(),
                state: "Booted".into(),
                can_touch: false,
            },
        ];
        sort_devices(&mut devices);
        let ids: Vec<&str> = devices.iter().map(|d| d.id.as_str()).collect();
        assert_eq!(
            ids,
            [
                "emulator-5554",
                "8010C576-41B5-4C64-BA6C-8D3CE304109B",
                "avd:Medium_Phone",
                "7224A642-4489-4042-9E66-212682FBA799",
            ]
        );
    }

    #[test]
    fn boot_target_validation_accepts_safe_ids_and_rejects_malformed_inputs() {
        assert_eq!(
            parse_boot_target(Platform::Android, "avd:Pixel_API_35.1").unwrap(),
            BootTarget::AndroidAvd("Pixel_API_35.1")
        );
        assert_eq!(
            parse_boot_target(Platform::Ios, "8010C576-41B5-4C64-BA6C-8D3CE304109B").unwrap(),
            BootTarget::IosSimulator("8010C576-41B5-4C64-BA6C-8D3CE304109B")
        );
        for bad_android in [
            "emulator-5554",
            "avd:",
            "avd:-flag",
            "avd:../escape",
            "avd:a;id",
            "avd:a b",
            "avd:foo:bar",
        ] {
            let err = parse_boot_target(Platform::Android, bad_android).unwrap_err();
            assert_eq!(err.status, hyper::StatusCode::BAD_REQUEST);
        }
        for bad_ios in [
            "not-a-uuid",
            "-e",
            "8010C57641B54C64BA6C8D3CE304109B",
            "../8010C576-41B5-4C64-BA6C-8D3CE304109B",
        ] {
            let err = parse_boot_target(Platform::Ios, bad_ios).unwrap_err();
            assert_eq!(err.status, hyper::StatusCode::BAD_REQUEST);
        }
    }
}
