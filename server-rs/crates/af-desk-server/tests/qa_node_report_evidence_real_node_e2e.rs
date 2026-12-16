#![forbid(unsafe_code)]

#[path = "support/child_server.rs"]
mod child_server;

use std::fs;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Command;

use child_server::{ChildServer, TEST_TOKEN};
use http::{Method, StatusCode};
use serde_json::Value;

const NODE_ID: &str = "node-evidence";
const PROJECT_ID: &str = "proj-evidence";
const PLAN_ID: &str = "plan-evidence";
const OTHER_PLAN_ID: &str = "plan-evidence-other-build";
const OTHER_COMMIT_SHA: &str = "fedcba0987654321fedcba0987654321fedcba09";
const COMMIT_SHA: &str = "1234567890abcdef1234567890abcdef12345678";
const DEVICE: &str = "emulator-5554";
const ARTIFACT_SHA: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

fn qa_node_bin() -> PathBuf {
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.toml");
    let build = Command::new(env!("CARGO"))
        .args([
            "build",
            "--locked",
            "--message-format=json",
            "--manifest-path",
        ])
        .arg(manifest)
        .args(["-p", "af-qa-node", "--bin", "qa-node"])
        .output()
        .expect("run cargo build");
    assert!(
        build.status.success(),
        "{}",
        String::from_utf8_lossy(&build.stderr)
    );
    String::from_utf8(build.stdout)
        .expect("cargo json")
        .lines()
        .filter_map(|line| {
            let message: Value = serde_json::from_str(line).ok()?;
            (message["target"]["name"] == "qa-node")
                .then(|| message["executable"].as_str().map(PathBuf::from))
                .flatten()
        })
        .next()
        .expect("qa-node executable")
}

fn write_executable(path: &Path, body: &str) {
    fs::write(path, body).expect("write executable");
    #[cfg(unix)]
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod executable");
}

struct NodeHost {
    bin: PathBuf,
    dir: PathBuf,
    path_env: String,
}

impl NodeHost {
    fn new(root: &Path) -> Self {
        let dir = root.join("node");
        let fake_bin = dir.join("bin");
        fs::create_dir_all(&fake_bin).expect("mkdir fake bin");
        fs::create_dir_all(dir.join("home")).expect("mkdir node home");
        write_executable(
            &fake_bin.join("adb"),
            &format!("#!/bin/sh\nprintf 'List of devices attached\\n{DEVICE}\\tdevice\\n'\n"),
        );
        write_executable(&fake_bin.join("gh"), "#!/bin/sh\nexit 1\n");
        write_executable(&fake_bin.join("ssh-add"), "#!/bin/sh\nexit 1\n");
        write_executable(
            &fake_bin.join("security"),
            "#!/bin/sh\nprintf '     0 valid identities found\\n'\n",
        );
        let summary = dir.join("summary.json");
        write_executable(
            &dir.join("app-qa"),
            &format!(
                "#!/bin/sh\nout=\nwhile [ $# -gt 0 ]; do\n  if [ \"$1\" = --result-json ]; then out=\"$2\"; shift; fi\n  shift\ndone\ncat '{}' > \"$out\"\n",
                summary.display()
            ),
        );
        let path_env = format!("{}:/usr/bin:/bin", fake_bin.display());
        let host = Self {
            bin: qa_node_bin(),
            dir,
            path_env,
        };
        host.write_fail_summary(PLAN_ID, COMMIT_SHA);
        host
    }

    fn write_fail_summary(&self, plan_id: &str, built_sha: &str) {
        fs::write(
            self.dir.join("summary.json"),
            serde_json::json!({
                "$schema": "app-qa/summary/v2",
                "runId": format!("dq-oncall-{plan_id}-android-1"),
                "qaStatus": "FAIL",
                "deviceId": DEVICE,
                "devices": [{ "platform": "android", "id": DEVICE }],
                "builtCommitSha": built_sha,
                "checkoutSha": built_sha,
                "artifactSha256": ARTIFACT_SHA,
                "installedSha256": ARTIFACT_SHA,
                "tests": [{ "id": "repro", "qaStatus": "FAIL", "deviceId": DEVICE }]
            })
            .to_string(),
        )
        .expect("write summary");
    }

    fn run(&self, args: &[&str]) -> std::process::Output {
        Command::new(&self.bin)
            .args(args)
            .env("HOME", self.dir.join("home"))
            .env("PATH", &self.path_env)
            .output()
            .expect("run qa-node")
    }

    fn config(&self) -> String {
        self.dir.join("config.json").display().to_string()
    }

    fn run_once(&self) -> std::process::Output {
        let app_qa = self.dir.join("app-qa").display().to_string();
        let journal = self.dir.join("journal").display().to_string();
        self.run(&[
            "run",
            "--config",
            &self.config(),
            "--once",
            "--app-qa-bin",
            &app_qa,
            "--journal-dir",
            &journal,
            "--json",
        ])
    }
}

fn describe(out: &std::process::Output) -> String {
    format!(
        "status={:?} stdout={} stderr={}",
        out.status.code(),
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    )
}

#[tokio::test]
async fn real_node_downgrades_a_fail_without_report_evidence_and_the_real_server_records_it() {
    let server = ChildServer::start("evidence", false).await;
    let node = NodeHost::new(&server.root);
    let code = server.issue_pair_code(NODE_ID, PROJECT_ID).await;
    let url = format!("http://127.0.0.1:{}", server.port);
    let paired = node.run(&[
        "pair",
        "--url",
        &url,
        "--code",
        &code,
        "--node-id",
        NODE_ID,
        "--config",
        &node.config(),
        "--platform",
        "android",
        "--project-id",
        PROJECT_ID,
    ]);
    assert!(paired.status.success(), "pair: {}", describe(&paired));

    let registered = node.run_once();
    assert!(
        registered.status.success(),
        "register: {}",
        describe(&registered)
    );
    server.dispatch_oncall_repro(PLAN_ID, PROJECT_ID, NODE_ID);

    let executed = node.run_once();
    assert!(
        executed.status.success(),
        "a FAIL without report evidence must not stop the node: {}",
        describe(&executed)
    );

    let (st, request) = server
        .send(
            Method::GET,
            &format!("/api/qa/requests/oncall-{PLAN_ID}"),
            Some(TEST_TOKEN),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "request: {request}");
    let attempt = &request["attempts"][0];
    assert_eq!(attempt["verdict"], "BLOCKED", "attempt: {attempt}");
    assert_eq!(attempt["code"], "no_report", "attempt: {attempt}");
    assert_eq!(
        attempt["failedStep"], "report_artifact_missing",
        "attempt: {attempt}"
    );

    let follow_up = node.run_once();
    assert!(
        follow_up.status.success(),
        "the node keeps polling after the downgraded report: {}",
        describe(&follow_up)
    );

    node.write_fail_summary(OTHER_PLAN_ID, OTHER_COMMIT_SHA);
    server.dispatch_oncall_repro(OTHER_PLAN_ID, PROJECT_ID, NODE_ID);
    let other_build = node.run_once();
    assert!(
        other_build.status.success(),
        "a FAIL from another build is reported, not refused: {}",
        describe(&other_build)
    );
    let (st, request) = server
        .send(
            Method::GET,
            &format!("/api/qa/requests/oncall-{OTHER_PLAN_ID}"),
            Some(TEST_TOKEN),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "request: {request}");
    let attempt = &request["attempts"][0];
    assert_eq!(attempt["verdict"], "BLOCKED", "attempt: {attempt}");
    assert_eq!(
        attempt["code"], "binding_mismatch",
        "a broken binding chain must stay visible instead of no_report: {attempt}"
    );
}
