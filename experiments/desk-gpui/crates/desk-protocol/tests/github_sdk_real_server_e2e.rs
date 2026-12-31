#![forbid(unsafe_code)]
#![cfg(unix)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use desk_protocol::{DeskClient, DeskConfig, DeskError, PtyClient, PtyEvent};
use serde_json::{Value, json};

const LIVE_HEAD_SHA: &str = "deadbeefcafebabe1234567890abcdef12345678";
const MERGE_COMMIT_SHA: &str = "abcdef1234567890fedcba098765432111223344";

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct ChildGuard(Option<Child>);

impl Drop for ChildGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn resolve_desk_server_bin() -> PathBuf {
    if let Some(bin) = std::env::var_os("AF_DESK_SERVER_BIN").filter(|v| !v.is_empty()) {
        let path = PathBuf::from(bin);
        assert!(
            path.is_file(),
            "missing AF_DESK_SERVER_BIN: {}",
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
        .args(["build", "--offline", "--locked", "--manifest-path"])
        .arg(&server_manifest)
        .args(["-p", "af-desk-server", "--bin", "af-desk-server"])
        .env("CARGO_TARGET_DIR", &target_dir)
        .status()
        .expect("build af-desk-server");
    assert!(status.success(), "cargo build af-desk-server failed");
    assert!(candidate.is_file(), "missing {}", candidate.display());
    candidate
}

fn write_fake_gh(dir: &Path) -> PathBuf {
    let path = dir.join("fake-gh");
    let script = format!(
        r#"#!/bin/sh
set -eu
case "${{1:-}} ${{2:-}}" in
  "api user")
    printf '{{"login":"octocat","name":"Octo Cat"}}\n'
    exit 0
    ;;
  "issue list")
    printf '[]\n'
    exit 0
    ;;
  "pr list")
    printf '[{{"number":7,"title":"Guarded merge PR","state":"OPEN","isDraft":false,"url":"https://github.com/acme/demo/pull/7","headRefName":"feat/guarded","baseRefName":"main","headRefOid":"{sha}","statusCheckRollup":[{{"conclusion":"SUCCESS","name":"ci/test","status":"COMPLETED"}}]}}]\n'
    exit 0
    ;;
  "pr view")
    case "$*" in
      *--json\ headRefOid*)
        printf '{{"headRefOid":"{sha}"}}\n'
        exit 0
        ;;
      *)
        printf '{{"number":7,"title":"Guarded merge PR","state":"OPEN","isDraft":false,"body":"Body","url":"https://github.com/acme/demo/pull/7","headRefName":"feat/guarded","baseRefName":"main","headRefOid":"{sha}","mergeStateStatus":"CLEAN","additions":1,"deletions":0,"changedFiles":1,"files":[],"comments":[],"statusCheckRollup":[{{"conclusion":"SUCCESS","name":"ci/test","status":"COMPLETED"}}]}}\n'
        exit 0
        ;;
    esac
    ;;
  "pr merge")
    case "$*" in
      *"--match-head-commit {sha}"*)
        printf '{{"sha":"{merge_sha}"}}\n'
        exit 0
        ;;
      *)
        echo "Head branch was modified. Review and try the merge again." >&2
        exit 1
        ;;
    esac
    ;;
esac
echo "unexpected args: $@" >&2
exit 1
"#,
        sha = LIVE_HEAD_SHA,
        merge_sha = MERGE_COMMIT_SHA,
    );
    fs::write(&path, script).expect("write fake gh");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod fake gh");
    path
}

fn start_real_desk_server(root: &Path, gh_bin: &Path, token: &str) -> (String, ChildGuard) {
    let bin = resolve_desk_server_bin();
    let lock_dir = root.join("lock");
    let data_dir = root.join("data");
    let fake_home = root.join("home");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&fake_home).expect("mkdir home");
    let migrations_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../../server-rs/crates/af-desk-db/migrations");
    assert!(migrations_dir.is_dir(), "missing migrations dir");

    let mut child = Command::new(bin)
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--lock-home",
            lock_dir.to_str().expect("utf8 lock"),
            "--data-dir",
            data_dir.to_str().expect("utf8 data"),
            "--migrations-dir",
            migrations_dir.to_str().expect("utf8 migrations"),
        ])
        .env("AFDESK_TOKEN", token)
        .env("AFDESK_TEST", "1")
        .env("AFDESK_TEST_GH_BIN", gh_bin)
        .env("AFDESK_HOME", root)
        .env("AF_DESK_HOME", root)
        .env("HOME", &fake_home)
        .env_remove("AGY_HOME")
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn af-desk-server");
    let stdout = child.stdout.take().expect("capture stdout");
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("read ready line");
    assert!(n > 0, "server exited before ready line");
    let ready: Value = serde_json::from_str(line.trim()).expect("parse ready json");
    assert_eq!(ready["ready"], true, "unexpected ready json: {ready}");
    let url = ready["url"].as_str().expect("ready url").to_string();
    (url, ChildGuard(Some(child)))
}

#[tokio::test]
async fn desk_client_merge_github_pr_with_sha_canonical_id_roundtrip() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "af-desk-proto-gh-e2e-{}-{nanos}",
        std::process::id()
    ));
    let repo_dir = root.join("repo-demo");
    fs::create_dir_all(repo_dir.join(".git")).expect("mkdir .git");
    fs::write(
        repo_dir.join(".git/config"),
        "[core]\n\trepositoryformatversion = 0\n[remote \"origin\"]\n\turl = https://github.com/acme/demo.git\n",
    )
    .expect("write git config");
    let _temp_guard = TempDirGuard(root.clone());

    let fake_gh = write_fake_gh(&root);
    let token = "desk-proto-gh-e2e-token-0123456789abcdef";
    let (base_url, _server_guard) = start_real_desk_server(&root, &fake_gh, token);

    let created = reqwest::Client::builder()
        .gzip(false)
        .build()
        .unwrap()
        .post(format!("{base_url}/api/projects"))
        .bearer_auth(token)
        .json(&json!({ "name": "Demo Repo", "path": repo_dir }))
        .send()
        .await
        .expect("create project")
        .json::<Value>()
        .await
        .expect("decode project");
    let project_id = created["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let client = DeskClient::new(DeskConfig::new(&base_url, token).expect("DeskConfig"))
        .expect("DeskClient");
    let sync = client
        .sync_project_github(&project_id)
        .await
        .expect("sync_project_github");
    assert_eq!(sync.project_id, project_id);
    assert!(sync.last_sync_at.is_some());
    assert!(sync.last_error.is_none());

    let prs = client
        .list_project_github_prs_response(&project_id)
        .await
        .expect("list_project_github_prs_response");
    assert_eq!(prs.prs.len(), 1);
    let pr = &prs.prs[0];
    let canonical_id = format!("{project_id}:7");
    let pr_id = pr.id.as_deref().expect("pr id");
    assert_eq!(pr_id, canonical_id);
    assert_eq!(pr.head_sha.as_deref(), Some(LIVE_HEAD_SHA));

    let stale_err = client
        .merge_github_pr_with_sha(
            pr_id,
            Some(&project_id),
            Some("squash"),
            Some("stale00001111"),
        )
        .await
        .expect_err("stale sha must reject");
    match stale_err {
        DeskError::HttpStatus { status, message } => {
            assert_eq!(status, 409, "unexpected status: {status} ({message})");
            assert!(
                message.contains("head_sha_mismatch"),
                "unexpected msg: {message}"
            );
        }
        other => panic!("expected HttpStatus 409, got {other:?}"),
    }

    let still_open = client
        .list_project_github_prs(&project_id)
        .await
        .expect("list_project_github_prs");
    assert_eq!(still_open[0].state, "open");

    let merged = client
        .merge_github_pr_with_sha(
            pr_id,
            Some(&project_id),
            Some("squash"),
            pr.head_sha.as_deref(),
        )
        .await
        .expect("merge_github_pr_with_sha");
    assert!(merged.merged);
    assert_eq!(merged.sha.as_deref(), Some(MERGE_COMMIT_SHA));
    assert_eq!(merged.pr.as_ref().map(|p| p.state.as_str()), Some("merged"));
}

#[tokio::test]
async fn mac_owner_opens_a_working_terminal_on_a_real_server() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "af-desk-proto-pty-e2e-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&root).expect("mkdir root");
    let _temp_guard = TempDirGuard(root.clone());
    let fake_gh = write_fake_gh(&root);
    let token = "desk-proto-pty-e2e-token-0123456789abcdef";
    let (base_url, _server_guard) = start_real_desk_server(&root, &fake_gh, token);
    let client = DeskClient::new(DeskConfig::new(&base_url, token).expect("DeskConfig"))
        .expect("DeskClient");

    let (terminal, mut events) = PtyClient::open_new(&client, None, 80, 24)
        .await
        .expect("owner terminal must open");
    assert!(terminal.info().pid > 0);
    terminal
        .send_input("printf 'MAC_PTY_%s\\n' \"$((3+4))\"\n")
        .expect("terminal input");

    let mut output = String::new();
    tokio::time::timeout(Duration::from_secs(10), async {
        while !output.contains("MAC_PTY_7") {
            match events.recv().await.expect("terminal closed") {
                PtyEvent::Output { data, .. } => output.push_str(&data),
                PtyEvent::Error { message } => panic!("terminal error: {message}"),
                _ => {}
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("no shell output: {output:?}"));
    terminal.kill().expect("close terminal");
}
