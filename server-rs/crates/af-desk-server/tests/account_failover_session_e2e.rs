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
        Self::start_with_setup(tag, extra_env, false, |_| {}).await
    }

    async fn start_with_isolated_claude_model_cache(tag: &str) -> Self {
        Self::start_with_setup(tag, &[], true, Self::seed_claude_model_cache_in).await
    }

    async fn start_with_setup<F>(
        tag: &str,
        extra_env: &[(&str, &str)],
        isolate_claude_discovery: bool,
        setup: F,
    ) -> Self
    where
        F: FnOnce(&Path),
    {
        let root = std::env::temp_dir().join(format!("af-sess-fo-{tag}-{}", uuid::Uuid::new_v4()));
        for d in ["bin", "home", "lock", "data", "proj", "cli-logs"] {
            fs::create_dir_all(root.join(d)).expect("mkdir");
        }
        setup(&root);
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
        if isolate_claude_discovery {
            let claude_bin = root.join("bin").join("claude");
            let disabled_bin = root.join("disabled-discovery-bin");
            cmd.env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "0")
                .env_remove("CLAUDE_CONFIG_DIR");
            for provider in af_desk_server::providers::SupportedProvider::ALL {
                let key = format!(
                    "AFDESK_TEST_DISCOVERY_BIN_{}",
                    provider.id().to_ascii_uppercase()
                );
                let value = if provider == af_desk_server::providers::SupportedProvider::Claude {
                    &claude_bin
                } else {
                    &disabled_bin
                };
                cmd.env(key, value);
            }
        }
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

    async fn set_account_enabled(&self, id: &str, enabled: bool) {
        let (st, body) = self
            .api(
                Method::PATCH,
                &format!("/api/provider-accounts/{id}"),
                Some(json!({ "enabled": enabled })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{body}");
    }

    fn install_owner_rotation_claude_cli_in(root: &Path) {
        let l = root.join("cli-logs").display().to_string();
        let d = root.display().to_string();
        let script = format!(
            "#!/bin/sh\n\
afm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac\n\
if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
set -eu\n\
id=$(basename \"${{CLAUDE_CONFIG_DIR:-default}}\")\n\
printf '%s\\n' \"$id\" >> \"{l}/claude-$id.log\"\n\
printf '%s' \"$*\" >> \"{l}/claude-$id.args.log\"\n\
printf '\\n---END---\\n' >> \"{l}/claude-$id.args.log\"\n\
if [ -f \"{d}/hold-$id\" ]; then\n\
  printf 'started\\n' > \"{d}/started-$id\"\n\
  while [ -f \"{d}/hold-$id\" ]; do sleep 0.02; done\n\
fi\n\
if [ -f \"{d}/client-blocked-$id\" ]; then\n\
  printf '%s\\n' '{{\"type\":\"result\",\"is_error\":true,\"result\":\"You'\\''ve hit your limit: client_access_disabled\"}}'\n\
  exit 0\n\
fi\n\
if [ -f \"{d}/auth-fail-$id\" ]; then\n\
  echo \"invalid_grant: OAuth token has expired\" >&2\n\
  exit 1\n\
fi\n\
if [ -f \"{d}/write-file-$id\" ]; then\n\
  printf '%s\\n' '{{\"type\":\"assistant\",\"message\":{{\"role\":\"assistant\",\"content\":[{{\"type\":\"tool_use\",\"id\":\"tu_w\",\"name\":\"Write\",\"input\":{{\"file_path\":\"b-output.txt\",\"content\":\"hello\"}}}}]}}}}'\n\
fi\n\
if [ -f \"{d}/tool-then-limit-$id\" ]; then\n\
  printf '%s\\n' '{{\"type\":\"assistant\",\"message\":{{\"role\":\"assistant\",\"content\":[{{\"type\":\"tool_use\",\"id\":\"tu_1\",\"name\":\"Read\",\"input\":{{\"file_path\":\"a.txt\"}}}}]}}}}'\n\
  printf '%s\\n' '{{\"type\":\"result\",\"is_error\":true,\"result\":\"You'\\''ve hit your limit · resets 2099-01-01T00:00:00Z\"}}'\n\
  exit 0\n\
fi\n\
if [ -f \"{d}/fail-once-$id\" ]; then\n\
  rm -f \"{d}/fail-once-$id\"\n\
  echo \"transient upstream error\" >&2\n\
  exit 1\n\
fi\n\
if [ -f \"{d}/limit-$id\" ] || [ -f \"{d}/limit-all\" ]; then\n\
  printf '%s\\n' '{{\"type\":\"result\",\"is_error\":true,\"result\":\"You'\\''ve hit your limit · resets 2099-01-01T00:00:00Z\"}}'\n\
  exit 0\n\
fi\n\
printf '{{\"type\":\"result\",\"result\":\"claude-%s-ok\",\"session_id\":\"s-%s\"}}\\n' \"$id\" \"$id\"\n"
        );
        write_exec(&root.join("bin").join("claude"), &script);
    }

    fn install_owner_rotation_claude_cli(&self) {
        Self::install_owner_rotation_claude_cli_in(&self.root);
    }

    fn seed_claude_model_cache_in(root: &Path) {
        let l = root.join("cli-logs").display().to_string();
        let d = root.display().to_string();
        let script = format!(
            "#!/bin/sh\n\
if [ \"${{1:-}}\" = \"--version\" ]; then echo '2.1.300 (Claude Code)'; exit 0; fi\n\
if [ \"${{1:-}}\" = \"auth\" ]; then echo '{{\"loggedIn\":true,\"authMethod\":\"oauth\",\"subscriptionType\":\"pro\"}}'; exit 0; fi\n\
case \" $* \" in *\" --input-format stream-json \"*) echo '{{\"type\":\"control_response\",\"response\":{{\"subtype\":\"success\",\"request_id\":\"req_1\",\"response\":{{\"models\":[{{\"value\":\"claude-sonnet-4-6\",\"displayName\":\"Sonnet 4.6\",\"description\":\"Sonnet\"}}]}}}}}}'; exit 0 ;; esac\n\
afm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac\n\
if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
set -eu\n\
id=$(basename \"${{CLAUDE_CONFIG_DIR:-default}}\")\n\
printf '%s\\n' \"$id\" >> \"{l}/claude-$id.log\"\n\
if [ -f \"{d}/limit-$id\" ]; then\n\
  printf '%s\\n' '{{\"type\":\"result\",\"is_error\":true,\"result\":\"You'\\''ve hit your limit · resets 2099-01-01T00:00:00Z\"}}'\n\
  exit 0\n\
fi\n\
printf '{{\"type\":\"result\",\"result\":\"claude-%s-ok\",\"session_id\":\"s-%s\"}}\\n' \"$id\" \"$id\"\n"
        );
        let claude_bin = root.join("bin").join("claude");
        write_exec(&claude_bin, &script);
        let meta = fs::metadata(&claude_bin).expect("claude bin meta");
        let mtime_unix_secs = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let cache_payload = json!({
            "version": 2,
            "providers": {
                "claude": {
                    "provider": "claude",
                    "fingerprint": {
                        "binaryPath": claude_bin.display().to_string(),
                        "fileSizeBytes": meta.len(),
                        "mtimeUnixSecs": mtime_unix_secs
                    },
                    "status": "live",
                    "fetchedAt": "2026-12-27T00:00:00Z",
                    "models": [
                        { "id": "claude-sonnet-4-6", "displayName": "Sonnet 4.6", "isDefault": true }
                    ]
                }
            }
        });
        fs::write(
            root.join("data").join("provider-models-cache.json"),
            serde_json::to_vec(&cache_payload).expect("serialize model cache"),
        )
        .expect("write provider-models-cache.json");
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

    async fn wait_for_event<F>(&self, desc: &str, pred: F) -> Vec<af_desk_db::EventRecord>
    where
        F: Fn(&af_desk_db::EventRecord) -> bool,
    {
        tokio::time::timeout(Duration::from_secs(3), async {
            loop {
                let evs = self.events();
                if evs.iter().any(&pred) {
                    return evs;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
        })
        .await
        .unwrap_or_else(|_| panic!("timed out waiting for event ({desc}): {:?}", self.events()))
    }

    fn install_fake_clis(&self, all_lim: &Path, auth: &Path) {
        let logs = self.sub("cli-logs");
        let (l, lim, a) = (logs.display(), all_lim.display(), auth.display());
        let bin = self.sub("bin");
        write_exec(
            &bin.join("claude"),
            &format!(
                "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\nset -eu\nid=$(basename \"${{CLAUDE_CONFIG_DIR:-default}}\")\nprintf '%s\\n' \"$id\" >> \"{l}/claude-$id.log\"\nprintf '%s' \"$*\" | tr '\\n' ' ' >> \"{l}/claude-$id.args.log\"\nprintf '\\n' >> \"{l}/claude-$id.args.log\"\nif [ -f \"{a}\" ] && [ \"$id\" = \"acc-c1\" ]; then echo \"HTTP 401 Unauthorized login_required\" >&2; exit 1; fi\nif [ \"$id\" = \"acc-c1\" ] || [ -f \"{lim}\" ]; then printf '%s\\n' '{{\"type\":\"result\",\"is_error\":true,\"result\":\"You'\\''ve hit your limit · resets 2099-01-01T00:00:00Z\"}}'; exit 0; fi\nprintf '{{\"type\":\"result\",\"result\":\"claude-%s-ok\",\"session_id\":\"s-%s\"}}\\n' \"$id\" \"$id\"\n"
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

    for (prov, acc1, _acc2, log1, log2, _expected_label) in [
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
                && ev.payload["recommendedBackupAccountId"].is_null()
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
            "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\nset -eu\nid=$(basename \"${{CLAUDE_CONFIG_DIR:-default}}\")\nprintf '%s\\n' \"$id\" >> \"{l}/claude-$id.log\"\nprintf '%s' \"$*\" | tr '\\n' ' ' >> \"{l}/claude-$id.args.log\"\nprintf '\\n' >> \"{l}/claude-$id.args.log\"\nif [ \"$id\" = \"acc-c1\" ] && [ -f \"{fl}\" ]; then printf '%s\\n' '{{\"type\":\"result\",\"is_error\":true,\"result\":\"You'\\''ve hit your limit · resets 2099-01-01T00:00:00Z\"}}'; exit 0; fi\nprintf '{{\"type\":\"result\",\"result\":\"claude-%s-ok\",\"session_id\":\"s-%s\"}}\\n' \"$id\" \"$id\"\n"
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
    assert_eq!(
        t2["turns"].as_array().unwrap().last().unwrap()["status"],
        "failed",
        "{t2}"
    );
    assert_eq!(t2["session"]["accountId"], "acc-c1");
    assert_eq!(
        fx.hits(&["claude-acc-c1.log", "claude-acc-c2.log"]),
        vec![2, 0]
    );
    assert!(!fx.events().iter().any(|ev| {
        ev.event_type == "provider.failover" && ev.session_id.as_deref() == Some(sid.as_str())
    }));

    let (sw_st, sw_body) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{sid}/switch-account"),
            Some(json!({ "accountId": "acc-c2" })),
        )
        .await;
    assert_eq!(sw_st, StatusCode::OK, "{sw_body}");
    assert_eq!(sw_body["accountId"], "acc-c2");
    assert_eq!(sw_body["autoSwitchOnLimit"], false);
    assert!(sw_body["turn"].is_null());

    let t3 = fx.send_session_and_wait(&sid, "manual continue").await;
    assert_eq!(t3["session"]["status"], "idle", "{t3}");
    assert_eq!(t3["session"]["accountId"], "acc-c2");
    assert_eq!(t3["session"]["resumeToken"], "s-acc-c2");
    assert_eq!(
        fx.hits(&["claude-acc-c1.log", "claude-acc-c2.log"]),
        vec![2, 1]
    );
    let c2_args = fs::read_to_string(logs.join("claude-acc-c2.args.log")).unwrap();
    assert!(!c2_args.contains("--resume"), "{c2_args}");

    let t4 = fx.send_session_and_wait(&sid, "follow up").await;
    assert_eq!(t4["session"]["status"], "idle", "{t4}");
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
        vec![2, 0, 0]
    );
    assert!(fx.events().iter().any(|ev| {
        ev.event_type == "provider.limit_reached"
            && ev.session_id.as_deref() == Some(sid_ex.as_str())
            && ev.payload["allBackupsLimited"] == false
            && ev.payload["attemptedAccountIds"] == json!(["acc-c1"])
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
        "account_auto_switch_forbidden"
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
        "account_auto_switch_forbidden"
    );

    let settings_before_bad_effort = fs::read_to_string(fx.sub("data").join("settings.json")).ok();
    let (bad_effort_st, bad_effort_body) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{sid}/switch-account"),
            Some(json!({
                "accountId": "acc-c2",
                "effort": "bogus-effort"
            })),
        )
        .await;
    assert_eq!(bad_effort_st, StatusCode::BAD_REQUEST, "{bad_effort_body}");
    assert_eq!(bad_effort_body["error"]["code"], "invalid_effort");
    assert_eq!(
        fs::read_to_string(fx.sub("data").join("settings.json")).ok(),
        settings_before_bad_effort
    );

    let (auto_opt_st, auto_opt_body) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{sid}/switch-account"),
            Some(json!({
                "accountId": "acc-c2",
                "autoSwitchOnLimit": true
            })),
        )
        .await;
    assert_eq!(auto_opt_st, StatusCode::CONFLICT, "{auto_opt_body}");
    assert_eq!(
        auto_opt_body["error"]["code"],
        "account_auto_switch_forbidden"
    );

    let (backups_opt_st, backups_opt_body) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{sid}/switch-account"),
            Some(json!({
                "accountId": "acc-c2",
                "backupAccountIds": ["acc-c1", "acc-c2"]
            })),
        )
        .await;
    assert_eq!(backups_opt_st, StatusCode::CONFLICT, "{backups_opt_body}");
    assert_eq!(
        backups_opt_body["error"]["code"],
        "account_auto_switch_forbidden"
    );

    let (retry_opt_st, retry_opt_body) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{sid}/switch-account"),
            Some(json!({
                "accountId": "acc-c2",
                "retryPrompt": "continue manually"
            })),
        )
        .await;
    assert_eq!(retry_opt_st, StatusCode::CONFLICT, "{retry_opt_body}");
    assert_eq!(
        retry_opt_body["error"]["code"],
        "account_switch_retry_transfer_forbidden"
    );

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
                "accountId": "acc-c2"
            })),
        )
        .await;
    assert_eq!(sw_st, StatusCode::OK, "{sw_body}");
    assert_eq!(sw_body["switchedFromAccountId"], "acc-c1");
    assert_eq!(sw_body["accountId"], "acc-c2");
    assert_eq!(sw_body["autoSwitchOnLimit"], false);
    assert!(sw_body["turn"].is_null());

    let after = fx.send_session_and_wait(&sid, "continue manually").await;
    assert_eq!(after["session"]["status"], "idle", "{after}");
    assert_eq!(after["session"]["accountId"], "acc-c2");
    assert_eq!(
        fx.hits(&["claude-acc-c1.log", "claude-acc-c2.log"]),
        vec![1, 1]
    );

    let (_, settings) = fx.api(Method::GET, "/api/settings", None).await;
    assert_eq!(
        settings["providers"]["accountFailover"]["claude"]["autoSwitchOnLimit"],
        false
    );
    assert_eq!(
        settings["providers"]["accountFailover"]["claude"]["backupAccountIds"],
        json!([])
    );

    let (sw3_st, sw3_body) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{sid}/switch-account"),
            Some(json!({ "accountId": "acc-c3" })),
        )
        .await;
    assert_eq!(sw3_st, StatusCode::OK, "{sw3_body}");
    assert_eq!(sw3_body["accountId"], "acc-c3");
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
            "#!/bin/sh\nset -eu\nid=$(basename \"${{CLAUDE_CONFIG_DIR:-default}}\")\nprintf '%s\\n' \"$id\" >> \"{l}/claude-$id.log\"\nprintf '%s\\n' '{{\"type\":\"assistant\",\"parent_tool_use_id\":null,\"usage\":{{\"input_tokens\":12,\"output_tokens\":7}},\"message\":{{\"id\":\"msg_1\",\"model\":\"claude-sonnet-5-5\",\"usage\":{{\"input_tokens\":12,\"output_tokens\":7}},\"content\":[{{\"type\":\"tool_use\",\"id\":\"w1\",\"name\":\"Edit\",\"input\":{{\"file_path\":\"{pf}\"}}}}]}}}}'\nprintf 'hello' > \"{pf}\"\nprintf '%s\\n' '{{\"type\":\"user\",\"message\":{{\"content\":[{{\"type\":\"tool_result\",\"tool_use_id\":\"w1\"}}]}}}}'\ntouch \"{bs}\"\ni=0\nwhile [ ! -f \"{rb}\" ] && [ \"$i\" -lt 100 ]; do\n  sleep 0.05\n  i=$((i+1))\ndone\n"
        ),
    );
    fx.create_account("acc-c1", "claude", "claude-1", false)
        .await;
    fx.create_account("acc-c2", "claude", "claude-2", false)
        .await;
    let pid = fx.create_project().await;
    let sid = fx.create_session(&pid, "claude", "acc-c1").await;

    let (send_st, send_body) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "start active turn" })),
        )
        .await;
    assert_eq!(send_st, StatusCode::OK, "{send_body}");

    tokio::time::timeout(TIMEOUT, async {
        while !backup_started.exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("active turn started");
    tokio::time::sleep(Duration::from_millis(100)).await;

    let (busy_st, busy_body) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{sid}/switch-account"),
            Some(json!({ "accountId": "acc-c2" })),
        )
        .await;
    assert_eq!(busy_st, StatusCode::CONFLICT, "{busy_body}");
    assert_eq!(busy_body["error"]["code"], "account_switch_blocked");
    assert_eq!(busy_body["error"]["blockReason"], "turn_running");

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
                        "SELECT COUNT(*) FROM usage_ledger WHERE session_id = ?1 AND account_id = 'acc-c1' AND input_tokens = 12 AND output_tokens = 7",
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

#[tokio::test]
async fn session_model_downgrade_default_off_and_unverified_scope_fail_closed() {
    let fx = ChildFixture::start("sess-g4-off", &[]).await;
    let logs = fx.sub("cli-logs");
    let bin = fx.sub("bin");
    let claude_mode_flag = fx.sub("claude-account-wide");
    let l = logs.display();
    let cm = claude_mode_flag.display();
    write_exec(
        &bin.join("claude"),
        &format!(
            "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\nset -eu\nprintf '%s' \"$*\" | tr '\\n' ' ' >> \"{l}/claude-calls.log\"\nprintf '\\n' >> \"{l}/claude-calls.log\"\nif [ -f \"{cm}\" ]; then\n  printf '%s\\n' '{{\"type\":\"rate_limit_event\",\"rate_limit_info\":{{\"rateLimitType\":\"five_hour\",\"status\":\"rejected\",\"resetsAt\":\"2099-01-01T00:00:00Z\"}}}}'\nelse\n  printf '%s\\n' '{{\"type\":\"rate_limit_event\",\"rate_limit_info\":{{\"rateLimitType\":\"seven_day_opus\",\"status\":\"rejected\",\"resetsAt\":\"2099-01-01T00:00:00Z\"}}}}'\nfi\nprintf '%s\\n' '{{\"type\":\"result\",\"is_error\":true,\"result\":\"You'\\''ve hit your limit · resets 2099-01-01T00:00:00Z\"}}'\nexit 0\n"
        ),
    );
    write_exec(
        &bin.join("codex"),
        &format!(
            "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\nset -eu\nprintf '%s' \"$*\" | tr '\\n' ' ' >> \"{l}/codex-calls.log\"\nprintf '\\n' >> \"{l}/codex-calls.log\"\nprintf '%s\\n' '{{\"type\":\"event_msg\",\"payload\":{{\"type\":\"token_count\",\"rate_limits\":{{\"limit_id\":\"codex\",\"primary\":{{\"used_percent\":100.0,\"window_minutes\":300,\"resets_at\":4070908800}}}}}}}}'\n>&2 echo \"HTTP 429 Too Many Requests · resets 2099-01-01T00:00:00Z\"\nexit 1\n"
        ),
    );
    let agy_fail_flag = fx.sub("agy-fail");
    let agy_body = concat!(
        "#!/bin/sh\nset -eu\n",
        "while IFS= read -r line; do\n",
        "  rid=$(printf '%s' \"$line\" | sed -n 's/^{\"jsonrpc\":\"2.0\",\"id\":\\([0-9]*\\),.*/\\1/p')\n",
        "  case \"$line\" in\n",
        "    *'\"method\":\"initialize\"'*) printf '{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{\"protocolVersion\":1}}\\n' \"$rid\" ;;\n",
        "    *'\"method\":\"session/new\"'*) printf '{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{\"sessionId\":\"agy-s\",\"modes\":{\"availableModes\":[{\"id\":\"default\"},{\"id\":\"plan\"}]},\"models\":{\"currentModelId\":\"claude-opus-5-5-high\",\"availableModels\":[{\"modelId\":\"claude-opus-5-5-high\"}]},\"configOptions\":[]}}\\n' \"$rid\" ;;\n",
        "    *'\"method\":\"session/set_mode\"'*) printf '{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{\"modeId\":\"plan\"}}\\n' \"$rid\" ;;\n",
        "    *'\"method\":\"session/set_model\"'*) printf '{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{}}\\n' \"$rid\" ;;\n",
        "    *'\"method\":\"session/set_config_option\"'*) printf '{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{\"configOptions\":[]}}\\n' \"$rid\" ;;\n",
        "    *'\"method\":\"session/prompt\"'*) printf '%s\\n' 'prompt' >> \"__LOGS__/agy-calls.log\"; if [ -f \"__AGY_FAIL__\" ]; then printf '{\"jsonrpc\":\"2.0\",\"id\":%s,\"error\":{\"code\":-32000,\"message\":\"RESOURCE_EXHAUSTED: You'\\''ve hit your limit · resets 2099-01-01T00:00:00Z\"}}\\n' \"$rid\"; else printf '{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{\"sessionId\":\"agy-s\",\"update\":{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{\"type\":\"text\",\"text\":\"agy-ok\"}}}}\\n' \"$rid\"; printf '{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{\"stopReason\":\"end_turn\"}}\\n' \"$rid\"; fi ;;\n",
        "    *'\"method\":\"session/close\"'*) printf '{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{}}\\n' \"$rid\"; exit 0 ;;\n",
        "  esac\ndone\n"
    )
    .replace("__LOGS__", &l.to_string())
    .replace("__AGY_FAIL__", &agy_fail_flag.display().to_string());
    write_exec(&bin.join("agy"), &agy_body);

    fx.create_account("acc-c1", "claude", "claude-1", false)
        .await;
    fx.create_account("acc-x1", "codex", "codex-1", false).await;
    fx.create_account("acc-a1", "agy", "agy-1", false).await;
    let pid = fx.create_project().await;

    let (_, settings_init) = fx.api(Method::GET, "/api/settings", None).await;
    for p in ["claude", "codex", "agy"] {
        assert_eq!(
            settings_init["providers"]["accountFailover"][p]["autoDowngradeModelOnLimit"],
            false
        );
        assert_eq!(
            settings_init["providers"]["accountFailover"][p]["fallbackModels"],
            json!([])
        );
    }

    fx.patch_settings(json!({
        "providers": {
            "accountFailover": {
                "claude": {
                    "fallbackModels": ["claude-sonnet-4-5"]
                }
            }
        }
    }))
    .await;

    let (st_c, out_c) = fx
        .api(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": pid,
                "role": "agent",
                "provider": "claude",
                "accountId": "acc-c1",
                "model": "claude-opus-4-6",
                "purpose": "g4 off test"
            })),
        )
        .await;
    assert_eq!(st_c, StatusCode::CREATED, "{out_c}");
    let sid_c = out_c["sessionId"].as_str().unwrap().to_string();
    let res_off = fx.send_session_and_wait(&sid_c, "hit opus limit").await;
    assert_eq!(
        res_off["turns"].as_array().unwrap().last().unwrap()["status"],
        "failed",
        "{res_off}"
    );
    assert_eq!(res_off["session"]["model"], "claude-opus-4-6");
    assert_eq!(fx.log_hits("claude-calls.log"), 1);
    fx.wait_for_event("g4-off-telemetry", |ev| {
        ev.event_type == "provider.model_telemetry"
            && ev.session_id.as_deref() == Some(sid_c.as_str())
            && ev.payload["modelRequested"] == "claude-opus-4-6"
            && ev.payload["modelObserved"].is_null()
            && ev.payload["downgraded"] == false
    })
    .await;

    fx.patch_settings(json!({
        "providers": {
            "accountFailover": {
                "claude": {
                    "autoDowngradeModelOnLimit": true,
                    "fallbackModels": ["claude-sonnet-4-5"]
                },
                "codex": {
                    "autoDowngradeModelOnLimit": true,
                    "fallbackModels": ["gpt-5.3-codex"]
                },
                "agy": {
                    "autoDowngradeModelOnLimit": true,
                    "fallbackModels": ["gemini-4-neon-high"]
                }
            }
        }
    }))
    .await;

    fs::write(&claude_mode_flag, b"1").unwrap();
    let res_acct_wide = fx.send_session_and_wait(&sid_c, "hit 5h limit").await;
    assert_eq!(
        res_acct_wide["turns"].as_array().unwrap().last().unwrap()["status"],
        "failed"
    );
    assert_eq!(fx.log_hits("claude-calls.log"), 2);

    let (st_x, out_x) = fx
        .api(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": pid,
                "role": "agent",
                "provider": "codex",
                "accountId": "acc-x1",
                "model": "gpt-5.4",
                "purpose": "codex fail closed"
            })),
        )
        .await;
    assert_eq!(st_x, StatusCode::CREATED, "{out_x}");
    let sid_x = out_x["sessionId"].as_str().unwrap().to_string();
    let res_x = fx.send_session_and_wait(&sid_x, "codex limit").await;
    assert_eq!(
        res_x["turns"].as_array().unwrap().last().unwrap()["status"],
        "failed"
    );
    assert_eq!(fx.log_hits("codex-calls.log"), 1);

    let (st_a, out_a) = fx
        .api(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": pid,
                "role": "agent",
                "provider": "agy",
                "accountId": "acc-a1",
                "model": "claude-opus-5-5-high",
                "purpose": "agy unobserved and fail closed"
            })),
        )
        .await;
    assert_eq!(st_a, StatusCode::CREATED, "{out_a}");
    let sid_a = out_a["sessionId"].as_str().unwrap().to_string();
    let res_a_ok = fx.send_session_and_wait(&sid_a, "normal agy turn").await;
    assert_eq!(res_a_ok["session"]["status"], "idle", "{res_a_ok}");
    fx.wait_for_event("agy-unobserved-telemetry", |ev| {
        ev.event_type == "provider.model_telemetry"
            && ev.session_id.as_deref() == Some(sid_a.as_str())
            && ev.payload["status"] == "completed"
            && ev.payload["modelRequested"] == "claude-opus-5-5-high"
            && ev.payload["modelObserved"].is_null()
    })
    .await;

    fs::write(&agy_fail_flag, b"1").unwrap();
    let res_a_fail = fx.send_session_and_wait(&sid_a, "agy limit").await;
    assert_eq!(
        res_a_fail["turns"].as_array().unwrap().last().unwrap()["status"],
        "failed"
    );
    assert_eq!(fx.log_hits("agy-calls.log"), 2);
}

#[tokio::test]
async fn session_model_downgrade_opt_in_on_downgrades_reseeds_preserves_session_model_and_records_requested_vs_observed()
 {
    let fx = ChildFixture::start("sess-g4-on", &[]).await;
    let logs = fx.sub("cli-logs");
    let bin = fx.sub("bin");
    let limit_opus = fx.sub("limit-opus");
    let emit_side_effect = fx.sub("emit-side-effect");
    let l = logs.display();
    let lo = limit_opus.display();
    let se = emit_side_effect.display();
    write_exec(
        &bin.join("claude"),
        &format!(
            "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\nset -eu\nargs=$(printf '%s' \"$*\" | tr '\\n' ' ')\nmodel=\"\"\nprev=\"\"\nfor arg in \"$@\"; do\n  if [ \"$prev\" = \"--model\" ]; then model=\"$arg\"; fi\n  prev=\"$arg\"\ndone\nprintf '%s|%s\\n' \"$model\" \"$args\" >> \"{l}/claude-models.log\"\nif [ \"$model\" = \"claude-opus-4-6\" ] && [ -f \"{lo}\" ]; then\n  if [ -f \"{se}\" ]; then\n    printf '%s\\n' '{{\"type\":\"assistant\",\"message\":{{\"id\":\"msg_se\",\"model\":\"claude-opus-4-6\",\"content\":[{{\"type\":\"text\",\"text\":\"partial\"}}]}}}}'\n  fi\n  printf '%s\\n' '{{\"type\":\"rate_limit_event\",\"rate_limit_info\":{{\"rateLimitType\":\"seven_day_opus\",\"status\":\"rejected\",\"resetsAt\":\"2099-01-01T00:00:00Z\"}}}}'\n  printf '%s\\n' '{{\"type\":\"result\",\"is_error\":true,\"result\":\"You'\\''ve hit your limit · resets 2099-01-01T00:00:00Z\"}}'\n  exit 0\nfi\nprintf '{{\"type\":\"assistant\",\"message\":{{\"id\":\"msg_1\",\"model\":\"%s\",\"usage\":{{\"input_tokens\":10,\"output_tokens\":5}},\"content\":[{{\"type\":\"text\",\"text\":\"ok-%s\"}}]}}}}\\n' \"$model\" \"$model\"\nprintf '{{\"type\":\"result\",\"result\":\"ok-%s\",\"session_id\":\"s-%s\",\"usage\":{{\"input_tokens\":10,\"output_tokens\":5}}}}\\n' \"$model\" \"$model\"\n"
        ),
    );

    fx.create_account("acc-c1", "claude", "claude-1", false)
        .await;
    let pid = fx.create_project().await;
    let (st, out) = fx
        .api(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": pid,
                "role": "agent",
                "provider": "claude",
                "accountId": "acc-c1",
                "model": "claude-opus-4-6",
                "purpose": "g4 downgrade e2e"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{out}");
    let sid = out["sessionId"].as_str().unwrap().to_string();

    let t1 = fx.send_session_and_wait(&sid, "remember beta-secret").await;
    assert_eq!(t1["session"]["status"], "idle", "{t1}");
    assert_eq!(t1["session"]["resumeToken"], "s-claude-opus-4-6");

    fx.patch_settings(json!({
        "providers": {
            "accountFailover": {
                "claude": {
                    "autoSwitchOnLimit": false,
                    "autoDowngradeModelOnLimit": true,
                    "fallbackModels": ["claude-opus-4-5", "claude-sonnet-4-5"]
                }
            }
        }
    }))
    .await;
    fs::write(&limit_opus, b"1").unwrap();

    let t2 = fx
        .send_session_and_wait(&sid, "continue with downgrade")
        .await;
    assert_eq!(t2["session"]["status"], "idle", "{t2}");
    assert_eq!(t2["session"]["model"], "claude-opus-4-6");
    assert_eq!(t2["session"]["resumeToken"], "s-claude-opus-4-6");
    let last_turn = t2["turns"].as_array().unwrap().last().unwrap();
    assert_eq!(last_turn["status"], "failed", "{t2}");

    let call_lines = fs::read_to_string(logs.join("claude-models.log")).unwrap();
    let lines: Vec<&str> = call_lines.lines().collect();
    assert_eq!(lines.len(), 2, "{call_lines}");
    assert!(lines[1].starts_with("claude-opus-4-6|"), "{call_lines}");
    assert!(
        !lines.iter().any(|l| l.starts_with("claude-sonnet-4-5|")),
        "{call_lines}"
    );

    assert!(!fx.events().iter().any(|ev| {
        ev.event_type == "provider.failover"
            && ev.session_id.as_deref() == Some(sid.as_str())
            && ev.payload["reason"] == "model_usage_limit_reached"
    }));

    let db = DeskDb::open(&fx.sub("data").join("agentflow.db"), None).expect("db");
    let windows = db.usage_limits().unwrap().windows;
    assert!(
        windows
            .iter()
            .any(|w| w.window_id == "weekly-opus" && w.status == "limited")
    );
    assert!(!windows.iter().any(|w| w.window_id == "account"));

    fs::write(&emit_side_effect, b"1").unwrap();
    let t3 = fx.send_session_and_wait(&sid, "side effect blocks").await;
    assert_eq!(
        t3["turns"].as_array().unwrap().last().unwrap()["status"],
        "failed"
    );
    assert_eq!(fx.log_hits("claude-models.log"), 3);

    let fx_boff = ChildFixture::start("sess-g4-boff", &[("AFDESK_B_OFF", "1")]).await;
    let bin_b = fx_boff.sub("bin");
    let logs_b = fx_boff.sub("cli-logs");
    write_exec(
        &bin_b.join("claude"),
        &format!(
            "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\nset -eu\nprintf '%s' \"$*\" | tr '\\n' ' ' >> \"{}/claude-boff.log\"\nprintf '\\n' >> \"{}/claude-boff.log\"\nprintf '%s\\n' '{{\"type\":\"rate_limit_event\",\"rate_limit_info\":{{\"rateLimitType\":\"seven_day_opus\",\"status\":\"rejected\",\"resetsAt\":\"2099-01-01T00:00:00Z\"}}}}'\nprintf '%s\\n' '{{\"type\":\"result\",\"is_error\":true,\"result\":\"You'\\''ve hit your limit · resets 2099-01-01T00:00:00Z\"}}'\nexit 0\n",
            logs_b.display(),
            logs_b.display()
        ),
    );
    fx_boff
        .create_account("acc-c1", "claude", "claude-1", false)
        .await;
    fx_boff
        .patch_settings(json!({
            "providers": {
                "accountFailover": {
                    "claude": {
                        "autoDowngradeModelOnLimit": true,
                        "fallbackModels": ["claude-sonnet-4-5"]
                    }
                }
            }
        }))
        .await;
    let pid_b = fx_boff.create_project().await;
    let (st_b, out_b) = fx_boff
        .api(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": pid_b,
                "role": "agent",
                "provider": "claude",
                "accountId": "acc-c1",
                "model": "claude-opus-4-6",
                "purpose": "g4 class b off"
            })),
        )
        .await;
    assert_eq!(st_b, StatusCode::CREATED, "{out_b}");
    let sid_b = out_b["sessionId"].as_str().unwrap().to_string();
    let res_b = fx_boff
        .send_session_and_wait(&sid_b, "blocked by b off")
        .await;
    assert_eq!(
        res_b["turns"].as_array().unwrap().last().unwrap()["status"],
        "failed"
    );
    assert_eq!(fx_boff.log_hits("claude-boff.log"), 1);
}

#[tokio::test]
async fn session_turn_hold_gate_rebind_race_skips_window_and_preserves_usage_ledger() {
    let fx = ChildFixture::start("sess-rebind-race", &[]).await;
    let bin = fx.sub("bin");
    let hold_gate = fx.sub("turn_hold_gate");
    let turn_started = fx.sub("turn_started");
    fs::write(&hold_gate, b"1").unwrap();
    write_exec(
        &bin.join("claude"),
        &format!(
            "#!/bin/sh\nset -eu\nprintf 'started\\n' > \"{started}\"\ni=0\nwhile [ -f \"{gate}\" ] && [ \"$i\" -lt 400 ]; do\n  /bin/sleep 0.02\n  i=$((i + 1))\ndone\nprintf '%s\\n' '{{\"type\":\"rate_limit_event\",\"rate_limit_info\":{{\"rateLimitType\":\"five_hour\",\"status\":\"rejected\",\"resetsAt\":\"2099-01-01T00:00:00Z\"}}}}'\nprintf '%s\\n' '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"done\",\"session_id\":\"cl-race-1\",\"usage\":{{\"input_tokens\":321,\"output_tokens\":55}}}}'\nexit 0\n",
            started = turn_started.display(),
            gate = hold_gate.display(),
        ),
    );
    fx.create_account("acc-race-1", "claude", "claude-race", false)
        .await;
    let pid = fx.create_project().await;
    let sid = fx.create_session(&pid, "claude", "acc-race-1").await;

    let (send_st, send_body) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "hold during rebind" })),
        )
        .await;
    assert_eq!(send_st, StatusCode::OK, "{send_body}");

    let start_deadline = tokio::time::Instant::now() + TIMEOUT;
    while !turn_started.exists() {
        assert!(
            tokio::time::Instant::now() < start_deadline,
            "session turn did not reach hold_gate"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let (rebind_st, rebind_body) = fx
        .api(
            Method::POST,
            "/api/provider-accounts/acc-race-1/login-command",
            Some(json!({ "rebind": true })),
        )
        .await;
    assert_eq!(rebind_st, StatusCode::OK, "{rebind_body}");
    let _ = fs::remove_file(&hold_gate);

    let done_deadline = tokio::time::Instant::now() + TIMEOUT;
    loop {
        let (st, body) = fx
            .api(Method::GET, &format!("/api/sessions/{sid}"), None)
            .await;
        assert_eq!(st, StatusCode::OK, "{body}");
        if body["session"]["status"] == "idle"
            && body["turns"].as_array().is_some_and(|t| !t.is_empty())
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < done_deadline,
            "session turn did not finish after releasing hold_gate: {body}"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }

    let (limits_st, limits_body) = fx.api(Method::GET, "/api/usage/limits", None).await;
    assert_eq!(limits_st, StatusCode::OK, "{limits_body}");
    assert!(
        !limits_body["windows"]
            .as_array()
            .unwrap()
            .iter()
            .any(|w| w["accountId"] == "acc-race-1"),
        "stale gen-1 turn must not write rate_limit_windows after rebind: {limits_body}"
    );

    let db = DeskDb::open(&fx.sub("data").join("agentflow.db"), None).expect("db");
    let acc = db.get_provider_account("acc-race-1").expect("acc-race-1");
    assert_eq!(acc["authGeneration"].as_i64(), Some(2), "{acc}");
    let (in_tok, out_tok): (i64, i64) = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT input_tokens, output_tokens FROM usage_ledger WHERE session_id = ?1 LIMIT 1",
                [sid.as_str()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .expect("usage_ledger preserved");
    assert_eq!((in_tok, out_tok), (321, 55));
}

#[tokio::test]
async fn owner_opt_in_default_off_legacy_and_class_b_off_do_not_rotate() {
    for (tag, extra_env, patch) in [
        (
            "opt-off-default",
            &[][..],
            json!({
                "providers": {
                    "accountFailover": {
                        "claude": { "ownerAutoRotate": false, "autoSwitchOnLimit": true }
                    }
                }
            }),
        ),
        (
            "opt-on-boff",
            &[("AFDESK_B_OFF", "1")][..],
            json!({
                "providers": {
                    "accountFailover": {
                        "claude": { "ownerAutoRotate": true }
                    }
                }
            }),
        ),
    ] {
        let fx = ChildFixture::start(tag, extra_env).await;
        fx.install_owner_rotation_claude_cli();
        for id in ["acc-c1", "acc-c2"] {
            fx.create_account(id, "claude", id, false).await;
            fx.seed_verified_probe(id, 1);
        }
        fx.patch_settings(patch).await;
        fs::write(fx.sub("limit-acc-c1"), b"1").unwrap();
        let pid = fx.create_project().await;
        let sid = fx.create_session(&pid, "claude", "acc-c1").await;
        let res = fx.send_session_and_wait(&sid, "must not rotate").await;
        assert_eq!(
            res["turns"].as_array().unwrap().last().unwrap()["status"],
            "failed",
            "{tag}: {res}"
        );
        assert_eq!(res["session"]["accountId"], "acc-c1", "{tag}");
        assert_eq!(
            fx.hits(&["claude-acc-c1.log", "claude-acc-c2.log"]),
            vec![1, 0],
            "{tag}"
        );
        assert!(!fx.events().iter().any(|ev| {
            ev.event_type == "provider.failover" && ev.session_id.as_deref() == Some(sid.as_str())
        }));
    }
}

#[tokio::test]
async fn owner_opt_in_n_account_permanent_id_rotation_emits_failover() {
    let fx = ChildFixture::start("owner-n-rot", &[]).await;
    fx.install_owner_rotation_claude_cli();
    for id in ["acc-c1", "acc-c2", "acc-c3"] {
        fx.create_account(id, "claude", id, false).await;
        fx.seed_verified_probe(id, 1);
    }
    fx.patch_settings(json!({
        "providers": {
            "accountFailover": {
                "claude": { "ownerAutoRotate": true }
            }
        }
    }))
    .await;
    fs::write(fx.sub("limit-acc-c1"), b"1").unwrap();

    let pid = fx.create_project().await;
    let sid = fx.create_session(&pid, "claude", "acc-c1").await;
    let res = fx.send_session_and_wait(&sid, "rotate cleanly").await;
    assert_eq!(res["session"]["status"], "idle", "{res}");
    assert_eq!(res["session"]["accountId"], "acc-c2", "{res}");
    assert_eq!(
        fx.hits(&[
            "claude-acc-c1.log",
            "claude-acc-c2.log",
            "claude-acc-c3.log"
        ]),
        vec![1, 1, 0]
    );
    let evs = fx
        .wait_for_event("provider.failover", |ev| {
            ev.event_type == "provider.failover" && ev.session_id.as_deref() == Some(sid.as_str())
        })
        .await;
    assert!(evs.iter().any(|ev| {
        ev.payload["from"]["accountId"] == "acc-c1"
            && ev.payload["to"]["accountId"] == "acc-c2"
            && ev.payload["reason"] == "usage_limit_reached"
    }));
}

#[tokio::test]
async fn owner_opt_in_post_side_effect_limit_queues_reseed_with_slash_quoting_and_unsent_retry() {
    let fx = ChildFixture::start("owner-reseed-se", &[]).await;
    fx.install_owner_rotation_claude_cli();
    for id in ["acc-c1", "acc-c2"] {
        fx.create_account(id, "claude", id, false).await;
        fx.seed_verified_probe(id, 1);
    }
    fx.patch_settings(json!({
        "providers": {
            "accountFailover": {
                "claude": { "ownerAutoRotate": true }
            }
        }
    }))
    .await;

    let pid = fx.create_project().await;
    let sid = fx.create_session(&pid, "claude", "acc-c1").await;
    let t1 = fx
        .send_session_and_wait(&sid, "remember /compact and path /Users/foo/bar")
        .await;
    assert_eq!(t1["session"]["status"], "idle", "{t1}");

    fs::write(fx.sub("tool-then-limit-acc-c1"), b"1").unwrap();
    let t2 = fx.send_session_and_wait(&sid, "side effect turn").await;
    assert_eq!(
        t2["turns"].as_array().unwrap().last().unwrap()["status"],
        "failed",
        "{t2}"
    );
    assert_eq!(
        fx.hits(&["claude-acc-c1.log", "claude-acc-c2.log"]),
        vec![2, 0]
    );
    assert_eq!(t2["session"]["accountId"], "acc-c2", "{t2}");
    let db = DeskDb::open(&fx.sub("data").join("agentflow.db"), None).expect("db");
    assert_eq!(
        db.session_account_reseed_state(&sid).unwrap().as_deref(),
        Some("pending")
    );
    assert!(fx.events().iter().any(|ev| {
        ev.event_type == "provider.failover"
            && ev.session_id.as_deref() == Some(sid.as_str())
            && ev.payload["reason"] == "usage_limit_reached_next_turn_reseed"
            && ev.payload["to"]["accountId"] == "acc-c2"
    }));

    fs::write(fx.sub("fail-once-acc-c2"), b"1").unwrap();
    let t3 = fx.send_session_and_wait(&sid, "transient fail on b").await;
    assert_eq!(
        t3["turns"].as_array().unwrap().last().unwrap()["status"],
        "failed",
        "{t3}"
    );
    assert_eq!(
        db.session_account_reseed_state(&sid).unwrap().as_deref(),
        Some("pending")
    );

    let t4 = fx.send_session_and_wait(&sid, "retry on b").await;
    assert_eq!(t4["session"]["status"], "idle", "{t4}");
    assert_eq!(db.session_account_reseed_state(&sid).unwrap(), None);
    let b_args = fs::read_to_string(fx.sub("cli-logs").join("claude-acc-c2.args.log")).unwrap();
    assert!(
        b_args.contains("/\u{2060}compact"),
        "expected slash-command joiner in handoff: {b_args}"
    );
    assert!(
        b_args.contains("/Users/foo/bar"),
        "expected filesystem path preserved in handoff: {b_args}"
    );
}

#[tokio::test]
async fn owner_opt_in_m7_reseed_pending_skips_disabled_target_and_routes_to_c() {
    let fx = ChildFixture::start("owner-m7-reseed", &[]).await;
    fx.install_owner_rotation_claude_cli();
    for id in ["acc-c1", "acc-c2", "acc-c3"] {
        fx.create_account(id, "claude", id, false).await;
        fx.seed_verified_probe(id, 1);
    }
    fx.patch_settings(json!({
        "providers": {
            "accountFailover": {
                "claude": { "ownerAutoRotate": true }
            }
        }
    }))
    .await;

    let pid = fx.create_project().await;
    let sid = fx.create_session(&pid, "claude", "acc-c1").await;
    let t1 = fx.send_session_and_wait(&sid, "seed turn").await;
    assert_eq!(t1["session"]["status"], "idle", "{t1}");

    let db = DeskDb::open(&fx.sub("data").join("agentflow.db"), None).expect("db");
    db.set_session_account_for_rotation(&sid, "acc-c2", Some("pending"))
        .expect("set pending reseed to acc-c2");
    fx.set_account_enabled("acc-c2", false).await;

    let t2 = fx
        .send_session_and_wait(&sid, "next turn after disable")
        .await;
    assert_eq!(t2["session"]["status"], "idle", "{t2}");
    assert_eq!(t2["session"]["accountId"], "acc-c3", "{t2}");
    assert_eq!(
        fx.hits(&[
            "claude-acc-c1.log",
            "claude-acc-c2.log",
            "claude-acc-c3.log"
        ]),
        vec![1, 0, 1]
    );
}

#[tokio::test]
async fn owner_opt_in_dynamic_two_one_zero_two_scaling_with_default_accounts() {
    let fx = ChildFixture::start("owner-scale", &[]).await;
    fx.install_owner_rotation_claude_cli();
    for id in ["acc-c1", "acc-c2"] {
        fx.create_account(id, "claude", id, false).await;
        fx.seed_verified_probe(id, 1);
    }
    fx.patch_settings(json!({
        "providers": {
            "accountFailover": {
                "claude": { "ownerAutoRotate": true }
            }
        }
    }))
    .await;

    let pid = fx.create_project().await;
    let (pst, pbody) = fx
        .api(
            Method::PATCH,
            &format!("/api/projects/{pid}"),
            Some(json!({ "defaultAccounts": { "claude": "acc-c1" } })),
        )
        .await;
    assert_eq!(pst, StatusCode::OK, "{pbody}");

    fx.set_account_enabled("acc-c1", false).await;
    let (cst, cbody) = fx
        .api(
            Method::POST,
            "/api/sessions",
            Some(json!({ "projectId": pid, "provider": "claude", "title": "scale-2-1" })),
        )
        .await;
    assert_eq!(cst, StatusCode::CREATED, "{cbody}");
    let sid = cbody["session"]["id"].as_str().unwrap().to_string();
    assert_eq!(cbody["session"]["accountId"], "acc-c2", "{cbody}");

    let t1 = fx.send_session_and_wait(&sid, "run on b").await;
    assert_eq!(t1["session"]["status"], "idle", "{t1}");
    assert_eq!(
        fx.hits(&["claude-acc-c1.log", "claude-acc-c2.log"]),
        vec![0, 1]
    );

    fs::write(fx.sub("limit-acc-c2"), b"1").unwrap();
    let t2 = fx.send_session_and_wait(&sid, "exhaust to zero").await;
    assert_eq!(
        t2["turns"].as_array().unwrap().last().unwrap()["status"],
        "failed",
        "{t2}"
    );
    assert_eq!(
        t2["turns"].as_array().unwrap().last().unwrap()["error"]["code"],
        "usage_limit_reached",
        "{t2}"
    );

    fx.set_account_enabled("acc-c1", true).await;
    fx.seed_verified_probe("acc-c1", 1);
    let t3 = fx.send_session_and_wait(&sid, "scale back to two").await;
    assert_eq!(
        t3["turns"].as_array().unwrap().last().unwrap()["status"],
        "completed",
        "{t3}"
    );
    assert_eq!(t3["session"]["accountId"], "acc-c1", "{t3}");
    assert_eq!(fx.log_hits("claude-acc-c1.log"), 1);
}

#[tokio::test]
async fn owner_opt_in_client_access_disabled_circuit_breaker_does_not_rotate() {
    let fx = ChildFixture::start("owner-client-blk", &[]).await;
    fx.install_owner_rotation_claude_cli();
    for id in ["acc-c1", "acc-c2"] {
        fx.create_account(id, "claude", id, false).await;
        fx.seed_verified_probe(id, 1);
    }
    fx.patch_settings(json!({
        "providers": {
            "accountFailover": {
                "claude": { "ownerAutoRotate": true }
            }
        }
    }))
    .await;
    fs::write(fx.sub("client-blocked-acc-c1"), b"1").unwrap();

    let pid = fx.create_project().await;
    let sid = fx.create_session(&pid, "claude", "acc-c1").await;
    let res = fx.send_session_and_wait(&sid, "client blocked").await;
    assert_eq!(
        res["turns"].as_array().unwrap().last().unwrap()["status"],
        "failed",
        "{res}"
    );
    assert_eq!(res["session"]["accountId"], "acc-c1", "{res}");
    assert_eq!(
        fx.hits(&["claude-acc-c1.log", "claude-acc-c2.log"]),
        vec![1, 0]
    );
    assert!(!fx.events().iter().any(|ev| {
        ev.event_type == "provider.failover" && ev.session_id.as_deref() == Some(sid.as_str())
    }));
}

#[tokio::test]
async fn owner_opt_in_manual_switch_mid_turn_prevents_stale_auto_rotation() {
    let fx = ChildFixture::start("owner-man-prec", &[]).await;
    fx.install_owner_rotation_claude_cli();
    for id in ["acc-c1", "acc-c2", "acc-c3"] {
        fx.create_account(id, "claude", id, false).await;
        fx.seed_verified_probe(id, 1);
    }
    fx.patch_settings(json!({
        "providers": {
            "accountFailover": {
                "claude": { "ownerAutoRotate": true }
            }
        }
    }))
    .await;
    fs::write(fx.sub("hold-acc-c1"), b"1").unwrap();
    fs::write(fx.sub("limit-acc-c1"), b"1").unwrap();

    let pid = fx.create_project().await;
    let sid = fx.create_session(&pid, "claude", "acc-c1").await;
    let (st, _) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "in-flight limit" })),
        )
        .await;
    assert!(st.is_success(), "{st}");

    let started = fx.sub("started-acc-c1");
    let start_deadline = tokio::time::Instant::now() + TIMEOUT;
    while !started.exists() {
        assert!(
            tokio::time::Instant::now() < start_deadline,
            "acc-c1 did not reach hold barrier"
        );
        tokio::time::sleep(Duration::from_millis(20)).await;
    }

    let db = DeskDb::open(&fx.sub("data").join("agentflow.db"), None).expect("db");
    db.set_session_account_for_rotation(&sid, "acc-c3", Some("pending"))
        .expect("simulate concurrent switch to acc-c3");
    db.bump_session_account_version(&sid)
        .expect("bump session account version mid-turn");
    let _ = fs::remove_file(fx.sub("hold-acc-c1"));

    let done = fx.wait_session_idle_after(&sid, 1).await;
    assert_eq!(done["session"]["accountId"], "acc-c3", "{done}");
    assert_eq!(fx.log_hits("claude-acc-c2.log"), 0);
}

#[tokio::test]
async fn owner_opt_in_round_robin_b_to_c_preserves_backup_file_evidence() {
    let fx = ChildFixture::start("owner-rr-bc", &[]).await;
    fx.install_owner_rotation_claude_cli();
    for id in ["acc-c1", "acc-c2", "acc-c3"] {
        fx.create_account(id, "claude", id, false).await;
        fx.seed_verified_probe(id, 1);
    }
    fx.patch_settings(json!({
        "providers": {
            "accountFailover": {
                "claude": { "ownerAutoRotate": true }
            }
        }
    }))
    .await;
    fs::write(fx.sub("limit-acc-c2"), b"1").unwrap();
    fs::write(fx.sub("write-file-acc-c3"), b"1").unwrap();

    let pid = fx.create_project().await;
    let sid = fx.create_session(&pid, "claude", "acc-c2").await;
    let res = fx.send_session_and_wait(&sid, "rotate b to c").await;
    assert_eq!(
        res["turns"].as_array().unwrap().last().unwrap()["status"],
        "completed",
        "{res}"
    );
    assert_eq!(res["session"]["accountId"], "acc-c3", "{res}");
    assert_eq!(
        fx.hits(&[
            "claude-acc-c1.log",
            "claude-acc-c2.log",
            "claude-acc-c3.log"
        ]),
        vec![0, 1, 1]
    );
    assert!(
        res.to_string().contains("b-output.txt"),
        "expected backup account C file evidence preserved: {res}"
    );
}

#[tokio::test]
async fn owner_opt_in_explicit_model_selection_account_skips_proactive_switch() {
    let fx = ChildFixture::start_with_isolated_claude_model_cache("owner-exp-pro").await;
    for id in ["acc-c1", "acc-c2"] {
        fx.create_account(id, "claude", id, false).await;
        fx.seed_verified_probe(id, 1);
    }
    fx.patch_settings(json!({
        "providers": {
            "accountFailover": {
                "claude": {
                    "ownerAutoRotate": true,
                    "proactiveSwitchRemainingPct": 20
                }
            }
        }
    }))
    .await;
    let db = DeskDb::open(&fx.sub("data").join("agentflow.db"), None).expect("db");
    db.upsert_rate_limit_window(af_desk_db::RecordRateLimitWindowInput {
        account_id: "acc-c1".to_string(),
        provider: "claude".to_string(),
        window_id: "five_hour".to_string(),
        status: "ok".to_string(),
        used_percent: Some(90.0),
        resets_at: Some("2099-01-01T00:00:00Z".to_string()),
        window_minutes: None,
        observed_at: Some(chrono::Utc::now().to_rfc3339()),
        session_id: None,
    })
    .expect("seed acc-c1 low headroom");
    db.upsert_rate_limit_window(af_desk_db::RecordRateLimitWindowInput {
        account_id: "acc-c2".to_string(),
        provider: "claude".to_string(),
        window_id: "five_hour".to_string(),
        status: "ok".to_string(),
        used_percent: Some(10.0),
        resets_at: Some("2099-01-01T00:00:00Z".to_string()),
        window_minutes: None,
        observed_at: Some(chrono::Utc::now().to_rfc3339()),
        session_id: None,
    })
    .expect("seed acc-c2 high headroom");

    let pid = fx.create_project().await;
    let sid = fx.create_session(&pid, "claude", "acc-c1").await;
    let (st, out) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({
                "text": "explicit account stays put",
                "modelSelection": { "provider": "claude", "accountId": "acc-c1", "model": "claude-sonnet-4-6" }
            })),
        )
        .await;
    assert!(st.is_success(), "{st} {out}");
    let res = fx.wait_session_idle_after(&sid, 1).await;
    assert_eq!(res["session"]["accountId"], "acc-c1", "{res}");
    assert_eq!(
        fx.hits(&["claude-acc-c1.log", "claude-acc-c2.log"]),
        vec![1, 0]
    );
}

#[tokio::test]
async fn owner_opt_in_mobile_standard_on_owner_session_does_not_rotate() {
    let fx = ChildFixture::start("owner-mob-sess", &[]).await;
    fx.install_owner_rotation_claude_cli();
    for id in ["acc-c1", "acc-c2"] {
        fx.create_account(id, "claude", id, false).await;
        fx.seed_verified_probe(id, 1);
    }
    fx.patch_settings(json!({
        "providers": {
            "accountFailover": {
                "claude": { "ownerAutoRotate": true }
            }
        }
    }))
    .await;
    let pid = fx.create_project().await;
    let sid = fx.create_session(&pid, "claude", "acc-c1").await;
    let mobile_token = fx.pair_mobile_standard_token().await;
    fx.set_account_enabled("acc-c1", false).await;
    let (mst, mbody) = fx
        .try_api_with_token(
            Some(&mobile_token),
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "mobile must not fallback" })),
        )
        .await
        .expect("mobile post");
    assert!(
        mst == StatusCode::CONFLICT || mst == StatusCode::FORBIDDEN,
        "mobile non-owner must not trigger 2->1 fallback: {mst} {mbody}"
    );
    assert_eq!(
        fx.hits(&["claude-acc-c1.log", "claude-acc-c2.log"]),
        vec![0, 0]
    );
}

#[tokio::test]
async fn owner_opt_in_backup_auth_failure_only_marks_backup_needs_login() {
    let fx = ChildFixture::start("owner-b-auth", &[]).await;
    fx.install_owner_rotation_claude_cli();
    for id in ["acc-c1", "acc-c2"] {
        fx.create_account(id, "claude", id, false).await;
        fx.seed_verified_probe(id, 1);
    }
    fx.patch_settings(json!({
        "providers": {
            "accountFailover": {
                "claude": { "ownerAutoRotate": true }
            }
        }
    }))
    .await;
    fs::write(fx.sub("limit-acc-c1"), b"1").unwrap();
    fs::write(fx.sub("auth-fail-acc-c2"), b"1").unwrap();

    let pid = fx.create_project().await;
    let sid = fx.create_session(&pid, "claude", "acc-c1").await;
    let res = fx.send_session_and_wait(&sid, "backup auth fail").await;
    assert_eq!(
        res["turns"].as_array().unwrap().last().unwrap()["status"],
        "failed",
        "{res}"
    );
    let probes_raw =
        fs::read_to_string(fx.sub("data").join("provider-account-probes.json")).expect("probes");
    let probes: Value = serde_json::from_str(&probes_raw).expect("parse probes");
    assert_eq!(
        probes["acc-c1"]["verificationState"], "verified",
        "primary acc-c1 must remain verified: {probes}"
    );
    assert_eq!(
        probes["acc-c2"]["verificationState"],
        "needs_login",
        "backup acc-c2 must be marked needs_login: probes={probes} hits={:?} res={res}",
        fx.hits(&["claude-acc-c1.log", "claude-acc-c2.log"])
    );
}

#[tokio::test]
async fn owner_opt_in_reseed_pending_with_explicit_model_selection_account_does_not_fail_model_unavailable()
 {
    let fx = ChildFixture::start_with_isolated_claude_model_cache("owner-reseed-exp").await;
    for id in ["acc-c1", "acc-c2"] {
        fx.create_account(id, "claude", id, false).await;
        fx.seed_verified_probe(id, 1);
    }
    fx.patch_settings(json!({
        "providers": {
            "accountFailover": {
                "claude": { "ownerAutoRotate": true }
            }
        }
    }))
    .await;
    let pid = fx.create_project().await;
    let sid = fx.create_session(&pid, "claude", "acc-c1").await;
    let db = DeskDb::open(&fx.sub("data").join("agentflow.db"), None).expect("db");
    db.set_session_account_reseed_state(&sid, "pending")
        .expect("reseed pending");
    db.upsert_rate_limit_window(af_desk_db::RecordRateLimitWindowInput {
        account_id: "acc-c1".to_string(),
        provider: "claude".to_string(),
        window_id: "account".to_string(),
        status: "limited".to_string(),
        used_percent: Some(100.0),
        resets_at: Some("2099-01-01T00:00:00Z".to_string()),
        window_minutes: None,
        observed_at: Some(chrono::Utc::now().to_rfc3339()),
        session_id: Some(sid.clone()),
    })
    .expect("seed acc-c1 limited");

    let (st, out) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({
                "text": "explicit limited account",
                "modelSelection": { "provider": "claude", "accountId": "acc-c1", "model": "claude-sonnet-4-6" }
            })),
        )
        .await;
    assert!(st.is_success(), "{st} {out}");
    let res = fx.wait_session_idle_after(&sid, 1).await;
    let last_err = res["turns"].as_array().unwrap().last().unwrap()["error"]["code"]
        .as_str()
        .unwrap_or("");
    assert_ne!(
        last_err, "model_unavailable",
        "explicit modelSelection.accountId must not trigger pre-turn switch to model_unavailable: {res}"
    );
    assert_eq!(
        res["session"]["accountId"], "acc-c1",
        "explicit modelSelection.accountId must keep session on acc-c1: {res}"
    );
    assert_eq!(
        fx.hits(&["claude-acc-c2.log"]),
        vec![0],
        "backup acc-c2 must not be invoked when explicit modelSelection.accountId pinned acc-c1: {res}"
    );
}

#[tokio::test]
async fn owner_opt_in_mobile_standard_mid_turn_limit_does_not_rotate() {
    let fx = ChildFixture::start("owner-mob-mid", &[]).await;
    fx.install_owner_rotation_claude_cli();
    for id in ["acc-c1", "acc-c2"] {
        fx.create_account(id, "claude", id, false).await;
        fx.seed_verified_probe(id, 1);
    }
    fx.patch_settings(json!({
        "providers": {
            "accountFailover": {
                "claude": { "ownerAutoRotate": true }
            }
        }
    }))
    .await;
    let pid = fx.create_project().await;
    let sid = fx.create_session(&pid, "claude", "acc-c1").await;
    let mobile_token = fx.pair_mobile_standard_token().await;
    fs::write(fx.sub("limit-acc-c1"), b"1").unwrap();

    let (mst, mbody) = fx
        .try_api_with_token(
            Some(&mobile_token),
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "mobile mid-turn limit" })),
        )
        .await
        .expect("mobile post");
    assert!(
        mst.is_success(),
        "mobile post must be accepted: {mst} {mbody}"
    );
    let res = fx.wait_session_idle_after(&sid, 1).await;
    assert_eq!(
        res["turns"].as_array().unwrap().last().unwrap()["status"],
        "failed",
        "mobile turn must fail honestly on limit without rotating: {res}"
    );
    assert_eq!(
        fx.hits(&["claude-acc-c1.log", "claude-acc-c2.log"]),
        vec![1, 0]
    );
}
