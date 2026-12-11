use super::process::{OwnedChild, checked, output, redact};
use super::{Result, fixture_server::Server};
use std::env;
use std::fs::File;
use std::io::{ErrorKind, Read};
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use tokio::time::{sleep, timeout};

const APP: &str = "com.agentflow.mobile";

fn instrument(uri: &str) -> String {
    let quoted = uri.replace('\'', "'\\''");
    format!(
        "am instrument -w -r -e class {APP}.e2e.McpReadOnlyRealServerE2eTest -e afdesk_pair_uri '{quoted}' {APP}.test/androidx.test.runner.AndroidJUnitRunner"
    )
}

async fn console_serial(listener: UnixListener, child: &mut OwnedChild) -> Result<String> {
    listener.set_nonblocking(true)?;
    loop {
        if let Some(status) = child.status()? {
            return Err(format!("emulator exited before reporting its port ({status})").into());
        }
        match listener.accept() {
            Ok((mut stream, _)) => {
                stream.set_nonblocking(false)?;
                stream.set_read_timeout(Some(Duration::from_secs(2)))?;
                let mut port = String::new();
                stream.read_to_string(&mut port)?;
                return Ok(format!("emulator-{}", port.trim().parse::<u16>()?));
            }
            Err(e) if e.kind() == ErrorKind::WouldBlock => sleep(Duration::from_millis(100)).await,
            Err(e) => return Err(e.into()),
        }
    }
}

pub(super) struct Emulator {
    child: OwnedChild,
    adb: PathBuf,
    serial: String,
    avd: String,
}

pub(super) async fn shutdown(owned: &mut Option<Emulator>) {
    if let Some(emu) = owned {
        let graceful = async {
            let cmd = |args: &[&str]| {
                let mut cmd = Command::new(&emu.adb);
                cmd.args(["-s", &emu.serial, "emu"]).args(args);
                cmd
            };
            let name = checked(&mut cmd(&["avd", "name"])).await?;
            if name.lines().next() == Some(&emu.avd) && emu.child.status()?.is_none() {
                checked(&mut cmd(&["kill"])).await?;
                while emu.child.status()?.is_none() {
                    sleep(Duration::from_millis(100)).await;
                }
            }
            Ok::<_, Box<dyn std::error::Error>>(())
        };
        let _ = timeout(Duration::from_secs(30), graceful).await;
        drop(owned.take());
        println!("[mobile-ui-e2e] Android emulator stopped");
    }
}

pub(super) async fn run(
    server: &Server,
    repo: &Path,
    avd: &str,
    root: &Path,
    owned: &mut Option<Emulator>,
) -> Result<()> {
    let sdk = env::var_os("ANDROID_HOME")
        .map(PathBuf::from)
        .or_else(|| env::var_os("HOME").map(|v| PathBuf::from(v).join("Library/Android/sdk")))
        .ok_or("missing Android SDK")?;
    let android = repo.join("mobile/android");
    let adb = sdk.join("platform-tools/adb");
    println!("[mobile-ui-e2e] Building Android debug and test APKs");
    checked(
        Command::new("./gradlew")
            .args([":app:assembleDebug", ":app:assembleDebugAndroidTest"])
            .current_dir(&android)
            .env("ANDROID_HOME", &sdk)
            .env("ANDROID_SDK_ROOT", &sdk),
    )
    .await?;
    let devices = checked(Command::new(&adb).arg("devices")).await?;
    let mut serial = env::var("ANDROID_SERIAL").ok();
    if !devices.lines().any(|line| line.ends_with("\tdevice")) {
        let socket = root.join("console");
        let listener = UnixListener::bind(&socket)?;
        println!("[mobile-ui-e2e] Booting AVD {avd}");
        let log = File::create(root.join("emulator.log"))?;
        let mut child = OwnedChild::start(
            Command::new(sdk.join("emulator/emulator"))
                .args([
                    "-avd",
                    avd,
                    "-report-console",
                    &format!("unix:{}", socket.display()),
                    "-no-audio",
                    "-no-snapshot-save",
                    "-no-boot-anim",
                ])
                .env("ANDROID_HOME", &sdk)
                .env("ANDROID_SDK_ROOT", &sdk)
                .stdout(log.try_clone()?)
                .stderr(log),
        )?;
        let id = timeout(
            Duration::from_secs(60),
            console_serial(listener, &mut child),
        )
        .await??;
        *owned = Some(Emulator {
            child,
            adb: adb.clone(),
            serial: id.clone(),
            avd: avd.into(),
        });
        serial = Some(id);
    }
    let device = || {
        let mut cmd = Command::new(&adb);
        if let Some(id) = &serial {
            cmd.args(["-s", id]);
        }
        cmd
    };
    if let Some(emu) = owned {
        timeout(Duration::from_secs(180), async {
            loop {
                if let Some(status) = emu.child.status()? {
                    return Err(format!("emulator exited during boot ({status})").into());
                }
                if output(device().args(["shell", "getprop", "sys.boot_completed"]))
                    .await?
                    .stdout
                    .trim()
                    == "1"
                {
                    return Ok::<_, Box<dyn std::error::Error>>(());
                }
                sleep(Duration::from_secs(2)).await;
            }
        })
        .await??;
        sleep(Duration::from_secs(3)).await;
    }
    output(device().args(["shell", "input", "keyevent", "82"])).await?;
    checked(device().args(["logcat", "-c"])).await?;
    let port = format!("tcp:{}", server.port);
    checked(device().args(["reverse", &port, &port])).await?;
    let apk = android.join("app/build/outputs/apk");
    output(device().args(["uninstall", APP])).await?;
    for path in [
        "debug/app-debug.apk",
        "androidTest/debug/app-debug-androidTest.apk",
    ] {
        checked(device().args(["install", "-r"]).arg(apk.join(path))).await?;
    }
    let run = output(device().args(["shell", &instrument(&server.pair_uri().await?)])).await?;
    for line in run.stdout.lines() {
        println!("{}", redact(line));
    }
    let log = checked(device().args(["logcat", "-d", "-s", "AndroidRuntime:E"])).await?;
    let fatal = log.matches("FATAL EXCEPTION").count();
    println!("[mobile-ui-e2e] Android logcat FATAL EXCEPTION count: {fatal}");
    if !run.status.success()
        || !run.stdout.contains("OK (1 test)")
        || run.stdout.contains("FAILURES!!!")
        || fatal != 0
    {
        return Err(format!(
            "Android instrumentation failed ({}, fatal={fatal})",
            run.status
        )
        .into());
    }
    println!("[mobile-ui-e2e] Android real-server UI E2E PASS");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn instrument_passes_pair_uri_as_one_shell_argument() {
        let uri = "agentflow://pair?host=localhost&code=x'y&scope=mobile";
        let cmd = instrument(uri);
        let check = Command::new("sh")
            .args(["-c", &format!("set -- {cmd}; printf '%s' \"${{10}}\"")])
            .output()
            .unwrap();
        assert!(check.status.success());
        assert_eq!(String::from_utf8(check.stdout).unwrap(), uri);
    }
}
