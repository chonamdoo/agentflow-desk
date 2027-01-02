#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::providers::SupportedProvider;
use af_desk_server::providers::drivers::TestProviderExecEnv;
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use af_desk_server::setup_status::SetupProbeEnv;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

#[path = "support/read_only_chats.rs"]
mod read_only_chats;

const TEST_TOKEN: &str = "derived-sessions-e2e-token-0123456789abcdef";
static SEQ: AtomicU64 = AtomicU64::new(1);

struct DerivedHarness {
    root: PathBuf,
    bin_dir: PathBuf,
    data_dir: PathBuf,
    repo_dir: PathBuf,
    server: Option<RunningServer>,
}

impl DerivedHarness {
    async fn start(label: &str) -> Self {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "af-derived-e2e-{label}-{}-{seq}-{nanos}",
            std::process::id()
        ));
        let bin_dir = root.join("bin");
        let home_dir = root.join("home");
        let lock_home = root.join("lock");
        let data_dir = root.join("data");
        let repo_dir = root.join("repo");
        for d in [&bin_dir, &home_dir, &lock_home, &data_dir, &repo_dir] {
            fs::create_dir_all(d).expect("create dir");
        }
        let config = Config {
            port: 0,
            host: "127.0.0.1".to_string(),
            token: TEST_TOKEN.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            lock_home,
            data_dir: Some(data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            version: "0.0.0-derived-e2e".to_string(),
            instance_id: "derived-e2e".to_string(),
            attach_port: None,
            headless_host: false,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let server =
            spawn_server_with_isolated_discovery(config, home_dir.clone(), bin_dir.clone(), true)
                .await
                .expect("spawn server");
        let mut child_env = BTreeMap::new();
        child_env.insert("PATH".to_string(), bin_dir.display().to_string());
        child_env.insert("HOME".to_string(), home_dir.display().to_string());
        child_env.insert(
            "AFDESK_DATA_DIR".to_string(),
            data_dir.display().to_string(),
        );
        server.set_test_setup_probe_env(
            Some(SetupProbeEnv::for_isolated_path(
                bin_dir.clone(),
                home_dir.clone(),
                Duration::from_millis(600),
            )),
            Some(Duration::from_secs(60)),
        );
        server.set_test_provider_exec_env(Some(TestProviderExecEnv {
            bin_dir: bin_dir.clone(),
            home_dir,
            child_env,
            stripped_env_prefixes: vec![
                "ANTHROPIC_".to_string(),
                "OPENAI_".to_string(),
                "GEMINI_".to_string(),
                "GOOGLE_".to_string(),
                "CLAUDE_".to_string(),
                "CODEX_".to_string(),
                "AGY_".to_string(),
            ],
        }));
        Self {
            root,
            bin_dir,
            data_dir,
            repo_dir,
            server: Some(server),
        }
    }

    fn install_provider(&self, provider: SupportedProvider) {
        let bin_path = self.bin_dir.join(provider.descriptor().binary_name);
        let root_str = self.root.display();
        let script = format!(
            r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
if [ -f "{root_str}/reseed-once-done" ] && [ ! -f "{root_str}/provider-args-reseed" ]; then
  printf '%s\n' "$@" > "{root_str}/provider-args-reseed"
fi
printf '%s\n' "$@" >> "{root_str}/provider-args"
last=""
for arg do last="$arg"; done
case "$last" in
  *"HOLD_RESTORE_TEST"*)
    printf '%s\n' "holding" > "{root_str}/holding"
    i=0
    while [ ! -f "{root_str}/release" ] && [ "$i" -lt 80 ]; do
      /bin/sleep 0.05
      i=$((i + 1))
    done
    ;;
  *"RESEED_ONCE_MARKER"*)
    if [ ! -f "{root_str}/reseed-once-done" ]; then
      printf '%s\n' "done" > "{root_str}/reseed-once-done"
      echo 'Error: thread/resume failed: no rollout found for thread id codex-th-1' >&2
      exit 1
    fi
    printf '%s\n' "$@" > "{root_str}/provider-args-reseed"
    ;;
esac
if [ "${{1:-}}" = "exec" ] || [ "${{2:-}}" = "exec" ]; then
  printf '%s\n' '{{"type":"thread.started","thread_id":"codex-th-1"}}'
  printf '%s\n' '{{"type":"item.completed","item":{{"type":"agent_message","text":"conformance ok"}}}}'
  printf '%s\n' '{{"type":"turn.completed","usage":{{"input_tokens":120,"output_tokens":30}}}}'
  exit 0
fi
reply="conformance ok"
prompt="${{2:-}}"
case "$*" in
  *"--input-format stream-json"*) IFS= read -r prompt ;;
esac
case "$prompt" in
  *"fixture-failed-review"*) exit 1 ;;
  *"fixture-held-review"*)
    i=0
    while [ ! -f "{root_str}/release-review" ]; do
      [ "$i" -lt 300 ] || exit 1
      /bin/sleep 0.05
      i=$((i + 1))
    done
    ;;
esac
case "$prompt" in
  *"fixture-no-verdict"*) reply="No structured verdict available" ;;
  *"fixture-approved-review"*) reply='approved fixture\nVERDICT: APPROVE' ;;
  *"Review instructions"*) reply='conformance ok\nVERDICT: REQUEST_CHANGES.' ;;
esac
printf '{{"type":"result","result":"%s","session_id":"claude-s-1","usage":{{"input_tokens":250,"output_tokens":60}}}}\n' "$reply"
"#
        );
        fs::write(&bin_path, script).expect("write fake cli");
        fs::set_permissions(&bin_path, fs::Permissions::from_mode(0o755)).expect("chmod cli");
    }

    fn server(&self) -> &RunningServer {
        self.server.as_ref().expect("server active")
    }

    async fn call(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        self.call_as(TEST_TOKEN, method, path, body).await
    }

    async fn call_as(
        &self,
        token: &str,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let port = self.server().port();
        let stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .expect("handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let payload = body
            .map(|v| serde_json::to_vec(&v).expect("json body"))
            .unwrap_or_default();
        let mut req = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{port}"))
            .header("content-type", "application/json");
        if !token.is_empty() {
            req = req.header("authorization", format!("Bearer {token}"));
        }
        let req = req
            .body(Full::new(bytes::Bytes::from(payload)))
            .expect("request");
        let resp = sender.send_request(req).await.expect("send request");
        let status = resp.status();
        let bytes = resp.into_body().collect().await.expect("bytes").to_bytes();
        let val = serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&bytes) }));
        (status, val)
    }

    async fn restart(&mut self) {
        if let Some(server) = self.server.take() {
            server.shutdown().await;
        }
        let home_dir = self.root.join("home");
        let lock_home = self.root.join("lock");
        let config = Config {
            port: 0,
            host: "127.0.0.1".to_string(),
            token: TEST_TOKEN.to_string(),
            allowed_origins: Vec::new(),
            legacy_upstream: None,
            shadow_log: None,
            lock_home,
            data_dir: Some(self.data_dir.clone()),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            version: "0.0.0-derived-e2e".to_string(),
            instance_id: "derived-e2e-restart".to_string(),
            attach_port: None,
            headless_host: false,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let server = spawn_server_with_isolated_discovery(
            config,
            home_dir.clone(),
            self.bin_dir.clone(),
            true,
        )
        .await
        .expect("respawn server");
        let mut child_env = BTreeMap::new();
        child_env.insert("PATH".to_string(), self.bin_dir.display().to_string());
        child_env.insert("HOME".to_string(), home_dir.display().to_string());
        child_env.insert(
            "AFDESK_DATA_DIR".to_string(),
            self.data_dir.display().to_string(),
        );
        server.set_test_setup_probe_env(
            Some(SetupProbeEnv::for_isolated_path(
                self.bin_dir.clone(),
                home_dir.clone(),
                Duration::from_millis(600),
            )),
            Some(Duration::from_secs(60)),
        );
        server.set_test_provider_exec_env(Some(TestProviderExecEnv {
            bin_dir: self.bin_dir.clone(),
            home_dir,
            child_env,
            stripped_env_prefixes: vec![
                "ANTHROPIC_".to_string(),
                "OPENAI_".to_string(),
                "GEMINI_".to_string(),
                "GOOGLE_".to_string(),
                "CLAUDE_".to_string(),
                "CODEX_".to_string(),
                "AGY_".to_string(),
            ],
        }));
        self.server = Some(server);
    }

    async fn shutdown(mut self) {
        if let Some(server) = self.server.take() {
            server.shutdown().await;
        }
    }
}

impl Drop for DerivedHarness {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
        let sibling_ws = self.root.join("data-workspaces");
        let _ = fs::remove_dir_all(sibling_ws);
    }
}

fn run_git_sync(dir: &Path, args: &[&str]) -> String {
    let out = af_desk_server::git_env::git_std_command()
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Tester")
        .env("GIT_AUTHOR_EMAIL", "tester@localhost")
        .env("GIT_COMMITTER_NAME", "Tester")
        .env("GIT_COMMITTER_EMAIL", "tester@localhost")
        .args(args)
        .output()
        .expect("spawn git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn init_git_repo(dir: &Path) {
    fs::create_dir_all(dir.join("src")).expect("create src");
    fs::write(dir.join("src/lib.rs"), "pub fn v() -> i32 { 1 }\n").expect("write lib.rs");
    run_git_sync(dir, &["init", "-b", "main"]);
    run_git_sync(dir, &["add", "-A"]);
    run_git_sync(dir, &["commit", "-m", "initial"]);
}

async fn wait_for_session_idle(harness: &DerivedHarness, session_id: &str) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    let mut last_status = String::from("<missing>");
    loop {
        let (status, snap) = harness.call(Method::GET, "/api/snapshot", None).await;
        assert_eq!(status, StatusCode::OK);
        if let Some(sess) = snap["sessions"]
            .as_array()
            .and_then(|arr| arr.iter().find(|s| s["id"] == session_id))
        {
            let st = sess["status"].as_str().unwrap_or("");
            last_status = st.to_string();
            if matches!(st, "idle" | "completed" | "failed" | "interrupted") {
                return sess.clone();
            }
        }
        if tokio::time::Instant::now() >= deadline {
            let (_, detail) = harness
                .call(
                    Method::GET,
                    &format!("/api/sessions/{session_id}/snapshot"),
                    None,
                )
                .await;
            panic!(
                "timed out waiting for session {session_id} to settle (last_status={last_status}, turns={})",
                detail["turns"]
            );
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn wait_for_checkpoint_count(
    harness: &DerivedHarness,
    session_id: &str,
    min_count: usize,
) -> Vec<Value> {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let (status, body) = harness
            .call(
                Method::GET,
                &format!("/api/sessions/{session_id}/checkpoints"),
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        if let Some(arr) = body["checkpoints"].as_array()
            && arr.len() >= min_count
        {
            return arr.clone();
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {min_count} checkpoints on {session_id}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

async fn start_restore_session(harness: &DerivedHarness, seed: &[(&str, &str)]) -> String {
    harness.install_provider(SupportedProvider::Codex);
    init_git_repo(&harness.repo_dir);
    for (file, content) in seed {
        let target = harness.repo_dir.join(file);
        fs::create_dir_all(target.parent().expect("parent")).expect("seed parent");
        fs::write(target, content).expect("seed");
    }
    let (st, proj) = harness
        .call(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "demo", "path": harness.repo_dir })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let (st, created) = harness
        .call(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": proj["project"]["id"],
                "role": "agent",
                "provider": "codex",
                "purpose": "Rename a file",
                "cwd": harness.repo_dir,
                "input": { "text": "Step 1" },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"]
        .as_str()
        .expect("session id")
        .to_string();
    wait_for_session_idle(harness, &sid).await;
    wait_for_checkpoint_count(harness, &sid, 2).await;
    sid
}

#[tokio::test]
async fn restoring_one_renamed_file_brings_back_the_old_name() {
    let harness = DerivedHarness::start("restore-rename").await;
    let sid = start_restore_session(&harness, &[]).await;
    let repo = &harness.repo_dir;
    fs::create_dir(repo.join("moved")).expect("create moved");
    run_git_sync(repo, &["mv", "src/lib.rs", "moved/lib.rs"]);
    fs::write(
        repo.join("moved/lib.rs"),
        "pub fn v() -> i32 { 1 }\npub fn w() {}\n",
    )
    .expect("edit renamed file");
    fs::write(repo.join("other.txt"), "keep\n").expect("write other");
    let (st, diff) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/diff"),
            Some(json!({ "kind": "uncommitted" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{diff}");

    let (st, restored) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/restore"),
            Some(json!({ "index": 0, "paths": ["moved/lib.rs"] })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{restored}");
    assert_eq!(
        fs::read_to_string(repo.join("src/lib.rs")).ok().as_deref(),
        Some("pub fn v() -> i32 { 1 }\n"),
        "{restored} {diff}"
    );
    assert!(!repo.join("moved/lib.rs").exists(), "{restored}");
    assert_eq!(
        fs::read_to_string(repo.join("other.txt")).expect("read other"),
        "keep\n"
    );
    assert_eq!(diff["files"][0]["path"], "moved/lib.rs", "{diff}");
    assert_eq!(diff["files"][0]["previousPath"], "src/lib.rs", "{diff}");
    assert_eq!(diff["files"][0]["change"], "rename", "{diff}");
}

#[tokio::test]
async fn korean_renamed_file_diff_and_restore_work_across_same_and_different_folders() {
    let harness = DerivedHarness::start("korean-rename").await;
    harness.install_provider(SupportedProvider::Codex);
    let repo = &harness.repo_dir;
    init_git_repo(repo);
    fs::create_dir_all(repo.join("문서")).expect("create doc dir");
    fs::create_dir_all(repo.join("원본폴더")).expect("create src dir");
    fs::create_dir_all(repo.join("회의 폴더")).expect("create meeting dir");
    fs::write(repo.join("문서/옛.md"), "같은 폴더 원문\n").expect("write same-folder file");
    fs::write(repo.join("원본폴더/자료.md"), "다른 폴더 원문\n").expect("write diff-folder file");
    fs::write(repo.join("회의 기록.md"), "회의 원문\n").expect("write spaced file");
    fs::write(repo.join("회의 폴더/표.md"), "표 원문\n").expect("write nested spaced file");
    fs::write(repo.join("sp ace.md"), "ascii spaced\n").expect("write ascii spaced file");
    fs::write(repo.join("지운 메모.md"), "지울 내용\n").expect("write deleted spaced file");
    run_git_sync(repo, &["add", "-A"]);
    run_git_sync(repo, &["commit", "-m", "add korean rename targets"]);
    let (st, proj) = harness
        .call(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "demo", "path": repo })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let (st, created) = harness
        .call(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": proj["project"]["id"],
                "role": "agent",
                "provider": "codex",
                "purpose": "Rename Korean files",
                "cwd": repo,
                "input": { "text": "Step 1" },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"]
        .as_str()
        .expect("session id")
        .to_string();
    wait_for_session_idle(&harness, &sid).await;
    wait_for_checkpoint_count(&harness, &sid, 2).await;

    fs::create_dir_all(repo.join("이동폴더")).expect("create dest dir");
    run_git_sync(repo, &["mv", "문서/옛.md", "문서/새.md"]);
    fs::write(repo.join("문서/새.md"), "같은 폴더 원문\n새 줄\n").expect("edit same-folder file");
    run_git_sync(repo, &["mv", "원본폴더/자료.md", "이동폴더/자료.md"]);
    fs::write(repo.join("이동폴더/자료.md"), "다른 폴더 원문\n이동 줄\n")
        .expect("edit diff-folder file");
    fs::write(repo.join("회의 기록.md"), "회의 원문\n회의 추가 줄\n").expect("edit spaced file");
    fs::write(repo.join("회의 폴더/표.md"), "표 원문\n표 추가 줄\n")
        .expect("edit nested spaced file");
    fs::write(repo.join("sp ace.md"), "ascii spaced\nadded line\n")
        .expect("edit ascii spaced file");
    fs::remove_file(repo.join("지운 메모.md")).expect("delete spaced file");

    run_git_sync(repo, &["config", "core.quotepath", "true"]);
    run_git_sync(repo, &["config", "diff.noprefix", "true"]);
    run_git_sync(repo, &["config", "diff.mnemonicPrefix", "true"]);
    let (st, quoted) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/diff"),
            Some(json!({ "kind": "uncommitted" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{quoted}");
    let files = quoted["files"].as_array().expect("diff files");
    let same = files
        .iter()
        .find(|f| f["path"] == "문서/새.md")
        .unwrap_or_else(|| panic!("missing same-folder rename entry: {quoted}"));
    assert_eq!(same["change"], "rename", "{same}");
    assert_eq!(same["previousPath"], "문서/옛.md", "{same}");
    let same_patch = same["patch"].as_str().unwrap_or_default();
    assert!(
        same_patch.contains("rename from 문서/옛.md"),
        "{same_patch}"
    );
    assert!(same_patch.contains("+새 줄"), "{same_patch}");

    let moved = files
        .iter()
        .find(|f| f["path"] == "이동폴더/자료.md")
        .unwrap_or_else(|| panic!("missing diff-folder rename entry: {quoted}"));
    assert_eq!(moved["change"], "rename", "{moved}");
    assert_eq!(moved["previousPath"], "원본폴더/자료.md", "{moved}");
    let moved_patch = moved["patch"].as_str().unwrap_or_default();
    assert!(
        moved_patch.contains("rename from 원본폴더/자료.md"),
        "{moved_patch}"
    );
    assert!(moved_patch.contains("+이동 줄"), "{moved_patch}");

    for (expected_path, expected_change, needle) in [
        ("회의 기록.md", "modify", "+회의 추가 줄"),
        ("회의 폴더/표.md", "modify", "+표 추가 줄"),
        ("sp ace.md", "modify", "+added line"),
        ("지운 메모.md", "delete", "-지울 내용"),
    ] {
        let entry = files
            .iter()
            .find(|f| f["path"] == expected_path)
            .unwrap_or_else(|| panic!("missing {expected_path}: {quoted}"));
        assert_eq!(entry["change"], expected_change, "{entry}");
        let patch = entry["patch"].as_str().unwrap_or_default();
        assert!(patch.contains(needle), "{expected_path}: {patch}");
    }

    run_git_sync(repo, &["config", "core.quotepath", "false"]);
    run_git_sync(repo, &["config", "diff.noprefix", "false"]);
    run_git_sync(repo, &["config", "diff.mnemonicPrefix", "false"]);
    let (st, unquoted) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/diff"),
            Some(json!({ "kind": "uncommitted" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{unquoted}");
    assert_eq!(quoted["files"], unquoted["files"], "{quoted} vs {unquoted}");
    assert_eq!(quoted["diff"], unquoted["diff"], "{quoted} vs {unquoted}");

    let (st, restored_same) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/restore"),
            Some(json!({ "index": 0, "paths": ["문서/새.md"] })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{restored_same}");
    assert_eq!(
        fs::read_to_string(repo.join("문서/옛.md")).ok().as_deref(),
        Some("같은 폴더 원문\n"),
        "{restored_same}"
    );
    assert!(!repo.join("문서/새.md").exists(), "{restored_same}");
    assert!(repo.join("이동폴더/자료.md").exists(), "{restored_same}");

    let (st, restored_moved) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/restore"),
            Some(json!({ "index": 0, "paths": ["이동폴더/자료.md"] })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{restored_moved}");
    assert_eq!(
        fs::read_to_string(repo.join("원본폴더/자료.md"))
            .ok()
            .as_deref(),
        Some("다른 폴더 원문\n"),
        "{restored_moved}"
    );
    assert!(!repo.join("이동폴더/자료.md").exists(), "{restored_moved}");
}

type Files<'a> = &'a [(&'a str, Option<&'a str>)];

#[tokio::test]
async fn restoring_a_new_file_never_overwrites_and_never_refuses() {
    let old = "pub fn v() -> i32 { 1 }\n";
    let edited = "pub fn v() -> i32 { 1 }\npub fn w() {}\n";
    let grown = "pub fn v() -> i32 { 1 }\npub fn grown_one() {}\npub fn grown_two() {}\npub fn grown_three() {}\n";
    let lines: Vec<String> = (0..10)
        .map(|i| format!("pub fn part_{i}() {{}}\n"))
        .collect();
    let (whole, kept, moved_out) = (lines.concat(), lines[..3].concat(), lines[3..].concat());
    let twin = "pub fn init() {}\n";
    let work = "user work\n";
    let harness = DerivedHarness::start("restore-new-file").await;
    let sid = start_restore_session(
        &harness,
        &[("big.rs", &whole), ("a/mod.rs", twin), ("b/mod.rs", twin)],
    )
    .await;
    let repo = &harness.repo_dir;
    let rows: [(&str, Files, &str, Files); 8] = [
        (
            "renamed",
            &[("src/lib.rs", None), ("moved/lib.rs", Some(edited))],
            "moved/lib.rs",
            &[("src/lib.rs", Some(old)), ("moved/lib.rs", None)],
        ),
        (
            "new file at the old name",
            &[("moved.rs", Some(old)), ("src/lib.rs", Some(work))],
            "moved.rs",
            &[("src/lib.rs", Some(work)), ("moved.rs", None)],
        ),
        (
            "ignored file at the old name",
            &[
                ("moved.rs", Some(old)),
                ("src/lib.rs", Some(work)),
                (".git/info/exclude", Some("src/lib.rs\n")),
            ],
            "moved.rs",
            &[("src/lib.rs", Some(work)), ("moved.rs", None)],
        ),
        (
            "file where the old folder was",
            &[
                ("src/lib.rs", None),
                ("moved.rs", Some(old)),
                ("src", Some(work)),
            ],
            "moved.rs",
            &[("src", Some(work)), ("moved.rs", None)],
        ),
        (
            "copied, original edited",
            &[("copy.rs", Some(old)), ("src/lib.rs", Some(edited))],
            "copy.rs",
            &[("src/lib.rs", Some(edited)), ("copy.rs", None)],
        ),
        (
            "copied, original grown",
            &[("copy.rs", Some(old)), ("src/lib.rs", Some(grown))],
            "copy.rs",
            &[("src/lib.rs", Some(grown)), ("copy.rs", None)],
        ),
        (
            "most of a file split out",
            &[("part.rs", Some(&moved_out)), ("big.rs", Some(&kept))],
            "part.rs",
            &[("big.rs", Some(&kept)), ("part.rs", None)],
        ),
        (
            "renamed beside a rewritten twin",
            &[
                ("a/mod.rs", Some(work)),
                ("b/mod.rs", None),
                ("c/mod.rs", Some(twin)),
            ],
            "c/mod.rs",
            &[
                ("a/mod.rs", Some(work)),
                ("b/mod.rs", Some(twin)),
                ("c/mod.rs", None),
            ],
        ),
    ];
    let url = format!("/api/sessions/{sid}/restore");
    let mut wrong = Vec::new();
    for (name, changes, path, expected) in rows {
        for (file, content) in changes {
            let target = repo.join(file);
            let parent = target.parent().expect("parent");
            if let Some(content) = content {
                fs::create_dir_all(parent).expect("create parent");
                fs::write(&target, content).expect("write");
            } else {
                fs::remove_file(&target).expect("remove");
                let _ = fs::remove_dir(parent);
            }
        }
        let (st, body) = harness
            .call(
                Method::POST,
                &url,
                Some(json!({ "index": 0, "paths": [path] })),
            )
            .await;
        if st != StatusCode::OK {
            wrong.push(format!("{name}: {st} {body}"));
        }
        for (file, content) in expected {
            let found = fs::read_to_string(repo.join(file)).ok();
            if found.as_deref() != *content {
                wrong.push(format!("{name}: {file} is {found:?}"));
            }
        }
        fs::write(repo.join(".git/info/exclude"), "").expect("clear exclude");
        let (st, body) = harness
            .call(Method::POST, &url, Some(json!({ "index": 0 })))
            .await;
        assert_eq!(st, StatusCode::OK, "reset after {name}: {body}");
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

#[tokio::test]
async fn checkpoints_restore_handoff_and_review_real_server_journey() {
    let mut harness = DerivedHarness::start("git-flow").await;
    harness.install_provider(SupportedProvider::Codex);
    harness.install_provider(SupportedProvider::Claude);
    init_git_repo(&harness.repo_dir);

    let (st, proj) = harness
        .call(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "demo", "path": harness.repo_dir })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let project_id = proj["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let project_state = format!("/api/projects/{project_id}/self-improvement");
    let (st, _) = harness
        .call(
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "selfImprovement": {"enabled": true, "captureReviewLessons": true}
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    for n in 1..=4 {
        let (st, _) = harness
            .call(
                Method::POST,
                &format!("{project_state}/lessons"),
                Some(json!({"text": format!("Check regression scenario {n}")})),
            )
            .await;
        assert_eq!(st, StatusCode::OK);
    }
    let (st, sess_resp) = harness
        .call(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "role": "agent",
                "provider": "codex",
                "purpose": "Implement feature X",
                "cwd": harness.repo_dir,
                "input": { "text": "Step 1 initial work" },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sess_resp}");
    let sid = sess_resp["sessionId"]
        .as_str()
        .expect("session id")
        .to_string();

    let settled_1 = wait_for_session_idle(&harness, &sid).await;
    assert_eq!(settled_1["status"], "idle", "{settled_1}");
    let cps_after_t1 = wait_for_checkpoint_count(&harness, &sid, 2).await;
    assert_eq!(cps_after_t1[0]["index"], 0);
    assert!(cps_after_t1[0]["turnId"].is_null());
    assert_eq!(cps_after_t1[1]["index"], 1);
    let t1_id = cps_after_t1[1]["turnId"]
        .as_str()
        .expect("turn1 id")
        .to_string();

    let delivered = fs::read_to_string(harness.root.join("provider-args")).expect("provider input");
    assert!(
        delivered.contains("[Project Learnings]")
            && delivered.contains("Check regression scenario 4")
    );
    let (_, before) = harness.call(Method::GET, &project_state, None).await;
    assert_eq!(before["slopMeter"]["recent7dLessonCount"], 4);
    assert_eq!(before["slopMeter"]["tightenVerificationRecommended"], false);

    let nested = harness.repo_dir.join("unborn");
    fs::create_dir(&nested).unwrap();
    run_git_sync(&nested, &["init", "-b", "main"]);
    let (status, failed) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/restore"),
            Some(json!({"index": 0})),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT, "{failed}");
    assert_eq!(failed["error"]["code"], "restore_failed");
    assert!(nested.join(".git").is_dir());
    fs::remove_dir_all(nested).unwrap();

    let (st, restore_t1) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/restore"),
            Some(json!({ "turnId": t1_id })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{restore_t1}");

    fs::write(
        harness.repo_dir.join("src/lib.rs"),
        "pub fn v() -> i32 { 2 }\n",
    )
    .expect("modify lib.rs");
    fs::write(harness.repo_dir.join("added_after_t1.txt"), "new file\n").expect("create file");
    std::os::unix::fs::symlink("src/lib.rs", harness.repo_dir.join("added_symlink"))
        .expect("create symlink");

    let (st, msg2) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "Step 2 follow-up" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{msg2}");
    let t2_id = msg2["turnId"].as_str().expect("turn2 id").to_string();
    let _ = wait_for_session_idle(&harness, &sid).await;
    let cps_after_t2 = wait_for_checkpoint_count(&harness, &sid, 3).await;
    assert_eq!(cps_after_t2[2]["index"], 2);
    assert_eq!(cps_after_t2[2]["turnId"], t2_id);

    fs::write(
        harness.repo_dir.join("src/lib.rs"),
        "pub fn v() -> i32 { 999 }\n",
    )
    .expect("dirty lib.rs");
    fs::write(harness.repo_dir.join("should_be_deleted.txt"), "temp\n").expect("temp file");

    let (st, bad_restore) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/restore"),
            Some(json!({ "turnId": t1_id, "index": 0 })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_restore}");

    let (st, bad_path) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/restore"),
            Some(json!({ "index": 0, "paths": ["../escape.txt"] })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_path}");
    assert_eq!(bad_path["error"]["code"], "invalid_path");

    let (st, restored) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/restore"),
            Some(json!({ "turnId": t2_id })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{restored}");
    assert_eq!(restored["index"], 1);
    assert!(
        !harness.repo_dir.join("added_after_t1.txt").exists(),
        "file added before turn 2 should be deleted when restoring before turn 2"
    );
    assert!(
        !harness.repo_dir.join("should_be_deleted.txt").exists(),
        "dirty untracked file should be deleted"
    );
    assert!(
        fs::symlink_metadata(harness.repo_dir.join("added_symlink")).is_err(),
        "symlink added before turn 2 should be unlinked when restoring before turn 2"
    );
    let (_, after) = harness.call(Method::GET, &project_state, None).await;
    assert!(
        after["lessons"]
            .as_array()
            .unwrap()
            .iter()
            .any(|lesson| lesson["text"].as_str().unwrap().starts_with("[rollback]"))
    );
    assert!(after["slopMeter"]["activeLessonCount"].as_u64().unwrap() >= 5);
    assert_eq!(after["slopMeter"]["tightenVerificationRecommended"], true);
    assert_eq!(after["slopMeter"]["weeklyThreshold"], 5);
    let (st, hold_msg) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "HOLD_RESTORE_TEST active guard" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{hold_msg}");
    let hold_flag = harness.root.join("holding");
    tokio::time::timeout(Duration::from_secs(5), async {
        while !hold_flag.exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("provider started holding");
    let (st, running_err) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/restore"),
            Some(json!({ "index": 0 })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{running_err}");
    assert_eq!(running_err["error"]["code"], "turn_running");
    fs::write(harness.root.join("release"), b"go").expect("release hold");
    let _ = wait_for_session_idle(&harness, &sid).await;
    assert_eq!(
        fs::read_to_string(harness.repo_dir.join("src/lib.rs")).expect("read lib.rs"),
        "pub fn v() -> i32 { 1 }\n"
    );

    let (st, restored_cp2) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/restore"),
            Some(json!({ "index": 2 })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{restored_cp2}");
    assert_eq!(restored_cp2["index"], 2);
    assert_eq!(
        fs::read_to_string(harness.repo_dir.join("src/lib.rs")).expect("read lib.rs"),
        "pub fn v() -> i32 { 2 }\n"
    );
    fs::write(
        harness.repo_dir.join("dirty_after_cp.txt"),
        "later dirty edit\n",
    )
    .expect("dirty file after cp3");

    let (st, blank_note) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/handoff"),
            Some(json!({ "provider": "claude", "note": "   \t\n  " })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{blank_note}");
    assert_eq!(blank_note["error"]["code"], "invalid_request");

    let (st, over_note) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/handoff"),
            Some(json!({ "provider": "claude", "note": "x".repeat(4_001) })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{over_note}");
    assert_eq!(over_note["error"]["code"], "invalid_request");

    let (st, handoff) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/handoff"),
            Some(json!({ "provider": "claude", "note": "Add edge-case tests" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{handoff}");
    let handoff_id = handoff["sessionId"]
        .as_str()
        .expect("handoff id")
        .to_string();
    let handoff_sess = wait_for_session_idle(&harness, &handoff_id).await;
    assert_eq!(handoff_sess["provider"], "claude");
    assert_eq!(handoff_sess["forkedFrom"]["kind"], "handoff");
    assert_eq!(handoff_sess["forkedFrom"]["sessionId"], sid);
    assert_eq!(handoff_sess["forkedFrom"]["checkpoint"], 3);
    let handoff_prov = harness
        .server()
        .state()
        .db
        .as_ref()
        .expect("server db")
        .get_policy_flag(&format!("last_turn_prov:{handoff_id}"))
        .expect("read handoff provenance");
    assert_eq!(
        handoff_prov.as_deref(),
        Some("owner:1"),
        "a derived session records the provenance of its first turn"
    );
    let wt_path = PathBuf::from(
        handoff_sess["worktreePath"]
            .as_str()
            .expect("handoff worktree"),
    );
    assert!(wt_path.is_dir(), "handoff worktree exists");
    assert_eq!(
        fs::read_to_string(wt_path.join("src/lib.rs")).expect("wt lib.rs"),
        "pub fn v() -> i32 { 1 }\n"
    );
    assert!(!wt_path.join("dirty_after_cp.txt").exists());
    assert!(!wt_path.join("added_after_t1.txt").exists());

    let (st, blank_focus) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/review"),
            Some(json!({ "provider": "claude", "focus": "   " })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{blank_focus}");
    assert_eq!(blank_focus["error"]["code"], "invalid_request");

    let (st, over_focus) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/review"),
            Some(json!({ "provider": "claude", "focus": "y".repeat(4_001) })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{over_focus}");
    assert_eq!(over_focus["error"]["code"], "invalid_request");

    let (st, agy_review) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/review"),
            Some(json!({ "provider": "agy" })),
        )
        .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{agy_review}");
    assert_eq!(agy_review["error"]["code"], "capability_unavailable");
    assert_eq!(agy_review["error"]["capability"], "providers.agy_read_only");

    let (st, review) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/review"),
            Some(json!({ "provider": "claude", "focus": "fixture-approved-review" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{review}");
    let review_id = review["sessionId"].as_str().expect("review id").to_string();
    let review_sess = wait_for_session_idle(&harness, &review_id).await;
    assert_eq!(review_sess["autonomy"], "read_only");
    assert_eq!(review_sess["planMode"], false);
    assert_eq!(review_sess["forkedFrom"]["kind"], "review");
    assert_eq!(review_sess["forkedFrom"]["sessionId"], sid);
    assert_eq!(review_sess["forkedFrom"]["checkpoint"], 3);
    let review_wt_path = PathBuf::from(
        review_sess["worktreePath"]
            .as_str()
            .expect("review worktree"),
    );
    assert_eq!(
        fs::read_to_string(review_wt_path.join("src/lib.rs")).expect("review wt lib.rs"),
        "pub fn v() -> i32 { 1 }\n"
    );
    assert!(!review_wt_path.join("dirty_after_cp.txt").exists());
    assert!(!review_wt_path.join("added_after_t1.txt").exists());
    let review_file = review_wt_path.join("src/lib.rs");
    let source_file = harness.repo_dir.join("src/lib.rs");
    let source_bytes = fs::read(&source_file).unwrap();
    let original_history = wait_for_checkpoint_count(&harness, &sid, 4).await;
    let review_history = wait_for_checkpoint_count(&harness, &review_id, 2).await;
    fs::write(&review_file, "external change\n").unwrap();
    for request in [
        json!({"index": 0, "paths": ["src/lib.rs"]}),
        json!({"turnId": review_history[1]["turnId"]}),
        json!({"index": 0}),
    ] {
        let (status, body) = harness
            .call(
                Method::POST,
                &format!("/api/sessions/{review_id}/restore"),
                Some(request),
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{body}");
        assert_eq!(body["error"]["code"], "session_read_only");
        assert_eq!(fs::read(&review_file).unwrap(), b"external change\n");
        assert_eq!(fs::read(&source_file).unwrap(), source_bytes);
    }
    assert_eq!(
        wait_for_checkpoint_count(&harness, &sid, 4).await,
        original_history
    );
    assert_eq!(
        wait_for_checkpoint_count(&harness, &review_id, 2).await,
        review_history
    );

    let review_path = format!("/api/sessions/{sid}/review");
    let db = harness.server().state().db.clone().unwrap();
    let request_review = |focus: &str| {
        harness.call(
            Method::POST,
            &review_path,
            Some(json!({"provider":"claude", "focus":focus})),
        )
    };
    for (focus, round, outcome) in [
        ("Check concurrency", 1, "completed"),
        ("fixture-approved-review", 2, "completed"),
        ("fixture-no-verdict", 1, "completed"),
        ("fixture-failed-review", 1, "failed"),
        ("fixture-held-review", 1, "interrupted"),
    ] {
        let (st, review) = request_review(focus).await;
        assert_eq!(st, StatusCode::OK, "{review}");
        let rid = review["sessionId"].as_str().unwrap();
        if outcome == "interrupted" {
            let (st, result) = harness
                .call(
                    Method::POST,
                    &format!("/api/sessions/{rid}/interrupt"),
                    Some(json!({})),
                )
                .await;
            assert_eq!(st, StatusCode::OK, "{result}");
        }
        wait_for_session_idle(&harness, rid).await;
        let snapshot = db.load_derived_source_snapshot(rid).unwrap();
        assert_eq!(snapshot.last_turn.unwrap().status, outcome);
        let brief = snapshot
            .root_items
            .iter()
            .find(|i| i["kind"] == "user_message")
            .unwrap()["input"]["text"]
            .as_str()
            .unwrap();
        assert!(brief.contains(&format!("Round {round} of 3")), "{brief}");
        if outcome != "completed" {
            assert!(
                !snapshot
                    .root_items
                    .iter()
                    .any(|item| item["kind"] == "assistant_message"
                        && item["text"].as_str().is_some_and(|s| !s.is_empty()))
            );
        }
    }
    let mut previous_sha = String::new();
    for round in 1..=3 {
        if round == 2 {
            let (st, _) = harness
                .call(
                    Method::POST,
                    &format!("/api/sessions/{sid}/messages"),
                    Some(json!({"text":"Validate revised source"})),
                )
                .await;
            assert_eq!(st, StatusCode::OK);
            wait_for_session_idle(&harness, &sid).await;
            wait_for_checkpoint_count(&harness, &sid, 5).await;
        }
        let (status, result) = if round == 3 {
            let (first, second) = tokio::join!(
                request_review("fixture-held-review"),
                request_review("fixture-held-review")
            );
            let (accepted, blocked) = if first.0 == StatusCode::OK {
                (first, second)
            } else {
                (second, first)
            };
            assert_eq!(blocked.0, StatusCode::CONFLICT, "{}", blocked.1);
            assert_eq!(blocked.1["error"]["code"], "turn_running");
            let (status, ledger) = harness
                .call(Method::GET, &format!("{project_state}/impossible"), None)
                .await;
            assert_eq!(status, StatusCode::OK);
            assert_eq!(ledger["proposals"], json!([]));
            fs::write(harness.root.join("release-review"), b"go").unwrap();
            accepted
        } else {
            request_review("Check revised source").await
        };
        assert_eq!(status, StatusCode::OK, "{result}");
        let rid = result["sessionId"].as_str().unwrap();
        let settled = wait_for_session_idle(&harness, rid).await;
        let head = settled["forkedFrom"]["reviewedSha"].as_str().unwrap();
        let snapshot = db.load_derived_source_snapshot(rid).unwrap();
        let brief = snapshot
            .root_items
            .iter()
            .find(|item| item["kind"] == "user_message")
            .unwrap()["input"]["text"]
            .as_str()
            .unwrap();
        for required in [
            format!("Round {round} of 3").as_str(),
            "BLOCKING: N | MAJOR: N | MINOR: N",
            "VERDICT: APPROVE | REQUEST_CHANGES",
            "[class:<name>]",
        ] {
            assert!(brief.contains(required), "{required} missing in {brief}");
        }
        assert_eq!(brief.contains("STEP_BACK_REQUIRED"), round == 3);
        if round == 3 {
            assert!(brief.contains("If BLOCKING or MAJOR defects remain"));
            assert!(
                brief.contains("stop incremental patching, step back and reconsider the approach")
            );
        }
        if round >= 2 {
            for required in [
                "diff-only",
                "Pre-existing",
                "conformance ok",
                "Do not repeat",
                &format!("git diff {previous_sha} {head}"),
            ] {
                assert!(brief.contains(required), "{required} missing in {brief}");
            }
        }
        if round == 1 {
            let (st, result) = harness
                .call(
                    Method::POST,
                    &format!("/api/sessions/{rid}/messages"),
                    Some(json!({"text":"fixture-no-verdict follow-up"})),
                )
                .await;
            assert_eq!(st, StatusCode::OK, "{result}");
            wait_for_session_idle(&harness, rid).await;
            let follow_up = db.load_derived_source_snapshot(rid).unwrap();
            assert!(
                follow_up
                    .root_items
                    .iter()
                    .any(|item| item["text"] == "No structured verdict available")
            );
        }
        if round == 2 {
            assert_ne!(previous_sha, head);
        }
        previous_sha = head.to_owned();
    }
    db.with_conn(|conn| Ok(conn.execute_batch("CREATE TEMP TRIGGER fail_review_ledger BEFORE INSERT ON self_improvement_proposals BEGIN SELECT RAISE(ABORT, 'capture failure'); END;")?)).unwrap();
    let (status, cap) = harness
        .call(
            Method::POST,
            &review_path,
            Some(json!({"provider":"claude"})),
        )
        .await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(cap["error"]["code"], "review_round_cap_reached");
    assert_eq!(cap["error"]["ledgerWriteFailed"], true);
    db.with_conn(|conn| Ok(conn.execute_batch("DROP TRIGGER fail_review_ledger")?))
        .unwrap();
    for _ in 0..2 {
        let (status, cap) = harness
            .call(
                Method::POST,
                &review_path,
                Some(json!({"provider":"claude"})),
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{cap}");
        assert_eq!(cap["error"]["code"], "review_round_cap_reached");
        assert_eq!(cap["error"]["roundCap"], 3);
        assert_eq!(cap["error"]["stepBackRequired"], true);
    }
    let (_, ledger) = harness
        .call(Method::GET, &format!("{project_state}/impossible"), None)
        .await;
    let proposals = ledger["proposals"].as_array().unwrap();
    assert_eq!(proposals.len(), 1);
    assert_eq!(proposals[0]["payload"]["sourceSessionId"], sid);
    assert_eq!(
        proposals[0]["payload"]["reasonCategory"],
        "verification_gap"
    );
    assert_eq!(proposals[0]["payload"]["roundsAttempted"], 3);

    db.with_conn(|conn| Ok(conn.execute_batch("CREATE TEMP TRIGGER fail_rollback_lesson BEFORE INSERT ON self_improvement_lessons BEGIN SELECT RAISE(ABORT, 'lesson failure'); END;")?)).unwrap();
    fs::write(harness.repo_dir.join("capture_failure_case"), "discard me").unwrap();
    let (st, restored) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/restore"),
            Some(json!({"index":0})),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(restored["lessonCaptureFailed"], true);
    assert!(!harness.repo_dir.join("capture_failure_case").exists());
    let (st, bad_promote) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/promote"),
            Some(json!({ "target": "note" })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_promote}");
    assert_eq!(bad_promote["error"]["code"], "invalid_session_mode");

    let (st, missing_cp_idx) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/restore"),
            Some(json!({ "index": 999 })),
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{missing_cp_idx}");
    assert_eq!(missing_cp_idx["error"]["code"], "checkpoint_not_found");

    let (st, missing_cp_turn) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/restore"),
            Some(json!({ "turnId": "no-such-turn" })),
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{missing_cp_turn}");
    assert_eq!(missing_cp_turn["error"]["code"], "checkpoint_not_found");

    let ctx_path = format!("/api/sessions/{sid}/context-handoff");
    let (st, unauth_ctx) = harness
        .call_as(
            "",
            Method::POST,
            &ctx_path,
            Some(json!({ "provider": "claude" })),
        )
        .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED, "{unauth_ctx}");

    let (st, ro_pair) = harness
        .call(
            Method::POST,
            "/api/network/mobile-pair",
            Some(json!({ "scope": "mobile:readonly", "allowLoopback": true })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{ro_pair}");
    let (_, ro_ex) = harness
        .call_as(
            "",
            Method::POST,
            "/api/auth/pair/exchange",
            Some(json!({
                "code": ro_pair["code"],
                "deviceName": "ro-phone",
                "host": format!("127.0.0.1:{}", harness.server().port())
            })),
        )
        .await;
    let ro_tok = ro_ex["sessionToken"].as_str().expect("ro token");
    let (st, ro_ctx) = harness
        .call_as(
            ro_tok,
            Method::POST,
            &ctx_path,
            Some(json!({ "provider": "claude" })),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{ro_ctx}");

    let other_proj_dir = harness.root.join("other-project");
    fs::create_dir_all(&other_proj_dir).expect("other proj dir");
    let (st, other_proj) = harness
        .call(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "other-ctx-proj", "path": other_proj_dir })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{other_proj}");
    let other_pid = other_proj["project"]["id"].as_str().expect("other pid");
    let (st, scope_pair) = harness
        .call(
            Method::POST,
            "/api/network/mobile-pair",
            Some(json!({
                "scope": "mobile:standard",
                "allowLoopback": true,
                "projectIds": [other_pid]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{scope_pair}");
    let (_, scope_ex) = harness
        .call_as(
            "",
            Method::POST,
            "/api/auth/pair/exchange",
            Some(json!({
                "code": scope_pair["code"],
                "deviceName": "other-phone",
                "host": format!("127.0.0.1:{}", harness.server().port())
            })),
        )
        .await;
    let scope_tok = scope_ex["sessionToken"].as_str().expect("scope token");
    let (st, foreign_ctx) = harness
        .call_as(
            scope_tok,
            Method::POST,
            &ctx_path,
            Some(json!({ "provider": "claude" })),
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{foreign_ctx}");

    let (st, secret_ctx) = harness
        .call(
            Method::POST,
            &ctx_path,
            Some(json!({
                "provider": "claude",
                "note": "use token sk-ant-api03-1234567890abcdefghijklmnop"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{secret_ctx}");
    assert_eq!(secret_ctx["error"]["code"], "secret_detected");

    let sessions_before = harness.call(Method::GET, "/api/snapshot", None).await.1["sessions"]
        .as_array()
        .expect("sessions")
        .len();
    let sess_before = harness
        .call(Method::GET, &format!("/api/sessions/{sid}"), None)
        .await
        .1["session"]
        .clone();
    let (st, noop_ctx) = harness
        .call(
            Method::POST,
            &ctx_path,
            Some(json!({
                "provider": sess_before["provider"],
                "model": sess_before["model"],
                "accountId": sess_before["accountId"]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{noop_ctx}");
    assert_eq!(noop_ctx["error"]["code"], "handoff_no_change");

    let orig_settings = af_desk_db::read_settings_json(&harness.data_dir);
    let orig_allowlist = orig_settings
        .pointer("/providers/allowlist")
        .cloned()
        .unwrap_or_else(|| json!([]));
    let (st, policy_set) = harness
        .call(
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "providers": {
                    "allowlist": [
                        { "provider": "claude", "model": "claude-sonnet-4-6", "account": "default" }
                    ]
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{policy_set}");
    let (st, policy_denied) = harness
        .call(
            Method::POST,
            &ctx_path,
            Some(json!({ "provider": "claude", "model": "not-allowed-model-xyz" })),
        )
        .await;
    assert!(
        matches!(st, StatusCode::FORBIDDEN | StatusCode::CONFLICT),
        "expected policy denial, got {st}: {policy_denied}"
    );
    assert_eq!(
        policy_denied["error"]["code"], "model_not_allowed",
        "{policy_denied}"
    );
    let (st, restore_settings) = harness
        .call(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": { "allowlist": orig_allowlist } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{restore_settings}");

    let holding_file = harness.root.join("holding");
    let release_file = harness.root.join("release");
    let _ = fs::remove_file(&holding_file);
    let _ = fs::remove_file(&release_file);
    let (st, hold_msg) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "HOLD_RESTORE_TEST" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{hold_msg}");
    let mut held_seen = false;
    for _ in 0..100 {
        if holding_file.exists() {
            held_seen = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(held_seen, "fake cli reached HOLD_RESTORE_TEST");
    let (st, busy_ctx) = harness
        .call(
            Method::POST,
            &ctx_path,
            Some(json!({ "provider": "claude" })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{busy_ctx}");
    assert_eq!(busy_ctx["error"]["code"], "turn_running");
    fs::write(&release_file, "go").expect("release hold");
    let _ = wait_for_session_idle(&harness, &sid).await;

    let db_ctx = harness.server().state().db.as_ref().expect("db").clone();
    db_ctx
        .with_conn(|conn| {
            let now = chrono::Utc::now().to_rfc3339();
            conn.execute(
                "INSERT INTO provider_accounts
                 (id, provider_kind, label, auth_mode, profile_isolation, enabled, priority, created_at, updated_at, default_display_number, display_alias)
                 VALUES ('acc-ctx-b', 'claude', 'Personal Claude', 'subscription_cli', 'host_default', 1, 1, ?1, ?1, 1, '개인 Claude')",
                [&now],
            )?;
            conn.execute(
                "INSERT INTO provider_accounts
                 (id, provider_kind, label, auth_mode, profile_isolation, enabled, priority, created_at, updated_at, default_display_number, display_alias)
                 VALUES ('acc-ctx-c', 'claude', 'user@example.com', 'subscription_cli', 'host_default', 1, 2, ?1, ?1, 2, '/Users/leak/token')",
                [&now],
            )?;
            Ok(())
        })
        .expect("seed accounts");
    let mut hop_allowlist = orig_allowlist.as_array().cloned().unwrap_or_default();
    hop_allowlist.push(json!({
        "provider": "claude",
        "model": "claude-sonnet-4-6",
        "account": "acc-ctx-b"
    }));
    hop_allowlist.push(json!({
        "provider": "claude",
        "model": "claude-opus-4-6",
        "account": "acc-ctx-c"
    }));
    hop_allowlist.push(json!({
        "provider": "codex",
        "model": "gpt-5.4",
        "account": "default"
    }));
    hop_allowlist.push(json!({
        "provider": "codex",
        "model": "gpt-5.4-mini",
        "account": "default"
    }));
    let (st, hop_policy_res) = harness
        .call(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": { "allowlist": hop_allowlist } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{hop_policy_res}");

    let (st, hop1) = harness
        .call(
            Method::POST,
            &ctx_path,
            Some(json!({
                "provider": "claude",
                "model": "claude-sonnet-4-6",
                "accountId": "no-such-account-5272"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{hop1}");
    assert_eq!(hop1["error"]["code"], "provider_account_not_found");

    let (st, mismatch_hop) = harness
        .call(
            Method::POST,
            &ctx_path,
            Some(json!({
                "provider": "codex",
                "model": "gpt-5.4",
                "accountId": "acc-ctx-b"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{mismatch_hop}");
    assert_eq!(mismatch_hop["error"]["code"], "account_provider_mismatch");

    let (st, same_pair) = harness
        .call(
            Method::POST,
            "/api/network/mobile-pair",
            Some(json!({
                "scope": "mobile:standard",
                "allowLoopback": true,
                "projectIds": [project_id]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{same_pair}");
    let (_, same_ex) = harness
        .call_as(
            "",
            Method::POST,
            "/api/auth/pair/exchange",
            Some(json!({
                "code": same_pair["code"],
                "deviceName": "same-phone",
                "host": format!("127.0.0.1:{}", harness.server().port())
            })),
        )
        .await;
    let same_tok = same_ex["sessionToken"]
        .as_str()
        .expect("same project token")
        .to_string();
    let (st, mob_denied) = harness
        .call_as(
            &same_tok,
            Method::POST,
            &ctx_path,
            Some(json!({
                "provider": "claude",
                "model": "claude-sonnet-4-6",
                "accountId": "acc-ctx-b"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{mob_denied}");
    assert_eq!(
        mob_denied["error"]["code"],
        "mobile_account_switch_forbidden"
    );
    let denied_audit_count = db_ctx
        .list_account_audit_events(None, 50)
        .expect("list account audit events")
        .into_iter()
        .filter(|ev| {
            ev.session_id.as_deref() == Some(sid.as_str())
                && ev.action == "session_context_handoff"
                && ev.outcome == "denied"
        })
        .count();
    assert!(
        denied_audit_count >= 1,
        "denied mobile context handoff must be audited"
    );

    let long_kr_note = format!(
        "Continue implementation note 5272\n{}\nEND_LONG_KR_NOTE_5272",
        "한글컨텍스트유지확인".repeat(110)
    );
    assert!(long_kr_note.chars().count() > 1_000);
    let (st, hop1) = harness
        .call(
            Method::POST,
            &ctx_path,
            Some(json!({
                "provider": "claude",
                "model": "claude-sonnet-4-6",
                "accountId": "acc-ctx-b",
                "note": long_kr_note
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{hop1}");
    assert!(
        db_ctx.get_session_account_version(&sid).unwrap_or(0) >= 2,
        "switching provider/account must increment session_account_versions"
    );
    assert_eq!(hop1["session"]["id"], sid);
    assert_eq!(hop1["session"]["provider"], "claude");
    assert_eq!(hop1["session"]["model"], "claude-sonnet-4-6");
    assert_eq!(hop1["session"]["accountId"], "acc-ctx-b");
    assert!(hop1["session"]["resumeToken"].is_null(), "{hop1}");
    assert_eq!(hop1["contextHandoff"]["seqIndex"], 1);
    assert_eq!(
        hop1["contextHandoff"]["sources"].as_array().unwrap().len(),
        1
    );
    assert_eq!(hop1["contextHandoff"]["target"]["provider"], "claude");
    assert_eq!(
        hop1["contextHandoff"]["target"]["accountDisplayName"],
        "개인 Claude"
    );
    assert_eq!(hop1["item"]["kind"], "notice");
    assert_eq!(hop1["item"]["code"], "context_handoff");
    assert!(
        db_ctx
            .has_session_account_reseed(&sid)
            .expect("reseed flag"),
        "switching provider/account must arm session_account_reseed"
    );

    let (st, post_hop_msg) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "after-hop-1-check" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{post_hop_msg}");
    let _ = wait_for_session_idle(&harness, &sid).await;
    let logged_args =
        fs::read_to_string(harness.root.join("provider-args")).expect("provider args");
    assert!(
        logged_args.contains("[Context Handoff Note]")
            && logged_args.contains("Continue implementation note 5272")
            && logged_args.contains("\nEND_LONG_KR_NOTE_5272"),
        "next turn must receive full multi-line >1000-char Korean context handoff note: {logged_args}"
    );
    assert!(
        logged_args.contains("[Previous Conversation Handoff]"),
        "next turn must receive previous conversation handoff: {logged_args}"
    );
    assert_eq!(
        db_ctx
            .read_pending_context_handoff_note(&sid)
            .expect("read note"),
        None,
        "handoff note must be consumed once"
    );

    let (st, hop2) = harness
        .call(
            Method::POST,
            &ctx_path,
            Some(json!({
                "provider": "claude",
                "model": "claude-opus-4-6",
                "accountId": "acc-ctx-c"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{hop2}");
    assert_eq!(hop2["contextHandoff"]["seqIndex"], 2);
    assert_eq!(
        hop2["contextHandoff"]["sources"].as_array().unwrap().len(),
        2
    );
    let c_label = hop2["contextHandoff"]["target"]["accountDisplayName"]
        .as_str()
        .expect("fallback label");
    assert!(
        !c_label.contains("user@example.com") && !c_label.contains("/Users/leak"),
        "unsafe account label leaked: {c_label}"
    );
    assert_eq!(c_label, "계정 2");

    let (st, hop3) = harness
        .call(
            Method::POST,
            &ctx_path,
            Some(json!({
                "provider": "codex",
                "model": "gpt-5.4"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{hop3}");
    assert_eq!(hop3["session"]["id"], sid);
    assert_eq!(hop3["contextHandoff"]["seqIndex"], 3);
    assert_eq!(
        hop3["contextHandoff"]["sources"].as_array().unwrap().len(),
        3
    );
    assert_eq!(hop3["contextHandoff"]["target"]["provider"], "codex");
    assert_eq!(hop3["contextHandoff"]["target"]["model"], "gpt-5.4");
    assert!(hop3["contextHandoff"]["target"]["accountId"].is_null());
    assert!(hop3["session"]["resumeToken"].is_null());

    let (st, prime_codex) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "prime-codex-resume-token" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{prime_codex}");
    let primed_sess = wait_for_session_idle(&harness, &sid).await;
    assert!(
        primed_sess["resumeToken"].is_string(),
        "codex turn must populate resumeToken before model-only switch test: {primed_sess}"
    );

    let (st, model_only_note) = harness
        .call(
            Method::POST,
            &ctx_path,
            Some(json!({
                "provider": "codex",
                "model": "gpt-5.4-mini",
                "note": "MODEL_ONLY_NOTE_5272"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{model_only_note}");
    assert_eq!(model_only_note["contextHandoff"]["seqIndex"], 4);
    assert!(
        model_only_note["session"]["resumeToken"].is_string(),
        "model-only switch must preserve resumeToken: {model_only_note}"
    );
    let _ = fs::remove_file(harness.root.join("reseed-once-done"));
    let _ = fs::remove_file(harness.root.join("provider-args-reseed"));
    let _ = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "after-model-only-switch RESEED_ONCE_MARKER" })),
        )
        .await;
    let _ = wait_for_session_idle(&harness, &sid).await;
    assert!(
        harness.root.join("reseed-once-done").exists(),
        "fake codex cli must trigger session_not_found once"
    );
    let logged_reseed = fs::read_to_string(harness.root.join("provider-args-reseed"))
        .unwrap_or_else(|e| {
            let args_all =
                fs::read_to_string(harness.root.join("provider-args")).unwrap_or_default();
            panic!("provider args on reseed retry missing ({e}); provider-args={args_all}");
        });
    assert!(
        logged_reseed.contains("RESEED_ONCE_MARKER")
            && logged_reseed.contains("[Context Handoff Note]")
            && logged_reseed.contains("MODEL_ONLY_NOTE_5272"),
        "session_not_found reseed retry must keep [Context Handoff Note]: {logged_reseed}"
    );
    let logged_after_model =
        fs::read_to_string(harness.root.join("provider-args")).expect("provider args");
    assert!(
        logged_after_model.contains("MODEL_ONLY_NOTE_5272"),
        "model-only switch with resume_token must inject note: {logged_after_model}"
    );
    assert_eq!(
        db_ctx
            .read_pending_context_handoff_note(&sid)
            .expect("read note after model-only"),
        None,
        "model-only note must be consumed once"
    );

    let (st, stale_set) = harness
        .call(
            Method::POST,
            &ctx_path,
            Some(json!({
                "provider": "codex",
                "model": "gpt-5.4",
                "note": "STALE_NOTE_TO_CLEAR_5272"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{stale_set}");
    assert_eq!(
        db_ctx
            .read_pending_context_handoff_note(&sid)
            .expect("stale note present")
            .as_deref(),
        Some("STALE_NOTE_TO_CLEAR_5272")
    );
    let (st, clear_hop) = harness
        .call(
            Method::POST,
            &ctx_path,
            Some(json!({
                "provider": "codex",
                "model": "gpt-5.4-mini"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{clear_hop}");
    assert_eq!(
        db_ctx
            .read_pending_context_handoff_note(&sid)
            .expect("stale note cleared"),
        None,
        "consecutive handoff without note must delete stale pending note"
    );

    let (st, dup_hop) = harness
        .call(
            Method::POST,
            &ctx_path,
            Some(json!({
                "provider": "codex",
                "model": "gpt-5.4-mini"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{dup_hop}");
    assert_eq!(dup_hop["error"]["code"], "handoff_no_change");

    let (st, zero_sess) = harness
        .call(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "provider": "codex",
                "purpose": "Zero-turn context handoff check"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{zero_sess}");
    let zero_sid = zero_sess["session"]["id"]
        .as_str()
        .expect("zero sid")
        .to_string();
    let (st, zero_hop) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{zero_sid}/context-handoff"),
            Some(json!({ "provider": "claude", "model": "claude-sonnet-4-6", "accountId": "acc-ctx-b" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{zero_hop}");
    let (st, zero_win) = harness
        .call(
            Method::GET,
            &format!("/api/sessions/{zero_sid}/snapshot?turns=5"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{zero_win}");
    assert!(
        zero_win["items"]
            .as_array()
            .expect("zero snapshot items")
            .iter()
            .any(|rec| rec["item"]["code"] == "context_handoff"),
        "0-turn session ?turns=5 snapshot must include context_handoff divider: {zero_win}"
    );
    let (st, archived_zero) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{zero_sid}/archive"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{archived_zero}");
    let zero_before_arch_hop = db_ctx.get_session(&zero_sid).expect("zero session before");
    let zero_hop_count_before: i64 = db_ctx
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM session_context_handoffs WHERE session_id = ?1",
                [&zero_sid],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("zero hop count before");
    let (st, arch_nochange) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{zero_sid}/context-handoff"),
            Some(json!({ "provider": "claude", "model": "claude-sonnet-4-6", "accountId": "acc-ctx-b" })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{arch_nochange}");
    assert_eq!(arch_nochange["error"]["code"], "session_archived");
    let (st, arch_policy) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{zero_sid}/context-handoff"),
            Some(json!({ "provider": "codex", "model": "not-allowed-model-xyz" })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{arch_policy}");
    assert_eq!(arch_policy["error"]["code"], "session_archived");
    let zero_after_arch_hop = db_ctx.get_session(&zero_sid).expect("zero session after");
    assert_eq!(zero_after_arch_hop.provider, zero_before_arch_hop.provider);
    assert_eq!(zero_after_arch_hop.model, zero_before_arch_hop.model);
    assert_eq!(
        zero_after_arch_hop.account_id,
        zero_before_arch_hop.account_id
    );
    let zero_hop_count_after: i64 = db_ctx
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM session_context_handoffs WHERE session_id = ?1",
                [&zero_sid],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("zero hop count after");
    assert_eq!(zero_hop_count_after, zero_hop_count_before);
    let (st, fork_res) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{sid}/fork"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{fork_res}");
    let fork_sid = fork_res["sessionId"]
        .as_str()
        .expect("fork sid")
        .to_string();
    let (st, fork_hop) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{fork_sid}/context-handoff"),
            Some(json!({
                "provider": "claude",
                "model": "claude-sonnet-4-6",
                "accountId": "acc-ctx-b",
                "note": "FORK_NOTE_5272"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{fork_hop}");
    let _ = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{fork_sid}/messages"),
            Some(json!({ "text": "after-fork-handoff" })),
        )
        .await;
    let _ = wait_for_session_idle(&harness, &fork_sid).await;
    let logged_after_fork =
        fs::read_to_string(harness.root.join("provider-args")).expect("provider args");
    assert!(
        logged_after_fork.contains("FORK_NOTE_5272"),
        "forked session must receive context_handoff_note: {logged_after_fork}"
    );

    drop(db_ctx);
    drop(db);
    harness.restart().await;
    let (st, after_detail) = harness
        .call(Method::GET, &format!("/api/sessions/{sid}"), None)
        .await;
    assert_eq!(st, StatusCode::OK, "{after_detail}");
    assert_eq!(after_detail["session"]["contextHandoff"]["seqIndex"], 6);
    assert_eq!(
        after_detail["session"]["contextHandoff"]["sources"]
            .as_array()
            .unwrap()
            .len(),
        6
    );
    assert_eq!(
        after_detail["session"]["contextHandoff"]["target"]["provider"],
        "codex"
    );
    let (st, after_snap) = harness
        .call(Method::GET, &format!("/api/sessions/{sid}/snapshot"), None)
        .await;
    assert_eq!(st, StatusCode::OK, "{after_snap}");
    assert_eq!(after_snap["session"]["contextHandoff"]["seqIndex"], 6);
    let dividers: Vec<&Value> = after_snap["items"]
        .as_array()
        .expect("snapshot items")
        .iter()
        .filter(|rec| rec["item"]["code"] == "context_handoff")
        .collect();
    assert_eq!(dividers.len(), 6, "{dividers:?}");
    assert_eq!(dividers[5]["item"]["data"]["seqIndex"], 6);
    assert_eq!(
        dividers[5]["item"]["data"]["sources"]
            .as_array()
            .unwrap()
            .len(),
        6
    );
    let (st, post_restart_pair) = harness
        .call(
            Method::POST,
            "/api/network/mobile-pair",
            Some(json!({
                "scope": "mobile:standard",
                "allowLoopback": true,
                "projectIds": [project_id]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{post_restart_pair}");
    let (_, post_restart_ex) = harness
        .call_as(
            "",
            Method::POST,
            "/api/auth/pair/exchange",
            Some(json!({
                "code": post_restart_pair["code"],
                "deviceName": "same-phone-after-restart",
                "host": format!("127.0.0.1:{}", harness.server().port())
            })),
        )
        .await;
    let same_tok = post_restart_ex["sessionToken"]
        .as_str()
        .expect("re-paired same project token")
        .to_string();
    let (st, mob_detail) = harness
        .call_as(
            &same_tok,
            Method::GET,
            &format!("/api/sessions/{sid}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{mob_detail}");
    assert!(
        !mob_detail.to_string().contains("개인 Claude"),
        "non-owner GET /api/sessions/:id leaked user alias: {mob_detail}"
    );
    let (st, mob_snap) = harness
        .call_as(
            &same_tok,
            Method::GET,
            &format!("/api/sessions/{sid}/snapshot"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{mob_snap}");
    assert!(
        !mob_snap.to_string().contains("개인 Claude"),
        "non-owner GET /api/sessions/:id/snapshot leaked user alias: {mob_snap}"
    );
    let (st, mob_list) = harness
        .call_as(&same_tok, Method::GET, "/api/sessions", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{mob_list}");
    assert!(
        mob_list
            .as_array()
            .expect("list sessions")
            .iter()
            .any(|s| s["id"] == sid && s["contextHandoff"]["seqIndex"] == 6)
    );
    assert!(
        !mob_list.to_string().contains("개인 Claude"),
        "non-owner GET /api/sessions leaked user alias: {mob_list}"
    );
    let root_tid = after_snap["threads"]
        .as_array()
        .expect("snapshot threads")
        .iter()
        .find(|t| t["parentThreadId"].is_null())
        .or_else(|| after_snap["threads"].as_array().and_then(|arr| arr.first()))
        .and_then(|t| t["id"].as_str())
        .expect("root thread id");
    let (st, mob_thread_items) = harness
        .call_as(
            &same_tok,
            Method::GET,
            &format!("/api/sessions/{sid}/threads/{root_tid}/items?limit=100"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{mob_thread_items}");
    assert!(
        mob_thread_items.to_string().contains("context_handoff"),
        "thread items must include context_handoff divider: {mob_thread_items}"
    );
    assert!(
        !mob_thread_items.to_string().contains("개인 Claude"),
        "non-owner GET /api/sessions/:id/threads/:tid/items leaked user alias: {mob_thread_items}"
    );
    let q_ctx: String = url::form_urlencoded::byte_serialize("컨텍스트".as_bytes()).collect();
    let q_alias: String = url::form_urlencoded::byte_serialize("개인 Claude".as_bytes()).collect();
    let (st, owner_search_ctx) = harness
        .call(
            Method::GET,
            &format!("/api/search/transcripts?q={q_ctx}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{owner_search_ctx}");
    assert!(
        owner_search_ctx.to_string().contains("컨텍스트 인계"),
        "search must find context_handoff divider: {owner_search_ctx}"
    );
    assert!(
        !owner_search_ctx.to_string().contains("개인 Claude"),
        "owner search snippet must not index user alias: {owner_search_ctx}"
    );
    let (st, mob_search_ctx) = harness
        .call_as(
            &same_tok,
            Method::GET,
            &format!("/api/search/transcripts?q={q_ctx}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{mob_search_ctx}");
    assert!(
        !mob_search_ctx.to_string().contains("개인 Claude"),
        "non-owner search snippet leaked user alias: {mob_search_ctx}"
    );
    let (st, mob_search_alias) = harness
        .call_as(
            &same_tok,
            Method::GET,
            &format!("/api/search/transcripts?q={q_alias}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{mob_search_alias}");
    assert!(
        mob_search_alias["hits"]
            .as_array()
            .is_some_and(Vec::is_empty),
        "search for user alias must not match context_handoff divider: {mob_search_alias}"
    );
    let (st, global_snap) = harness.call(Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK, "{global_snap}");
    let all_sessions = global_snap["sessions"].as_array().expect("global sessions");
    assert_eq!(
        all_sessions.len(),
        sessions_before + 2,
        "only explicit zero_sess and fork_sess may be added"
    );
    let global_s = all_sessions
        .iter()
        .find(|s| s["id"] == sid)
        .expect("sid in global snapshot");
    assert_eq!(global_s["contextHandoff"]["seqIndex"], 6);

    let (st, allow_mob_res) = harness
        .call(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "mobile": { "allowConversationAccountSwitch": true } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{allow_mob_res}");
    let (st, mob_allowed_hop) = harness
        .call_as(
            &same_tok,
            Method::POST,
            &ctx_path,
            Some(json!({
                "provider": "claude",
                "model": "claude-sonnet-4-6",
                "accountId": "acc-ctx-b"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{mob_allowed_hop}");
    assert_eq!(mob_allowed_hop["contextHandoff"]["seqIndex"], 7);
    assert!(
        !mob_allowed_hop.to_string().contains("개인 Claude"),
        "non-owner POST context-handoff response leaked user alias: {mob_allowed_hop}"
    );
    let db_post_restart = harness
        .server()
        .state()
        .db
        .as_ref()
        .expect("db post restart")
        .clone();
    let allowed_audit_count = db_post_restart
        .list_account_audit_events(None, 50)
        .expect("list account audit events post restart")
        .into_iter()
        .filter(|ev| {
            ev.session_id.as_deref() == Some(sid.as_str())
                && ev.action == "session_context_handoff"
                && ev.outcome == "allowed"
        })
        .count();
    assert!(
        allowed_audit_count >= 1,
        "allowed mobile context handoff must be audited"
    );
    let (st, disallow_mob_res) = harness
        .call(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "mobile": { "allowConversationAccountSwitch": false } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{disallow_mob_res}");

    db_post_restart
        .with_conn(|conn| {
            let now = chrono::Utc::now().to_rfc3339();
            conn.execute(
                "INSERT INTO provider_accounts
                 (id, provider_kind, label, auth_mode, profile_isolation, enabled, priority, created_at, updated_at, default_display_number, display_alias)
                 VALUES ('acc-ctx-unver', 'claude', 'Unverified Sub', 'subscription_cli', 'host_default', 1, 3, ?1, ?1, 3, '미검증')",
                [&now],
            )?;
            conn.execute(
                "INSERT INTO provider_accounts
                 (id, provider_kind, label, auth_mode, profile_isolation, enabled, priority, created_at, updated_at, default_display_number, display_alias)
                 VALUES ('acc-ctx-ver', 'claude', 'Verified Sub', 'subscription_cli', 'host_default', 1, 4, ?1, ?1, 4, '검증됨')",
                [&now],
            )?;
            conn.execute(
                "INSERT INTO provider_accounts
                 (id, provider_kind, label, auth_mode, vault_secret_ref, profile_isolation, enabled, priority, created_at, updated_at, default_display_number, display_alias)
                 VALUES ('acc-ctx-api', 'claude', 'API Key Claude', 'api_key', 'vault:test-acc-ctx-api', 'host_default', 1, 5, ?1, ?1, 5, 'API키')",
                [&now],
            )?;
            Ok(())
        })
        .expect("seed multi-account test accounts");
    let now_probe = chrono::Utc::now().to_rfc3339();
    let probes_json = json!({
        "acc-ctx-ver": {
            "authState": "ready",
            "lastCheckedAt": now_probe,
            "verificationState": "verified",
            "isolationStatus": "isolated"
        }
    });
    fs::write(
        harness.data_dir.join("provider-account-probes.json"),
        serde_json::to_vec_pretty(&probes_json).expect("probes json"),
    )
    .expect("write probes json");
    hop_allowlist.push(
        json!({ "provider": "claude", "model": "claude-opus-4-6", "account": "acc-ctx-unver" }),
    );
    hop_allowlist.push(
        json!({ "provider": "claude", "model": "claude-opus-4-6", "account": "acc-ctx-ver" }),
    );
    hop_allowlist.push(
        json!({ "provider": "claude", "model": "claude-opus-4-6", "account": "acc-ctx-api" }),
    );
    let (st, multi_on) = harness
        .call(
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "providers": {
                    "multiAccountLogin": true,
                    "allowlist": hop_allowlist
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{multi_on}");
    let (st, unver_res) = harness
        .call(
            Method::POST,
            &ctx_path,
            Some(json!({
                "provider": "claude",
                "model": "claude-opus-4-6",
                "accountId": "acc-ctx-unver"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{unver_res}");
    assert_eq!(unver_res["error"]["code"], "account_identity_unverified");
    let (st, sel_req_res) = harness
        .call(
            Method::POST,
            &ctx_path,
            Some(json!({
                "provider": "claude",
                "model": "claude-opus-4-6",
                "accountId": Value::Null
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{sel_req_res}");
    assert_eq!(sel_req_res["error"]["code"], "account_selection_required");
    let (st, ver_res) = harness
        .call(
            Method::POST,
            &ctx_path,
            Some(json!({
                "provider": "claude",
                "model": "claude-opus-4-6",
                "accountId": "acc-ctx-ver"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{ver_res}");
    assert_eq!(ver_res["contextHandoff"]["seqIndex"], 8);
    let (st, api_res) = harness
        .call(
            Method::POST,
            &ctx_path,
            Some(json!({
                "provider": "claude",
                "model": "claude-opus-4-6",
                "accountId": "acc-ctx-api"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{api_res}");
    assert_eq!(api_res["contextHandoff"]["seqIndex"], 9);
    let (st, restore_after_hops) = harness
        .call(
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "providers": {
                    "multiAccountLogin": false,
                    "allowlist": orig_allowlist
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{restore_after_hops}");

    harness.shutdown().await;
}

#[tokio::test]
async fn everyday_promote_and_guards_real_server_journey() {
    let harness = DerivedHarness::start("promote").await;
    harness.install_provider(SupportedProvider::Codex);
    let project_target = harness.root.join("promoted-proj");
    init_git_repo(&project_target);

    let fake_af = harness.bin_dir.join("af");
    let fake_af_body = format!(
        r#"#!/bin/sh
set -eu
if [ "${{1:-}}" = "state-root" ]; then
  printf '{{"resolved":"{state_root}","source":"env"}}\n'
  exit 0
fi
if [ "${{1:-}}" = "project" ] && [ "${{2:-}}" = "add" ]; then
  printf '{{"project":{{"id":"proj-promoted-1","path":"%s"}}}}\n' "$3"
  exit 0
fi
exit 1
"#,
        state_root = harness.root.join("state-root").display(),
    );
    fs::write(&fake_af, fake_af_body).expect("write fake af");
    fs::set_permissions(&fake_af, fs::Permissions::from_mode(0o755)).expect("chmod fake af");
    let lock_json = json!({
        "schema": 1,
        "af": { "path": fake_af }
    });
    fs::write(
        harness.data_dir.join("tools.lock.json"),
        serde_json::to_vec_pretty(&lock_json).expect("lock json"),
    )
    .expect("write tools.lock.json");

    let (st, ev_sess) = harness
        .call(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "role": "agent",
                "provider": "codex",
                "sessionMode": "ideation",
                "purpose": "Explore product ideas",
                "input": { "text": "Should we build offline sync?" },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{ev_sess}");
    let ev_id = ev_sess["sessionId"]
        .as_str()
        .expect("everyday id")
        .to_string();
    let _ = wait_for_session_idle(&harness, &ev_id).await;

    let (st, no_git) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{ev_id}/handoff"),
            Some(json!({ "provider": "codex" })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{no_git}");
    assert_eq!(no_git["error"]["code"], "everyday_session_no_git");

    let (st, note) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{ev_id}/promote"),
            Some(json!({ "target": "note", "filename": "offline-sync-note" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{note}");
    assert_eq!(note["target"], "note");
    assert_eq!(note["fileName"], "offline-sync-note.md");
    let note_path = PathBuf::from(note["path"].as_str().expect("note path"));
    assert!(note_path.is_file());
    assert!(
        note["markdown"]
            .as_str()
            .unwrap_or("")
            .contains("Should we build offline sync?")
    );

    let (st, dup) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{ev_id}/promote"),
            Some(json!({ "target": "note", "filename": "offline-sync-note.md" })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{dup}");
    assert_eq!(dup["error"]["code"], "file_already_exists");

    let (st, bad_fn) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{ev_id}/promote"),
            Some(json!({ "target": "note", "filename": "../escape.md" })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_fn}");
    assert_eq!(bad_fn["error"]["code"], "invalid_filename");

    let (st, prd) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{ev_id}/promote"),
            Some(json!({ "target": "prd" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{prd}");
    assert_eq!(prd["target"], "prd");
    assert!(PathBuf::from(prd["path"].as_str().expect("prd path")).is_file());

    let (st, proj_promote) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{ev_id}/promote"),
            Some(json!({ "target": "project", "path": project_target })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{proj_promote}");
    assert_eq!(proj_promote["target"], "project");
    assert_eq!(proj_promote["action"], "registered_project");
    assert_eq!(proj_promote["projectId"], "proj-promoted-1");
    assert_eq!(proj_promote["afStartDraft"]["projectId"], "proj-promoted-1");
    assert!(PathBuf::from(proj_promote["prdPath"].as_str().expect("prdPath")).is_file());

    let db_af = Arc::clone(harness.server().state().db.as_ref().expect("server db"));
    let target_c = project_target.clone();
    let af_sess = tokio::task::spawn_blocking(move || {
        let (sess, _) = db_af.create_session(
            &json!({
                "role": "agent",
                "provider": "codex",
                "purpose": "Managed af run",
                "cwd": target_c,
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )?;
        db_af.with_write_tx(|tx| {
            tx.execute(
                "UPDATE sessions SET af_run = 'run-123' WHERE id = ?1",
                af_desk_db::rusqlite::params![sess.id],
            )?;
            Ok(())
        })?;
        Ok::<_, af_desk_db::DbError>(sess)
    })
    .await
    .expect("join")
    .expect("create af session");
    let (st, af_refusal) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{}/restore", af_sess.id),
            Some(json!({ "index": 0 })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{af_refusal}");
    assert_eq!(af_refusal["error"]["code"], "af_session_unsupported");

    let (st, ev_restore_refusal) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{ev_id}/restore"),
            Some(json!({ "index": 0 })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{ev_restore_refusal}");
    assert_eq!(
        ev_restore_refusal["error"]["code"],
        "everyday_session_no_git"
    );

    let non_git_dir = harness.root.join("plain-dir-restore");
    fs::create_dir_all(&non_git_dir).expect("create non-git dir");
    let db_solo = Arc::clone(harness.server().state().db.as_ref().expect("server db"));
    let non_git_c = non_git_dir.clone();
    let solo_cp_sess = tokio::task::spawn_blocking(move || {
        let (s2, _) = db_solo.create_session(
            &json!({
                "role": "agent",
                "provider": "codex",
                "purpose": "Solo turn without baseline",
                "cwd": non_git_c,
            }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )?;
        db_solo.insert_session_checkpoint(
            &s2.id,
            0,
            "refs/codeden/checkpoints/solo/0",
            "0000000000000000000000000000000000000000",
            Some("solo-turn-0"),
            "2026-01-01T00:00:00Z",
        )?;
        Ok::<_, af_desk_db::DbError>(s2)
    })
    .await
    .expect("join")
    .expect("create solo cp session");

    let (st, no_base_err) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{}/restore", solo_cp_sess.id),
            Some(json!({ "turnId": "solo-turn-0" })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{no_base_err}");
    assert_eq!(no_base_err["error"]["code"], "no_baseline");

    let (st, bad_proj_path) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{ev_id}/promote"),
            Some(json!({ "target": "project", "path": "relative/proj" })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_proj_path}");
    assert_eq!(bad_proj_path["error"]["code"], "invalid_project_path");

    let empty_git_dir = harness.root.join("empty-git-repo");
    fs::create_dir_all(&empty_git_dir).expect("mkdir empty-git");
    run_git_sync(&empty_git_dir, &["init", "-q"]);
    let db_neg = Arc::clone(harness.server().state().db.as_ref().expect("server db"));
    let empty_c = empty_git_dir.clone();
    let target_neg = project_target.clone();
    let (empty_sid, missing_br_sid, arch_pid) = tokio::task::spawn_blocking(move || {
        let (proj, _) = db_neg.create_project(&json!({ "id": "proj-arch-1", "path": target_neg }))?;
        db_neg.with_write_tx(|tx| {
            tx.execute(
                "UPDATE projects SET archived_at = '2026-01-01T00:00:00Z' WHERE id = ?1",
                af_desk_db::rusqlite::params![proj.id],
            )?;
            Ok(())
        })?;
        let (s1, _) = db_neg.create_session(&json!({
            "role": "agent",
            "provider": "codex",
            "purpose": "Empty repo",
            "cwd": empty_c,
        }), af_desk_db::UsageInitiatorKind::Unknown)?;
        let (s2, _) = db_neg.create_session(&json!({
            "role": "agent",
            "provider": "codex",
            "purpose": "Missing branch",
            "cwd": target_neg,
            "worktreePath": target_neg,
            "branch": "nonexistent-branch-for-test",
        }), af_desk_db::UsageInitiatorKind::Unknown)?;
        db_neg.with_write_tx(|tx| {
            tx.execute(
                "UPDATE sessions SET branch = 'nonexistent-branch-for-test' WHERE id = ?1",
                af_desk_db::rusqlite::params![s2.id],
            )?;
            for sid in [&s1.id, &s2.id] {
                tx.execute(
                    "INSERT INTO turns (session_id, id, thread_id, status, started_at, kind) VALUES (?1, ?2, ?3, 'completed', '2026-01-01T00:00:00Z', 'turn')",
                    af_desk_db::rusqlite::params![sid, format!("t-{sid}"), format!("th-{sid}")],
                )?;
            }
            Ok(())
        })?;
        Ok::<_, af_desk_db::DbError>((s1.id, s2.id, proj.id))
    })
    .await
    .expect("join")
    .expect("seed negative fixtures");

    let (st, arch_err) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{ev_id}/promote"),
            Some(json!({ "target": "project", "projectId": arch_pid })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{arch_err}");
    assert_eq!(arch_err["error"]["code"], "project_archived");

    let (st, fork_err) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{empty_sid}/handoff"),
            Some(json!({ "provider": "codex" })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{fork_err}");
    assert_eq!(fork_err["error"]["code"], "fork_unsupported");

    let (st, wt_err) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{missing_br_sid}/handoff"),
            Some(json!({ "provider": "codex" })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{wt_err}");
    assert_eq!(wt_err["error"]["code"], "worktree_setup_failed");

    let cp1_repo = harness.root.join("cp1-materialization-repo");
    init_git_repo(&cp1_repo);
    fs::write(cp1_repo.join("src/lib.rs"), "pub fn v() -> i32 { 10 }\n").expect("write cp1 lib");
    fs::write(cp1_repo.join("cp1_only.txt"), "from checkpoint 1\n").expect("write cp1 file");
    let (st, cp1_proj) = harness
        .call(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "cp1-proj", "path": cp1_repo })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{cp1_proj}");
    let cp1_proj_id = cp1_proj["project"]["id"]
        .as_str()
        .expect("cp1 project id")
        .to_string();
    let (st, cp1_sess_resp) = harness
        .call(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": cp1_proj_id,
                "role": "agent",
                "provider": "codex",
                "purpose": "Verify checkpoint 1 materialization",
                "cwd": cp1_repo,
                "input": { "text": "Write checkpoint 1 state" },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{cp1_sess_resp}");
    let cp1_sid = cp1_sess_resp["sessionId"]
        .as_str()
        .expect("cp1 session id")
        .to_string();
    let _ = wait_for_session_idle(&harness, &cp1_sid).await;
    let cp1_cps = wait_for_checkpoint_count(&harness, &cp1_sid, 2).await;
    assert_eq!(cp1_cps.last().and_then(|c| c["index"].as_i64()), Some(1));

    fs::write(cp1_repo.join("src/lib.rs"), "pub fn v() -> i32 { 999 }\n").expect("dirty lib");
    fs::write(cp1_repo.join("cp1_only.txt"), "dirty overwrite\n").expect("dirty cp1 file");
    fs::write(cp1_repo.join("dirty_after_cp1.txt"), "dirty extra\n").expect("dirty extra");

    let (st, cp1_handoff) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{cp1_sid}/handoff"),
            Some(json!({ "provider": "claude", "note": "n".repeat(4_000) })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{cp1_handoff}");
    let cp1_ho_sess = wait_for_session_idle(
        &harness,
        cp1_handoff["sessionId"].as_str().expect("cp1 handoff id"),
    )
    .await;
    assert_eq!(cp1_ho_sess["forkedFrom"]["checkpoint"], 1);
    let cp1_ho_wt = PathBuf::from(cp1_ho_sess["worktreePath"].as_str().expect("cp1 ho wt"));
    assert_eq!(
        fs::read_to_string(cp1_ho_wt.join("src/lib.rs")).expect("cp1 ho lib"),
        "pub fn v() -> i32 { 10 }\n"
    );
    assert_eq!(
        fs::read_to_string(cp1_ho_wt.join("cp1_only.txt")).expect("cp1 ho file"),
        "from checkpoint 1\n"
    );
    assert!(!cp1_ho_wt.join("dirty_after_cp1.txt").exists());

    let (st, cp1_review) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{cp1_sid}/review"),
            Some(json!({ "provider": "claude", "focus": "f".repeat(4_000) })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{cp1_review}");
    let cp1_rv_sess = wait_for_session_idle(
        &harness,
        cp1_review["sessionId"].as_str().expect("cp1 review id"),
    )
    .await;
    assert_eq!(cp1_rv_sess["forkedFrom"]["checkpoint"], 1);
    let cp1_rv_wt = PathBuf::from(cp1_rv_sess["worktreePath"].as_str().expect("cp1 rv wt"));
    assert_eq!(
        fs::read_to_string(cp1_rv_wt.join("src/lib.rs")).expect("cp1 rv lib"),
        "pub fn v() -> i32 { 10 }\n"
    );
    assert_eq!(
        fs::read_to_string(cp1_rv_wt.join("cp1_only.txt")).expect("cp1 rv file"),
        "from checkpoint 1\n"
    );
    assert!(!cp1_rv_wt.join("dirty_after_cp1.txt").exists());

    harness.shutdown().await;
}

#[tokio::test]
async fn disabled_class_b_omits_project_learnings_at_provider_entry() {
    if std::env::var("AFDESK_B_OFF").as_deref() != Ok("1") {
        let output = std::process::Command::new(std::env::current_exe().unwrap())
            .args([
                "--exact",
                "disabled_class_b_omits_project_learnings_at_provider_entry",
                "--nocapture",
            ])
            .env("AFDESK_B_OFF", "1")
            .output()
            .unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }
    let harness = DerivedHarness::start("class-b-off").await;
    harness.install_provider(SupportedProvider::Codex);
    init_git_repo(&harness.repo_dir);
    let (st, project) = harness
        .call(
            Method::POST,
            "/api/projects",
            Some(json!({"name":"Disabled loop","path":harness.repo_dir})),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);
    let pid = project["project"]["id"].as_str().unwrap();
    let (st, _) = harness
        .call(
            Method::PATCH,
            "/api/settings",
            Some(json!({"selfImprovement":{"enabled":true,"captureReviewLessons":true}})),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let project_state = format!("/api/projects/{pid}/self-improvement");
    let (st, err) = harness
        .call(
            Method::POST,
            &format!("{project_state}/lessons"),
            Some(json!({"text":"Blocked sentinel lesson"})),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{err}");
    assert_eq!(err["error"]["code"], "class_b_disabled");
    harness
        .server()
        .state()
        .db
        .as_ref()
        .expect("server db")
        .upsert_self_improvement_lesson(pid, "Previously saved sentinel lesson", None)
        .expect("seed lesson");
    let (st, state) = harness.call(Method::GET, &project_state, None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(state["slopMeter"]["activeLessonCount"], 1);
    let path = format!("/api/projects/{pid}/self-improvement/impossible");
    let (st, err) = harness.call(Method::POST, &path, Some(json!({}))).await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(err["error"]["code"], "class_b_disabled");
    let (st, err) = harness.call(Method::GET, &path, None).await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(err["error"]["code"], "class_b_disabled");
    let (st, session) = harness.call(Method::POST, "/api/sessions", Some(json!({"provider":"codex","projectId":pid,"role":"agent","purpose":"Verify disabled context","cwd":harness.repo_dir,"input":{"text":"Confirm delivery sentinel"}}))).await;
    assert_eq!(st, StatusCode::CREATED, "{session}");
    let settled = wait_for_session_idle(&harness, session["sessionId"].as_str().unwrap()).await;
    assert_eq!(settled["status"], "idle");
    let args = fs::read_to_string(harness.root.join("provider-args")).unwrap();
    assert!(args.contains("Confirm delivery sentinel"));
    assert!(
        !args.contains("[Project Learnings]") && !args.contains("Previously saved sentinel lesson")
    );
    harness.shutdown().await;
}

fn count_derived_branches(repo_dir: &Path) -> usize {
    let out = run_git_sync(repo_dir, &["branch", "--list", "codeden/*"]);
    out.lines().filter(|line| !line.trim().is_empty()).count()
}

fn count_derived_worktrees(data_dir: &Path) -> usize {
    let derived_dir = data_dir
        .parent()
        .expect("data parent")
        .join(format!(
            "{}-workspaces",
            data_dir
                .file_name()
                .and_then(|n| n.to_str())
                .expect("data dir name")
        ))
        .join("derived");
    fs::read_dir(derived_dir)
        .map(|entries| entries.flatten().count())
        .unwrap_or(0)
}

fn install_fake_agy_acp_cli(harness: &DerivedHarness) {
    let bin_path = harness
        .bin_dir
        .join(SupportedProvider::Agy.descriptor().binary_name);
    let root_str = harness.root.display();
    let script = format!(
        r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
printf '%s\n' "$@" >> "{root_str}/agy-calls"
if [ "${{1:-}}" = "acp" ]; then
  while IFS= read -r line; do
    case "$line" in
      *'"id":'*)
        id=${{line#*'"id":'}}
        id=${{id%%[!0-9]*}}
        ;;
      *)
        id=""
        ;;
    esac
    case "$line" in
      *'"method":"initialize"'*)
        printf 'initialize\n' >> "{root_str}/agy-acp-methods"
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1}}}}\n' "$id"
        ;;
      *'"method":"session/new"'*)
        printf 'session/new\n' >> "{root_str}/agy-acp-methods"
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"acp-c56-1","modes":{{"availableModes":[{{"id":"code","name":"Code"}},{{"id":"plan","name":"Plan"}}]}},"configOptions":[{{"id":"mode","type":"select","options":[{{"value":"code"}},{{"value":"plan"}}]}}]}}}}\n' "$id"
        ;;
      *'"method":"session/set_mode"'*|*'"method":"session/set_model"'*|*'"method":"session/set_config_option"'*)
        printf 'session/set\n' >> "{root_str}/agy-acp-methods"
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id"
        ;;
      *'"method":"session/prompt"'*)
        printf 'session/prompt\n' >> "{root_str}/agy-acp-methods"
        printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"acp-c56-1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"AGY_C56_OK"}}}}}}}}\n'
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$id"
        ;;
    esac
  done
  exit 0
fi
printf '{{"type":"result","result":"AGY_C56_OK"}}\n'
"#
    );
    fs::write(&bin_path, script).expect("write fake agy");
    fs::set_permissions(&bin_path, fs::Permissions::from_mode(0o755)).expect("chmod fake agy");
}

#[tokio::test]
async fn c56_derived_handoff_and_review_enforce_permissions_lifecycle_and_zero_side_effects_across_providers()
 {
    let harness = DerivedHarness::start("c56-lifecycle").await;
    harness.install_provider(SupportedProvider::Codex);
    harness.install_provider(SupportedProvider::Claude);
    install_fake_agy_acp_cli(&harness);
    init_git_repo(&harness.repo_dir);

    let (st, proj) = harness
        .call(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "c56-demo", "path": harness.repo_dir })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let project_id = proj["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (st, ro_resp) = harness
        .call(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "role": "agent",
                "provider": "codex",
                "autonomy": "read_only",
                "purpose": "Read-only investigation",
                "cwd": harness.repo_dir,
                "input": { "text": "Inspect repository read-only" },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{ro_resp}");
    let ro_sid = ro_resp["sessionId"]
        .as_str()
        .expect("ro session id")
        .to_string();
    let _ = wait_for_session_idle(&harness, &ro_sid).await;

    for target in ["claude", "codex"] {
        let (st, ho) = harness
            .call(
                Method::POST,
                &format!("/api/sessions/{ro_sid}/handoff"),
                Some(json!({ "provider": target, "note": "Continue read-only audit" })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{target}: {ho}");
        let child_id = ho["sessionId"].as_str().expect("child id");
        let child = wait_for_session_idle(&harness, child_id).await;
        assert_eq!(child["provider"], target);
        assert_eq!(child["autonomy"], "read_only");
    }

    let branches_before = count_derived_branches(&harness.repo_dir);
    let worktrees_before = count_derived_worktrees(&harness.data_dir);
    let (_, snap_before) = harness.call(Method::GET, "/api/snapshot", None).await;
    let sessions_before = snap_before["sessions"].as_array().expect("sessions").len();

    let (st, agy_ro_ho) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{ro_sid}/handoff"),
            Some(json!({ "provider": "agy", "note": "Must not escalate to supervised" })),
        )
        .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{agy_ro_ho}");
    assert_eq!(agy_ro_ho["error"]["code"], "capability_unavailable");
    assert_eq!(agy_ro_ho["error"]["capability"], "providers.agy_read_only");
    assert_eq!(count_derived_branches(&harness.repo_dir), branches_before);
    assert_eq!(count_derived_worktrees(&harness.data_dir), worktrees_before);
    assert!(!harness.root.join("agy-calls").exists());
    let (_, snap_after) = harness.call(Method::GET, "/api/snapshot", None).await;
    assert_eq!(
        snap_after["sessions"].as_array().expect("sessions").len(),
        sessions_before
    );

    let (st, plan_resp) = harness
        .call(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "role": "agent",
                "provider": "codex",
                "autonomy": "supervised",
                "planMode": true,
                "purpose": "Plan-only design",
                "cwd": harness.repo_dir,
                "input": { "text": "Draft plan without writes" },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{plan_resp}");
    let plan_sid = plan_resp["sessionId"]
        .as_str()
        .expect("plan session id")
        .to_string();
    let _ = wait_for_session_idle(&harness, &plan_sid).await;

    let (st, plan_claude_ho) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{plan_sid}/handoff"),
            Some(json!({ "provider": "claude", "note": "Keep plan read-only" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{plan_claude_ho}");
    let plan_child = wait_for_session_idle(
        &harness,
        plan_claude_ho["sessionId"].as_str().expect("plan child id"),
    )
    .await;
    assert_eq!(plan_child["autonomy"], "read_only");

    let branches_before_plan_agy = count_derived_branches(&harness.repo_dir);
    let worktrees_before_plan_agy = count_derived_worktrees(&harness.data_dir);
    let (st, plan_agy_ho) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{plan_sid}/handoff"),
            Some(json!({ "provider": "agy" })),
        )
        .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{plan_agy_ho}");
    assert_eq!(plan_agy_ho["error"]["code"], "capability_unavailable");
    assert_eq!(
        count_derived_branches(&harness.repo_dir),
        branches_before_plan_agy
    );
    assert_eq!(
        count_derived_worktrees(&harness.data_dir),
        worktrees_before_plan_agy
    );
    assert!(!harness.root.join("agy-calls").exists());

    let (st, writable_resp) = harness
        .call(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "role": "agent",
                "provider": "codex",
                "autonomy": "supervised",
                "purpose": "Writable parent work",
                "cwd": harness.repo_dir,
                "input": { "text": "Initial implementation turn" },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{writable_resp}");
    let parent_sid = writable_resp["sessionId"]
        .as_str()
        .expect("parent sid")
        .to_string();
    let _ = wait_for_session_idle(&harness, &parent_sid).await;

    let (st, agy_writable_ho) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{parent_sid}/handoff"),
            Some(json!({ "provider": "agy", "note": "Writable agy control handoff" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{agy_writable_ho}");
    let agy_child_id = agy_writable_ho["sessionId"].as_str().expect("agy child id");
    let agy_child = wait_for_session_idle(&harness, agy_child_id).await;
    assert_eq!(agy_child["status"], "idle", "{agy_child}");
    assert_eq!(agy_child["provider"], "agy");
    assert_eq!(agy_child["autonomy"], "supervised");
    assert!(harness.root.join("agy-calls").exists());
    let acp_methods = fs::read_to_string(harness.root.join("agy-acp-methods"))
        .expect("fake agy must complete ACP JSON-RPC handshake");
    let methods: Vec<&str> = acp_methods.lines().collect();
    assert_eq!(
        methods,
        vec!["initialize", "session/new", "session/prompt"],
        "unexpected ACP handshake methods: {methods:?}"
    );
    let (st, agy_detail) = harness
        .call(
            Method::GET,
            &format!("/api/sessions/{agy_child_id}/snapshot"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{agy_detail}");
    assert_eq!(
        agy_detail["session"]["resumeToken"], "acp-c56-1",
        "{agy_detail}"
    );
    let agy_turns = agy_detail["turns"].as_array().expect("agy turns");
    assert_eq!(agy_turns.len(), 1, "{agy_detail}");
    assert_eq!(agy_turns[0]["status"], "completed", "{agy_detail}");
    assert!(agy_turns[0]["error"].is_null(), "{agy_detail}");
    assert!(
        agy_detail["items"].as_array().is_some_and(|items| {
            items.iter().any(|entry| {
                entry["item"]["kind"] == "assistant_message"
                    && entry["item"]["status"] == "completed"
                    && entry["item"]["text"]
                        .as_str()
                        .is_some_and(|text| text.contains("AGY_C56_OK"))
            })
        }),
        "expected completed AGY ACP reply in {agy_detail}"
    );

    let db = Arc::clone(harness.server().state().db.as_ref().expect("server db"));
    db.set_estop(true).expect("enable estop");
    let branches_before_estop = count_derived_branches(&harness.repo_dir);
    let worktrees_before_estop = count_derived_worktrees(&harness.data_dir);
    for target in ["claude", "codex", "agy"] {
        let (st, estop_err) = harness
            .call(
                Method::POST,
                &format!("/api/sessions/{parent_sid}/handoff"),
                Some(json!({ "provider": target })),
            )
            .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{target}: {estop_err}");
        assert_eq!(estop_err["error"]["code"], "estop_active");
    }
    assert_eq!(
        count_derived_branches(&harness.repo_dir),
        branches_before_estop
    );
    assert_eq!(
        count_derived_worktrees(&harness.data_dir),
        worktrees_before_estop
    );
    db.set_estop(false).expect("clear estop");

    let (st, detached_resp) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{parent_sid}/handoff"),
            Some(json!({ "provider": "claude", "note": "fixture-held-review detached job" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{detached_resp}");
    let detached_id = detached_resp["sessionId"]
        .as_str()
        .expect("detached id")
        .to_string();

    let (st, parent_followup) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{parent_sid}/messages"),
            Some(json!({ "text": "HOLD_RESTORE_TEST parent follow-up" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{parent_followup}");
    let hold_flag = harness.root.join("holding");
    tokio::time::timeout(Duration::from_secs(5), async {
        while !hold_flag.exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("parent follow-up holding");

    let branches_during_parent = count_derived_branches(&harness.repo_dir);
    let worktrees_during_parent = count_derived_worktrees(&harness.data_dir);
    for action in ["handoff", "review"] {
        let (st, busy_err) = harness
            .call(
                Method::POST,
                &format!("/api/sessions/{parent_sid}/{action}"),
                Some(json!({ "provider": "claude" })),
            )
            .await;
        assert_eq!(st, StatusCode::CONFLICT, "{action}: {busy_err}");
        assert_eq!(busy_err["error"]["code"], "turn_running");
    }
    assert_eq!(
        count_derived_branches(&harness.repo_dir),
        branches_during_parent
    );
    assert_eq!(
        count_derived_worktrees(&harness.data_dir),
        worktrees_during_parent
    );

    let (st, interrupted) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{parent_sid}/interrupt"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{interrupted}");
    let _ = wait_for_session_idle(&harness, &parent_sid).await;

    let (st, archived) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{parent_sid}/archive"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{archived}");

    let branches_after_archive = count_derived_branches(&harness.repo_dir);
    let worktrees_after_archive = count_derived_worktrees(&harness.data_dir);
    for action in ["handoff", "review"] {
        let (st, arch_err) = harness
            .call(
                Method::POST,
                &format!("/api/sessions/{parent_sid}/{action}"),
                Some(json!({ "provider": "claude" })),
            )
            .await;
        assert_eq!(st, StatusCode::CONFLICT, "{action}: {arch_err}");
        assert_eq!(arch_err["error"]["code"], "session_archived");
    }
    fs::write(
        harness.repo_dir.join("src/lib.rs"),
        "pub fn v() -> i32 { 77 }\n",
    )
    .expect("modify parent file");
    let (st, arch_restore) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{parent_sid}/restore"),
            Some(json!({ "index": 0 })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{arch_restore}");
    assert_eq!(arch_restore["error"]["code"], "session_archived");
    assert_eq!(
        fs::read_to_string(harness.repo_dir.join("src/lib.rs")).expect("read parent file"),
        "pub fn v() -> i32 { 77 }\n"
    );
    assert_eq!(
        count_derived_branches(&harness.repo_dir),
        branches_after_archive
    );
    assert_eq!(
        count_derived_worktrees(&harness.data_dir),
        worktrees_after_archive
    );

    fs::write(harness.root.join("release-review"), b"go").expect("release detached handoff");
    let detached_settled = wait_for_session_idle(&harness, &detached_id).await;
    assert_eq!(detached_settled["status"], "idle");
    assert_eq!(detached_settled["autonomy"], "supervised");
    let detached_wt = PathBuf::from(
        detached_settled["worktreePath"]
            .as_str()
            .expect("detached worktree"),
    );
    assert!(detached_wt.is_dir());
    let detached_snap = db
        .load_derived_source_snapshot(&detached_id)
        .expect("detached snapshot");
    assert_eq!(
        detached_snap.last_turn.as_ref().map(|t| t.status.as_str()),
        Some("completed")
    );

    let detached_file = detached_wt.join("src/lib.rs");
    fs::write(&detached_file, "pub fn v() -> i32 { 88 }\n").expect("edit detached file");
    db.with_write_tx(|tx| {
        tx.execute(
            "UPDATE sessions SET worktree_removed_at = '2026-01-01T00:00:00Z' WHERE id = ?1",
            af_desk_db::rusqlite::params![detached_id],
        )?;
        Ok(())
    })
    .expect("mark worktree removed");
    let (st, removed_wt_err) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{detached_id}/restore"),
            Some(json!({ "index": 0 })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{removed_wt_err}");
    assert_eq!(removed_wt_err["error"]["code"], "worktree_removed");
    assert_eq!(
        fs::read_to_string(&detached_file).expect("read detached file"),
        "pub fn v() -> i32 { 88 }\n"
    );

    let _ = fs::remove_file(harness.root.join("release-review"));
    let (st, rev_src_resp) = harness
        .call(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "role": "agent",
                "provider": "codex",
                "autonomy": "supervised",
                "purpose": "Review continuity source",
                "cwd": harness.repo_dir,
                "input": { "text": "Prepare patch for review" },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{rev_src_resp}");
    let rev_src_id = rev_src_resp["sessionId"]
        .as_str()
        .expect("rev src id")
        .to_string();
    let _ = wait_for_session_idle(&harness, &rev_src_id).await;

    let (st, r1_resp) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{rev_src_id}/review"),
            Some(json!({ "provider": "claude", "focus": "Round 1 check" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{r1_resp}");
    let r1_id = r1_resp["sessionId"].as_str().expect("r1 id").to_string();
    let _ = wait_for_session_idle(&harness, &r1_id).await;

    let (st, r1_agy_ho) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{r1_id}/handoff"),
            Some(json!({ "provider": "agy" })),
        )
        .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{r1_agy_ho}");
    assert_eq!(r1_agy_ho["error"]["code"], "capability_unavailable");

    let (st, r1_followup) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{r1_id}/messages"),
            Some(json!({ "text": "fixture-held-review follow-up to abort" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{r1_followup}");
    let (st, r1_int) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{r1_id}/interrupt"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{r1_int}");
    let _ = wait_for_session_idle(&harness, &r1_id).await;

    let (st, r2_resp) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{rev_src_id}/review"),
            Some(json!({ "provider": "claude", "focus": "Round 2 check" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{r2_resp}");
    let r2_id = r2_resp["sessionId"].as_str().expect("r2 id").to_string();
    let _ = wait_for_session_idle(&harness, &r2_id).await;
    let r2_snap = db.load_derived_source_snapshot(&r2_id).expect("r2 snap");
    let r2_brief = r2_snap
        .root_items
        .iter()
        .find(|i| i["kind"] == "user_message")
        .expect("r2 brief")["input"]["text"]
        .as_str()
        .expect("r2 brief text");
    assert!(
        r2_brief.contains("Round 2 of 3"),
        "interrupted follow-up on R1 must not reset review round counter: {r2_brief}"
    );

    harness.shutdown().await;
}

fn install_fake_af_for_c56_delegations(harness: &DerivedHarness, head_sha: &str) {
    let fake_af = harness.bin_dir.join("af");
    let root_str = harness.root.display();
    let repo_str = harness.repo_dir.display();
    let script = format!(
        r#"#!/bin/sh
set -eu
ROOT="{root_str}"
cmd="${{1:-}}"
case "$cmd" in
  host)
    printf '%s\n' '0190a1b2-c3d4-7e5f-8a9b-00000000c560'
    exit 0
    ;;
  state-root)
    printf '{{"resolved":"{root_str}/state-root","source":"env"}}\n'
    exit 0
    ;;
  abort)
    printf '%s\n' "$*" >> "$ROOT/af-abort-calls"
    exit 0
    ;;
  start)
    seq=0
    if [ -f "$ROOT/af-start-seq" ]; then
      seq=$(cat "$ROOT/af-start-seq")
    fi
    seq=$((seq + 1))
    printf '%s' "$seq" > "$ROOT/af-start-seq"
    run_id="af-run-c56-$seq"
    printf '{{"requested":"req-c56-%s","origin":"bot:c56","run":"%s"}}\n' "$seq" "$run_id"
    printf '{{"run":"%s","branch":"af/%s","worktree":"{repo_str}"}}\n' "$run_id" "$run_id"
    exit 0
    ;;
  status)
    proj=""
    run_arg=""
    prev=""
    mode="board"
    for a in "$@"; do
      if [ "$prev" = "--project" ]; then proj="$a"; fi
      if [ "$prev" = "--run" ]; then run_arg="$a"; fi
      if [ "$a" = "--summary" ]; then mode="summary"; fi
      if [ "$a" = "--watch" ]; then mode="watch"; fi
      prev="$a"
    done
    if [ -z "$run_arg" ]; then
      seq=$(cat "$ROOT/af-start-seq" 2>/dev/null || echo 1)
      run_arg="af-run-c56-$seq"
    fi
    case "$mode" in
      summary)
        printf '{{"summary":{{"sha":"{head_sha}","base_oid":"{head_sha}","verify":[]}}}}\n'
        ;;
      watch)
        printf '{{"schema":"af-events/1","trace_id":"0192f3a45b6c70008000000000000001","span_id":"bf31c492df405b0c","parent_span_id":null,"name":"run.created","time":"2026-12-01T00:00:01Z","attributes":{{"agent_flow.run_id":"%s","agent_flow.seq":1,"agent_flow.record.hash":"ad2898a21d861217333ec21ef4e8c074a281534d0f83ee3d8ff7e45ece0ae65b","agent_flow.actor.kind":"controller","agent_flow.span.kind":"run"}}}}\n' "$run_arg"
        printf '{{"schema":"af-events/1","trace_id":"0192f3a45b6c70008000000000000001","span_id":"bf31c492df405b0c","parent_span_id":null,"name":"run.done","time":"2026-12-01T00:00:06Z","attributes":{{"agent_flow.run_id":"%s","agent_flow.seq":6,"agent_flow.record.hash":"ad2898a21d861217333ec21ef4e8c074a281534d0f83ee3d8ff7e45ece0ae65b","agent_flow.actor.kind":"controller","agent_flow.span.kind":"run"}}}}\n' "$run_arg"
        ;;
      *)
        if [ -f "$ROOT/hold-$run_arg" ]; then
          printf '{{"schema":"af-board/1","project":{{"id":"%s"}},"runs":[{{"run":"%s","desired":"live","card_state":"RUNNING","waiting_on":"none"}}]}}\n' "$proj" "$run_arg"
        else
          printf '{{"schema":"af-board/1","project":{{"id":"%s"}},"runs":[{{"run":"%s","desired":"done","card_state":"DONE","branch":"af/%s","worktree":"{repo_str}"}}]}}\n' "$proj" "$run_arg" "$run_arg"
        fi
        ;;
    esac
    exit 0
    ;;
  *)
    exit 2
    ;;
esac
"#
    );
    fs::write(&fake_af, script).expect("write fake af");
    fs::set_permissions(&fake_af, fs::Permissions::from_mode(0o755)).expect("chmod fake af");
    fs::write(
        harness.data_dir.join("tools.lock.json"),
        serde_json::to_vec_pretty(&json!({ "schema": 1, "af": { "path": fake_af } }))
            .expect("lock json"),
    )
    .expect("write tools.lock.json");
}

#[tokio::test]
async fn c56_parent_abort_archive_and_budget_exhaustion_preserve_detached_handoff_and_af_delegation()
 {
    let harness = DerivedHarness::start("c56-budget-proof").await;
    harness.install_provider(SupportedProvider::Codex);
    harness.install_provider(SupportedProvider::Claude);
    init_git_repo(&harness.repo_dir);
    let head_sha = run_git_sync(&harness.repo_dir, &["rev-parse", "HEAD"]);
    install_fake_af_for_c56_delegations(&harness, &head_sha);

    let (st, proj) = harness
        .call(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "c56-budget", "path": harness.repo_dir })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let project_id = proj["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (st, parent_resp) = harness
        .call(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "role": "agent",
                "provider": "codex",
                "autonomy": "supervised",
                "purpose": "Parent session with finite review and usage budget",
                "cwd": harness.repo_dir,
                "input": { "text": "Parent initial work" },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{parent_resp}");
    let parent_sid = parent_resp["sessionId"]
        .as_str()
        .expect("parent sid")
        .to_string();
    let _ = wait_for_session_idle(&harness, &parent_sid).await;

    let (st, parent_usage_before) = harness
        .call(
            Method::GET,
            &format!("/api/usage/sessions/{parent_sid}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{parent_usage_before}");
    assert_eq!(parent_usage_before["turns"], 1, "{parent_usage_before}");
    assert_eq!(
        parent_usage_before["totals"]["inputTokens"], 120,
        "{parent_usage_before}"
    );
    assert_eq!(
        parent_usage_before["totals"]["outputTokens"], 30,
        "{parent_usage_before}"
    );

    let (st, detached_resp) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{parent_sid}/handoff"),
            Some(json!({
                "provider": "claude",
                "note": "fixture-held-review detached budget proof"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{detached_resp}");
    let detached_id = detached_resp["sessionId"]
        .as_str()
        .expect("detached id")
        .to_string();

    for round in 1..=3 {
        let (st, rev) = harness
            .call(
                Method::POST,
                &format!("/api/sessions/{parent_sid}/review"),
                Some(json!({ "provider": "claude", "focus": format!("Parent budget round {round}") })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "round {round}: {rev}");
        let rid = rev["sessionId"].as_str().expect("rev id");
        let _ = wait_for_session_idle(&harness, rid).await;
    }
    let (st, parent_cap_err) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{parent_sid}/review"),
            Some(json!({ "provider": "claude", "focus": "Parent round 4 must fail" })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{parent_cap_err}");
    assert_eq!(parent_cap_err["error"]["code"], "review_round_cap_reached");
    assert_eq!(parent_cap_err["error"]["roundCap"], 3);

    let (st, parent_followup) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{parent_sid}/messages"),
            Some(json!({ "text": "HOLD_RESTORE_TEST parent turn to cancel" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{parent_followup}");
    let hold_flag = harness.root.join("holding");
    tokio::time::timeout(Duration::from_secs(5), async {
        while !hold_flag.exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("parent follow-up holding");
    let (st, int_resp) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{parent_sid}/interrupt"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{int_resp}");
    let _ = wait_for_session_idle(&harness, &parent_sid).await;
    let (st, arch_resp) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{parent_sid}/archive"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{arch_resp}");

    fs::write(harness.root.join("release-review"), b"go").expect("release detached handoff");
    let detached_settled = wait_for_session_idle(&harness, &detached_id).await;
    assert_eq!(detached_settled["status"], "idle");
    let (st, detached_usage) = harness
        .call(
            Method::GET,
            &format!("/api/usage/sessions/{detached_id}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{detached_usage}");
    assert_eq!(detached_usage["turns"], 1, "{detached_usage}");
    assert_eq!(
        detached_usage["totals"]["inputTokens"], 250,
        "{detached_usage}"
    );
    assert_eq!(
        detached_usage["totals"]["outputTokens"], 60,
        "{detached_usage}"
    );

    let (st, parent_usage_after) = harness
        .call(
            Method::GET,
            &format!("/api/usage/sessions/{parent_sid}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{parent_usage_after}");
    assert_eq!(parent_usage_after["turns"], 1, "{parent_usage_after}");
    assert_eq!(
        parent_usage_after["totals"]["inputTokens"], 120,
        "{parent_usage_after}"
    );
    assert_eq!(
        parent_usage_after["totals"]["outputTokens"], 30,
        "{parent_usage_after}"
    );

    let (st, detached_review) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{detached_id}/review"),
            Some(json!({ "provider": "claude", "focus": "Detached independent budget round 1" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{detached_review}");
    let detached_rev_id = detached_review["sessionId"]
        .as_str()
        .expect("detached review id");
    let _ = wait_for_session_idle(&harness, detached_rev_id).await;
    let db = Arc::clone(harness.server().state().db.as_ref().expect("server db"));
    let detached_rev_snap = db
        .load_derived_source_snapshot(detached_rev_id)
        .expect("detached review snapshot");
    let detached_rev_brief = detached_rev_snap
        .root_items
        .iter()
        .find(|i| i["kind"] == "user_message")
        .expect("detached review brief")["input"]["text"]
        .as_str()
        .expect("brief text");
    assert!(
        detached_rev_brief.contains("Round 1 of 3"),
        "detached handoff must have its own review budget: {detached_rev_brief}"
    );

    let _ = fs::remove_file(harness.root.join("release-review"));
    let (st, bot_resp) = harness
        .call(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "bot-c56-indep",
                "slug": "bot-c56-indep",
                "displayName": "C56 Coder",
                "kind": "specialist",
                "role": "coding",
                "agentHarness": "claude",
                "autonomyLevel": 3,
                "projectId": project_id,
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot_resp}");

    fs::write(harness.root.join("hold-af-run-c56-1"), b"hold").expect("hold af run 1");
    let (st, bot_msg_1) = harness
        .call(
            Method::POST,
            "/api/bots/bot-c56-indep/messages",
            Some(json!({
                "conversationId": "conv-c56-live",
                "content": "fixture-held-review parent bot turn 1"
            })),
        )
        .await;
    assert!(
        st == StatusCode::OK || st == StatusCode::CREATED || st == StatusCode::ACCEPTED,
        "{st}: {bot_msg_1}"
    );
    let (st, del_1_resp) = harness
        .call(
            Method::POST,
            "/api/bots/bot-c56-indep/delegate-af",
            Some(json!({
                "conversationId": "conv-c56-live",
                "projectId": project_id,
                "title": "Independent coding job 1",
                "task": "Implement independent job 1",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{del_1_resp}");
    let del_1_id = del_1_resp["delegationId"]
        .as_str()
        .expect("delegationId 1")
        .to_string();
    assert_eq!(del_1_resp["afRunId"], "af-run-c56-1");

    let (st, stop_conv) = harness
        .call(
            Method::POST,
            "/api/bots/bot-c56-indep/conversations/conv-c56-live/stop",
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{stop_conv}");
    let del_1_after_stop = db
        .get_af_delegation(&del_1_id)
        .expect("read del 1 after parent stop");
    assert_eq!(del_1_after_stop.status, "RUNNING");
    assert!(!harness.root.join("af-abort-calls").exists());

    fs::remove_file(harness.root.join("hold-af-run-c56-1")).expect("release af run 1");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let rec = db.get_af_delegation(&del_1_id).expect("poll del 1");
        if rec.status == "DONE_VERIFIED" {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "del_1 did not reach DONE_VERIFIED: {rec:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        db.get_af_run_seal(&del_1_id).expect("seal 1").is_some(),
        "del_1 must persist af_run_seals"
    );
    assert!(!harness.root.join("af-abort-calls").exists());
    let notice_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let live_msgs = db
            .list_bot_chat_messages("bot-c56-indep", Some("conv-c56-live"))
            .expect("list live msgs");
        if live_msgs.iter().any(|m| {
            m["linkedRunId"].as_str() == Some("af-run-c56-1")
                && m["content"].as_str().unwrap_or("").contains("run.done")
        }) {
            break;
        }
        assert!(
            tokio::time::Instant::now() < notice_deadline,
            "expected verified run.done notice in conv-c56-live: {live_msgs:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    fs::write(harness.root.join("hold-af-run-c56-2"), b"hold").expect("hold af run 2");
    let (st, bot_msg_2) = harness
        .call(
            Method::POST,
            "/api/bots/bot-c56-indep/messages",
            Some(json!({
                "conversationId": "conv-c56-purged",
                "content": "fixture-held-review parent bot turn 2"
            })),
        )
        .await;
    assert!(
        st == StatusCode::OK || st == StatusCode::CREATED || st == StatusCode::ACCEPTED,
        "{st}: {bot_msg_2}"
    );
    let (st, del_2_resp) = harness
        .call(
            Method::POST,
            "/api/bots/bot-c56-indep/delegate-af",
            Some(json!({
                "conversationId": "conv-c56-purged",
                "projectId": project_id,
                "title": "Independent coding job 2",
                "task": "Implement independent job 2",
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{del_2_resp}");
    let del_2_id = del_2_resp["delegationId"]
        .as_str()
        .expect("delegationId 2")
        .to_string();
    assert_eq!(del_2_resp["afRunId"], "af-run-c56-2");

    let (st, purge_resp) = harness
        .call(
            Method::DELETE,
            "/api/bots/bot-c56-indep/conversations/conv-c56-purged",
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{purge_resp}");
    assert_eq!(purge_resp["purgeQueued"], true);
    let del_2_after_purge = db
        .get_af_delegation(&del_2_id)
        .expect("read del 2 after purge");
    assert_eq!(del_2_after_purge.status, "RUNNING");

    fs::remove_file(harness.root.join("hold-af-run-c56-2")).expect("release af run 2");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let rec = db.get_af_delegation(&del_2_id).expect("poll del 2");
        if rec.status == "DONE_VERIFIED" {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "del_2 did not reach DONE_VERIFIED: {rec:?}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        db.get_af_run_seal(&del_2_id).expect("seal 2").is_some(),
        "del_2 must still seal DONE_VERIFIED after parent conversation purge"
    );
    assert!(!harness.root.join("af-abort-calls").exists());
    let purged_notice_err = db
        .append_bot_chat_notice_message(
            "bot-c56-indep",
            Some("conv-c56-purged"),
            "late notice after purge",
            Some("af-run-c56-2"),
            Some(&project_id),
        )
        .expect_err("purged conversation must stay closed to late notices");
    assert!(matches!(
        purged_notice_err,
        af_desk_db::DbError::NotFound {
            code: "conversation_not_found",
            ..
        }
    ));

    fs::write(harness.root.join("release-review"), b"go").expect("release any trailing hook");
    harness.shutdown().await;
}

#[tokio::test]
async fn c04_session_branch_persists_across_restart_for_git_detached_non_git_and_derived_sessions()
{
    let mut harness = DerivedHarness::start("c04-branch-802").await;
    harness.install_provider(SupportedProvider::Claude);
    harness.install_provider(SupportedProvider::Codex);
    harness.install_provider(SupportedProvider::Agy);
    init_git_repo(&harness.repo_dir);
    let orig_git_branch = run_git_sync(&harness.repo_dir, &["rev-parse", "--abbrev-ref", "HEAD"]);
    assert_eq!(orig_git_branch, "main");

    let detached_repo = harness.root.join("detached-repo");
    fs::create_dir_all(&detached_repo).expect("create detached repo");
    init_git_repo(&detached_repo);
    let detached_head_sha = run_git_sync(&detached_repo, &["rev-parse", "HEAD"]);
    run_git_sync(&detached_repo, &["checkout", "--detach", "HEAD"]);

    let non_git_dir = harness.root.join("non-git-dir");
    fs::create_dir_all(&non_git_dir).expect("create non-git dir");

    let (st_orig, orig_created) = harness
        .call(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "role": "agent",
                "cwd": harness.repo_dir.to_string_lossy(),
                "title": "C04 git original",
                "branch": "forged/client-branch",
                "baseBranch": "forged/client-base"
            })),
        )
        .await;
    assert_eq!(st_orig, StatusCode::CREATED, "{orig_created}");
    let orig_sid = orig_created["session"]["id"]
        .as_str()
        .expect("orig session id")
        .to_string();
    assert_eq!(
        orig_created["session"]["branch"].as_str(),
        Some(orig_git_branch.as_str()),
        "public create must derive branch from cwd and ignore forged client branch: {orig_created}"
    );
    assert!(
        orig_created["session"]["baseBranch"].is_null(),
        "public create must ignore forged client baseBranch: {orig_created}"
    );

    let (st_empty_rev, empty_rev_err) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{orig_sid}/review"),
            Some(json!({ "provider": "codex" })),
        )
        .await;
    assert_eq!(st_empty_rev, StatusCode::CONFLICT, "{empty_rev_err}");
    assert_eq!(empty_rev_err["error"]["code"], "nothing_to_review");

    let (st_orig_turn, orig_turn) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{orig_sid}/messages"),
            Some(json!({ "text": "C04 initial git work" })),
        )
        .await;
    assert_eq!(st_orig_turn, StatusCode::OK, "{orig_turn}");
    let _ = wait_for_session_idle(&harness, &orig_sid).await;

    let (st_rev, rev_resp) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{orig_sid}/review"),
            Some(json!({ "provider": "codex", "note": "C04 review branch check" })),
        )
        .await;
    assert_eq!(st_rev, StatusCode::OK, "{rev_resp}");
    let rev_sid = rev_resp["sessionId"]
        .as_str()
        .expect("review sessionId")
        .to_string();
    let rev_sess = wait_for_session_idle(&harness, &rev_sid).await;
    let rev_wt = PathBuf::from(
        rev_sess["worktreePath"]
            .as_str()
            .expect("review worktreePath"),
    );
    let rev_wt_branch = run_git_sync(&rev_wt, &["rev-parse", "--abbrev-ref", "HEAD"]);
    assert_eq!(
        rev_sess["branch"].as_str(),
        Some(rev_wt_branch.as_str()),
        "review child branch must match child worktree HEAD: {rev_sess}"
    );
    assert_eq!(
        rev_sess["baseBranch"].as_str(),
        Some(orig_git_branch.as_str()),
        "review child baseBranch must persist source branch: {rev_sess}"
    );

    let (st_ho, ho_resp) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{orig_sid}/handoff"),
            Some(json!({ "provider": "codex", "note": "C04 handoff branch check" })),
        )
        .await;
    assert_eq!(st_ho, StatusCode::OK, "{ho_resp}");
    let ho_sid = ho_resp["sessionId"]
        .as_str()
        .expect("handoff sessionId")
        .to_string();
    let ho_sess = wait_for_session_idle(&harness, &ho_sid).await;
    let ho_wt = PathBuf::from(
        ho_sess["worktreePath"]
            .as_str()
            .expect("handoff worktreePath"),
    );
    let ho_wt_branch = run_git_sync(&ho_wt, &["rev-parse", "--abbrev-ref", "HEAD"]);
    assert_eq!(
        ho_sess["branch"].as_str(),
        Some(ho_wt_branch.as_str()),
        "handoff child branch must match child worktree HEAD: {ho_sess}"
    );
    assert_eq!(
        ho_sess["baseBranch"].as_str(),
        Some(orig_git_branch.as_str()),
        "handoff child baseBranch must persist source branch: {ho_sess}"
    );

    run_git_sync(&harness.repo_dir, &["checkout", "-b", "feat/live-switch"]);
    let (st_sw_rev, sw_rev_resp) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{orig_sid}/review"),
            Some(json!({ "provider": "codex", "note": "Review after live branch switch" })),
        )
        .await;
    assert_eq!(st_sw_rev, StatusCode::OK, "{sw_rev_resp}");
    let sw_rev_sid = sw_rev_resp["sessionId"]
        .as_str()
        .expect("switched review sessionId")
        .to_string();
    let sw_rev_sess = wait_for_session_idle(&harness, &sw_rev_sid).await;
    let sw_rev_wt = PathBuf::from(
        sw_rev_sess["worktreePath"]
            .as_str()
            .expect("switched review worktree"),
    );
    let sw_rev_wt_branch = run_git_sync(&sw_rev_wt, &["rev-parse", "--abbrev-ref", "HEAD"]);
    assert_eq!(
        sw_rev_sess["branch"].as_str(),
        Some(sw_rev_wt_branch.as_str())
    );
    assert_eq!(
        sw_rev_sess["baseBranch"].as_str(),
        Some("feat/live-switch"),
        "review after live branch switch must target live HEAD: {sw_rev_sess}"
    );

    run_git_sync(
        &harness.repo_dir,
        &["branch", "-m", "feat/live-switch", "feat/renamed-live"],
    );
    let (st_rn_ho, rn_ho_resp) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{orig_sid}/handoff"),
            Some(json!({ "provider": "codex", "note": "Handoff after live branch rename" })),
        )
        .await;
    assert_eq!(st_rn_ho, StatusCode::OK, "{rn_ho_resp}");
    let rn_ho_sid = rn_ho_resp["sessionId"]
        .as_str()
        .expect("renamed handoff sessionId")
        .to_string();
    let rn_ho_sess = wait_for_session_idle(&harness, &rn_ho_sid).await;
    let rn_ho_wt = PathBuf::from(
        rn_ho_sess["worktreePath"]
            .as_str()
            .expect("renamed handoff worktree"),
    );
    let rn_ho_wt_branch = run_git_sync(&rn_ho_wt, &["rev-parse", "--abbrev-ref", "HEAD"]);
    assert_eq!(
        rn_ho_sess["branch"].as_str(),
        Some(rn_ho_wt_branch.as_str())
    );
    assert_eq!(
        rn_ho_sess["baseBranch"].as_str(),
        Some("feat/renamed-live"),
        "handoff after branch rename must target renamed live HEAD: {rn_ho_sess}"
    );

    let (st_det, det_created) = harness
        .call(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "role": "agent",
                "cwd": detached_repo.to_string_lossy(),
                "title": "C04 detached head",
                "branch": "forged/detached"
            })),
        )
        .await;
    assert_eq!(st_det, StatusCode::CREATED, "{det_created}");
    let det_sid = det_created["session"]["id"]
        .as_str()
        .expect("detached session id")
        .to_string();
    assert_eq!(
        det_created["session"]["branch"].as_str(),
        Some(detached_head_sha.as_str()),
        "detached HEAD must preserve commit-SHA fallback: {det_created}"
    );
    assert!(det_created["session"]["baseBranch"].is_null());

    let (st_det_turn, det_turn) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{det_sid}/messages"),
            Some(json!({ "text": "C04 detached HEAD work" })),
        )
        .await;
    assert_eq!(st_det_turn, StatusCode::OK, "{det_turn}");
    let _ = wait_for_session_idle(&harness, &det_sid).await;

    let (st_det_rev, det_rev_resp) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{det_sid}/review"),
            Some(json!({ "provider": "codex", "note": "Detached HEAD review" })),
        )
        .await;
    assert_eq!(st_det_rev, StatusCode::OK, "{det_rev_resp}");
    let det_rev_sid = det_rev_resp["sessionId"]
        .as_str()
        .expect("detached review sessionId")
        .to_string();
    let det_rev_sess = wait_for_session_idle(&harness, &det_rev_sid).await;
    let det_rev_wt = PathBuf::from(
        det_rev_sess["worktreePath"]
            .as_str()
            .expect("detached review worktree"),
    );
    let det_rev_wt_branch = run_git_sync(&det_rev_wt, &["rev-parse", "--abbrev-ref", "HEAD"]);
    assert_eq!(
        det_rev_sess["branch"].as_str(),
        Some(det_rev_wt_branch.as_str())
    );
    assert_eq!(
        det_rev_sess["baseBranch"].as_str(),
        Some(detached_head_sha.as_str())
    );

    let (st_ng, ng_created) = harness
        .call(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "claude",
                "role": "agent",
                "cwd": non_git_dir.to_string_lossy(),
                "title": "C04 non-git",
                "branch": "forged/non-git",
                "baseBranch": "forged/non-git-base"
            })),
        )
        .await;
    assert_eq!(st_ng, StatusCode::CREATED, "{ng_created}");
    let ng_sid = ng_created["session"]["id"]
        .as_str()
        .expect("non-git session id")
        .to_string();
    assert!(
        ng_created["session"]["branch"].is_null(),
        "non-git cwd must keep branch null even with forged input: {ng_created}"
    );
    assert!(ng_created["session"]["baseBranch"].is_null());

    let (st_ng_turn, ng_turn) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{ng_sid}/messages"),
            Some(json!({ "text": "C04 non-git work" })),
        )
        .await;
    assert_eq!(st_ng_turn, StatusCode::OK, "{ng_turn}");
    let _ = wait_for_session_idle(&harness, &ng_sid).await;

    let (st_ng_rev, ng_rev_err) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{ng_sid}/review"),
            Some(json!({ "provider": "codex" })),
        )
        .await;
    assert_eq!(st_ng_rev, StatusCode::BAD_REQUEST, "{ng_rev_err}");
    assert_eq!(ng_rev_err["error"]["code"], "review_unsupported");

    let (st_ng_ho, ng_ho_err) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{ng_sid}/handoff"),
            Some(json!({ "provider": "codex" })),
        )
        .await;
    assert_eq!(st_ng_ho, StatusCode::BAD_REQUEST, "{ng_ho_err}");
    assert_eq!(ng_ho_err["error"]["code"], "fork_unsupported");

    harness.restart().await;

    let (st_snap, snap) = harness.call(Method::GET, "/api/snapshot", None).await;
    assert_eq!(st_snap, StatusCode::OK, "{snap}");
    let runner_providers = snap["runner"]["providers"]
        .as_array()
        .expect("runner.providers array");
    assert!(
        !runner_providers.is_empty(),
        "expected runner.providers in snapshot: {snap}"
    );
    let provider_ids: Vec<&str> = runner_providers
        .iter()
        .filter_map(|p| p["id"].as_str())
        .collect();
    for expected_id in ["claude", "codex", "agy"] {
        assert!(
            provider_ids.contains(&expected_id),
            "missing {expected_id} in runner.providers: {provider_ids:?}"
        );
    }
    for prov in runner_providers {
        let id = prov["id"].as_str().expect("provider id");
        let desc = SupportedProvider::from_id(id)
            .expect("supported provider")
            .descriptor();
        let caps = desc.capabilities;
        assert_eq!(
            prov["capabilities"]["fork"],
            json!(caps.fork_handoff),
            "descriptor-driven fork capability mismatch: {prov}"
        );
        assert_eq!(
            prov["capabilities"]["userQuestions"],
            json!(caps.interactive_question),
            "descriptor-driven userQuestions capability mismatch: {prov}"
        );
        assert_eq!(
            prov["capabilities"]["subagents"],
            json!(caps.subagents),
            "descriptor-driven subagents capability mismatch: {prov}"
        );
        assert_eq!(
            prov["capabilities"]["images"],
            json!(caps.images),
            "descriptor-driven images capability mismatch: {prov}"
        );
        assert_eq!(
            prov["capabilities"]["planMode"],
            json!(caps.plan_mode && prov["capabilities"]["readOnly"] == json!(true)),
            "descriptor-driven planMode capability mismatch: {prov}"
        );
        assert_eq!(
            prov["capabilities"]["approvals"],
            json!(caps.live_tool_approval),
            "descriptor-driven approvals capability mismatch: {prov}"
        );
        assert_eq!(
            prov["capabilities"]["vendorHistory"],
            json!(caps.history_hide_enabled()),
            "descriptor-driven vendorHistory capability mismatch: {prov}"
        );
    }
    let sessions = snap["sessions"].as_array().expect("sessions array");
    let find_sess = |id: &str| {
        sessions
            .iter()
            .find(|s| s["id"] == id)
            .unwrap_or_else(|| panic!("missing session {id} in snapshot"))
    };

    let orig_after = find_sess(&orig_sid);
    assert_eq!(orig_after["branch"].as_str(), Some("feat/renamed-live"));
    assert!(orig_after["baseBranch"].is_null());

    let sw_rev_after = find_sess(&sw_rev_sid);
    assert_eq!(
        sw_rev_after["branch"].as_str(),
        Some(sw_rev_wt_branch.as_str())
    );
    assert_eq!(
        sw_rev_after["baseBranch"].as_str(),
        Some("feat/live-switch")
    );

    let rn_ho_after = find_sess(&rn_ho_sid);
    assert_eq!(
        rn_ho_after["branch"].as_str(),
        Some(rn_ho_wt_branch.as_str())
    );
    assert_eq!(
        rn_ho_after["baseBranch"].as_str(),
        Some("feat/renamed-live")
    );

    let rev_after = find_sess(&rev_sid);
    assert_eq!(rev_after["branch"].as_str(), Some(rev_wt_branch.as_str()));
    assert_eq!(
        rev_after["baseBranch"].as_str(),
        Some(orig_git_branch.as_str())
    );

    let ho_after = find_sess(&ho_sid);
    assert_eq!(ho_after["branch"].as_str(), Some(ho_wt_branch.as_str()));
    assert_eq!(
        ho_after["baseBranch"].as_str(),
        Some(orig_git_branch.as_str())
    );

    let det_after = find_sess(&det_sid);
    assert_eq!(
        det_after["branch"].as_str(),
        Some(detached_head_sha.as_str())
    );
    assert!(det_after["baseBranch"].is_null());

    let det_rev_after = find_sess(&det_rev_sid);
    assert_eq!(
        det_rev_after["branch"].as_str(),
        Some(det_rev_wt_branch.as_str())
    );
    assert_eq!(
        det_rev_after["baseBranch"].as_str(),
        Some(detached_head_sha.as_str())
    );

    let ng_after = find_sess(&ng_sid);
    assert!(ng_after["branch"].is_null());
    assert!(ng_after["baseBranch"].is_null());

    let (st_orig_detail, orig_detail) = harness
        .call(
            Method::GET,
            &format!("/api/sessions/{orig_sid}/snapshot"),
            None,
        )
        .await;
    assert_eq!(st_orig_detail, StatusCode::OK, "{orig_detail}");
    assert_eq!(
        orig_detail["session"]["branch"].as_str(),
        Some("feat/renamed-live")
    );

    harness.shutdown().await;
}

#[tokio::test]
async fn handoff_mints_desk_created_origin_and_archives_cleanly_preserving_branch() {
    let harness = DerivedHarness::start("desk-origin").await;
    harness.install_provider(SupportedProvider::Codex);
    harness.install_provider(SupportedProvider::Claude);
    init_git_repo(&harness.repo_dir);

    let (st, proj) = harness
        .call(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "desk-origin", "path": harness.repo_dir })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let project_id = proj["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (st, sess) = harness
        .call(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "role": "agent",
                "provider": "codex",
                "purpose": "prepare handoff",
                "cwd": harness.repo_dir,
                "input": { "text": "prepare handoff" },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sess}");
    let parent_sid = sess["sessionId"].as_str().expect("parent sid").to_string();
    let _ = wait_for_session_idle(&harness, &parent_sid).await;
    let _ = wait_for_checkpoint_count(&harness, &parent_sid, 2).await;

    let (st, handoff) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{parent_sid}/handoff"),
            Some(json!({ "provider": "claude", "note": "verify desk_created" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{handoff}");
    let child_sid = handoff["sessionId"]
        .as_str()
        .expect("child sid")
        .to_string();
    let child = wait_for_session_idle(&harness, &child_sid).await;
    let origin = harness
        .server()
        .state()
        .db
        .as_ref()
        .expect("db")
        .get_session_worktree_origin(&child_sid)
        .expect("origin");
    assert_eq!(
        origin,
        af_desk_db::worktree_claims::WorktreeOrigin::DeskCreated
    );

    let wt_path = PathBuf::from(child["worktreePath"].as_str().expect("worktree path"));
    let branch = child["branch"].as_str().expect("branch").to_string();
    assert!(wt_path.is_dir());
    let branch_sha = run_git_sync(
        &harness.repo_dir,
        &["rev-parse", &format!("refs/heads/{branch}")],
    );

    let (st_arch, arch) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{child_sid}/archive"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st_arch, StatusCode::OK, "{arch}");
    assert_eq!(arch["worktree"]["status"], "removed", "{arch}");
    assert!(arch["worktree"]["reason"].is_null(), "{arch}");
    assert!(arch["session"]["worktreeRemovedAt"].is_string(), "{arch}");
    assert!(!wt_path.exists());
    assert_eq!(
        run_git_sync(
            &harness.repo_dir,
            &["rev-parse", &format!("refs/heads/{branch}")],
        ),
        branch_sha
    );

    harness.shutdown().await;
}

#[tokio::test]
async fn handoff_worktree_setup_failure_preserves_created_directory_and_branch() {
    let harness = DerivedHarness::start("setup-fail").await;
    harness.install_provider(SupportedProvider::Codex);
    harness.install_provider(SupportedProvider::Claude);
    init_git_repo(&harness.repo_dir);

    let (st, proj) = harness
        .call(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "setup-fail", "path": harness.repo_dir })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let project_id = proj["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (st, sess) = harness
        .call(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "role": "agent",
                "provider": "codex",
                "purpose": "prepare corrupt checkpoint",
                "cwd": harness.repo_dir,
                "input": { "text": "prepare corrupt checkpoint" },
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sess}");
    let parent_sid = sess["sessionId"].as_str().expect("parent sid").to_string();
    let _ = wait_for_session_idle(&harness, &parent_sid).await;
    let cps = wait_for_checkpoint_count(&harness, &parent_sid, 2).await;
    let latest_idx = cps.last().expect("latest cp")["index"]
        .as_i64()
        .expect("idx");

    let before_worktrees = count_derived_worktrees(&harness.data_dir);
    let before_branches = count_derived_branches(&harness.repo_dir);
    harness
        .server()
        .state()
        .db
        .as_ref()
        .expect("db")
        .with_conn(|conn| {
            conn.execute(
                "UPDATE checkpoints SET commit_sha = '0000000000000000000000000000000000000000' \
                 WHERE session_id = ?1 AND idx = ?2",
                af_desk_db::rusqlite::params![parent_sid, latest_idx],
            )?;
            Ok(())
        })
        .expect("corrupt checkpoint commit");

    let (st_fail, fail_body) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{parent_sid}/handoff"),
            Some(json!({ "provider": "claude" })),
        )
        .await;
    assert_eq!(st_fail, StatusCode::CONFLICT, "{fail_body}");
    assert_eq!(fail_body["error"]["code"], "worktree_setup_failed");
    assert_eq!(
        count_derived_worktrees(&harness.data_dir),
        before_worktrees + 1
    );
    assert_eq!(
        count_derived_branches(&harness.repo_dir),
        before_branches + 1
    );

    harness.shutdown().await;
}

#[tokio::test]
async fn handoff_brief_uses_utility_model_summary_and_falls_back_when_disabled() {
    let harness = DerivedHarness::start("utility-handoff").await;
    harness.install_provider(SupportedProvider::Codex);
    harness.install_provider(SupportedProvider::Claude);
    init_git_repo(&harness.repo_dir);

    let (st, proj) = harness
        .call(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "demo", "path": harness.repo_dir })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let project_id = proj["project"]["id"].as_str().expect("project id");

    let (st, sess) = harness
        .call(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "role": "agent",
                "provider": "codex",
                "purpose": "Utility handoff test",
                "cwd": harness.repo_dir,
                "input": { "text": "Do initial step" }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sess}");
    let source_sid = sess["sessionId"].as_str().expect("source sid");
    let _ = wait_for_session_idle(&harness, source_sid).await;
    let (st, titled) = harness
        .call(
            Method::PATCH,
            &format!("/api/sessions/{source_sid}"),
            Some(json!({ "title": "SCREEN_ONLY_TITLE" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{titled}");
    let (st, side) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{source_sid}/side-chat"),
            Some(json!({})),
        )
        .await;
    assert!(st.is_success(), "{side}");
    assert!(side.to_string().contains("Side chat: "), "{side}");
    assert!(!side.to_string().contains("SCREEN_ONLY_TITLE"), "{side}");

    let (st, _) = harness
        .call(
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "providers": { "allowlist": [{ "provider": "claude", "model": "haiku-4.5" }] },
                "utilityModel": {
                    "provider": "claude",
                    "model": "haiku-4.5",
                    "jobs": { "handoffSummaries": true }
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let enabled_calls = harness
        .server()
        .set_test_utility_model_outcome(Some(Ok("E2E_UTILITY_HANDOFF_SUMMARY_OK".to_string())));

    let (st, ho_enabled) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{source_sid}/handoff"),
            Some(json!({ "provider": "claude", "model": "haiku-4.5" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{ho_enabled}");
    assert!(
        enabled_calls.load(std::sync::atomic::Ordering::SeqCst) >= 1,
        "expected utility executor call when handoffSummaries enabled"
    );
    let ho_enabled_sid = ho_enabled["sessionId"].as_str().expect("handoff sid");
    let (_, snap_enabled) = harness
        .call(
            Method::GET,
            &format!("/api/sessions/{ho_enabled_sid}"),
            None,
        )
        .await;
    let enabled_text = serde_json::to_string(&snap_enabled).unwrap();
    assert!(
        enabled_text.contains("E2E_UTILITY_HANDOFF_SUMMARY_OK"),
        "expected utility summary in handoff brief: {enabled_text}"
    );
    let brief = snap_enabled["items"]
        .as_array()
        .and_then(|items| {
            items
                .iter()
                .find_map(|record| record["item"]["input"]["text"].as_str())
        })
        .expect("handoff brief");
    assert!(
        brief.contains("another Nara session, \"Do initial step\""),
        "{brief}"
    );
    assert!(!brief.contains("SCREEN_ONLY_TITLE"), "{brief}");
    let _ = wait_for_session_idle(&harness, ho_enabled_sid).await;
    let _ = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{ho_enabled_sid}/archive"),
            Some(json!({})),
        )
        .await;

    let (st, _) = harness
        .call(
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "utilityModel": {
                    "provider": "claude",
                    "model": "haiku-4.5",
                    "jobs": { "handoffSummaries": false }
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let disabled_calls = harness
        .server()
        .set_test_utility_model_outcome(Some(Ok("SHOULD_NOT_BE_CALLED".to_string())));
    let (st, ho_disabled) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{source_sid}/handoff"),
            Some(json!({ "provider": "claude", "model": "haiku-4.5" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{ho_disabled}");
    assert_eq!(
        disabled_calls.load(std::sync::atomic::Ordering::SeqCst),
        0,
        "disabled handoffSummaries must make 0 calls"
    );
    let ho_disabled_sid = ho_disabled["sessionId"].as_str().expect("disabled sid");
    let (_, snap_disabled) = harness
        .call(
            Method::GET,
            &format!("/api/sessions/{ho_disabled_sid}"),
            None,
        )
        .await;
    let disabled_text = serde_json::to_string(&snap_disabled).unwrap();
    assert!(
        disabled_text.contains("Its last reply:"),
        "disabled handoffSummaries must fall back to last reply quote: {disabled_text}"
    );
    assert!(
        !disabled_text.contains("SHOULD_NOT_BE_CALLED"),
        "disabled handoffSummaries leaked mock text: {disabled_text}"
    );
    let _ = wait_for_session_idle(&harness, ho_disabled_sid).await;
    let _ = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{ho_disabled_sid}/archive"),
            Some(json!({})),
        )
        .await;

    let (st, _) = harness
        .call(
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "utilityModel": {
                    "provider": "claude",
                    "model": "haiku-4.5",
                    "jobs": { "handoffSummaries": true }
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let timeout_calls = harness
        .server()
        .set_test_utility_model_outcome(Some(Err("timeout")));
    let (st, ho_timeout) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{source_sid}/handoff"),
            Some(json!({ "provider": "claude", "model": "haiku-4.5" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{ho_timeout}");
    assert!(
        timeout_calls.load(std::sync::atomic::Ordering::SeqCst) >= 1,
        "expected executor call before timeout fallback"
    );
    let ho_timeout_sid = ho_timeout["sessionId"].as_str().expect("timeout sid");
    let (_, snap_timeout) = harness
        .call(
            Method::GET,
            &format!("/api/sessions/{ho_timeout_sid}"),
            None,
        )
        .await;
    let timeout_text = serde_json::to_string(&snap_timeout).unwrap();
    assert!(
        timeout_text.contains("Its last reply:"),
        "timeout must fall back to last reply quote: {timeout_text}"
    );

    harness.shutdown().await;
}

fn install_utility_cli(harness: &DerivedHarness) {
    let bin_path = harness
        .bin_dir
        .join(SupportedProvider::Claude.descriptor().binary_name);
    let root = harness.root.display();
    let script = format!(
        r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
case "$*" in
  *"utility job 'sessionTitles'"*)
    code=0
    [ ! -f "{root}/title-fails" ] || code=1
    echo sessionTitles >> "{root}/utility-calls"
    [ "$code" = 0 ] || exit "$code"
    while [ -f "{root}/title-waits" ]; do /bin/sleep 0.05; done
    printf '%s\n' '{{"type":"result","result":"- Fix the login button\nsecond line","session_id":"utility-2","usage":{{"input_tokens":5,"output_tokens":5}}}}'
    exit 0
    ;;
  *"utility job 'followups'"*)
    code=0
    [ ! -f "{root}/utility-fails" ] || code=1
    echo followups >> "{root}/utility-calls"
    [ "$code" = 0 ] || exit "$code"
    printf '%s\n' '{{"type":"result","result":"- Add one more test\n- Update the guide","session_id":"utility-1","usage":{{"input_tokens":5,"output_tokens":5}}}}'
    exit 0
    ;;
  *"--input-format stream-json"*) IFS= read -r _ ;;
esac
printf '%s\n' '{{"type":"result","result":"turn reply","session_id":"claude-s-1","usage":{{"input_tokens":5,"output_tokens":5}}}}'
"#
    );
    fs::write(&bin_path, script).expect("write utility cli");
    fs::set_permissions(&bin_path, fs::Permissions::from_mode(0o755)).expect("chmod utility cli");
}

fn utility_calls(harness: &DerivedHarness, job: &str) -> usize {
    fs::read_to_string(harness.root.join("utility-calls"))
        .unwrap_or_default()
        .lines()
        .filter(|line| *line == job)
        .count()
}

async fn patch_settings_ok(harness: &DerivedHarness, patch: Value) {
    let (st, body) = harness
        .call(Method::PATCH, "/api/settings", Some(patch))
        .await;
    assert_eq!(st, StatusCode::OK, "{body}");
}

fn claude_only() -> Value {
    json!({ "allowlist": [{ "provider": "claude", "model": "haiku-4.5" }] })
}

fn save_unknown_utility_provider(data_dir: &Path) {
    let path = data_dir.join("settings.json");
    let raw = fs::read(&path).expect("read settings");
    let mut settings: Value = serde_json::from_slice(&raw).expect("parse settings");
    settings["utilityModel"]["provider"] = json!("future-cli");
    settings["providers"]["allowlist"] = Value::Null;
    fs::write(
        &path,
        serde_json::to_vec(&settings).expect("encode settings"),
    )
    .expect("write settings");
}

async fn wait_for_session_detail(
    harness: &DerivedHarness,
    session_id: &str,
    what: &str,
    ready: impl Fn(&Value) -> bool,
) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        let (st, detail) = harness
            .call(
                Method::GET,
                &format!("/api/sessions/{session_id}/snapshot"),
                None,
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{detail}");
        if ready(&detail) {
            return detail;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for {what}: {detail}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

fn completed_turns(detail: &Value) -> usize {
    detail["turns"].as_array().map_or(0, |turns| {
        turns
            .iter()
            .filter(|turn| turn["status"] == "completed")
            .count()
    })
}

fn followup_items(detail: &Value) -> Vec<Value> {
    detail["items"]
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter(|record| record["item"]["kind"] == "followups")
                .cloned()
                .collect()
        })
        .unwrap_or_default()
}

async fn send_and_wait(harness: &DerivedHarness, session_id: &str, turns: usize) -> String {
    let (st, sent) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{session_id}/messages"),
            Some(json!({ "text": format!("Step {turns}") })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{sent}");
    wait_for_session_detail(harness, session_id, "the turn to complete", |detail| {
        completed_turns(detail) == turns && detail["session"]["status"] == "idle"
    })
    .await;
    sent["turnId"].as_str().expect("turn id").to_string()
}

#[tokio::test]
async fn followups_run_the_utility_cli_and_leave_the_turn_alone_when_off_failed_or_unknown() {
    let harness = DerivedHarness::start("utility-followups").await;
    install_utility_cli(&harness);
    init_git_repo(&harness.repo_dir);

    let utility = |followups: bool| {
        json!({
            "provider": "claude",
            "model": "haiku-4.5",
            "jobs": { "followups": followups }
        })
    };
    patch_settings_ok(&harness, json!({ "providers": claude_only() })).await;
    let (st, proj) = harness
        .call(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "demo", "path": harness.repo_dir })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let (st, sess) = harness
        .call(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": proj["project"]["id"],
                "role": "agent",
                "provider": "claude",
                "model": "haiku-4.5",
                "purpose": "Utility follow-ups",
                "cwd": harness.repo_dir,
                "input": { "text": "Step 1" }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sess}");
    let sid = sess["sessionId"].as_str().expect("session id").to_string();
    wait_for_session_detail(&harness, &sid, "the first turn", |detail| {
        completed_turns(detail) == 1 && detail["session"]["status"] == "idle"
    })
    .await;
    settle_post_turn_jobs().await;
    let (st, auto_detail) = harness
        .call(Method::GET, &format!("/api/sessions/{sid}/snapshot"), None)
        .await;
    assert_eq!(st, StatusCode::OK, "{auto_detail}");
    assert!(followup_items(&auto_detail).is_empty(), "{auto_detail}");
    assert_eq!(utility_calls(&harness, "followups"), 0);

    patch_settings_ok(&harness, json!({ "utilityModel": utility(false) })).await;
    send_and_wait(&harness, &sid, 2).await;
    settle_post_turn_jobs().await;
    assert_eq!(utility_calls(&harness, "followups"), 0);

    patch_settings_ok(
        &harness,
        json!({ "utilityModel": utility(true), "followups": { "enabled": false } }),
    )
    .await;
    send_and_wait(&harness, &sid, 3).await;
    settle_post_turn_jobs().await;

    patch_settings_ok(&harness, json!({ "followups": { "enabled": true } })).await;
    let (st, refused) = harness
        .call(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "utilityModel": { "provider": "future-cli" } })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{refused}");
    assert_eq!(refused["error"]["code"], "unknown_provider");
    save_unknown_utility_provider(&harness.data_dir);
    send_and_wait(&harness, &sid, 4).await;
    settle_post_turn_jobs().await;
    assert_eq!(utility_calls(&harness, "followups"), 0);

    patch_settings_ok(
        &harness,
        json!({ "providers": claude_only(), "utilityModel": utility(true) }),
    )
    .await;
    fs::write(harness.root.join("utility-fails"), "").expect("make the utility cli fail");
    send_and_wait(&harness, &sid, 5).await;
    wait_for_session_detail(&harness, &sid, "the failed utility call", |_| {
        utility_calls(&harness, "followups") == 1
    })
    .await;

    fs::remove_file(harness.root.join("utility-fails")).expect("let the utility cli work");
    let last_turn = send_and_wait(&harness, &sid, 6).await;
    let detail = wait_for_session_detail(&harness, &sid, "the follow-ups", |detail| {
        !followup_items(detail).is_empty()
    })
    .await;
    let items = followup_items(&detail);
    assert_eq!(items.len(), 1, "{items:?}");
    assert_eq!(items[0]["turnId"], last_turn);
    assert_eq!(items[0]["item"]["source"], "utility");
    assert_eq!(
        items[0]["item"]["suggestions"],
        json!([{ "prompt": "Add one more test" }, { "prompt": "Update the guide" }])
    );
    assert_eq!(utility_calls(&harness, "followups"), 2);
    assert_eq!(completed_turns(&detail), 6);

    harness.shutdown().await;
}

async fn settle_post_turn_jobs() {
    tokio::time::sleep(Duration::from_millis(300)).await;
}

async fn start_titled_by_first_line(
    harness: &DerivedHarness,
    project_id: &Value,
    first_line: &str,
    title: Option<&str>,
) -> String {
    let mut body = json!({
        "projectId": project_id,
        "role": "agent",
        "provider": "claude",
        "model": "haiku-4.5",
        "cwd": harness.repo_dir,
        "input": { "text": format!("{first_line}\nMore detail") }
    });
    if let Some(title) = title {
        body["title"] = json!(title);
    }
    let (st, created) = harness
        .call(Method::POST, "/api/sessions", Some(body))
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    assert_eq!(
        created["session"]["title"],
        title.unwrap_or(first_line),
        "{created}"
    );
    created["sessionId"]
        .as_str()
        .expect("session id")
        .to_string()
}

#[tokio::test]
async fn session_title_from_the_first_line_is_replaced_once_and_only_by_the_utility_cli() {
    let harness = DerivedHarness::start("utility-titles").await;
    install_utility_cli(&harness);
    init_git_repo(&harness.repo_dir);
    let (st, proj) = harness
        .call(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "demo", "path": harness.repo_dir })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let pid = &proj["project"]["id"];
    let utility = |titles: bool| {
        json!({
            "provider": "claude",
            "model": "haiku-4.5",
            "jobs": { "followups": true, "sessionTitles": titles }
        })
    };
    let first_turn_done =
        |detail: &Value| completed_turns(detail) == 1 && detail["session"]["status"] == "idle";
    let has_followups = |detail: &Value| !followup_items(detail).is_empty();
    let mut kept: Vec<(String, &str)> = Vec::new();

    patch_settings_ok(&harness, json!({ "providers": claude_only() })).await;
    let auto = start_titled_by_first_line(&harness, pid, "Local only", None).await;
    wait_for_session_detail(&harness, &auto, "the local-only turn", first_turn_done).await;
    settle_post_turn_jobs().await;
    kept.push((auto, "Local only"));

    patch_settings_ok(
        &harness,
        json!({
            "providers": claude_only(),
            "utilityModel": utility(true)
        }),
    )
    .await;
    save_unknown_utility_provider(&harness.data_dir);
    let unknown = start_titled_by_first_line(&harness, pid, "Unknown provider", None).await;
    wait_for_session_detail(
        &harness,
        &unknown,
        "the unknown provider turn",
        first_turn_done,
    )
    .await;
    settle_post_turn_jobs().await;
    kept.push((unknown, "Unknown provider"));

    patch_settings_ok(
        &harness,
        json!({ "providers": claude_only(), "utilityModel": utility(false) }),
    )
    .await;
    let off = start_titled_by_first_line(&harness, pid, "Switched off", None).await;
    wait_for_session_detail(&harness, &off, "follow-ups with titles off", has_followups).await;
    kept.push((off, "Switched off"));

    patch_settings_ok(&harness, json!({ "utilityModel": utility(true) })).await;
    let named =
        start_titled_by_first_line(&harness, pid, "Named at the start", Some("My own name")).await;
    wait_for_session_detail(
        &harness,
        &named,
        "follow-ups of the named one",
        has_followups,
    )
    .await;
    kept.push((named, "My own name"));
    assert_eq!(utility_calls(&harness, "sessionTitles"), 0);

    fs::write(harness.root.join("title-fails"), "").expect("make the title cli fail");
    let failed = start_titled_by_first_line(&harness, pid, "Title call fails", None).await;
    wait_for_session_detail(
        &harness,
        &failed,
        "follow-ups after the failure",
        has_followups,
    )
    .await;
    kept.push((failed, "Title call fails"));
    assert_eq!(utility_calls(&harness, "sessionTitles"), 1);
    fs::remove_file(harness.root.join("title-fails")).expect("let the title cli work");

    fs::write(harness.root.join("title-waits"), "").expect("hold the title cli");
    let renamed = start_titled_by_first_line(&harness, pid, "Renamed meanwhile", None).await;
    wait_for_session_detail(&harness, &renamed, "the held title call", |_| {
        utility_calls(&harness, "sessionTitles") == 2
    })
    .await;
    let (st, patched) = harness
        .call(
            Method::PATCH,
            &format!("/api/sessions/{renamed}"),
            Some(json!({ "title": "Owner rename" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{patched}");
    fs::remove_file(harness.root.join("title-waits")).expect("release the title cli");
    wait_for_session_detail(
        &harness,
        &renamed,
        "follow-ups after the rename",
        has_followups,
    )
    .await;
    kept.push((renamed, "Owner rename"));

    let (st, created) = harness
        .call(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": pid,
                "role": "agent",
                "provider": "claude",
                "model": "haiku-4.5",
                "cwd": harness.repo_dir
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let works = created["sessionId"]
        .as_str()
        .expect("session id")
        .to_string();
    send_and_wait(&harness, &works, 1).await;
    wait_for_session_detail(&harness, &works, "the utility title", |detail| {
        detail["session"]["title"] == "Fix the login button" && has_followups(detail)
    })
    .await;
    assert_eq!(utility_calls(&harness, "sessionTitles"), 3);
    send_and_wait(&harness, &works, 2).await;
    wait_for_session_detail(&harness, &works, "the second follow-ups", |detail| {
        followup_items(detail).len() == 2
    })
    .await;
    assert_eq!(utility_calls(&harness, "sessionTitles"), 3);
    kept.push((works, "Fix the login button"));

    for (sid, title) in kept {
        let (st, detail) = harness
            .call(Method::GET, &format!("/api/sessions/{sid}/snapshot"), None)
            .await;
        assert_eq!(st, StatusCode::OK, "{detail}");
        assert_eq!(detail["session"]["title"], title, "{detail}");
    }

    harness.shutdown().await;
}

#[tokio::test]
async fn fork_creates_dedicated_worktree_with_snapshot_checkpoint_guards_and_cleanup() {
    let harness = DerivedHarness::start("fork-2667").await;
    init_git_repo(&harness.repo_dir);
    let repo = harness.repo_dir.clone();
    let (st_proj, proj) = harness
        .call(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": "fork-proj", "path": repo.display().to_string() })),
        )
        .await;
    assert_eq!(st_proj, StatusCode::CREATED, "{proj}");
    let pid = proj["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    fs::write(repo.join(".gitignore"), "ignored.log\n").expect("write gitignore");
    fs::write(repo.join("tracked.txt"), "base-tracked\n").expect("write tracked");
    fs::write(repo.join("deleted.txt"), "to-delete\n").expect("write deleted");
    run_git_sync(&repo, &["add", ".gitignore", "tracked.txt", "deleted.txt"]);
    run_git_sync(&repo, &["commit", "-m", "fork-2667-base"]);

    let sub_origin = harness.root.join("sub-origin");
    fs::create_dir_all(&sub_origin).expect("create sub origin");
    run_git_sync(&sub_origin, &["init", "-b", "main"]);
    fs::write(sub_origin.join("sub.txt"), "sub-clean\n").expect("write sub");
    run_git_sync(&sub_origin, &["add", "sub.txt"]);
    run_git_sync(&sub_origin, &["commit", "-m", "sub-base"]);
    let sub_url = format!("file://{}", sub_origin.display());
    run_git_sync(
        &repo,
        &[
            "-c",
            "protocol.file.allow=always",
            "submodule",
            "add",
            &sub_url,
            "submod",
        ],
    );
    run_git_sync(&repo, &["commit", "-m", "add-submodule"]);
    let cp_commit_sha = run_git_sync(&repo, &["rev-parse", "HEAD"]);

    let (st_src, src_body) = harness
        .call(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": pid,
                "role": "agent",
                "provider": "claude",
                "title": "Fork Source",
                "cwd": repo.display().to_string(),
            })),
        )
        .await;
    assert_eq!(st_src, StatusCode::CREATED, "{src_body}");
    let src_id = src_body["sessionId"].as_str().expect("src_id").to_string();

    let db =
        af_desk_db::DeskDb::open(&harness.data_dir.join("agentflow.db"), None).expect("open db");
    let src_rec = db.get_session(&src_id).expect("src rec");
    let src_branch_before = run_git_sync(&repo, &["rev-parse", "--abbrev-ref", "HEAD"]);
    let turn_cp_id = "turn-with-cp";
    let turn_no_cp_id = "turn-without-cp";
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at)
             VALUES (?1, ?2, ?3, 'completed', '2026-12-27T00:00:00.000Z', '2026-12-27T00:00:01.000Z')",
            af_desk_db::rusqlite::params![src_id, turn_cp_id, src_rec.root_thread_id],
        )?;
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at)
             VALUES (?1, ?2, ?3, 'completed', '2026-12-27T00:01:00.000Z', '2026-12-27T00:01:01.000Z')",
            af_desk_db::rusqlite::params![src_id, turn_no_cp_id, src_rec.root_thread_id],
        )?;
        Ok(())
    })
    .expect("insert turns");
    let cp_ref = af_desk_server::routes_batch3::derived_sessions::checkpoint_ref(&src_id, 0);
    run_git_sync(&repo, &["update-ref", &cp_ref, &cp_commit_sha]);
    db.insert_session_checkpoint(
        &src_id,
        0,
        &cp_ref,
        &cp_commit_sha,
        Some(turn_cp_id),
        "2026-12-27T00:00:01.000Z",
    )
    .expect("insert cp");

    fs::write(repo.join("tracked.txt"), "modified-uncommitted\n").expect("modify tracked");
    fs::write(repo.join("staged.txt"), "staged-new\n").expect("write staged");
    run_git_sync(&repo, &["add", "staged.txt"]);
    fs::remove_file(repo.join("deleted.txt")).expect("delete tracked");
    fs::write(repo.join("untracked.txt"), "untracked-new\n").expect("write untracked");
    fs::write(repo.join("ignored.log"), "secret-ignored\n").expect("write ignored");
    fs::write(repo.join("submod/sub.txt"), "sub-dirty-change\n").expect("dirty submodule");
    let outside_file = harness.root.join("outside.txt");
    fs::write(&outside_file, "do-not-escape\n").expect("write outside");
    std::os::unix::fs::symlink("tracked.txt", repo.join("safe_link.txt")).expect("safe symlink");
    std::os::unix::fs::symlink(&outside_file, repo.join("escape_abs.txt"))
        .expect("abs escape symlink");
    std::os::unix::fs::symlink("../outside.txt", repo.join("escape_rel.txt"))
        .expect("rel escape symlink");
    let nested_repo = repo.join("nested_repo");
    fs::create_dir_all(nested_repo.join(".git")).expect("nested .git");
    fs::write(nested_repo.join("inner.txt"), "nested-content\n").expect("nested file");

    let (st_wt_fork, wt_fork) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{src_id}/fork"),
            Some(json!({ "title": "Working Tree Fork" })),
        )
        .await;
    assert_eq!(st_wt_fork, StatusCode::CREATED, "{wt_fork}");
    let wt_fork_id = wt_fork["sessionId"].as_str().expect("wt_fork_id");
    let wt_fork_path = PathBuf::from(
        wt_fork["session"]["worktreePath"]
            .as_str()
            .expect("wt_fork worktreePath"),
    );
    assert_ne!(wt_fork_path, repo);
    assert_eq!(
        wt_fork["session"]["cwd"].as_str(),
        Some(wt_fork_path.to_str().expect("str"))
    );
    assert_ne!(
        wt_fork["session"]["branch"].as_str(),
        Some(src_branch_before.as_str())
    );
    assert_eq!(
        db.get_session_worktree_origin(wt_fork_id)
            .expect("worktree origin"),
        af_desk_db::worktree_claims::WorktreeOrigin::DeskCreated
    );
    assert!(
        db.get_session_worktree_identity(wt_fork_id, wt_fork_path.to_str().expect("str"))
            .expect("identity query")
            .is_some()
    );
    assert_eq!(
        fs::read_to_string(wt_fork_path.join("tracked.txt")).expect("read forked tracked"),
        "modified-uncommitted\n"
    );
    assert_eq!(
        fs::read_to_string(wt_fork_path.join("staged.txt")).expect("read forked staged"),
        "staged-new\n"
    );
    assert!(!wt_fork_path.join("deleted.txt").exists());
    assert_eq!(
        fs::read_to_string(wt_fork_path.join("untracked.txt")).expect("read forked untracked"),
        "untracked-new\n"
    );
    assert!(!wt_fork_path.join("ignored.log").exists());
    assert!(
        !wt_fork_path.join("submod/sub.txt").exists()
            || fs::read_to_string(wt_fork_path.join("submod/sub.txt")).expect("sub")
                != "sub-dirty-change\n"
    );
    assert_eq!(
        fs::read_link(wt_fork_path.join("safe_link.txt")).expect("safe link preserved"),
        PathBuf::from("tracked.txt")
    );
    assert!(fs::symlink_metadata(wt_fork_path.join("escape_abs.txt")).is_err());
    assert!(fs::symlink_metadata(wt_fork_path.join("escape_rel.txt")).is_err());
    assert!(!wt_fork_path.join("nested_repo/.git").exists());

    assert_eq!(
        run_git_sync(&repo, &["rev-parse", "--abbrev-ref", "HEAD"]),
        src_branch_before
    );
    assert_eq!(
        fs::read_to_string(repo.join("tracked.txt")).expect("source untouched"),
        "modified-uncommitted\n"
    );

    let (st_cp_fork, cp_fork) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{src_id}/fork"),
            Some(json!({ "turnId": turn_cp_id })),
        )
        .await;
    assert_eq!(st_cp_fork, StatusCode::CREATED, "{cp_fork}");
    let cp_fork_path = PathBuf::from(
        cp_fork["session"]["worktreePath"]
            .as_str()
            .expect("cp_fork worktreePath"),
    );
    assert_eq!(
        cp_fork["session"]["forkedFrom"],
        json!({
            "sessionId": src_id,
            "checkpoint": 0,
            "kind": "fork",
            "turnId": turn_cp_id,
        })
    );
    assert_eq!(
        fs::read_to_string(cp_fork_path.join("tracked.txt")).expect("cp tracked"),
        "base-tracked\n"
    );
    assert!(cp_fork_path.join("deleted.txt").exists());
    assert!(!cp_fork_path.join("untracked.txt").exists());

    let (st_no_cp, no_cp_err) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{src_id}/fork"),
            Some(json!({ "turnId": turn_no_cp_id })),
        )
        .await;
    assert_eq!(st_no_cp, StatusCode::NOT_FOUND, "{no_cp_err}");
    assert_eq!(no_cp_err["error"]["code"], "checkpoint_not_found");

    let (st_bad_tid, bad_tid_err) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{src_id}/fork"),
            Some(json!({ "turnId": "foreign-or-missing-turn" })),
        )
        .await;
    assert_eq!(st_bad_tid, StatusCode::BAD_REQUEST, "{bad_tid_err}");
    assert_eq!(bad_tid_err["error"]["code"], "invalid_request");

    let non_git_dir = harness.root.join("non-git-proj");
    fs::create_dir_all(&non_git_dir).expect("create non-git");
    let (st_ng_p, ng_p) = harness
        .call(
            Method::POST,
            "/api/projects",
            Some(json!({
                "name": "non-git",
                "path": non_git_dir.display().to_string(),
            })),
        )
        .await;
    assert_eq!(st_ng_p, StatusCode::CREATED, "{ng_p}");
    let ng_pid = ng_p["project"]["id"].as_str().expect("ng_pid");
    let (st_ng_s, ng_s) = harness
        .call(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": ng_pid,
                "role": "agent",
                "provider": "claude",
                "cwd": non_git_dir.display().to_string(),
            })),
        )
        .await;
    assert_eq!(st_ng_s, StatusCode::CREATED, "{ng_s}");
    let ng_sid = ng_s["sessionId"].as_str().expect("ng_sid");
    let (st_ng_fork, ng_fork_err) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{ng_sid}/fork"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st_ng_fork, StatusCode::BAD_REQUEST, "{ng_fork_err}");
    assert_eq!(ng_fork_err["error"]["code"], "fork_unsupported");

    let (st_ev, ev_s) = harness
        .call(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "role": "agent",
                "provider": "claude",
                "sessionMode": "ideation",
            })),
        )
        .await;
    assert_eq!(st_ev, StatusCode::CREATED, "{ev_s}");
    let ev_sid = ev_s["sessionId"].as_str().expect("ev_sid");
    let (st_ev_fork, ev_fork_err) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{ev_sid}/fork"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st_ev_fork, StatusCode::BAD_REQUEST, "{ev_fork_err}");
    assert_eq!(ev_fork_err["error"]["code"], "fork_unsupported");

    let (st_wk, wk_s) = harness
        .call(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": pid,
                "role": "worker",
                "provider": "claude",
                "cwd": repo.display().to_string(),
            })),
        )
        .await;
    assert_eq!(st_wk, StatusCode::CREATED, "{wk_s}");
    let wk_sid = wk_s["sessionId"].as_str().expect("wk_sid");
    let (st_wk_fork, wk_fork_err) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{wk_sid}/fork"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st_wk_fork, StatusCode::BAD_REQUEST, "{wk_fork_err}");
    assert_eq!(wk_fork_err["error"]["code"], "fork_unsupported");

    let af_sid = "af:run-2667:task-1";
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, provider, autonomy, status, cwd, af_run, created_at, updated_at)
             VALUES (?1, ?2, 'agent', '{\"kind\":\"user\"}', 'af task', 'af:2667', '{\"projectId\":\"p\"}', 'claude', 'auto', 'idle', ?3, 'run-2667', '2026-12-27T00:00:00.000Z', '2026-12-27T00:00:00.000Z')",
            af_desk_db::rusqlite::params![af_sid, pid, repo.display().to_string()],
        )?;
        Ok(())
    })
    .expect("insert af session");
    let (st_af_fork, af_fork_err) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{af_sid}/fork"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st_af_fork, StatusCode::BAD_REQUEST, "{af_fork_err}");
    assert_eq!(af_fork_err["error"]["code"], "fork_unsupported");

    for busy_status in ["running", "waiting"] {
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET status = ?1 WHERE id = ?2",
                af_desk_db::rusqlite::params![busy_status, src_id],
            )?;
            Ok(())
        })
        .expect("set busy status");
        let (st_busy, busy_err) = harness
            .call(
                Method::POST,
                &format!("/api/sessions/{src_id}/fork"),
                Some(json!({})),
            )
            .await;
        assert_eq!(st_busy, StatusCode::CONFLICT, "{busy_err}");
        assert_eq!(busy_err["error"]["code"], "turn_running");
    }
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE sessions SET status = 'idle' WHERE id = ?1",
            af_desk_db::rusqlite::params![src_id],
        )?;
        Ok(())
    })
    .expect("restore idle status");

    let branches_before = run_git_sync(&repo, &["branch", "--list", "codeden/fork/*"]);
    let derived_dir =
        af_desk_server::workspace_isolation::sibling_workspace_root(&harness.data_dir)
            .join("derived");
    let dirs_before = fs::read_dir(&derived_dir)
        .expect("read derived dir")
        .count();
    let sessions_before: i64 = db
        .with_conn(|conn| Ok(conn.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))?))
        .expect("count sessions before");
    db.with_conn(|conn| {
        conn.execute_batch(
            "CREATE TRIGGER fail_fork_insert BEFORE INSERT ON sessions
             WHEN NEW.forked_from LIKE '%\"fork\"%'
             BEGIN SELECT RAISE(ABORT, 'injected_fork_insert_failure'); END;",
        )?;
        Ok(())
    })
    .expect("install trigger");
    let (st_fail, _fail_body) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{src_id}/fork"),
            Some(json!({ "title": "Should Fail And Clean Up" })),
        )
        .await;
    assert!(
        st_fail.is_server_error() || st_fail.is_client_error(),
        "{st_fail}"
    );
    let sessions_after: i64 = db
        .with_conn(|conn| Ok(conn.query_row("SELECT COUNT(*) FROM sessions", [], |r| r.get(0))?))
        .expect("count sessions after");
    assert_eq!(sessions_after, sessions_before);
    let dirs_after = fs::read_dir(&derived_dir)
        .expect("read derived dir after")
        .count();
    assert_eq!(dirs_after, dirs_before);
    let branches_after = run_git_sync(&repo, &["branch", "--list", "codeden/fork/*"]);
    assert_eq!(branches_after, branches_before);

    db.with_conn(|conn| {
        conn.execute_batch("DROP TRIGGER fail_fork_insert;")?;
        Ok(())
    })
    .expect("drop trigger");

    fs::create_dir_all(repo.join("dir_to_file")).expect("create dir_to_file");
    fs::write(repo.join("dir_to_file/x.txt"), "old-nested\n").expect("write nested");
    run_git_sync(&repo, &["add", "dir_to_file/x.txt"]);
    run_git_sync(&repo, &["commit", "-m", "add-dir-to-file"]);
    fs::remove_dir_all(repo.join("dir_to_file")).expect("remove dir_to_file");
    fs::write(repo.join("dir_to_file"), "now-a-file\n").expect("write file replacement");

    let (st_d2f, d2f_fork) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{src_id}/fork"),
            Some(json!({ "title": "Dir To File Fork" })),
        )
        .await;
    assert_eq!(st_d2f, StatusCode::CREATED, "{d2f_fork}");
    let d2f_path = PathBuf::from(
        d2f_fork["session"]["worktreePath"]
            .as_str()
            .expect("d2f wt"),
    );
    assert_eq!(
        fs::read_to_string(d2f_path.join("dir_to_file")).expect("read replaced file"),
        "now-a-file\n"
    );
    fs::remove_file(repo.join("dir_to_file")).expect("cleanup file replacement");
    run_git_sync(&repo, &["checkout", "--", "dir_to_file"]);

    let (st_eff_src, eff_src) = harness
        .call(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": pid,
                "role": "agent",
                "provider": "claude",
                "effort": "high",
                "cwd": repo.display().to_string(),
            })),
        )
        .await;
    assert_eq!(st_eff_src, StatusCode::CREATED, "{eff_src}");
    let eff_src_id = eff_src["sessionId"].as_str().expect("eff_src_id");
    let (st_eff_fork, eff_fork) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{eff_src_id}/fork"),
            Some(json!({ "title": "Inherited Effort Fork" })),
        )
        .await;
    assert_eq!(st_eff_fork, StatusCode::CREATED, "{eff_fork}");
    assert_eq!(eff_fork["session"]["effort"], json!("high"));

    let (st_bad_eff, bad_eff_body) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{eff_src_id}/fork"),
            Some(json!({ "effort": "not-a-valid-effort" })),
        )
        .await;
    assert_eq!(st_bad_eff, StatusCode::BAD_REQUEST, "{bad_eff_body}");

    let branches_before_chain = run_git_sync(&repo, &["branch", "--list", "codeden/fork/*"]);
    let dirs_before_chain = fs::read_dir(&derived_dir)
        .expect("read derived dir")
        .count();
    std::os::unix::fs::symlink(".", repo.join("chain_b")).expect("create chain_b");
    std::os::unix::fs::symlink("chain_b/..", repo.join("chain_l")).expect("create chain_l");
    let (st_chain, chain_err) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{src_id}/fork"),
            Some(json!({ "title": "Should Reject Chained Symlink" })),
        )
        .await;
    assert_eq!(st_chain, StatusCode::CONFLICT, "{chain_err}");
    assert_eq!(chain_err["error"]["code"], "worktree_setup_failed");
    assert_eq!(
        fs::read_dir(&derived_dir)
            .expect("read derived dir after chain")
            .count(),
        dirs_before_chain
    );
    assert_eq!(
        run_git_sync(&repo, &["branch", "--list", "codeden/fork/*"]),
        branches_before_chain
    );
    fs::remove_file(repo.join("chain_l")).expect("remove chain_l");
    fs::remove_file(repo.join("chain_b")).expect("remove chain_b");

    let cp_escape_turn = "turn-with-escape-cp";
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at)
             VALUES (?1, ?2, ?3, 'completed', '2026-12-27T00:02:00.000Z', '2026-12-27T00:02:01.000Z')",
            af_desk_db::rusqlite::params![src_id, cp_escape_turn, src_rec.root_thread_id],
        )?;
        Ok(())
    })
    .expect("insert cp escape turn");
    std::os::unix::fs::symlink("../outside.txt", repo.join("cp_escape_link"))
        .expect("create cp escape link");
    run_git_sync(&repo, &["add", "cp_escape_link"]);
    run_git_sync(&repo, &["commit", "-m", "checkpoint-with-escape-symlink"]);
    let escape_cp_sha = run_git_sync(&repo, &["rev-parse", "HEAD"]);
    let escape_cp_ref = af_desk_server::routes_batch3::derived_sessions::checkpoint_ref(&src_id, 1);
    run_git_sync(&repo, &["update-ref", &escape_cp_ref, &escape_cp_sha]);
    db.insert_session_checkpoint(
        &src_id,
        1,
        &escape_cp_ref,
        &escape_cp_sha,
        Some(cp_escape_turn),
        "2026-12-27T00:02:01.000Z",
    )
    .expect("insert escape cp");
    run_git_sync(&repo, &["reset", "--hard", "HEAD~1"]);

    let (st_cp_esc, cp_esc_err) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{src_id}/fork"),
            Some(json!({ "turnId": cp_escape_turn })),
        )
        .await;
    assert_eq!(st_cp_esc, StatusCode::CONFLICT, "{cp_esc_err}");
    assert_eq!(cp_esc_err["error"]["code"], "worktree_setup_failed");
    assert_eq!(
        fs::read_dir(&derived_dir)
            .expect("read derived dir after cp escape")
            .count(),
        dirs_before_chain
    );
    assert_eq!(
        run_git_sync(&repo, &["branch", "--list", "codeden/fork/*"]),
        branches_before_chain
    );

    let (st_cutoff_fork, cutoff_fork) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{src_id}/fork"),
            Some(json!({ "title": "Cutoff Recorded Fork" })),
        )
        .await;
    assert_eq!(st_cutoff_fork, StatusCode::CREATED, "{cutoff_fork}");
    let cutoff_fork_id = cutoff_fork["sessionId"].as_str().expect("cutoff fork id");
    let recorded_cutoff = db
        .get_session_fork_cutoff(cutoff_fork_id)
        .expect("read cutoff")
        .expect("cutoff recorded when turnId omitted");
    assert_eq!(recorded_cutoff.source_session_id, src_id);

    harness.shutdown().await;
}

struct BusyFolder {
    harness: DerivedHarness,
    db: af_desk_db::DeskDb,
    source_id: String,
    checkpoint: String,
    checkpoint_tree: String,
    branch_tip: String,
    _lease: af_desk_server::workspace_isolation::WorkspaceWriteLease,
}

async fn busy_folder_after_a_checkpoint(name: &str) -> BusyFolder {
    let harness = DerivedHarness::start(name).await;
    let repo = harness.repo_dir.clone();
    init_git_repo(&repo);
    let (st, project) = harness
        .call(
            Method::POST,
            "/api/projects",
            Some(json!({ "name": name, "path": repo.display().to_string() })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{project}");
    let (st, source) = harness
        .call(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project["project"]["id"],
                "role": "agent",
                "provider": "claude",
                "cwd": repo.display().to_string(),
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{source}");
    let source_id = source["sessionId"].as_str().expect("source id").to_string();

    fs::write(repo.join("at-turn.txt"), "checkpoint\n").expect("write checkpoint file");
    run_git_sync(&repo, &["add", "-A"]);
    let checkpoint_tree = run_git_sync(&repo, &["write-tree"]);
    let checkpoint = run_git_sync(
        &repo,
        &["commit-tree", &checkpoint_tree, "-p", "HEAD", "-m", "turn"],
    );
    let db =
        af_desk_db::DeskDb::open(&harness.data_dir.join("agentflow.db"), None).expect("open db");
    let thread_id = db.get_session(&source_id).expect("source").root_thread_id;
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at, completed_at)
             VALUES (?1, 'turn-1', ?2, 'completed', '2026-12-27T00:00:00.000Z', '2026-12-27T00:00:01.000Z')",
            af_desk_db::rusqlite::params![source_id, thread_id],
        )?;
        Ok(())
    })
    .expect("insert turn");
    let checkpoint_ref =
        af_desk_server::routes_batch3::derived_sessions::checkpoint_ref(&source_id, 0);
    run_git_sync(&repo, &["update-ref", &checkpoint_ref, &checkpoint]);
    db.insert_session_checkpoint(
        &source_id,
        0,
        &checkpoint_ref,
        &checkpoint,
        Some("turn-1"),
        "2026-12-27T00:00:01.000Z",
    )
    .expect("insert checkpoint");

    fs::write(repo.join("at-turn.txt"), "later commit\n").expect("write later commit");
    run_git_sync(&repo, &["commit", "-am", "later"]);
    let branch_tip = run_git_sync(&repo, &["rev-parse", "refs/heads/main"]);
    fs::write(repo.join("src/lib.rs"), "half-written\n").expect("write live edit");
    fs::write(repo.join("live.txt"), "live\n").expect("write live file");

    let state = harness.server().state();
    state
        .batch3_state
        .set_workspace_write_lease_timeout(Some(Duration::from_millis(80)));
    let busy = af_desk_server::workspace_isolation::acquire_workspace_write_lease(&repo).await;

    BusyFolder {
        harness,
        db,
        source_id,
        checkpoint,
        checkpoint_tree,
        branch_tip,
        _lease: busy,
    }
}

#[tokio::test]
async fn fork_from_turn_skips_a_busy_folder_only_while_head_is_on_a_branch() {
    let BusyFolder {
        harness,
        source_id,
        checkpoint_tree,
        branch_tip,
        _lease: busy,
        ..
    } = busy_folder_after_a_checkpoint("fork-busy-folder").await;
    let repo = harness.repo_dir.clone();
    let fork_path = format!("/api/sessions/{source_id}/fork");
    let from_turn = json!({ "turnId": "turn-1" });

    let (st, fork) = harness
        .call(Method::POST, &fork_path, Some(from_turn.clone()))
        .await;
    assert_eq!(st, StatusCode::CREATED, "busy folder, HEAD on main: {fork}");
    let fork_dir = PathBuf::from(fork["session"]["worktreePath"].as_str().expect("worktree"));
    assert_eq!(run_git_sync(&fork_dir, &["rev-parse", "HEAD"]), branch_tip);
    run_git_sync(&fork_dir, &["add", "-A"]);
    assert_eq!(
        run_git_sync(&fork_dir, &["write-tree"]),
        checkpoint_tree,
        "the fork must hold the checkpoint, not the live folder"
    );

    let (st, latest) = harness
        .call(Method::POST, &fork_path, Some(json!({})))
        .await;
    assert_eq!(
        (st, latest["error"]["code"].as_str()),
        (StatusCode::CONFLICT, Some("workspace_lease_timeout")),
        "busy folder, no turnId: {latest}"
    );

    run_git_sync(&repo, &["branch", "docs/site"]);
    run_git_sync(&repo, &["symbolic-ref", "HEAD", "refs/heads/docs"]);
    let (st, unborn) = harness
        .call(Method::POST, &fork_path, Some(from_turn.clone()))
        .await;
    assert_eq!(
        (st, unborn["error"]["code"].as_str()),
        (StatusCode::CONFLICT, Some("workspace_lease_timeout")),
        "busy folder, HEAD on a branch without commits next to docs/site: {unborn}"
    );
    run_git_sync(&repo, &["symbolic-ref", "HEAD", "refs/heads/main"]);

    run_git_sync(&repo, &["checkout", "--detach"]);
    let (st, detached) = harness
        .call(Method::POST, &fork_path, Some(from_turn.clone()))
        .await;
    assert_eq!(
        (st, detached["error"]["code"].as_str()),
        (StatusCode::CONFLICT, Some("workspace_lease_timeout")),
        "busy folder, detached HEAD: {detached}"
    );

    drop(busy);
    let (st, after_wait) = harness
        .call(Method::POST, &fork_path, Some(from_turn))
        .await;
    assert_eq!(
        st,
        StatusCode::CREATED,
        "free folder, detached HEAD: {after_wait}"
    );

    harness.shutdown().await;
}

async fn assert_handoff_and_review_wait(harness: &DerivedHarness, source_id: &str, label: &str) {
    for kind in ["handoff", "review"] {
        let (st, body) = harness
            .call(
                Method::POST,
                &format!("/api/sessions/{source_id}/{kind}"),
                Some(json!({ "provider": "claude" })),
            )
            .await;
        assert_eq!(
            (st, body["error"]["code"].as_str()),
            (StatusCode::CONFLICT, Some("workspace_lease_timeout")),
            "{kind}, {label}: {body}"
        );
    }
}

#[tokio::test]
async fn handoff_and_review_skip_a_busy_folder_only_when_nothing_live_is_needed() {
    let BusyFolder {
        harness,
        db,
        source_id,
        checkpoint,
        checkpoint_tree,
        branch_tip,
        _lease,
    } = busy_folder_after_a_checkpoint("derived-busy-folder").await;
    harness.install_provider(SupportedProvider::Claude);
    let repo = harness.repo_dir.clone();
    let set_source = |assignment: &str| {
        db.with_conn(|conn| {
            conn.execute(
                &format!("UPDATE sessions SET {assignment} WHERE id = ?1"),
                [&source_id],
            )?;
            Ok(())
        })
        .expect("update source");
    };
    set_source("status = 'idle'");

    for kind in ["handoff", "review"] {
        let (st, body) = harness
            .call(
                Method::POST,
                &format!("/api/sessions/{source_id}/{kind}"),
                Some(json!({ "provider": "claude" })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{kind}, HEAD on main: {body}");
        let child_id = body["sessionId"].as_str().expect("child id");
        wait_for_session_idle(&harness, child_id).await;
        let child = db.get_session(child_id).expect("child");
        let folder = PathBuf::from(child.worktree_path.expect("worktree"));
        assert_eq!(
            run_git_sync(&folder, &["rev-parse", "HEAD"]),
            branch_tip,
            "{kind}"
        );
        run_git_sync(&folder, &["add", "-A"]);
        assert_eq!(
            run_git_sync(&folder, &["write-tree"]),
            checkpoint_tree,
            "{kind} must hold the checkpoint, not the live folder"
        );
        assert_eq!(child.base_branch.as_deref(), Some("main"), "{kind}");
        if kind == "review" {
            let from = child.forked_from.expect("forked from");
            assert_eq!(from["reviewedSha"], json!(checkpoint));
        }
    }

    let config = repo.join(".codeden/project.json");
    fs::create_dir_all(repo.join(".codeden")).expect("mkdir config");
    fs::write(&config, r#"{ "setupFiles": ["local.txt"] }"#).expect("write config");
    assert_handoff_and_review_wait(&harness, &source_id, "setupFiles set").await;
    fs::write(&config, r#"{ "setupFiles": ["#).expect("write half a config");
    assert_handoff_and_review_wait(&harness, &source_id, "half-written config").await;
    fs::remove_file(&config).expect("remove config");

    set_source(&format!("worktree_path = '{}'", repo.display()));
    assert_handoff_and_review_wait(&harness, &source_id, "own worktree").await;
    set_source("worktree_path = NULL, worktree_removed_at = '2026-12-27T00:00:02.000Z'");
    assert_handoff_and_review_wait(&harness, &source_id, "removed worktree").await;
    set_source("worktree_removed_at = NULL");

    run_git_sync(&repo, &["symbolic-ref", "HEAD", "refs/heads/unborn"]);
    assert_handoff_and_review_wait(&harness, &source_id, "HEAD on an unborn branch").await;
    run_git_sync(&repo, &["symbolic-ref", "HEAD", "refs/heads/main"]);
    run_git_sync(&repo, &["checkout", "--detach"]);
    assert_handoff_and_review_wait(&harness, &source_id, "detached HEAD").await;
    run_git_sync(&repo, &["symbolic-ref", "HEAD", "refs/heads/main"]);

    db.with_conn(|conn| {
        conn.execute(
            "DELETE FROM checkpoints WHERE session_id = ?1",
            [&source_id],
        )?;
        Ok(())
    })
    .expect("delete checkpoints");
    assert_handoff_and_review_wait(&harness, &source_id, "no checkpoint").await;

    harness.shutdown().await;
}
