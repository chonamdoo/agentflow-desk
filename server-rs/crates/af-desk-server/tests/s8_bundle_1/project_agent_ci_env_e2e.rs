#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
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

const TEST_TOKEN: &str = "agent-ci-env-e2e-token-0123456789abcdef";
const REPLY: &str = "agent ci ok";
const UNSET: &str = "__UNSET__";
const BOT_MODEL: &str = "offline-model";
static SEQ: AtomicU64 = AtomicU64::new(1);

struct Harness {
    root: PathBuf,
    data_dir: PathBuf,
    log: PathBuf,
    release: PathBuf,
    server: Option<RunningServer>,
}

impl Harness {
    async fn start(label: &str, owner_ci: Option<&str>) -> Self {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "af-agent-ci-{label}-{}-{seq}-{nanos}",
            std::process::id()
        ));
        let bin_dir = root.join("bin");
        let home_dir = root.join("home");
        let lock_home = root.join("lock");
        let data_dir = root.join("data");
        for dir in [&bin_dir, &home_dir, &lock_home, &data_dir] {
            fs::create_dir_all(dir).expect("create dir");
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
            version: "0.0.0-agent-ci".to_string(),
            instance_id: "agent-ci".to_string(),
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
        if let Some(value) = owner_ci {
            child_env.insert("CI".to_string(), value.to_string());
        }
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
                "CLAUDE_".to_string(),
                "CODEX_".to_string(),
            ],
        }));
        let harness = Self {
            log: root.join("ci.log"),
            release: root.join("release"),
            root,
            data_dir,
            server: Some(server),
        };
        for provider in SupportedProvider::ALL {
            harness.install_provider(&bin_dir, provider);
        }
        harness
    }

    fn install_provider(&self, bin_dir: &Path, provider: SupportedProvider) {
        let bin_path = bin_dir.join(provider.descriptor().binary_name);
        let script = format!(
            r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
printf '%s\n' "${{CI-{UNSET}}}" >> '{log}'
case "$*" in *HOLDPROBE*)
  printf 'held-start:%s\n' "${{CI-{UNSET}}}" >> '{log}'
  n=0
  while [ ! -e '{release}' ] && [ "$n" -lt 400 ]; do /bin/sleep 0.05; n=$((n+1)); done
  printf 'held-end:%s\n' "${{CI-{UNSET}}}" >> '{log}'
  ;;
esac
if [ "${{1:-}}" = "acp" ] || [ "${{1:-}}" = "--no-memory" ]; then
  while IFS= read -r line; do
    id=$(printf '%s' "$line" | /usr/bin/sed -n 's/^{{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
    case "$line" in
      *'"method":"initialize"'*)
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1}}}}\n' "$id" ;;
      *'"method":"_x.ai/hooks/list"'*)
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"result":{{"hooks":[{{"name":"plugin/desk-ask-first/","matcher":"^Bash$","disabled":false}},{{"name":"plugin/desk-ask-first/","matcher":"^(Edit|Write|Delete|WebFetch|Task|[Mm]onitor|mcp__.*)$","disabled":false}}]}}}}}}\n' "$id" ;;
      *'"method":"session/new"'*|*'"method":"session/resume"'*)
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"acp-s-1"}}}}\n' "$id" ;;
      *'"method":"session/prompt"'*)
        printf '%s\n' '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"acp-s-1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"{REPLY}"}}}}}}}}'
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$id" ;;
      *)
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id" ;;
    esac
  done
  exit 0
fi
if [ "${{1:-}}" = "exec" ] || [ "${{2:-}}" = "exec" ]; then
  printf '%s\n' '{{"type":"thread.started","thread_id":"codex-th-1"}}'
  printf '%s\n' '{{"type":"item.completed","item":{{"type":"agent_message","text":"{REPLY}"}}}}'
  exit 0
fi
printf '%s\n' '{{"type":"result","result":"{REPLY}","session_id":"claude-s-1"}}'
"#,
            log = self.log.display(),
            release = self.release.display(),
        );
        fs::write(&bin_path, script).expect("write fake cli");
        fs::set_permissions(&bin_path, fs::Permissions::from_mode(0o755)).expect("chmod cli");
    }

    async fn call(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let port = self.server.as_ref().expect("server active").port();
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
        let req = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{port}"))
            .header("authorization", format!("Bearer {TEST_TOKEN}"))
            .header("content-type", "application/json")
            .body(Full::new(bytes::Bytes::from(payload)))
            .expect("request");
        let resp = sender.send_request(req).await.expect("send request");
        let status = resp.status();
        let bytes = resp.into_body().collect().await.expect("bytes").to_bytes();
        let val = serde_json::from_slice(&bytes)
            .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&bytes) }));
        (status, val)
    }

    fn lines(&self) -> Vec<String> {
        fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .map(ToString::to_string)
            .collect()
    }

    fn clear_log(&self) {
        let _ = fs::remove_file(&self.log);
    }

    async fn wait_for_line(&self, wanted: &str) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        while !self.lines().iter().any(|line| line == wanted) {
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for {wanted:?}: {:?}",
                self.lines()
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn session_snapshot(&self, session_id: &str) -> Value {
        let path = format!("/api/sessions/{session_id}/snapshot");
        let (status, body) = self.call(Method::GET, &path, None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body
    }

    async fn session_replies(&self, session_id: &str) -> usize {
        self.session_snapshot(session_id).await["items"]
            .as_array()
            .expect("items")
            .iter()
            .filter(|item| item.to_string().contains(REPLY))
            .count()
    }

    async fn wait_session_replies_past(&self, session_id: &str, before: usize) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        while self.session_replies(session_id).await <= before {
            if tokio::time::Instant::now() >= deadline {
                let snapshot = self.session_snapshot(session_id).await;
                panic!(
                    "timed out waiting for a new reply in session {session_id}: {snapshot} cli log: {:?}",
                    self.lines()
                );
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn wait_idle(&self, session_id: &str) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        loop {
            let (status, snap) = self.call(Method::GET, "/api/snapshot", None).await;
            assert_eq!(status, StatusCode::OK);
            if let Some(sess) = snap["sessions"]
                .as_array()
                .and_then(|arr| arr.iter().find(|s| s["id"] == session_id))
                && matches!(
                    sess["status"].as_str().unwrap_or(""),
                    "idle" | "completed" | "failed" | "interrupted"
                )
            {
                return;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for session {session_id}"
            );
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn replies(&self, path: &str) -> usize {
        let (status, body) = self.call(Method::GET, path, None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        body.to_string().matches(REPLY).count()
    }

    async fn wait_replies_past(&self, path: &str, before: usize) {
        let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
        while self.replies(path).await <= before {
            if tokio::time::Instant::now() >= deadline {
                let (_, body) = self.call(Method::GET, path, None).await;
                panic!("timed out waiting for a new reply at {path}: {body}");
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
    }

    async fn create_project(&self, name: &str, ci_on: bool) -> (String, PathBuf) {
        let repo = self.root.join(name);
        init_git_repo(&repo);
        let (status, body) = self
            .call(
                Method::POST,
                "/api/projects",
                Some(json!({ "name": name, "path": repo })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        let id = body["project"]["id"]
            .as_str()
            .expect("project id")
            .to_string();
        if !ci_on {
            self.set_ci_env(&id, false).await;
        }
        (id, repo)
    }

    async fn set_ci_env(&self, project_id: &str, on: bool) {
        let (status, body) = self
            .call(
                Method::PATCH,
                &format!("/api/projects/{project_id}"),
                Some(json!({ "agentCiEnv": on })),
            )
            .await;
        assert!(status.is_success(), "{body}");
        let (status, snapshot) = self.call(Method::GET, "/api/snapshot", None).await;
        assert_eq!(status, StatusCode::OK, "{snapshot}");
        let project = snapshot["projects"]
            .as_array()
            .expect("projects")
            .iter()
            .find(|project| project["id"] == project_id)
            .expect("project");
        assert_eq!(project["agentCiEnv"], json!(on));
    }

    async fn start_session(
        &self,
        project: &(String, PathBuf),
        provider: &str,
        text: &str,
    ) -> String {
        let (status, body) = self
            .call(
                Method::POST,
                "/api/sessions",
                Some(json!({
                    "projectId": project.0,
                    "role": "agent",
                    "provider": provider,
                    "purpose": "ci env check",
                    "cwd": project.1,
                    "input": { "text": text },
                })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
        body["sessionId"].as_str().expect("session id").to_string()
    }

    async fn session_run_env(&self, project: &(String, PathBuf), provider: &str) -> Vec<String> {
        self.clear_log();
        let session = self.start_session(project, provider, "ci env run").await;
        self.wait_session_replies_past(&session, 0).await;
        self.wait_idle(&session).await;
        self.lines()
    }

    fn allow_bot_model(&self) {
        DeskDb::open(&self.data_dir.join("agentflow.db"), None)
            .expect("open db")
            .append_account_to_provider_allowlist(
                &self.data_dir,
                "codex",
                "default",
                Some(BOT_MODEL),
            )
            .expect("allow bot model");
    }

    async fn create_bot(&self, bot_id: &str, project_id: &str) {
        let (status, body) = self
            .call(
                Method::POST,
                "/api/bots",
                Some(json!({
                    "botId": bot_id,
                    "slug": bot_id,
                    "displayName": bot_id,
                    "role": "engineer",
                    "agentHarness": "codex",
                    "model": BOT_MODEL,
                    "projectId": project_id,
                })),
            )
            .await;
        assert_eq!(status, StatusCode::CREATED, "{body}");
    }

    async fn bot_run_env(&self, bot_id: &str) -> Vec<String> {
        self.clear_log();
        let path = format!("/api/bots/{bot_id}/messages");
        let before = self.replies(&path).await;
        let (status, body) = self
            .call(
                Method::POST,
                &path,
                Some(json!({ "content": "ci env bot" })),
            )
            .await;
        assert!(status.is_success(), "{body}");
        self.wait_replies_past(&path, before).await;
        self.lines()
    }

    async fn room_run_env(&self, room_id: &str, bot_id: &str) -> Vec<String> {
        self.clear_log();
        let path = format!("/api/rooms/{room_id}/messages");
        let before = self.replies(&path).await;
        let (status, body) = self
            .call(
                Method::POST,
                &path,
                Some(json!({
                    "content": "ci env room",
                    "replyTarget": { "mode": "bot", "botId": bot_id },
                })),
            )
            .await;
        assert!(status.is_success(), "{body}");
        self.wait_replies_past(&path, before).await;
        self.lines()
    }

    async fn shutdown(mut self) {
        if let Some(server) = self.server.take() {
            server.shutdown().await;
        }
    }
}

impl Drop for Harness {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn run_git(dir: &Path, args: &[&str]) {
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
    assert!(out.status.success(), "git {args:?} failed");
}

fn init_git_repo(dir: &Path) {
    fs::create_dir_all(dir).expect("create repo");
    fs::write(dir.join("README.md"), "probe\n").expect("write readme");
    run_git(dir, &["init", "-b", "main"]);
    run_git(dir, &["add", "-A"]);
    run_git(dir, &["commit", "-m", "initial"]);
}

fn assert_ci_added(lines: &[String], label: &str) {
    assert!(
        lines.iter().any(|line| line == "true"),
        "{label}: the run must get CI=true: {lines:?}"
    );
}

fn assert_ci_absent(lines: &[String], label: &str) {
    assert!(
        !lines.is_empty() && lines.iter().all(|line| line.ends_with(UNSET)),
        "{label}: nothing may get CI: {lines:?}"
    );
}

#[tokio::test]
async fn project_agent_ci_env_reaches_only_runs_of_projects_that_keep_it_on() {
    let harness = Harness::start("on-off", None).await;
    let kept_on = harness.create_project("ci-on", true).await;
    let turned_off = harness.create_project("ci-off", false).await;

    for provider in SupportedProvider::ALL.map(|provider| provider.descriptor().id) {
        let lines = harness.session_run_env(&turned_off, provider).await;
        assert_ci_absent(&lines, &format!("{provider} in the off project"));
        let lines = harness.session_run_env(&kept_on, provider).await;
        assert_ci_added(&lines, &format!("{provider} in the on project"));
    }

    harness.shutdown().await;
}

#[tokio::test]
async fn project_agent_ci_env_keeps_the_ci_value_the_owner_already_set() {
    let harness = Harness::start("owner-value", Some("owner-value")).await;
    let kept_on = harness.create_project("ci-on", true).await;
    let turned_off = harness.create_project("ci-off", false).await;

    for project in [&kept_on, &turned_off] {
        let lines = harness.session_run_env(project, "codex").await;
        assert!(
            !lines.is_empty() && lines.iter().all(|line| line == "owner-value"),
            "the owner's CI value must reach the run unchanged: {lines:?}"
        );
    }

    harness.shutdown().await;
}

#[tokio::test]
async fn project_agent_ci_env_change_waits_for_the_next_run() {
    let harness = Harness::start("running", None).await;
    let project = harness.create_project("ci-running", true).await;

    let session = harness
        .start_session(&project, "codex", "HOLDPROBE first run")
        .await;
    harness.wait_for_line("held-start:true").await;
    harness.set_ci_env(&project.0, false).await;
    fs::write(&harness.release, "go").expect("release the running turn");
    harness.wait_for_line("held-end:true").await;
    harness.wait_session_replies_past(&session, 0).await;
    harness.wait_idle(&session).await;

    harness.clear_log();
    let before = harness.session_replies(&session).await;
    let (status, body) = harness
        .call(
            Method::POST,
            &format!("/api/sessions/{session}/messages"),
            Some(json!({ "text": "second run" })),
        )
        .await;
    assert!(status.is_success(), "{body}");
    harness.wait_session_replies_past(&session, before).await;
    harness.wait_idle(&session).await;
    assert_ci_absent(&harness.lines(), "the run after turning it off");

    harness.shutdown().await;
}

#[tokio::test]
async fn project_agent_ci_env_follows_the_bot_and_room_member_project() {
    let harness = Harness::start("bot-room", None).await;
    let kept_on = harness.create_project("ci-on", true).await;
    let turned_off = harness.create_project("ci-off", false).await;
    harness.allow_bot_model();
    harness.create_bot("bot-ci-off", &turned_off.0).await;
    harness.create_bot("bot-ci-on", &kept_on.0).await;

    let lines = harness.bot_run_env("bot-ci-off").await;
    assert_ci_absent(&lines, "bot of the off project");
    let lines = harness.bot_run_env("bot-ci-on").await;
    assert_ci_added(&lines, "bot of the on project");

    let (status, room) = harness
        .call(
            Method::POST,
            "/api/rooms",
            Some(json!({
                "roomId": "room-ci",
                "name": "ci room",
                "mode": "pipeline",
                "memberBotIds": ["bot-ci-off", "bot-ci-on"],
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{room}");

    let lines = harness.room_run_env("room-ci", "bot-ci-off").await;
    assert_ci_absent(&lines, "room member of the off project");
    let lines = harness.room_run_env("room-ci", "bot-ci-on").await;
    assert_ci_added(&lines, "room member of the on project");

    harness.shutdown().await;
}
