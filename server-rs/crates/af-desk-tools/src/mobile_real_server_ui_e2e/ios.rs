use super::process::{checked, output, redact};
use super::{Result, fixture_server::Server};
use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;
use tokio::time::sleep;

const BUNDLE: &str = "app.agentflow.ios";
const TEST: &str =
    "-only-testing:AgentFlowUITests/McpReadOnlyRealServerUITests/testBotThreadMcpSectionIsReadOnly";

fn built_app(settings: &str) -> Result<PathBuf> {
    let mut dir = None;
    let mut name = None;
    for line in settings.lines() {
        match line.trim().split_once(" = ") {
            Some(("TARGET_BUILD_DIR", v)) => dir = Some(v),
            Some(("FULL_PRODUCT_NAME", v)) => name = Some(v),
            _ => {}
        }
    }
    Ok(Path::new(dir.ok_or("missing TARGET_BUILD_DIR")?)
        .join(name.ok_or("missing FULL_PRODUCT_NAME")?))
}

pub(super) async fn run(
    server: &Server,
    repo: &Path,
    name: &str,
    shutdown: &mut Option<String>,
) -> Result<()> {
    let sim = || {
        let mut cmd = Command::new("xcrun");
        cmd.arg("simctl");
        cmd
    };
    let list: Value =
        serde_json::from_str(&checked(sim().args(["list", "devices", "available", "-j"])).await?)?;
    let device = list["devices"]
        .as_object()
        .ok_or("missing devices")?
        .values()
        .filter_map(Value::as_array)
        .flatten()
        .find(|d| d["name"] == name && d["isAvailable"] != false)
        .ok_or_else(|| format!("available iOS simulator '{name}' not found"))?;
    let id = device["udid"].as_str().ok_or("missing simulator UDID")?;
    let build = |action| {
        let mut cmd = Command::new("xcodebuild");
        cmd.args([action, "-project"])
            .arg(repo.join("mobile/ios/AgentFlow.xcodeproj"))
            .args([
                "-scheme",
                "AgentFlow",
                "-destination",
                &format!("platform=iOS Simulator,id={id}"),
                "CODE_SIGN_ALLOWED=NO",
            ]);
        cmd
    };
    println!("[mobile-ui-e2e] Building iOS UI tests on {name} ({id})");
    checked(&mut build("build-for-testing")).await?;
    let app = built_app(&checked(&mut build("-showBuildSettings")).await?)?;
    if !app.is_dir() {
        return Err(format!("built app missing: {}", app.display()).into());
    }
    if device["state"] != "Booted" {
        *shutdown = Some(id.to_string());
        output(sim().args(["boot", id])).await?;
        checked(sim().args(["bootstatus", id, "-b"])).await?;
    }
    output(sim().args(["uninstall", id, BUNDLE])).await?;
    checked(sim().args(["install", id]).arg(app)).await?;
    checked(sim().args(["launch", id, BUNDLE])).await?;
    sleep(Duration::from_secs(2)).await;
    checked(sim().args(["openurl", id, &server.pair_uri().await?])).await?;
    println!("[mobile-ui-e2e] iOS deep link opened (token redacted)");
    sleep(Duration::from_secs(2)).await;
    let run = output(build("test-without-building").arg(TEST)).await?;
    let combined = format!("{}\n{}", run.stdout, run.stderr);
    for line in combined.lines().filter(|l| {
        ["Test Case", "Executed ", "TEST ", "XCTAssert"]
            .iter()
            .any(|m| l.contains(m))
    }) {
        println!("{}", redact(line));
    }
    if !run.status.success()
        || !["** TEST EXECUTE SUCCEEDED **", "** TEST SUCCEEDED **"]
            .iter()
            .any(|s| combined.contains(s))
        || !combined.contains("with 0 failures")
    {
        return Err(format!("iOS XCUITest failed ({})", run.status).into());
    }
    println!("[mobile-ui-e2e] iOS real-server UI E2E PASS");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_xcode_build_settings_with_spaces_and_equals() {
        let settings = "Build settings:\r\n  FULL_PRODUCT_NAME = Agent Flow.app\r\n  TARGET_BUILD_DIR = /tmp/a = b/Debug\r\n";
        assert_eq!(
            built_app(settings).unwrap(),
            Path::new("/tmp/a = b/Debug/Agent Flow.app")
        );
        assert!(built_app("TARGET_BUILD_DIR = /tmp").is_err());
        assert!(built_app("FULL_PRODUCT_NAME = App.app").is_err());
    }
}
