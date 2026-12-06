#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use af_desk_db::DeskDb;
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "account-failover-session-e2e-token-012345";
const TIMEOUT: Duration = Duration::from_secs(15);

struct ChildFixture {
    child: Child,
    port: u16,
    root: PathBuf,
}

impl Drop for ChildFixture {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn write_exec(path: &Path, body: &str) {
    fs::write(path, body).unwrap();
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).unwrap();
}

fn snapshot_tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(cur) = stack.pop() {
        for e in fs::read_dir(&cur).into_iter().flatten().flatten() {
            let p = e.path();
            if p.is_dir() {
                stack.push(p);
            } else if let Ok(rel) = p.strip_prefix(root) {
                out.insert(rel.to_string_lossy().into(), fs::read(&p).unwrap());
            }
        }
    }
    out
}

impl ChildFixture {
    fn sub(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    async fn start(tag: &str, extra_env: &[(&str, &str)]) -> Self {
        let root = std::env::temp_dir().join(format!("af-sess-fo-{tag}-{}", uuid::Uuid::new_v4()));
        for d in ["bin", "home", "lock", "data", "proj", "cli-logs"] {
            fs::create_dir_all(root.join(d)).expect("mkdir");
        }
        let token_path = root.join("token.txt");
        fs::write(&token_path, format!("{TEST_TOKEN}\n")).expect("token");
        fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod");
        let stderr = fs::File::create(root.join("server.stderr")).expect("stderr");
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_af-desk-server"));
        cmd.env(
            "AFDESK_MIGRATIONS_DIR",
            af_desk_db::test_support::migrations_dir(),
        )
        .env("HOME", root.join("home"))
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin", root.join("bin").display()),
        )
        .env_remove("AFDESK_TEST_PROVIDER_BIN")
        .env_remove("AFDESK_B_OFF");
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        let mut child = cmd
            .args(["--host", "127.0.0.1", "--port", "0"])
            .args(["--token-file", token_path.to_str().unwrap()])
            .args(["--lock-home", root.join("lock").to_str().unwrap()])
            .args(["--data-dir", root.join("data").to_str().unwrap()])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::from(stderr))
            .spawn()
            .expect("spawn");
        let mut reader = BufReader::new(child.stdout.take().expect("stdout"));
        let mut line = String::new();
        assert!(reader.read_line(&mut line).expect("ready") > 0);
        let v: Value = serde_json::from_str(line.trim()).unwrap();
        let port = v["port"].as_u64().unwrap() as u16;
        std::thread::spawn(move || {
            let _ = std::io::Read::read_to_end(&mut reader, &mut Vec::new());
        });
        let fx = Self { child, port, root };
        let deadline = tokio::time::Instant::now() + TIMEOUT;
        while tokio::time::Instant::now() < deadline {
            if fx
                .try_api(Method::GET, "/api/health", None)
                .await
                .is_some_and(|(s, _)| s == StatusCode::OK)
            {
                return fx;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        panic!("server did not become healthy");
    }

    async fn try_api(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Option<(StatusCode, Value)> {
        let stream = TcpStream::connect(("127.0.0.1", self.port)).await.ok()?;
        let (mut tx, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .ok()?;
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let bytes = body
            .map(|v| serde_json::to_vec(&v).unwrap())
            .unwrap_or_default();
        let mut req = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{}", self.port))
            .header("authorization", format!("Bearer {TEST_TOKEN}"));
        if !bytes.is_empty() {
            req = req.header("content-type", "application/json");
        }
        let resp = tx
            .send_request(req.body(Full::new(Bytes::from(bytes))).unwrap())
            .await
            .ok()?;
        let st = resp.status();
        let raw = resp.into_body().collect().await.ok()?.to_bytes();
        Some((st, serde_json::from_slice(&raw).unwrap_or(Value::Null)))
    }

    async fn api(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        self.try_api(method, path, body).await.expect("http")
    }

    async fn patch_settings(&self, patch: Value) -> Value {
        let (st, body) = self.api(Method::PATCH, "/api/settings", Some(patch)).await;
        assert_eq!(st, StatusCode::OK, "{body}");
        body
    }

    async fn create_account(&self, id: &str, kind: &str, label: &str, seed_sentinels: bool) {
        let pdir = self.sub("data").join("profiles").join(id);
        fs::create_dir_all(&pdir).expect("profile dir");
        if seed_sentinels {
            fs::write(
                pdir.join("credentials.json"),
                r#"{"token":"SENTINEL_OAUTH_SECRET_999"}"#,
            )
            .unwrap();
            fs::write(
                pdir.join("transcript.jsonl"),
                "{\"role\":\"user\",\"text\":\"local-cli\"}\n",
            )
            .unwrap();
        }
        let body = json!({
            "id": id, "providerKind": kind, "label": label, "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir", "profileDir": format!("profiles/{id}")
        });
        let (st, out) = self
            .api(Method::POST, "/api/provider-accounts", Some(body))
            .await;
        assert_eq!(st, StatusCode::CREATED, "{out}");
    }

    async fn create_project(&self) -> String {
        let (st, out) = self
            .api(
                Method::POST,
                "/api/projects",
                Some(json!({
                    "name": "Session Failover Proj",
                    "path": self.sub("proj").display().to_string()
                })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{out}");
        out["project"]["id"].as_str().unwrap().to_string()
    }

    async fn create_session(&self, project_id: &str, provider: &str, account_id: &str) -> String {
        let (st, out) = self
            .api(
                Method::POST,
                "/api/sessions",
                Some(json!({
                    "projectId": project_id,
                    "role": "agent",
                    "provider": provider,
                    "accountId": account_id,
                    "purpose": "account failover e2e"
                })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{out}");
        out["sessionId"].as_str().unwrap().to_string()
    }

    async fn send_session_and_wait(&self, sid: &str, text: &str) -> Value {
        let (_, before) = self
            .api(Method::GET, &format!("/api/sessions/{sid}"), None)
            .await;
        let prev_turns = before["turns"].as_array().map_or(0, Vec::len);
        let (st, out) = self
            .api(
                Method::POST,
                &format!("/api/sessions/{sid}/messages"),
                Some(json!({ "text": text })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{out}");
        self.wait_session_idle_after(sid, prev_turns + 1).await
    }

    async fn wait_session_idle_after(&self, sid: &str, min_turns: usize) -> Value {
        tokio::time::timeout(TIMEOUT, async {
            loop {
                let (st, detail) = self
                    .api(Method::GET, &format!("/api/sessions/{sid}"), None)
                    .await;
                assert_eq!(st, StatusCode::OK, "{detail}");
                let status = detail["session"]["status"].as_str().unwrap_or("");
                let turns = detail["turns"].as_array().map_or(0, Vec::len);
                if turns >= min_turns && status != "running" {
                    return detail;
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .expect("session turn terminal")
    }

    fn log_hits(&self, name: &str) -> usize {
        fs::read_to_string(self.sub("cli-logs").join(name)).map_or(0, |s| s.lines().count())
    }

    fn hits(&self, names: &[&str]) -> Vec<usize> {
        names.iter().map(|n| self.log_hits(n)).collect()
    }

    fn events(&self) -> Vec<af_desk_db::EventRecord> {
        DeskDb::open(&self.sub("data").join("agentflow.db"), None)
            .expect("db")
            .list_events_after(0, 500)
            .expect("events")
    }

    fn install_fake_clis(&self, all_lim: &Path, auth: &Path) {
        let logs = self.sub("cli-logs");
        let (l, lim, a) = (logs.display(), all_lim.display(), auth.display());
        let bin = self.sub("bin");
        write_exec(
            &bin.join("claude"),
            &format!(
                "#!/bin/sh\nset -eu\nid=$(basename \"${{CLAUDE_CONFIG_DIR:-default}}\")\nprintf '%s\\n' \"$id\" >> \"{l}/claude-$id.log\"\nprintf '%s' \"$*\" | tr '\\n' ' ' >> \"{l}/claude-$id.args.log\"\nprintf '\\n' >> \"{l}/claude-$id.args.log\"\nif [ -f \"{a}\" ] && [ \"$id\" = \"acc-c1\" ]; then echo \"HTTP 401 Unauthorized login_required\" >&2; exit 1; fi\nif [ \"$id\" = \"acc-c1\" ] || [ -f \"{lim}\" ]; then printf '%s\\n' '{{\"type\":\"result\",\"is_error\":true,\"result\":\"You'\\''ve hit your limit · resets 2099-01-01T00:00:00Z\"}}'; exit 0; fi\nprintf '{{\"type\":\"result\",\"result\":\"claude-%s-ok\",\"session_id\":\"s-%s\"}}\\n' \"$id\" \"$id\"\n"
            ),
        );
        write_exec(
            &bin.join("codex"),
            &format!(
                "#!/bin/sh\nset -eu\nid=$(basename \"${{CODEX_HOME:-default}}\")\nprintf '%s\\n' \"$id\" >> \"{l}/codex-$id.log\"\nif [ \"$id\" = \"acc-x1\" ] || [ -f \"{lim}\" ]; then echo \"HTTP 429 Too Many Requests · resets 2099-01-01T00:00:00Z\" >&2; exit 1; fi\nprintf '%s\\n' '{{\"type\":\"thread.started\",\"thread_id\":\"t-%s\"}}'\nprintf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"m1\",\"type\":\"agent_message\",\"text\":\"codex-%s-ok\"}}}}\\n' \"$id\"\n"
            ),
        );
        let agy_body = concat!(
            "#!/bin/sh\nset -eu\nid=$(basename \"${AGY_HOME:-default}\")\n",
            "printf '%s\\n' \"$id\" >> \"__LOGS__/agy-$id.log\"\n",
            "while IFS= read -r line; do\n",
            "  rid=$(printf '%s' \"$line\" | sed -n 's/^{\"jsonrpc\":\"2.0\",\"id\":\\([0-9]*\\),.*/\\1/p')\n",
            "  case \"$line\" in\n",
            "    *'\"method\":\"initialize\"'*) printf '{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{\"protocolVersion\":1}}\\n' \"$rid\" ;;\n",
            "    *'\"method\":\"session/new\"'*) printf '{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{\"sessionId\":\"agy-s\",\"modes\":{\"availableModes\":[{\"id\":\"default\"},{\"id\":\"plan\"}]},\"configOptions\":[]}}\\n' \"$rid\" ;;\n",
            "    *'\"method\":\"session/set_mode\"'*) printf '{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{\"modeId\":\"plan\"}}\\n' \"$rid\" ;;\n",
            "    *'\"method\":\"session/prompt\"'*) if [ \"$id\" = \"acc-a1\" ] || [ -f \"__LIM__\" ]; then printf '{\"jsonrpc\":\"2.0\",\"id\":%s,\"error\":{\"code\":-32000,\"message\":\"RESOURCE_EXHAUSTED: You'\\''ve hit your limit · resets 2099-01-01T00:00:00Z\"}}\\n' \"$rid\"; else printf '{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{\"sessionId\":\"agy-s\",\"update\":{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{\"type\":\"text\",\"text\":\"agy-%s-ok\"}}}}\\n' \"$id\"; printf '{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{\"stopReason\":\"end_turn\"}}\\n' \"$rid\"; fi ;;\n",
            "    *'\"method\":\"session/close\"'*) printf '{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{}}\\n' \"$rid\"; exit 0 ;;\n",
            "  esac\ndone\n"
        )
        .replace("__LOGS__", &l.to_string())
        .replace("__LIM__", &lim.to_string());
        write_exec(&bin.join("agy"), &agy_body);
    }
}

#[tokio::test]
async fn session_opt_in_off_blocks_same_provider_backups_and_recommends_modal_target() {
    let fx = ChildFixture::start("sess-off", &[]).await;
    let (all_lim, auth) = (fx.sub("all-lim"), fx.sub("auth-err"));
    fx.install_fake_clis(&all_lim, &auth);
    for (id, kind, label) in [
        ("acc-c1", "claude", "claude-1"),
        ("acc-c2", "claude", "claude-2"),
        ("acc-x1", "codex", "codex-1"),
        ("acc-x2", "codex", "codex-2"),
        ("acc-a1", "agy", "agy-1"),
        ("acc-a2", "agy", "agy-2"),
    ] {
        fx.create_account(id, kind, label, false).await;
    }
    let pid = fx.create_project().await;

    for (prov, acc1, acc2, log1, log2, expected_label) in [
        (
            "claude",
            "acc-c1",
            "acc-c2",
            "claude-acc-c1.log",
            "claude-acc-c2.log",
            "claude-2",
        ),
        (
            "codex",
            "acc-x1",
            "acc-x2",
            "codex-acc-x1.log",
            "codex-acc-x2.log",
            "codex-2",
        ),
        (
            "agy",
            "acc-a1",
            "acc-a2",
            "agy-acc-a1.log",
            "agy-acc-a2.log",
            "agy-2",
        ),
    ] {
        let sid = fx.create_session(&pid, prov, acc1).await;
        let detail = fx.send_session_and_wait(&sid, "hit limit").await;
        assert_eq!(
            detail["turns"].as_array().unwrap().last().unwrap()["status"],
            "failed",
            "{detail}"
        );
        assert_eq!(detail["session"]["accountId"], acc1);
        assert_eq!(fx.hits(&[log1, log2]), vec![1, 0]);
        assert!(fx.events().iter().any(|ev| {
            ev.event_type == "provider.limit_reached"
                && ev.session_id.as_deref() == Some(sid.as_str())
                && ev.payload["accountId"] == acc1
                && ev.payload["allBackupsLimited"] == false
                && ev.payload["recommendedBackupAccountId"] == acc2
                && ev.payload["recommendedBackupAccountLabel"] == expected_label
        }));
    }
}

#[tokio::test]
async fn session_opt_in_on_switches_reseeds_emits_failover_and_keeps_cli_files_isolated() {
    let fx = ChildFixture::start("sess-on", &[]).await;
    let (all_lim, auth) = (fx.sub("all-lim"), fx.sub("auth-err"));
    let logs = fx.sub("cli-logs");
    let bin = fx.sub("bin");
    fx.install_fake_clis(&all_lim, &auth);
    let l = logs.display();
    let fail_once = fx.sub("c1-limit-now");
    let fl = fail_once.display();
    write_exec(
        &bin.join("claude"),
        &format!(
            "#!/bin/sh\nset -eu\nid=$(basename \"${{CLAUDE_CONFIG_DIR:-default}}\")\nprintf '%s\\n' \"$id\" >> \"{l}/claude-$id.log\"\nprintf '%s' \"$*\" | tr '\\n' ' ' >> \"{l}/claude-$id.args.log\"\nprintf '\\n' >> \"{l}/claude-$id.args.log\"\nif [ \"$id\" = \"acc-c1\" ] && [ -f \"{fl}\" ]; then printf '%s\\n' '{{\"type\":\"result\",\"is_error\":true,\"result\":\"You'\\''ve hit your limit · resets 2099-01-01T00:00:00Z\"}}'; exit 0; fi\nprintf '{{\"type\":\"result\",\"result\":\"claude-%s-ok\",\"session_id\":\"s-%s\"}}\\n' \"$id\" \"$id\"\n"
        ),
    );

    fx.create_account("acc-c1", "claude", "claude-1", true)
        .await;
    fx.create_account("acc-c2", "claude", "claude-2", true)
        .await;
    let c1_before = snapshot_tree(&fx.sub("data").join("profiles").join("acc-c1"));
    let c2_before = snapshot_tree(&fx.sub("data").join("profiles").join("acc-c2"));

    let pid = fx.create_project().await;
    let sid = fx.create_session(&pid, "claude", "acc-c1").await;
    let t1 = fx
        .send_session_and_wait(&sid, "remember alpha-secret")
        .await;
    assert_eq!(t1["session"]["status"], "idle", "{t1}");
    assert_eq!(t1["session"]["resumeToken"], "s-acc-c1");

    fx.patch_settings(json!({
        "providers": {
            "accountFailover": {
                "claude": { "autoSwitchOnLimit": true, "backupAccountIds": ["acc-c2"] }
            }
        }
    }))
    .await;
    fs::write(&fail_once, b"1").unwrap();

    let t2 = fx.send_session_and_wait(&sid, "continue task").await;
    assert_eq!(t2["session"]["status"], "idle", "{t2}");
    assert_eq!(t2["session"]["accountId"], "acc-c2");
    assert_eq!(t2["session"]["resumeToken"], "s-acc-c2");
    assert_eq!(
        fx.hits(&["claude-acc-c1.log", "claude-acc-c2.log"]),
        vec![2, 1]
    );

    let c2_args = fs::read_to_string(logs.join("claude-acc-c2.args.log")).unwrap();
    assert!(!c2_args.contains("--resume"), "{c2_args}");
    assert!(c2_args.contains("remember alpha-secret"), "{c2_args}");
    assert!(c2_args.contains("claude-acc-c1-ok"), "{c2_args}");

    let t3 = fx.send_session_and_wait(&sid, "follow up").await;
    assert_eq!(t3["session"]["status"], "idle", "{t3}");
    assert_eq!(
        fx.hits(&["claude-acc-c1.log", "claude-acc-c2.log"]),
        vec![2, 2]
    );
    let c2_args_after = fs::read_to_string(logs.join("claude-acc-c2.args.log")).unwrap();
    let second_line = c2_args_after.lines().nth(1).unwrap();
    assert!(second_line.contains("--resume s-acc-c2"), "{second_line}");
    assert!(
        !second_line.contains("remember alpha-secret"),
        "{second_line}"
    );
    assert!(!second_line.contains("claude-acc-c1-ok"), "{second_line}");

    assert!(fx.events().iter().any(|ev| {
        ev.event_type == "provider.failover"
            && ev.session_id.as_deref() == Some(sid.as_str())
            && ev.payload["scope"] == "session"
            && ev.payload["reason"] == "usage_limit_reached"
            && ev.payload["from"]["accountId"] == "acc-c1"
            && ev.payload["to"]["accountId"] == "acc-c2"
            && ev.payload["title"] == "사용 한도로 백업 계정으로 자동 전환했습니다"
    }));
    assert_eq!(
        snapshot_tree(&fx.sub("data").join("profiles").join("acc-c1")),
        c1_before
    );
    assert_eq!(
        snapshot_tree(&fx.sub("data").join("profiles").join("acc-c2")),
        c2_before
    );
}

#[tokio::test]
async fn session_all_backups_limited_stops_once_per_account_and_auth_or_class_b_never_rotates() {
    let fx = ChildFixture::start("sess-exhaust", &[]).await;
    let (all_lim, auth) = (fx.sub("all-lim"), fx.sub("auth-err"));
    fx.install_fake_clis(&all_lim, &auth);
    for (id, label) in [
        ("acc-c1", "claude-1"),
        ("acc-c2", "claude-2"),
        ("acc-c3", "claude-3"),
    ] {
        fx.create_account(id, "claude", label, false).await;
    }
    fx.patch_settings(json!({
        "providers": {
            "accountFailover": {
                "claude": { "autoSwitchOnLimit": true, "backupAccountIds": ["acc-c2", "acc-c3"] }
            }
        }
    }))
    .await;
    let pid = fx.create_project().await;

    fs::write(&auth, b"1").unwrap();
    let sid_auth = fx.create_session(&pid, "claude", "acc-c1").await;
    let res_auth = fx.send_session_and_wait(&sid_auth, "auth err").await;
    assert_eq!(
        res_auth["turns"].as_array().unwrap().last().unwrap()["status"],
        "failed",
        "{res_auth}"
    );
    assert_eq!(
        fx.hits(&[
            "claude-acc-c1.log",
            "claude-acc-c2.log",
            "claude-acc-c3.log"
        ]),
        vec![1, 0, 0]
    );
    fs::remove_file(&auth).unwrap();

    fs::write(&all_lim, b"1").unwrap();
    let sid_ex = fx.create_session(&pid, "claude", "acc-c1").await;
    let res_ex = fx.send_session_and_wait(&sid_ex, "exhaust all").await;
    assert_eq!(
        res_ex["turns"].as_array().unwrap().last().unwrap()["status"],
        "failed",
        "{res_ex}"
    );
    assert_eq!(
        fx.hits(&[
            "claude-acc-c1.log",
            "claude-acc-c2.log",
            "claude-acc-c3.log"
        ]),
        vec![2, 1, 1]
    );
    assert!(fx.events().iter().any(|ev| {
        ev.event_type == "provider.limit_reached"
            && ev.session_id.as_deref() == Some(sid_ex.as_str())
            && ev.payload["allBackupsLimited"] == true
            && ev.payload["attemptedAccountIds"] == json!(["acc-c1", "acc-c2", "acc-c3"])
            && ev.payload["message"]
                .as_str()
                .is_some_and(|m| m.contains("claude에 설정한 백업 계정이 모두 사용 한도에 도달해"))
    }));
}

#[tokio::test]
async fn session_class_b_kill_switch_disables_auto_rotation() {
    let fx = ChildFixture::start("sess-boff", &[("AFDESK_B_OFF", "1")]).await;
    let (all_lim, auth) = (fx.sub("all-lim"), fx.sub("auth-err"));
    fx.install_fake_clis(&all_lim, &auth);
    fx.create_account("acc-c1", "claude", "claude-1", false)
        .await;
    fx.create_account("acc-c2", "claude", "claude-2", false)
        .await;
    fx.patch_settings(json!({
        "providers": {
            "accountFailover": {
                "claude": { "autoSwitchOnLimit": true, "backupAccountIds": ["acc-c2"] }
            }
        }
    }))
    .await;
    let pid = fx.create_project().await;
    let sid = fx.create_session(&pid, "claude", "acc-c1").await;
    let res = fx.send_session_and_wait(&sid, "kill switch").await;
    assert_eq!(
        res["turns"].as_array().unwrap().last().unwrap()["status"],
        "failed",
        "{res}"
    );
    assert_eq!(
        fx.hits(&["claude-acc-c1.log", "claude-acc-c2.log"]),
        vec![1, 0]
    );
    assert!(fx.events().iter().any(|ev| {
        ev.event_type == "provider.limit_reached"
            && ev.session_id.as_deref() == Some(sid.as_str())
            && ev.payload["allBackupsLimited"] == false
    }));

    let (untargeted_boff_st, untargeted_boff_body) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{sid}/switch-account"),
            Some(json!({})),
        )
        .await;
    assert_eq!(
        untargeted_boff_st,
        StatusCode::CONFLICT,
        "{untargeted_boff_body}"
    );
    assert_eq!(
        untargeted_boff_body["error"]["code"],
        "no_backup_account_available"
    );
}

#[tokio::test]
async fn session_manual_switch_account_validates_enables_dont_ask_again_and_retries_prompt() {
    let fx = ChildFixture::start("sess-manual", &[]).await;
    let (all_lim, auth) = (fx.sub("all-lim"), fx.sub("auth-err"));
    fx.install_fake_clis(&all_lim, &auth);
    fx.create_account("acc-c1", "claude", "claude-1", false)
        .await;
    fx.create_account("acc-c2", "claude", "claude-2", false)
        .await;
    fx.create_account("acc-c3", "claude", "claude-3", false)
        .await;
    fx.create_account("acc-x1", "codex", "codex-1", false).await;
    fs::write(
        fx.sub("data").join("secrets.json"),
        r#"{"claude_api_key":"sk-ant-test"}"#,
    )
    .unwrap();
    let (st_api, body_api) = fx
        .api(
            Method::POST,
            "/api/provider-accounts",
            Some(json!({
                "id": "acc-key",
                "providerKind": "claude",
                "label": "claude-api",
                "authMode": "api_key",
                "vaultSecretRef": "vault:claude_api_key"
            })),
        )
        .await;
    assert_eq!(st_api, StatusCode::CREATED, "{body_api}");
    let pid = fx.create_project().await;
    let sid = fx.create_session(&pid, "claude", "acc-c1").await;

    let (bad_st, bad_body) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{sid}/switch-account"),
            Some(json!({ "accountId": "acc-x1" })),
        )
        .await;
    assert_eq!(bad_st, StatusCode::BAD_REQUEST, "{bad_body}");
    assert_eq!(bad_body["error"]["code"], "invalid_account_id");

    let (api_key_st, api_key_body) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{sid}/switch-account"),
            Some(json!({ "accountId": "acc-key" })),
        )
        .await;
    assert_eq!(api_key_st, StatusCode::BAD_REQUEST, "{api_key_body}");
    assert_eq!(api_key_body["error"]["code"], "invalid_account_id");

    let (untargeted_off_st, untargeted_off_body) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{sid}/switch-account"),
            Some(json!({})),
        )
        .await;
    assert_eq!(
        untargeted_off_st,
        StatusCode::CONFLICT,
        "{untargeted_off_body}"
    );
    assert_eq!(
        untargeted_off_body["error"]["code"],
        "no_backup_account_available"
    );

    let (bad_effort_st, bad_effort_body) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{sid}/switch-account"),
            Some(json!({
                "accountId": "acc-c2",
                "autoSwitchOnLimit": true,
                "effort": "bogus-effort"
            })),
        )
        .await;
    assert_eq!(bad_effort_st, StatusCode::BAD_REQUEST, "{bad_effort_body}");
    assert_eq!(bad_effort_body["error"]["code"], "invalid_effort");
    assert!(!fx.sub("data").join("settings.json").exists());

    let (bad_model_st, bad_model_body) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{sid}/switch-account"),
            Some(json!({ "accountId": "acc-c2", "model": 123 })),
        )
        .await;
    assert_eq!(bad_model_st, StatusCode::BAD_REQUEST, "{bad_model_body}");
    assert_eq!(bad_model_body["error"]["code"], "invalid_model");

    let (empty_st, empty_body) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{sid}/switch-account"),
            Some(json!({ "accountId": "" })),
        )
        .await;
    assert_eq!(empty_st, StatusCode::BAD_REQUEST, "{empty_body}");
    assert_eq!(empty_body["error"]["code"], "invalid_account_id");

    let (bad_bool_st, bad_bool_body) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{sid}/switch-account"),
            Some(json!({ "accountId": "acc-c2", "autoSwitchOnLimit": "yes" })),
        )
        .await;
    assert_eq!(bad_bool_st, StatusCode::BAD_REQUEST, "{bad_bool_body}");
    assert_eq!(bad_bool_body["error"]["code"], "invalid_settings_patch");

    let (bad_prompt_st, bad_prompt_body) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{sid}/switch-account"),
            Some(json!({ "accountId": "acc-c2", "retryPrompt": 123 })),
        )
        .await;
    assert_eq!(bad_prompt_st, StatusCode::BAD_REQUEST, "{bad_prompt_body}");
    assert_eq!(bad_prompt_body["error"]["code"], "invalid_request");

    let failed = fx.send_session_and_wait(&sid, "needs manual switch").await;
    assert_eq!(
        failed["turns"].as_array().unwrap().last().unwrap()["status"],
        "failed",
        "{failed}"
    );

    let (sw_st, sw_body) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{sid}/switch-account"),
            Some(json!({
                "accountId": "acc-c2",
                "autoSwitchOnLimit": true,
                "retryPrompt": "continue manually"
            })),
        )
        .await;
    assert_eq!(sw_st, StatusCode::OK, "{sw_body}");
    assert_eq!(sw_body["switchedFromAccountId"], "acc-c1");
    assert_eq!(sw_body["accountId"], "acc-c2");
    assert_eq!(sw_body["autoSwitchOnLimit"], true);

    let after = fx.wait_session_idle_after(&sid, 2).await;
    assert_eq!(after["session"]["status"], "idle", "{after}");
    assert_eq!(after["session"]["accountId"], "acc-c2");
    assert_eq!(
        fx.hits(&["claude-acc-c1.log", "claude-acc-c2.log"]),
        vec![1, 1]
    );

    let (_, settings) = fx.api(Method::GET, "/api/settings", None).await;
    assert_eq!(
        settings["providers"]["accountFailover"]["claude"]["autoSwitchOnLimit"],
        true
    );
    assert_eq!(
        settings["providers"]["accountFailover"]["claude"]["backupAccountIds"],
        json!([])
    );

    let (backups_only_st, backups_only_body) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{sid}/switch-account"),
            Some(json!({
                "accountId": "acc-c1",
                "backupAccountIds": ["acc-c1", "acc-c2"]
            })),
        )
        .await;
    assert_eq!(backups_only_st, StatusCode::OK, "{backups_only_body}");
    assert_eq!(backups_only_body["autoSwitchOnLimit"], true);
    let (_, settings2) = fx.api(Method::GET, "/api/settings", None).await;
    assert_eq!(
        settings2["providers"]["accountFailover"]["claude"]["backupAccountIds"],
        json!(["acc-c1", "acc-c2"])
    );

    let (outside_st, outside_body) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{sid}/switch-account"),
            Some(json!({ "accountId": "acc-c3" })),
        )
        .await;
    assert_eq!(outside_st, StatusCode::BAD_REQUEST, "{outside_body}");
    assert_eq!(outside_body["error"]["code"], "invalid_account_id");
}

#[tokio::test]
async fn session_switch_account_rejects_active_turn_and_backup_cancel_preserves_files_and_usage() {
    let fx = ChildFixture::start("sess-cancel", &[]).await;
    let logs = fx.sub("cli-logs");
    let bin = fx.sub("bin");
    let backup_started = fx.sub("backup-started");
    let release_backup = fx.sub("release-backup");
    let l = logs.display();
    let bs = backup_started.display();
    let rb = release_backup.display();
    let proj_file = fx.sub("proj").join("backup-edit.txt");
    let pf = proj_file.display();
    write_exec(
        &bin.join("claude"),
        &format!(
            "#!/bin/sh\nset -eu\nid=$(basename \"${{CLAUDE_CONFIG_DIR:-default}}\")\nprintf '%s\\n' \"$id\" >> \"{l}/claude-$id.log\"\nif [ \"$id\" = \"acc-c1\" ]; then\n  printf '%s\\n' '{{\"type\":\"result\",\"is_error\":true,\"result\":\"You'\\''ve hit your limit · resets 2099-01-01T00:00:00Z\"}}'\n  exit 0\nfi\nprintf '%s\\n' '{{\"type\":\"assistant\",\"parent_tool_use_id\":null,\"usage\":{{\"input_tokens\":12,\"output_tokens\":7}},\"message\":{{\"id\":\"msg_1\",\"model\":\"claude-sonnet-5-5\",\"usage\":{{\"input_tokens\":12,\"output_tokens\":7}},\"content\":[{{\"type\":\"tool_use\",\"id\":\"w1\",\"name\":\"Edit\",\"input\":{{\"file_path\":\"{pf}\"}}}}]}}}}'\nprintf 'hello' > \"{pf}\"\nprintf '%s\\n' '{{\"type\":\"user\",\"message\":{{\"content\":[{{\"type\":\"tool_result\",\"tool_use_id\":\"w1\"}}]}}}}'\ntouch \"{bs}\"\ni=0\nwhile [ ! -f \"{rb}\" ] && [ \"$i\" -lt 100 ]; do\n  sleep 0.05\n  i=$((i+1))\ndone\n"
        ),
    );
    fx.create_account("acc-c1", "claude", "claude-1", false)
        .await;
    fx.create_account("acc-c2", "claude", "claude-2", false)
        .await;
    fx.patch_settings(json!({
        "providers": {
            "accountFailover": {
                "claude": { "autoSwitchOnLimit": true, "backupAccountIds": ["acc-c2"] }
            }
        }
    }))
    .await;
    let pid = fx.create_project().await;
    let sid = fx.create_session(&pid, "claude", "acc-c1").await;

    let (send_st, send_body) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "start failover" })),
        )
        .await;
    assert_eq!(send_st, StatusCode::OK, "{send_body}");

    tokio::time::timeout(TIMEOUT, async {
        while !backup_started.exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("backup attempt started");
    tokio::time::sleep(Duration::from_millis(100)).await;

    let (busy_st, busy_body) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{sid}/switch-account"),
            Some(json!({ "accountId": "acc-c1" })),
        )
        .await;
    assert_eq!(busy_st, StatusCode::CONFLICT, "{busy_body}");
    assert_eq!(busy_body["error"]["code"], "turn_running");

    let (stop_st, stop_body) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{sid}/interrupt"),
            Some(json!({})),
        )
        .await;
    assert_eq!(stop_st, StatusCode::OK, "{stop_body}");
    fs::write(&release_backup, b"1").unwrap();

    let after_cancel = tokio::time::timeout(TIMEOUT, async {
        loop {
            let detail = fx.wait_session_idle_after(&sid, 1).await;
            let has_cancelled_files = detail["items"].as_array().is_some_and(|items| {
                items.iter().any(|it| {
                    it["item"]["kind"] == "assistant_message"
                        && it["item"]["status"] == "cancelled"
                        && it["item"]["fileEvidence"]["files"]
                            .as_array()
                            .is_some_and(|arr| !arr.is_empty())
                })
            });
            if has_cancelled_files {
                return detail;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("cancelled backup fileEvidence persisted");
    assert_eq!(after_cancel["session"]["status"], "idle");
    let db = DeskDb::open(&fx.sub("data").join("agentflow.db"), None).expect("db");
    let backup_usage_hits = tokio::time::timeout(TIMEOUT, async {
        loop {
            let hits: i64 = db
                .with_conn(|conn| {
                    Ok(conn.query_row(
                        "SELECT COUNT(*) FROM usage_ledger WHERE session_id = ?1 AND account_id = 'acc-c2' AND input_tokens = 12 AND output_tokens = 7",
                        [&sid],
                        |r| r.get(0),
                    )?)
                })
                .expect("usage_ledger query");
            if hits == 1 {
                return hits;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("backup usage persisted");
    assert_eq!(backup_usage_hits, 1);

    let (ok_sw_st, ok_sw_body) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{sid}/switch-account"),
            Some(json!({ "accountId": "acc-c2" })),
        )
        .await;
    assert_eq!(ok_sw_st, StatusCode::OK, "{ok_sw_body}");
}
