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

const TEST_TOKEN: &str = "account-failover-bot-e2e-token-0123456789";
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

fn last_content(chat: &Value) -> &str {
    chat["messages"]
        .as_array()
        .and_then(|m| m.last())
        .and_then(|m| m["content"].as_str())
        .unwrap_or("")
}

impl ChildFixture {
    fn sub(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    async fn start(tag: &str, extra_env: &[(&str, &str)]) -> Self {
        let root = std::env::temp_dir().join(format!("af-failover-{tag}-{}", uuid::Uuid::new_v4()));
        for d in ["bin", "home", "lock", "data", "cli-logs"] {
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

    async fn create_bot(&self, bot_id: &str, harness: &str, account_id: &str) {
        let write_mode = if harness == "agy" {
            "workspace_write"
        } else {
            "read_only"
        };
        let body = json!({
            "botId": bot_id, "slug": bot_id, "displayName": bot_id,
            "agentHarness": harness, "accountId": account_id,
            "writeMode": write_mode,
            "subagentConfig": {"mode":"auto","maxConcurrency":2,"failoverOnLimit":true,"subAgents":[]}
        });
        let (st, bot) = self.api(Method::POST, "/api/bots", Some(body)).await;
        assert_eq!(st, StatusCode::CREATED, "{bot}");
    }

    async fn send_bot(&self, bot_id: &str, prompt: &str, min_msgs: usize) -> Value {
        let (st, out) = self
            .api(
                Method::POST,
                &format!("/api/bots/{bot_id}/messages"),
                Some(json!({"content":prompt})),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{out}");
        tokio::time::timeout(TIMEOUT, async {
            loop {
                let (st, chat) = self
                    .api(Method::GET, &format!("/api/bots/{bot_id}/messages"), None)
                    .await;
                assert_eq!(st, StatusCode::OK);
                if let Some(msgs) = chat["messages"].as_array()
                    && msgs.len() >= min_msgs
                    && let Some(last) = msgs.last()
                    && last["role"] == "assistant"
                {
                    let c = last["content"].as_str().unwrap_or("");
                    if c != "생각 중…"
                        && !c.contains("실행 중…")
                        && c != "1단계 심화 프롬프트 재작성 중…"
                    {
                        return chat;
                    }
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .expect("bot turn terminal")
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
                "#!/bin/sh\nset -eu\nid=$(basename \"${{CLAUDE_CONFIG_DIR:-default}}\")\nprintf '%s\\n' \"$id\" >> \"{l}/claude-$id.log\"\nif [ -f \"{a}\" ] && [ \"$id\" = \"acc-c3\" ]; then echo \"HTTP 401 Unauthorized login_required\" >&2; exit 1; fi\nif [ \"$id\" = \"acc-c1\" ] || [ -f \"{lim}\" ]; then printf '%s\\n' '{{\"type\":\"result\",\"is_error\":true,\"result\":\"You'\\''ve hit your limit · resets 2099-01-01T00:00:00Z\"}}'; exit 0; fi\nprintf '{{\"type\":\"result\",\"result\":\"claude-%s-ok\",\"session_id\":\"s-%s\"}}\\n' \"$id\" \"$id\"\n"
            ),
        );
        write_exec(
            &bin.join("codex"),
            &format!(
                "#!/bin/sh\nset -eu\nid=$(basename \"${{CODEX_HOME:-default}}\")\nprintf '%s\\n' \"$id\" >> \"{l}/codex-$id.log\"\nif [ \"$id\" = \"acc-x1\" ] || [ -f \"{lim}\" ]; then echo \"HTTP 429 Too Many Requests · resets 2099-01-01T00:00:00Z\" >&2; exit 1; fi\nprintf '%s\\n' '{{\"type\":\"thread.started\",\"thread_id\":\"t-x\"}}'\nprintf '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"m1\",\"type\":\"agent_message\",\"text\":\"codex-%s-ok\"}}}}\\n' \"$id\"\n"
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
async fn b1_settings_api_validates_per_provider_failover_and_isolates_legacy_global() {
    let fx = ChildFixture::start("b1-settings", &[]).await;
    let (st, initial) = fx.api(Method::GET, "/api/settings", None).await;
    assert_eq!(st, StatusCode::OK);
    let legacy = fx
        .patch_settings(json!({"providers":{"autoSwitchOnLimit":true}}))
        .await;
    for p in ["claude", "codex", "agy"] {
        assert_eq!(
            initial["providers"]["accountFailover"][p],
            json!({
                "autoSwitchOnLimit": false,
                "backupAccountIds": [],
                "autoDowngradeModelOnLimit": false,
                "fallbackModels": []
            })
        );
        assert_eq!(
            legacy["providers"]["accountFailover"][p]["autoSwitchOnLimit"],
            false
        );
    }
    for (id, kind) in [
        ("acc-c1", "claude"),
        ("acc-c2", "claude"),
        ("acc-arch", "claude"),
        ("acc-x1", "codex"),
        ("acc-a1", "agy"),
    ] {
        fx.create_account(id, kind, id, false).await;
    }
    assert_eq!(
        fx.api(Method::DELETE, "/api/provider-accounts/acc-arch", None)
            .await
            .0,
        StatusCode::OK
    );
    let patched = fx
        .patch_settings(json!({"providers":{"accountFailover":{
            "claude":{"autoSwitchOnLimit":true,"backupAccountIds":["acc-c2"," acc-c1 ","acc-c2"]},
            "codex":{"autoSwitchOnLimit":false,"backupAccountIds":["acc-x1"]},
            "agy":{"autoSwitchOnLimit":true,"backupAccountIds":["acc-a1"]}
        }}}))
        .await;
    assert_eq!(
        patched["providers"]["accountFailover"]["claude"]["backupAccountIds"],
        json!(["acc-c2", "acc-c1"])
    );
    assert_eq!(
        patched["providers"]["accountFailover"]["agy"]["autoSwitchOnLimit"],
        true
    );
    let bad_raw = [
        r#"{"providers":{"accountFailover":"bad"}}"#,
        r#"{"providers":{"accountFailover":{"gemini":{"autoSwitchOnLimit":true}}}}"#,
        r#"{"providers":{"accountFailover":{"claude":{"autoSwitchOnLimit":"true"}}}}"#,
        r#"{"providers":{"accountFailover":{"claude":{"backupAccountIds":[""]}}}}"#,
        r#"{"providers":{"accountFailover":{"claude":{"backupAccountIds":["acc-x1"]}}}}"#,
        r#"{"providers":{"accountFailover":{"claude":{"backupAccountIds":["missing"]}}}}"#,
        r#"{"providers":{"accountFailover":{"claude":{"backupAccountIds":["acc-arch"]}}}}"#,
        r#"{"providers":{"accountFailover":{"claude":{"extraKey":1}}}}"#,
    ];
    let too_many =
        json!({"providers":{"accountFailover":{"claude":{"backupAccountIds":vec!["acc-c1";17]}}}});
    for bad in bad_raw
        .into_iter()
        .map(|s| serde_json::from_str(s).unwrap())
        .chain([too_many])
    {
        let (st, err) = fx.api(Method::PATCH, "/api/settings", Some(bad)).await;
        assert_eq!(
            (st, err["error"]["code"].as_str()),
            (StatusCode::BAD_REQUEST, Some("invalid_settings_patch")),
            "{err}"
        );
    }
    let (st, after_bad) = fx.api(Method::GET, "/api/settings", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        after_bad["providers"]["accountFailover"],
        patched["providers"]["accountFailover"]
    );
}

#[tokio::test]
async fn b5_b6_bot_gate_default_off_opt_in_exhaustion_auth_and_zero_config_tampering() {
    let fx = ChildFixture::start("b5-b6-bot", &[]).await;
    let (all_lim, auth_fail) = (fx.sub("all-lim"), fx.sub("auth-fail"));
    fx.install_fake_clis(&all_lim, &auth_fail);
    fx.patch_settings(json!({"providers":{"autoSwitchOnLimit":true}}))
        .await;
    for (id, kind, label) in [
        ("acc-c1", "claude", "claude-1"),
        ("acc-c2", "claude", "claude-2"),
        ("acc-c3", "claude", "claude-3"),
        ("acc-x1", "codex", "codex-1"),
        ("acc-x2", "codex", "codex-2"),
        ("acc-a1", "agy", "agy-1"),
        ("acc-a2", "agy", "agy-2"),
    ] {
        fx.create_account(id, kind, label, true).await;
    }
    let profiles_before = snapshot_tree(&fx.sub("data").join("profiles"));

    fx.patch_settings(json!({"providers":{"disabled":["agy"]}}))
        .await;
    fx.create_bot("bot-no-cross-hop", "claude", "acc-c1").await;
    let no_hop = fx.send_bot("bot-no-cross-hop", "cross hop guard", 2).await;
    assert!(last_content(&no_hop).starts_with("실행 실패"));
    assert_eq!(
        fx.hits(&["codex-acc-x1.log", "codex-acc-x2.log", "claude-acc-c2.log"]),
        vec![1, 0, 0]
    );

    for (prov, disabled, p, b) in [
        ("claude", ["codex", "agy"], "acc-c1", "acc-c2"),
        ("codex", ["claude", "agy"], "acc-x1", "acc-x2"),
        ("agy", ["claude", "codex"], "acc-a1", "acc-a2"),
    ] {
        let bot_id = format!("bot-{prov}");
        fx.patch_settings(json!({"providers":{"disabled":disabled}}))
            .await;
        fx.create_bot(&bot_id, prov, p).await;
        for (prompt, min_msgs) in [("reactive limit", 2), ("primary_limited", 4)] {
            let res = fx.send_bot(&bot_id, prompt, min_msgs).await;
            assert!(last_content(&res).starts_with("실행 실패"), "{prov}: {res}");
            assert_eq!(fx.log_hits(&format!("{prov}-{b}.log")), 0);
        }
        fx.patch_settings(json!({"providers":{"accountFailover":{prov:{"autoSwitchOnLimit":true,"backupAccountIds":[b]}}}})).await;
        let ok_chat = fx.send_bot(&bot_id, "opt-in enabled run", 6).await;
        let last = ok_chat["messages"].as_array().unwrap().last().unwrap();
        assert_eq!(last["content"], format!("{prov}-{b}-ok"), "{ok_chat}");
        assert_eq!(fx.log_hits(&format!("{prov}-{b}.log")), 1);
        let expected = format!("{prov}({prov}-1) 한도 도달로 {prov}-2 계정으로 자동 전환");
        assert!(last["toolEvents"].as_array().unwrap().iter().any(|ev| {
            ev["kind"] == "failover" && ev["summary"] == expected && ev["accountId"] == b
        }));
        assert!(fx.events().iter().any(|ev| {
            ev.event_type == "provider.failover"
                && ev.payload["scope"] == "bot"
                && ev.payload["reason"] == "usage_limit_reached"
                && ev.payload["from"]["accountId"] == p
                && ev.payload["to"]["accountId"] == b
                && ev.payload["title"] == "사용 한도로 백업 계정으로 자동 전환했습니다"
        }));
    }

    fx.patch_settings(json!({"providers":{"disabled":["codex","agy"],"accountFailover":{"claude":{"autoSwitchOnLimit":true,"backupAccountIds":["acc-c2","acc-c3"]}}}})).await;
    fs::write(&auth_fail, "1").unwrap();
    let before_auth = fx.hits(&["claude-acc-c2.log", "claude-acc-c3.log"]);
    fx.create_bot("bot-auth", "claude", "acc-c3").await;
    let auth_res = fx.send_bot("bot-auth", "trigger auth fail", 2).await;
    assert!(last_content(&auth_res).starts_with("실행 실패"));
    assert_eq!(
        fx.hits(&["claude-acc-c2.log", "claude-acc-c3.log"]),
        vec![before_auth[0], before_auth[1] + 1]
    );
    fs::remove_file(&auth_fail).unwrap();

    fs::write(&all_lim, "1").unwrap();
    let before_exh = fx.hits(&["claude-acc-c2.log", "claude-acc-c3.log"]);
    fx.create_bot("bot-exhaust", "claude", "acc-c1").await;
    let exh = fx.send_bot("bot-exhaust", "exhaust all backups", 2).await;
    assert!(last_content(&exh).starts_with("실행 실패"));
    assert_eq!(
        fx.hits(&["claude-acc-c2.log", "claude-acc-c3.log"]),
        vec![before_exh[0] + 1, before_exh[1] + 1]
    );
    let exhaust_events: Vec<_> = fx
        .events()
        .into_iter()
        .filter(|ev| {
            ev.event_type == "provider.failover" && ev.payload["targetId"] == "bot-exhaust"
        })
        .collect();
    assert!(
        !exhaust_events
            .iter()
            .any(|ev| ev.payload["reason"] == "usage_limit_reached"),
        "bot-exhaust must emit zero usage_limit_reached events: {exhaust_events:?}"
    );
    assert!(exhaust_events.iter().any(|ev| {
        ev.payload["reason"] == "all_exhausted"
            && ev.payload["from"]["accountId"] == "acc-c1"
            && ev.payload["to"].is_null()
            && ev.payload["resetsAt"] == "2099-01-01T00:00:00Z"
    }));
    let exhaust_msg = exh["messages"].as_array().unwrap().last().unwrap();
    assert!(
        !exhaust_msg["toolEvents"]
            .as_array()
            .is_some_and(|evs| evs.iter().any(|ev| ev["kind"] == "failover")),
        "bot-exhaust must not emit premature failover tool event: {exhaust_msg}"
    );

    assert_eq!(
        profiles_before,
        snapshot_tree(&fx.sub("data").join("profiles"))
    );
    for ev in fx.events() {
        assert!(!ev.payload.to_string().contains("SENTINEL_OAUTH_SECRET_999"));
    }
}

#[tokio::test]
async fn class_b_off_disables_same_provider_bot_backup_rotation() {
    let fx = ChildFixture::start("class-b-off", &[("AFDESK_B_OFF", "1")]).await;
    fx.install_fake_clis(&fx.sub("none-lim"), &fx.sub("none-auth"));
    fx.create_account("acc-c1", "claude", "Claude 1", false)
        .await;
    fx.create_account("acc-c2", "claude", "Claude 2", false)
        .await;
    fx.patch_settings(json!({"providers":{"accountFailover":{"claude":{"autoSwitchOnLimit":true,"backupAccountIds":["acc-c2"]}}}})).await;
    fx.create_bot("bot-b-off", "claude", "acc-c1").await;
    let res = fx.send_bot("bot-b-off", "hit limit with B off", 2).await;
    assert!(last_content(&res).starts_with("실행 실패"));
    assert_eq!(fx.log_hits("claude-acc-c2.log"), 0);
}

#[tokio::test]
async fn allowlist_enforces_backup_account_ids_empty_list_and_explicit_order() {
    let fx = ChildFixture::start("allowlist", &[]).await;
    fx.install_fake_clis(&fx.sub("none-lim"), &fx.sub("none-auth"));
    fx.patch_settings(json!({"providers":{"disabled":["codex","agy"]}}))
        .await;
    for (id, label) in [
        ("acc-c1", "claude-1"),
        ("acc-c2", "claude-2"),
        ("acc-c3", "claude-3"),
        ("acc-c4", "claude-4"),
    ] {
        fx.create_account(id, "claude", label, false).await;
    }

    fx.patch_settings(json!({"providers":{"accountFailover":{"claude":{"autoSwitchOnLimit":true,"backupAccountIds":[]}}}})).await;
    fx.create_bot("bot-empty-list", "claude", "acc-c1").await;
    let empty_res = fx.send_bot("bot-empty-list", "empty allowlist", 2).await;
    assert!(last_content(&empty_res).starts_with("실행 실패"));
    assert_eq!(
        fx.hits(&[
            "claude-acc-c2.log",
            "claude-acc-c3.log",
            "claude-acc-c4.log"
        ]),
        vec![0, 0, 0]
    );

    fx.patch_settings(json!({"providers":{"accountFailover":{"claude":{"autoSwitchOnLimit":true,"backupAccountIds":["acc-c3"]}}}})).await;
    fx.create_bot("bot-only-c3", "claude", "acc-c1").await;
    let c3_res = fx.send_bot("bot-only-c3", "allowlist c3 only", 2).await;
    assert_eq!(last_content(&c3_res), "claude-acc-c3-ok");
    assert_eq!(
        fx.hits(&[
            "claude-acc-c2.log",
            "claude-acc-c3.log",
            "claude-acc-c4.log"
        ]),
        vec![0, 1, 0]
    );

    fx.patch_settings(json!({"providers":{"accountFailover":{"claude":{"autoSwitchOnLimit":true,"backupAccountIds":["acc-c4","acc-c2"]}}}})).await;
    fx.create_bot("bot-order-c4-c2", "claude", "acc-c1").await;
    let ord_res = fx.send_bot("bot-order-c4-c2", "explicit order", 2).await;
    assert_eq!(last_content(&ord_res), "claude-acc-c4-ok");
    assert_eq!(
        fx.hits(&[
            "claude-acc-c2.log",
            "claude-acc-c3.log",
            "claude-acc-c4.log"
        ]),
        vec![0, 1, 1]
    );
}

#[tokio::test]
async fn reactive_same_provider_failover_on_fresh_primary_with_opt_in() {
    let fx = ChildFixture::start("reactive-opt-in", &[]).await;
    fx.install_fake_clis(&fx.sub("none-lim"), &fx.sub("none-auth"));
    fx.patch_settings(json!({"providers":{"disabled":["codex","agy"]}}))
        .await;
    fx.create_account("acc-c1", "claude", "claude-1", false)
        .await;
    fx.create_account("acc-c2", "claude", "claude-2", false)
        .await;
    fx.patch_settings(json!({"providers":{"accountFailover":{"claude":{"autoSwitchOnLimit":true,"backupAccountIds":["acc-c2"]}}}})).await;
    fx.create_bot("bot-reactive", "claude", "acc-c1").await;

    let chat = fx.send_bot("bot-reactive", "fresh reactive hit", 2).await;
    let last = chat["messages"].as_array().unwrap().last().unwrap();
    assert_eq!(last["content"], "claude-acc-c2-ok", "{chat}");
    assert_eq!(
        fx.hits(&["claude-acc-c1.log", "claude-acc-c2.log"]),
        vec![1, 1]
    );
    assert!(last["toolEvents"].as_array().unwrap().iter().any(|ev| {
        ev["kind"] == "failover"
            && ev["fromAccountId"] == "acc-c1"
            && ev["accountId"] == "acc-c2"
            && ev["summary"] == "claude(claude-1) 한도 도달로 claude-2 계정으로 자동 전환"
    }));
    assert!(fx.events().iter().any(|ev| {
        ev.event_type == "provider.failover"
            && ev.payload["targetId"] == "bot-reactive"
            && ev.payload["reason"] == "usage_limit_reached"
            && ev.payload["from"]["accountId"] == "acc-c1"
            && ev.payload["to"]["accountId"] == "acc-c2"
            && ev.payload["resetsAt"] == "2099-01-01T00:00:00Z"
    }));
}

#[tokio::test]
async fn cross_phase_proactive_to_reactive_failover_blocks_opt_in_off_provider_reentry() {
    let fx = ChildFixture::start("cross-phase-guard", &[]).await;
    fx.install_fake_clis(&fx.sub("none-lim"), &fx.sub("none-auth"));
    for (id, kind, label) in [
        ("acc-c1", "claude", "claude-1"),
        ("acc-c2", "claude", "claude-2"),
        ("acc-x1", "codex", "codex-1"),
        ("acc-x2", "codex", "codex-2"),
    ] {
        fx.create_account(id, kind, label, false).await;
    }

    fx.patch_settings(json!({"providers":{"disabled":["codex","agy"]}}))
        .await;
    fx.create_bot("bot-seed-limit", "claude", "acc-c1").await;
    let seed = fx.send_bot("bot-seed-limit", "seed c1 limit", 2).await;
    assert!(last_content(&seed).starts_with("실행 실패"));
    assert_eq!(
        fx.hits(&["claude-acc-c1.log", "claude-acc-c2.log"]),
        vec![1, 0]
    );

    fx.patch_settings(json!({"providers":{"disabled":["agy"]}}))
        .await;
    fx.create_bot("bot-cross-phase", "claude", "acc-c1").await;
    let res = fx
        .send_bot("bot-cross-phase", "proactive codex then reactive 429", 2)
        .await;
    assert!(last_content(&res).starts_with("실행 실패"), "{res}");
    assert_eq!(
        fx.hits(&[
            "claude-acc-c1.log",
            "claude-acc-c2.log",
            "codex-acc-x1.log",
            "codex-acc-x2.log"
        ]),
        vec![1, 0, 1, 0]
    );
    assert!(!fx.events().iter().any(|ev| {
        ev.event_type == "provider.failover"
            && ev.payload["targetId"] == "bot-cross-phase"
            && ev.payload["reason"] == "usage_limit_reached"
    }));
    let last = res["messages"].as_array().unwrap().last().unwrap();
    assert!(
        !last["toolEvents"]
            .as_array()
            .is_some_and(|evs| evs.iter().any(|ev| ev["kind"] == "failover")),
        "failed proactive switch must not emit failover tool event: {last}"
    );
}

#[tokio::test]
async fn deep_drill_cross_phase_failover_blocks_opt_in_off_reentry_and_formats_cross_provider_copy()
{
    let fx = ChildFixture::start("deep-drill-guard", &[]).await;
    let logs = fx.sub("cli-logs");
    let bin = fx.sub("bin");
    let l = logs.display();
    write_exec(
        &bin.join("claude"),
        &format!(
            "#!/bin/sh\nset -eu\nid=$(basename \"${{CLAUDE_CONFIG_DIR:-default}}\")\nprintf '%s\\n' \"$id\" >> \"{l}/claude-$id.log\"\nif [ \"$id\" = \"acc-c1\" ]; then printf '%s\\n' '{{\"type\":\"result\",\"is_error\":true,\"result\":\"You'\\''ve hit your limit · resets 2099-01-01T00:00:00Z\"}}'; exit 0; fi\nprintf '{{\"type\":\"result\",\"result\":\"claude-%s-ok\",\"session_id\":\"s-%s\"}}\\n' \"$id\" \"$id\"\n"
        ),
    );
    write_exec(
        &bin.join("codex"),
        &format!(
            "#!/bin/sh\nset -eu\nid=$(basename \"${{CODEX_HOME:-default}}\")\nlog=\"{l}/codex-$id.log\"\nprintf '%s\\n' \"$id\" >> \"$log\"\ncount=$(wc -l < \"$log\" | tr -d ' ')\nif [ \"$count\" -eq 1 ]; then\n  printf '%s\\n' '{{\"type\":\"thread.started\",\"thread_id\":\"t-p1\"}}'\n  printf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"m1\",\"type\":\"agent_message\",\"text\":\"<rewritten_prompt>execute pass2</rewritten_prompt>\"}}}}'\n  exit 0\nfi\necho \"HTTP 429 Too Many Requests · resets 2099-01-01T00:00:00Z\" >&2\nexit 1\n"
        ),
    );
    for (id, kind, label) in [
        ("acc-c1", "claude", "claude-1"),
        ("acc-c2", "claude", "claude-2"),
        ("acc-x1", "codex", "codex-1"),
    ] {
        fx.create_account(id, kind, label, false).await;
    }
    fx.patch_settings(json!({"providers":{"disabled":["agy"]}}))
        .await;
    let (st, bot) = fx
        .api(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "bot-deep-guard",
                "slug": "bot-deep-guard",
                "displayName": "bot-deep-guard",
                "agentHarness": "claude",
                "accountId": "acc-c1",
                "executionMode": "rewrite_and_execute",
                "subagentConfig": {"mode":"auto","maxConcurrency":2,"failoverOnLimit":true,"subAgents":[]}
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot}");

    let res = fx.send_bot("bot-deep-guard", "deep drill guard", 2).await;
    assert!(last_content(&res).contains("실행 실패"), "{res}");
    assert_eq!(
        fx.hits(&["claude-acc-c1.log", "claude-acc-c2.log", "codex-acc-x1.log"]),
        vec![1, 0, 2]
    );
    assert!(fx.events().iter().any(|ev| {
        ev.event_type == "provider.failover"
            && ev.payload["targetId"] == "bot-deep-guard"
            && ev.payload["reason"] == "usage_limit_reached"
            && ev.payload["from"]["provider"] == "claude"
            && ev.payload["to"]["provider"] == "codex"
            && ev.payload["body"]
                .as_str()
                .is_some_and(|b| b.contains("codex의 codex-1 계정으로"))
    }));
}

#[tokio::test]
async fn subagent_task_respects_same_provider_opt_in_gate() {
    let fx = ChildFixture::start("subagent-opt-in", &[]).await;
    let logs = fx.sub("cli-logs");
    let bin = fx.sub("bin");
    let l = logs.display();
    write_exec(
        &bin.join("claude"),
        &format!(
            "#!/bin/sh\nset -eu\nid=$(basename \"${{CLAUDE_CONFIG_DIR:-default}}\")\nprintf '%s\\n' \"$id\" >> \"{l}/claude-$id.log\"\nif [ \"$id\" = \"acc-c1\" ] || [ \"$id\" = \"acc-c3\" ]; then printf '%s\\n' '{{\"type\":\"result\",\"is_error\":true,\"result\":\"You'\\''ve hit your limit · resets 2099-01-01T00:00:00Z\"}}'; exit 0; fi\nprintf '{{\"type\":\"result\",\"result\":\"claude-%s-sub-ok\",\"session_id\":\"s-%s\"}}\\n' \"$id\" \"$id\"\n"
        ),
    );
    write_exec(
        &bin.join("codex"),
        &format!(
            "#!/bin/sh\nset -eu\nid=$(basename \"${{CODEX_HOME:-default}}\")\nprintf '%s\\n' \"$id\" >> \"{l}/codex-$id.log\"\nfor arg do last=$arg; done\nif printf '%s' \"$last\" | grep -q 'max_depth=1'; then\n  echo \"subagent_codex_blocked\" >&2\n  exit 1\nfi\nif printf '%s' \"$last\" | grep -q '하위 에이전트 분석 결과'; then\n  printf '%s\\n' '{{\"type\":\"thread.started\",\"thread_id\":\"t-syn\"}}'\n  printf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"ms\",\"type\":\"agent_message\",\"text\":\"synth-ok\"}}}}'\n  exit 0\nfi\nprintf '%s\\n' '{{\"type\":\"thread.started\",\"thread_id\":\"t-plan\"}}'\nprintf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"mp\",\"type\":\"agent_message\",\"text\":\"<subagent_plan>{{\\\"tasks\\\":[{{\\\"slot\\\":0,\\\"task\\\":\\\"sub work\\\"}}]}}</subagent_plan>\"}}}}'\n"
        ),
    );
    for (id, kind, label) in [
        ("acc-x1", "codex", "codex-1"),
        ("acc-c1", "claude", "claude-1"),
        ("acc-c2", "claude", "claude-2"),
        ("acc-c3", "claude", "claude-3"),
    ] {
        fx.create_account(id, kind, label, false).await;
    }
    fx.patch_settings(json!({"providers":{"disabled":["agy"]}}))
        .await;

    let (st, bot_off) = fx
        .api(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "bot-sub-off",
                "slug": "bot-sub-off",
                "displayName": "bot-sub-off",
                "agentHarness": "codex",
                "accountId": "acc-x1",
                "subagentConfig": {
                    "mode": "manual",
                    "maxConcurrency": 1,
                    "failoverOnLimit": true,
                    "subAgents": [{"harness": "claude", "accountId": "acc-c1", "role": "worker"}]
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot_off}");

    let off_chat = fx.send_bot("bot-sub-off", "delegate off", 2).await;
    assert_eq!(last_content(&off_chat), "synth-ok", "{off_chat}");
    assert_eq!(
        fx.hits(&[
            "claude-acc-c1.log",
            "claude-acc-c2.log",
            "claude-acc-c3.log"
        ]),
        vec![1, 0, 0]
    );
    let off_last = off_chat["messages"].as_array().unwrap().last().unwrap();
    assert!(off_last["toolEvents"].as_array().unwrap().iter().any(|ev| {
        ev["kind"] == "subagent" && ev["status"] == "error" && ev["accountId"] == "acc-c1"
    }));

    fx.patch_settings(json!({"providers":{"accountFailover":{"claude":{"autoSwitchOnLimit":true,"backupAccountIds":["acc-c2"]}}}})).await;
    let (st, bot_on) = fx
        .api(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "bot-sub-on",
                "slug": "bot-sub-on",
                "displayName": "bot-sub-on",
                "agentHarness": "codex",
                "accountId": "acc-x1",
                "subagentConfig": {
                    "mode": "manual",
                    "maxConcurrency": 1,
                    "failoverOnLimit": true,
                    "subAgents": [{"harness": "claude", "accountId": "acc-c3", "role": "worker"}]
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot_on}");

    let on_chat = fx.send_bot("bot-sub-on", "delegate on", 2).await;
    assert_eq!(last_content(&on_chat), "synth-ok", "{on_chat}");
    assert_eq!(
        fx.hits(&[
            "claude-acc-c1.log",
            "claude-acc-c2.log",
            "claude-acc-c3.log"
        ]),
        vec![1, 1, 1]
    );
    let on_last = on_chat["messages"].as_array().unwrap().last().unwrap();
    assert!(on_last["toolEvents"].as_array().unwrap().iter().any(|ev| {
        ev["kind"] == "subagent"
            && ev["status"] == "done"
            && ev["accountId"] == "acc-c2"
            && ev["failover"]["fromAccountId"] == "acc-c3"
    }));
    assert!(fx.events().iter().any(|ev| {
        ev.event_type == "provider.failover"
            && ev.payload["targetId"] == "bot-sub-on"
            && ev.payload["reason"] == "usage_limit_reached"
            && ev.payload["from"]["accountId"] == "acc-c3"
            && ev.payload["to"]["accountId"] == "acc-c2"
    }));
}

#[tokio::test]
async fn proactive_cross_provider_then_same_provider_api_key_exhaustion_emits_all_exhausted() {
    let fx = ChildFixture::start("proactive-same-ep", &[]).await;
    let logs = fx.sub("cli-logs");
    let bin = fx.sub("bin");
    let l = logs.display();
    fs::write(
        fx.sub("data").join("secrets.json"),
        r#"{"claude_api_key":"sk-ant-test"}"#,
    )
    .unwrap();
    write_exec(
        &bin.join("claude"),
        &format!(
            "#!/bin/sh\nset -eu\nprintf 'claude\\n' >> \"{l}/claude.log\"\nprintf '%s\\n' '{{\"type\":\"result\",\"is_error\":true,\"result\":\"You'\\''ve hit your limit · resets 2099-01-01T00:00:00Z\"}}'\n"
        ),
    );
    write_exec(
        &bin.join("codex"),
        &format!(
            "#!/bin/sh\nset -eu\nprintf 'codex\\n' >> \"{l}/codex.log\"\necho \"HTTP 429 Too Many Requests · resets 2099-01-01T00:00:00Z\" >&2\nexit 1\n"
        ),
    );
    fx.create_account("acc-c1", "claude", "claude-1", false)
        .await;
    fx.create_account("acc-x1", "codex", "codex-1", false).await;
    let (st_api, body_api) = fx
        .api(
            Method::POST,
            "/api/provider-accounts",
            Some(json!({
                "id": "acc-c-api",
                "providerKind": "claude",
                "label": "claude-api",
                "authMode": "api_key",
                "vaultSecretRef": "vault:claude_api_key"
            })),
        )
        .await;
    assert_eq!(st_api, StatusCode::CREATED, "{body_api}");
    fx.patch_settings(json!({"providers":{"disabled":["agy"]}}))
        .await;
    DeskDb::open(&fx.sub("data").join("agentflow.db"), None)
        .expect("db")
        .upsert_rate_limit_window(af_desk_db::RecordRateLimitWindowInput {
            account_id: "acc-c1".to_string(),
            provider: "claude".to_string(),
            window_id: "account".to_string(),
            status: "limited".to_string(),
            used_percent: Some(100.0),
            resets_at: Some("2099-01-01T00:00:00Z".to_string()),
            observed_at: None,
            session_id: None,
        })
        .expect("seed limit");

    fx.create_bot("bot-pro-ep", "claude", "acc-c1").await;
    let second = fx
        .send_bot("bot-pro-ep", "proactive codex then claude api", 2)
        .await;
    assert!(last_content(&second).contains("실행 실패"), "{second}");
    assert_eq!(fx.hits(&["claude.log", "codex.log"]), vec![1, 1]);
    assert!(fx.events().iter().any(|ev| {
        ev.event_type == "provider.failover"
            && ev.payload["targetId"] == "bot-pro-ep"
            && ev.payload["reason"] == "all_exhausted"
            && ev.payload["from"]["provider"] == "claude"
            && ev.payload["from"]["accountId"] == "acc-c1"
            && ev.payload["to"].is_null()
    }));
}

#[tokio::test]
async fn deep_drill_workspace_write_failover_skips_agy_and_succeeds_on_backup() {
    let fx = ChildFixture::start("dd-skip-agy", &[]).await;
    let none_lim = fx.sub("none-lim");
    let none_auth = fx.sub("none-auth");
    fx.install_fake_clis(&none_lim, &none_auth);
    fx.create_account("acc-c1", "claude", "claude-1", false)
        .await;
    fx.create_account("acc-a1", "agy", "agy-1", false).await;
    fx.create_account("acc-x2", "codex", "codex-2", false).await;

    let (st, bot) = fx
        .api(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "bot-dd-ww",
                "slug": "bot-dd-ww",
                "displayName": "DeepDrill WW Skip Agy",
                "role": "engineer",
                "agentHarness": "claude",
                "accountId": "acc-c1",
                "writeMode": "workspace_write",
                "executionMode": "rewrite_and_execute",
                "subagentConfig": {
                    "mode": "auto",
                    "maxConcurrency": 2,
                    "failoverOnLimit": true,
                    "subAgents": [
                        { "harness": "agy", "accountId": "acc-a1", "role": "backup-agy" },
                        { "harness": "codex", "accountId": "acc-x2", "role": "backup-codex" }
                    ]
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot}");

    let chat = fx.send_bot("bot-dd-ww", "run deep drill task", 2).await;
    assert!(
        last_content(&chat).contains("### 2단계 · 자동 실행 결과\ncodex-acc-x2-ok"),
        "{chat}"
    );
    assert_eq!(fx.log_hits("agy-acc-a1.log"), 0);
    assert!(fx.log_hits("codex-acc-x2.log") >= 1);
    assert!(fx.events().iter().any(|ev| {
        ev.event_type == "provider.failover"
            && ev.payload["targetId"] == "bot-dd-ww"
            && ev.payload["reason"] == "usage_limit_reached"
            && ev.payload["from"]["provider"] == "claude"
            && ev.payload["to"]["provider"] == "codex"
            && ev.payload["to"]["accountId"] == "acc-x2"
    }));
}
