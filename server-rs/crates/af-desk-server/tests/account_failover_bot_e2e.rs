#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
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
        let mut cmd = af_desk_server::git_env::command_std_without_git_env(env!(
            "CARGO_BIN_EXE_af-desk-server"
        ));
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

    async fn try_api_with_token(
        &self,
        token: Option<&str>,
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
            .header("host", format!("127.0.0.1:{}", self.port));
        if let Some(tok) = token {
            req = req.header("authorization", format!("Bearer {tok}"));
        }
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

    async fn try_api(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Option<(StatusCode, Value)> {
        self.try_api_with_token(Some(TEST_TOKEN), method, path, body)
            .await
    }

    async fn api(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        self.try_api(method, path, body).await.expect("http")
    }

    async fn api_with_token(
        &self,
        token: &str,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        self.try_api_with_token(Some(token), method, path, body)
            .await
            .expect("http")
    }

    async fn pair_mobile_standard_token(&self) -> String {
        let (st, pair_resp) = self
            .api(
                Method::POST,
                "/api/network/mobile-pair",
                Some(json!({"scope": "mobile:standard", "allowLoopback": true})),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{pair_resp}");
        let code = pair_resp["code"].as_str().expect("pair code");
        let (st, ex_body) = self
            .try_api_with_token(
                None,
                Method::POST,
                "/api/auth/pair/exchange",
                Some(json!({
                    "code": code,
                    "deviceName": "Loopback Mobile",
                    "host": format!("127.0.0.1:{}", self.port)
                })),
            )
            .await
            .expect("exchange");
        assert_eq!(st, StatusCode::OK, "{ex_body}");
        ex_body["sessionToken"]
            .as_str()
            .expect("sessionToken")
            .to_string()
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

    fn seed_verified_probe(&self, id: &str, auth_generation: i64) {
        let path = self.sub("data").join("provider-account-probes.json");
        let mut map: BTreeMap<String, Value> = fs::read_to_string(&path)
            .ok()
            .and_then(|raw| serde_json::from_str(&raw).ok())
            .unwrap_or_default();
        map.insert(
            id.to_string(),
            json!({
                "authState": "ready",
                "lastCheckedAt": "2026-12-27T12:00:00Z",
                "verificationState": "verified",
                "isolationStatus": "isolated_verified",
                "authGeneration": auth_generation
            }),
        );
        fs::create_dir_all(self.sub("data")).expect("data dir");
        fs::write(&path, serde_json::to_vec_pretty(&map).unwrap()).expect("write probes");
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).expect("chmod probes");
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
        let grok_body = r#"#!/bin/sh
set -eu
id=$(basename "$GROK_HOME")
printf '%s\n' "$*" >> "__LOGS__/args"
printf '%s\n' "$id" >> "__LOGS__/grok-$id.log"
while IFS= read -r line; do
    rid=$(printf '%s' "$line" | sed -n 's/^{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
    case "$line" in
        *'"method":"initialize"'*) result='{"protocolVersion":1}' ;;
        *'"method":"session/new"'*) result='{"sessionId":"grok-s"}' ;;
        *'"method":"_x.ai/hooks/list"'*) result='{"result":{"hooks":[{"name":"plugin/desk-ask-first/","matcher":"^Bash$","disabled":false},{"name":"plugin/desk-ask-first/","matcher":"^(Edit|Write|Delete|WebFetch|Task|[Mm]onitor|mcp__.*)$","disabled":false}]}}' ;;
        *'"method":"session/prompt"'*)
            if [ "$id" = "acc-g1" ]; then
                printf '{"jsonrpc":"2.0","id":%s,"error":{"code":-32603,"message":"Internal error","data":{"http_status":429,"message":"You have hit your usage limit"}}}\n' "$rid"
                continue
            fi
            printf '{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"grok-s","update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":"grok-%s-ok"}}}}\n' "$id"
            result='{"stopReason":"end_turn"}' ;;
        *) result='{}' ;;
    esac
    if [ -n "$rid" ]; then printf '{"jsonrpc":"2.0","id":%s,"result":%s}\n' "$rid" "$result"; fi
done
"#.replace("__LOGS__", &l.to_string());
        write_exec(&bin.join("grok"), &grok_body);
    }
}

#[tokio::test]
async fn b1_settings_api_validates_per_provider_failover_and_isolates_legacy_global() {
    let fx = ChildFixture::start("b1-settings", &[]).await;
    let (st, initial) = fx.api(Method::GET, "/api/settings", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        initial["providers"]["accountFailover"]["grok"]["ownerAutoRotate"],
        false
    );
    let legacy = fx
        .patch_settings(json!({"providers":{"autoSwitchOnLimit":true}}))
        .await;
    for &p in af_protocol::providers::ACCOUNT_FAILOVER_PROVIDERS {
        assert_eq!(
            initial["providers"]["accountFailover"][p],
            json!({
                "autoSwitchOnLimit": false,
                "backupAccountIds": [],
                "autoDowngradeModelOnLimit": false,
                "fallbackModels": [],
                "ownerAutoRotate": false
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
        json!([])
    );
    assert_eq!(
        patched["providers"]["accountFailover"]["claude"]["autoSwitchOnLimit"],
        false
    );
    assert_eq!(
        patched["providers"]["accountFailover"]["agy"]["autoSwitchOnLimit"],
        false
    );
    let bad_raw = [
        r#"{"providers":{"accountFailover":"bad"}}"#,
        r#"{"providers":{"accountFailover":{"claude-code":{"autoSwitchOnLimit":true}}}}"#,
        r#"{"providers":{"accountFailover":{"Bad Key\n":{"autoSwitchOnLimit":true}}}}"#,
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

    let owner_opt_in = fx
        .patch_settings(json!({
            "providers": {
                "accountFailover": {
                    "acme": {
                        "ownerAutoRotate": true,
                        "proactiveSwitchRemainingPct": 15,
                        "backupAccountIds": []
                    },
                    "claude": {
                        "ownerAutoRotate": true,
                        "proactiveSwitchRemainingPct": 20,
                        "backupAccountIds": ["missing-orphan", "acc-arch", "acc-c2"]
                    }
                }
            }
        }))
        .await;
    assert_eq!(
        owner_opt_in["providers"]["accountFailover"]["acme"]["ownerAutoRotate"],
        json!(true)
    );
    assert_eq!(
        owner_opt_in["providers"]["accountFailover"]["acme"]["proactiveSwitchRemainingPct"],
        json!(15)
    );
    assert_eq!(
        owner_opt_in["providers"]["accountFailover"]["claude"]["backupAccountIds"],
        json!(["missing-orphan", "acc-arch", "acc-c2"])
    );
    let turned_off_stale = fx
        .patch_settings(json!({
            "providers": {
                "accountFailover": {
                    "claude": {
                        "ownerAutoRotate": false,
                        "backupAccountIds": ["missing-orphan"]
                    }
                }
            }
        }))
        .await;
    assert_eq!(
        turned_off_stale["providers"]["accountFailover"]["claude"]["ownerAutoRotate"],
        json!(false)
    );
    assert_eq!(
        turned_off_stale["providers"]["accountFailover"]["claude"]["backupAccountIds"],
        json!([])
    );
    let re_enabled = fx
        .patch_settings(json!({
            "providers": {
                "accountFailover": {
                    "claude": {
                        "ownerAutoRotate": true,
                        "proactiveSwitchRemainingPct": 20,
                        "backupAccountIds": ["missing-orphan", "acc-arch", "acc-c2"]
                    }
                }
            }
        }))
        .await;
    assert_eq!(
        re_enabled["providers"]["accountFailover"]["claude"]["backupAccountIds"],
        json!(["missing-orphan", "acc-arch", "acc-c2"])
    );
    let (st, read_back) = fx.api(Method::GET, "/api/settings", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        read_back["providers"]["accountFailover"]["acme"]["ownerAutoRotate"],
        json!(true)
    );
    assert_eq!(
        read_back["providers"]["accountFailover"]["acme"]["proactiveSwitchRemainingPct"],
        json!(15)
    );

    let (st, wrong_prov_err) = fx
        .api(
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "providers": {
                    "accountFailover": {
                        "claude": {
                            "ownerAutoRotate": true,
                            "backupAccountIds": ["acc-x1"]
                        }
                    }
                }
            })),
        )
        .await;
    assert_eq!(
        (st, wrong_prov_err["error"]["code"].as_str()),
        (StatusCode::BAD_REQUEST, Some("invalid_settings_patch")),
        "{wrong_prov_err}"
    );

    let mobile_token = fx.pair_mobile_standard_token().await;
    for non_owner_patch in [
        json!({"providers":{"accountFailover":{"codex":{"ownerAutoRotate":true}}}}),
        json!({"providers":{"accountFailover":{"codex":{"proactiveSwitchRemainingPct":15}}}}),
        json!({"providers":{"accountFailover":{"claude":{"backupAccountIds":["acc-c1"]}}}}),
    ] {
        let (st, err) = fx
            .api_with_token(
                &mobile_token,
                Method::PATCH,
                "/api/settings",
                Some(non_owner_patch),
            )
            .await;
        assert_eq!(
            (st, err["error"]["code"].as_str()),
            (StatusCode::FORBIDDEN, Some("owner_required")),
            "{err}"
        );
    }

    let probes_path = fx.sub("data").join("provider-account-probes.json");
    fs::write(
        &probes_path,
        json!({
            "acc-c1": {
                "authState": "error",
                "lastCheckedAt": "2026-12-27T12:00:00Z",
                "errorMessage": "subscription_expired",
                "verificationState": "unverified",
                "isolationStatus": "isolated_verified",
                "failureClass": "billing_inactive"
            }
        })
        .to_string(),
    )
    .expect("write billing_inactive probe snapshot");
    fs::set_permissions(&probes_path, fs::Permissions::from_mode(0o600)).expect("chmod probes");
    let (st, accounts_resp) = fx.api(Method::GET, "/api/provider-accounts", None).await;
    assert_eq!(st, StatusCode::OK, "{accounts_resp}");
    let acc_c1 = accounts_resp["accounts"]
        .as_array()
        .expect("accounts array")
        .iter()
        .find(|a| a["id"] == "acc-c1")
        .expect("acc-c1 present");
    assert_eq!(acc_c1["status"]["failureClass"], json!("billing_inactive"));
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
        vec![0, 0, 0]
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
        let blocked_chat = fx.send_bot(&bot_id, "opt-in neutralized run", 6).await;
        assert!(
            last_content(&blocked_chat).starts_with("실행 실패"),
            "{prov}: {blocked_chat}"
        );
        assert_eq!(fx.log_hits(&format!("{prov}-{b}.log")), 0);
        assert!(!fx.events().iter().any(|ev| {
            ev.event_type == "provider.failover"
                && ev.payload["scope"] == "bot"
                && ev.payload["to"]["accountId"] == b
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
        vec![before_exh[0], before_exh[1]]
    );
    let exhaust_events: Vec<_> = fx
        .events()
        .into_iter()
        .filter(|ev| {
            ev.event_type == "provider.failover" && ev.payload["targetId"] == "bot-exhaust"
        })
        .collect();
    assert!(
        exhaust_events.is_empty(),
        "bot-exhaust must emit zero provider.failover events: {exhaust_events:?}"
    );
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
    assert!(last_content(&c3_res).starts_with("실행 실패"));
    assert_eq!(
        fx.hits(&[
            "claude-acc-c2.log",
            "claude-acc-c3.log",
            "claude-acc-c4.log"
        ]),
        vec![0, 0, 0]
    );

    fx.patch_settings(json!({"providers":{"accountFailover":{"claude":{"autoSwitchOnLimit":true,"backupAccountIds":["acc-c4","acc-c2"]}}}})).await;
    fx.create_bot("bot-order-c4-c2", "claude", "acc-c1").await;
    let ord_res = fx.send_bot("bot-order-c4-c2", "explicit order", 2).await;
    assert!(last_content(&ord_res).starts_with("실행 실패"));
    assert_eq!(
        fx.hits(&[
            "claude-acc-c2.log",
            "claude-acc-c3.log",
            "claude-acc-c4.log"
        ]),
        vec![0, 0, 0]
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
    assert!(last_content(&chat).starts_with("실행 실패"), "{chat}");
    assert_eq!(
        fx.hits(&["claude-acc-c1.log", "claude-acc-c2.log"]),
        vec![1, 0]
    );
    assert!(
        !last["toolEvents"]
            .as_array()
            .is_some_and(|evs| { evs.iter().any(|ev| ev["kind"] == "failover") })
    );
    assert!(!fx.events().iter().any(|ev| {
        ev.event_type == "provider.failover" && ev.payload["targetId"] == "bot-reactive"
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
        vec![2, 0, 0, 0]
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
        vec![1, 0, 0]
    );
    assert!(!fx.events().iter().any(|ev| {
        ev.event_type == "provider.failover"
            && ev.payload["targetId"] == "bot-deep-guard"
            && ev.payload["to"]["provider"] == "codex"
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
            "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\nset -eu\nid=$(basename \"${{CODEX_HOME:-default}}\")\nprintf '%s\\n' \"$id\" >> \"{l}/codex-$id.log\"\nfor arg do last=$arg; done\nif printf '%s' \"$last\" | grep -q 'max_depth=1'; then\n  echo \"subagent_codex_blocked\" >&2\n  exit 1\nfi\nif printf '%s' \"$last\" | grep -q '하위 에이전트 분석 결과'; then\n  printf '%s\\n' '{{\"type\":\"thread.started\",\"thread_id\":\"t-syn\"}}'\n  printf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"ms\",\"type\":\"agent_message\",\"text\":\"synth-ok\"}}}}'\n  exit 0\nfi\nprintf '%s\\n' '{{\"type\":\"thread.started\",\"thread_id\":\"t-plan\"}}'\nprintf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"mp\",\"type\":\"agent_message\",\"text\":\"<subagent_plan>{{\\\"tasks\\\":[{{\\\"slot\\\":0,\\\"task\\\":\\\"sub work\\\"}}]}}</subagent_plan>\"}}}}'\n"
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
        vec![1, 0, 1]
    );
    let on_last = on_chat["messages"].as_array().unwrap().last().unwrap();
    assert!(on_last["toolEvents"].as_array().unwrap().iter().any(|ev| {
        ev["kind"] == "subagent" && ev["status"] == "error" && ev["accountId"] == "acc-c3"
    }));
    assert!(!fx.events().iter().any(|ev| {
        ev.event_type == "provider.failover" && ev.payload["targetId"] == "bot-sub-on"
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
            window_minutes: None,
            observed_at: None,
            session_id: None,
        })
        .expect("seed limit");

    fx.create_bot("bot-pro-ep", "claude", "acc-c1").await;
    let second = fx
        .send_bot("bot-pro-ep", "proactive codex then claude api", 2)
        .await;
    assert!(last_content(&second).contains("실행 실패"), "{second}");
    assert_eq!(fx.hits(&["claude.log", "codex.log"]), vec![1, 0]);
    assert!(!fx.events().iter().any(|ev| {
        ev.event_type == "provider.failover"
            && ev.payload["targetId"] == "bot-pro-ep"
            && ev.payload["to"]["provider"] == "codex"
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
    assert!(last_content(&chat).contains("실행 실패"), "{chat}");
    assert_eq!(fx.log_hits("agy-acc-a1.log"), 0);
    assert_eq!(fx.log_hits("codex-acc-x2.log"), 0);
    assert!(!fx.events().iter().any(|ev| {
        ev.event_type == "provider.failover"
            && ev.payload["targetId"] == "bot-dd-ww"
            && ev.payload["to"]["provider"] == "codex"
    }));
}

#[tokio::test]
async fn owner_opt_in_bot_rotates_on_limit_and_blocks_client_disabled_and_mobile_standard() {
    let fx = ChildFixture::start("owner-bot-rot", &[]).await;
    let l = fx.sub("cli-logs").display().to_string();
    let d = fx.root.display().to_string();
    write_exec(
        &fx.sub("bin").join("claude"),
        &format!(
            "#!/bin/sh\n\
afm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
set -eu\n\
id=$(basename \"${{CLAUDE_CONFIG_DIR:-default}}\")\n\
printf '%s\\n' \"$id\" >> \"{l}/claude-$id.log\"\n\
if [ -f \"{d}/client-blocked-$id\" ]; then\n\
  printf '%s\\n' '{{\"type\":\"result\",\"is_error\":true,\"result\":\"You'\\''ve hit your limit: client_access_disabled\"}}'\n\
  exit 0\n\
fi\n\
if [ -f \"{d}/limit-$id\" ]; then\n\
  printf '%s\\n' '{{\"type\":\"result\",\"is_error\":true,\"result\":\"You'\\''ve hit your limit · resets 2099-01-01T00:00:00Z\"}}'\n\
  exit 0\n\
fi\n\
printf '{{\"type\":\"result\",\"result\":\"bot-%s-ok\",\"session_id\":\"b-%s\"}}\\n' \"$id\" \"$id\"\n"
        ),
    );
    for id in ["acc-c1", "acc-c2"] {
        fx.create_account(id, "claude", id, false).await;
        fx.seed_verified_probe(id, 1);
    }
    fx.patch_settings(json!({
        "providers": {
            "disabled": ["codex", "agy"],
            "accountFailover": {
                "claude": { "ownerAutoRotate": true }
            }
        }
    }))
    .await;
    fs::write(fx.sub("limit-acc-c1"), b"1").unwrap();

    fx.create_bot("bot-owner-rot", "claude", "acc-c1").await;
    let ok_chat = fx.send_bot("bot-owner-rot", "owner turn", 2).await;
    assert!(
        last_content(&ok_chat).contains("bot-acc-c2-ok"),
        "{ok_chat}"
    );
    assert_eq!(
        fx.hits(&["claude-acc-c1.log", "claude-acc-c2.log"]),
        vec![1, 1]
    );
    assert!(fx.events().iter().any(|ev| {
        ev.event_type == "provider.failover"
            && ev.payload["scope"] == "bot"
            && ev.payload["from"]["accountId"] == "acc-c1"
            && ev.payload["to"]["accountId"] == "acc-c2"
    }));

    fs::write(fx.sub("client-blocked-acc-c1"), b"1").unwrap();
    fx.create_bot("bot-client-blk", "claude", "acc-c1").await;
    let blk_chat = fx.send_bot("bot-client-blk", "blocked turn", 2).await;
    assert!(
        last_content(&blk_chat).starts_with("실행 실패"),
        "{blk_chat}"
    );
    assert_eq!(
        fx.hits(&["claude-acc-c1.log", "claude-acc-c2.log"]),
        vec![2, 1]
    );
    let _ = fs::remove_file(fx.sub("client-blocked-acc-c1"));

    let mobile_token = fx.pair_mobile_standard_token().await;
    fx.create_bot("bot-mob-no-rot", "claude", "acc-c1").await;
    let (mst, mbody) = fx
        .api_with_token(
            &mobile_token,
            Method::POST,
            "/api/bots/bot-mob-no-rot/messages",
            Some(json!({ "content": "mobile turn" })),
        )
        .await;
    if mst.is_success() {
        let mut saw_final = false;
        let deadline = tokio::time::Instant::now() + TIMEOUT;
        while tokio::time::Instant::now() < deadline {
            let (cst, chat) = fx
                .api(Method::GET, "/api/bots/bot-mob-no-rot/messages", None)
                .await;
            assert_eq!(cst, StatusCode::OK, "{chat}");
            if chat["messages"].as_array().is_some_and(|m| m.len() >= 2)
                && chat["messages"]
                    .as_array()
                    .and_then(|m| m.last())
                    .is_some_and(|msg| msg["role"] == "assistant" && msg["isFinal"] == true)
            {
                assert!(
                    last_content(&chat).starts_with("실행 실패"),
                    "mobile non-owner must not rotate: {chat}"
                );
                saw_final = true;
                break;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
        assert!(saw_final, "timed out waiting for mobile bot final reply");
        assert_eq!(
            fx.log_hits("claude-acc-c2.log"),
            1,
            "mobile non-owner must never invoke backup acc-c2"
        );
    } else {
        assert_eq!(mst, StatusCode::FORBIDDEN, "{mbody}");
    }

    fx.create_account("acc-c3", "claude", "acc-c3", false).await;
    fx.seed_verified_probe("acc-c3", 1);
    fs::write(fx.sub("limit-acc-c2"), b"1").unwrap();
    fx.create_bot("bot-rr-bc", "claude", "acc-c2").await;
    let rr_chat = fx.send_bot("bot-rr-bc", "round robin b to c", 2).await;
    assert!(
        last_content(&rr_chat).contains("bot-acc-c3-ok"),
        "{rr_chat}"
    );
    assert_eq!(fx.log_hits("claude-acc-c3.log"), 1);
}

#[tokio::test]
async fn auto_pool_agy_grok_filters_unavailable_accounts_before_delegation() {
    let fx = ChildFixture::start("auto-pool", &[("AFDESK_AGY_PM_SANDBOX", "0")]).await;
    fx.install_fake_clis(&fx.sub("limit"), &fx.sub("auth"));
    for (id, provider) in [
        ("primary", "codex"),
        ("alpha", "agy"),
        ("alpha2", "agy"),
        ("stale", "grok"),
        ("broken", "grok"),
        ("beta", "grok"),
        ("archived", "grok"),
        ("disabled", "agy"),
        ("expired", "grok"),
        ("limited", "grok"),
    ] {
        fx.create_account(id, provider, id, false).await;
        fx.seed_verified_probe(id, 1);
    }
    assert!(
        fx.api(Method::DELETE, "/api/provider-accounts/archived", None)
            .await
            .0
            .is_success()
    );
    assert!(
        fx.api(
            Method::PATCH,
            "/api/provider-accounts/disabled",
            Some(json!({"enabled":false}))
        )
        .await
        .0
        .is_success()
    );
    let db = DeskDb::open(&fx.sub("data/agentflow.db"), None).unwrap();
    af_desk_server::account_failover::set_account_rate_limit(
        &db,
        "grok",
        Some("limited"),
        Some(1),
        Some("2099-01-01T00:00:00Z"),
        true,
        None,
    );
    assert!(
        db.usage_limits()
            .unwrap()
            .windows
            .iter()
            .any(|w| w.account_id == "limited" && w.status == "limited")
    );
    let probes = fx.sub("data/provider-account-probes.json");
    let mut snapshots: Value = serde_json::from_slice(&fs::read(&probes).unwrap()).unwrap();
    snapshots["stale"]["loginExpiresAt"] = json!("2020-01-01T00:00:00Z");
    snapshots["broken"]["failureClass"] = json!("account_org_mismatch");
    snapshots["beta"]["authState"] = json!("error");
    snapshots["beta"]["failureClass"] = json!("auth_check_delayed");
    snapshots["expired"]["authState"] = json!("needs_login");
    fs::write(probes, serde_json::to_vec(&snapshots).unwrap()).unwrap();
    let cli = fx.sub("bin/codex");
    let script = fs::read_to_string(&cli).unwrap().replace(
        "set -eu",
        &format!("set -eu\ncat > '{}'", fx.sub("prompt").display()),
    );
    write_exec(&cli, &script);
    fx.create_bot("pool", "codex", "primary").await;
    let chat = fx.send_bot("pool", "check roster", 2).await;
    assert!(last_content(&chat).contains("codex-primary-ok"), "{chat}");
    let prompt = fs::read_to_string(fx.sub("prompt")).unwrap();
    let slots: Vec<_> = prompt
        .lines()
        .filter(|line| line.contains("harness="))
        .collect();
    assert!(
        slots
            .iter()
            .any(|line| line.contains("harness=grok,") && line.contains("role=beta")),
        "{slots:?}"
    );
    assert!(
        slots.iter().all(|line| !line.contains("harness=agy,")),
        "{slots:?}"
    );
    assert!(
        slots.iter().all(|line| [
            "disabled", "archived", "expired", "limited", "stale", "broken"
        ]
        .iter()
        .all(|id| !line.contains(id))),
        "{slots:?}"
    );
    assert_eq!(fx.log_hits("codex-primary.log"), 1);
    if cfg!(target_os = "macos") {
        fx.patch_settings(json!({"providers":{"agyReadOnlySandbox":true}}))
            .await;
        fx.create_bot("unlocked", "codex", "primary").await;
        let chat = fx.send_bot("unlocked", "check unlocked", 2).await;
        assert!(last_content(&chat).contains("codex-primary-ok"), "{chat}");
        let prompt = fs::read_to_string(fx.sub("prompt")).unwrap();
        assert_eq!(prompt.matches("harness=agy,").count(), 1);
        let config = json!({"subagentConfig":{
            "mode":"auto",
            "subAgents":[
                {"harness":"agy","accountId":"alpha","role":"first"},
                {"harness":"agy","accountId":"alpha2","role":"second"}
            ]
        }});
        let (status, body) = fx
            .api(Method::PATCH, "/api/bots/unlocked", Some(config))
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        fx.send_bot("unlocked", "check explicit", 4).await;
        let prompt = fs::read_to_string(fx.sub("prompt")).unwrap();
        assert_eq!(prompt.matches("harness=agy,").count(), 1);
        assert!(prompt.contains("role=first"));
        assert!(!prompt.contains("role=second"));
    }
    fx.patch_settings(json!({"providers":{"accountFailover":{"agy":{"ownerAutoRotate":true}}}}))
        .await;
    for id in ["acc-a1", "acc-a2"] {
        fx.create_account(id, "agy", id, false).await;
        fx.seed_verified_probe(id, 1);
    }
    fx.create_bot("single", "agy", "acc-a1").await;
    let chat = fx.send_bot("single", "limit", 2).await;
    assert!(last_content(&chat).starts_with("실행 실패"), "{chat}");
    assert_eq!(fx.hits(&["agy-acc-a1.log", "agy-acc-a2.log"]), vec![1, 0]);
    assert!(
        !fx.events()
            .iter()
            .any(|e| e.event_type == "provider.failover"
                && e.payload["from"]["provider"] == "agy"
                && !e.payload["to"].is_null())
    );
}

fn seed_grok_usage(db: &DeskDb, used_percent: Option<f64>) {
    let generation = db.begin_quota_probe("grok", "acc-g3").unwrap();
    let now = chrono::Utc::now().to_rfc3339();
    let scope = af_desk_db::RateLimitWriteScope {
        provider: "grok".into(),
        account_id: "acc-g3".into(),
        auth_generation: 1,
    };
    let window = af_desk_db::RecordRateLimitWindowInput {
        provider: "grok".into(),
        account_id: "acc-g3".into(),
        window_id: "5h".into(),
        status: "ok".into(),
        used_percent,
        resets_at: Some("2098-01-01T00:00:00Z".into()),
        window_minutes: Some(300),
        observed_at: Some(now.clone()),
        session_id: None,
    };
    assert!(
        db.apply_quota_probe_scoped("grok", &scope, generation, &now, vec![window])
            .unwrap()
    );
}

#[tokio::test]
async fn auto_pool_grok_limit_requires_owner_and_verified_isolation() {
    for (off, opt_in) in [("0", true), ("0", false), ("1", true)] {
        let fx = ChildFixture::start("grok-limit", &[("AFDESK_B_OFF", off)]).await;
        fx.install_fake_clis(&fx.sub("limit"), &fx.sub("auth"));
        for id in ["acc-g1", "acc-g2", "acc-g3"] {
            fx.create_account(id, "grok", id, false).await;
            if id != "acc-g2" {
                fx.seed_verified_probe(id, 1);
            }
        }
        fx.patch_settings(
            json!({"providers":{"accountFailover":{"grok":{"ownerAutoRotate":opt_in}}}}),
        )
        .await;
        let db = DeskDb::open(&fx.sub("data/agentflow.db"), None).unwrap();
        seed_grok_usage(&db, None);
        fx.create_bot("rotate", "grok", "acc-g1").await;
        let chat = fx.send_bot("rotate", "limit", 2).await;
        let allowed = opt_in && off == "0";
        assert_eq!(
            fx.hits(&["grok-acc-g1.log", "grok-acc-g2.log", "grok-acc-g3.log"]),
            vec![1, 0, usize::from(allowed)],
            "{chat}"
        );
        assert!(
            if allowed {
                last_content(&chat).contains("grok-acc-g3-ok")
            } else {
                last_content(&chat).starts_with("실행 실패")
            },
            "{chat}"
        );
        if allowed {
            seed_grok_usage(&db, Some(100.0));
            fx.create_bot("exhausted", "grok", "acc-g1").await;
            let stopped = fx.send_bot("exhausted", "no backup", 2).await;
            assert!(last_content(&stopped).starts_with("실행 실패"), "{stopped}");
            let events = fx.events();
            assert!(
                events.iter().any(|e| e.event_type == "provider.failover"
                    && e.payload["reason"] == "all_exhausted"
                    && e.payload["resetsAt"] == "2098-01-01T00:00:00Z"),
                "{:?}",
                events
                    .iter()
                    .filter(|e| e.event_type == "provider.failover")
                    .map(|e| &e.payload)
                    .collect::<Vec<_>>()
            );
            assert_eq!(fx.hits(&["grok-acc-g2.log", "grok-acc-g3.log"]), vec![0, 1]);
        }
        let args = fs::read_to_string(fx.sub("cli-logs/args")).unwrap();
        assert!(
            args.lines()
                .all(|line| line.contains("--permission-mode default")
                    && line.contains("--no-subagents")
                    && line.contains("--deny ")),
            "{args}"
        );
    }
}
