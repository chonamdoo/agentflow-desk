#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::DeskDb;
use bytes::Bytes;
use futures_util::future::join_all;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::Semaphore;

const TEST_TOKEN: &str = "multi-account-retention-e2e-token-0123456789";
const TIMEOUT: Duration = Duration::from_secs(20);

struct ServerFx {
    child: Child,
    port: u16,
    root: PathBuf,
    token: String,
    keep_root_on_drop: bool,
}

impl Drop for ServerFx {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        if !self.keep_root_on_drop {
            let _ = fs::remove_dir_all(&self.root);
        }
    }
}

fn write_exec(path: &Path, body: &str) {
    fs::write(path, body).expect("write script");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod");
}

impl ServerFx {
    fn sub(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    fn create_root(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("af-ma-ret-{tag}-{}", uuid::Uuid::new_v4()));
        for d in ["bin", "home", "lock", "data", "proj-a", "proj-b", "logs"] {
            fs::create_dir_all(root.join(d)).expect("mkdir");
        }
        root
    }

    async fn start(tag: &str, extra_env: &[(&str, &str)]) -> Self {
        let root = Self::create_root(tag);
        Self::start_in_root(root, TEST_TOKEN, extra_env).await
    }

    async fn start_in_root(root: PathBuf, token: &str, extra_env: &[(&str, &str)]) -> Self {
        let token_path = root.join("token.txt");
        fs::write(&token_path, format!("{token}\n")).expect("token");
        fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod");
        let stderr = fs::File::create(root.join("server.stderr")).expect("stderr");
        let mut cmd = af_desk_server::git_env::command_std_without_git_env(env!(
            "CARGO_BIN_EXE_af-desk-server"
        ));
        for (k, _) in std::env::vars() {
            if k.starts_with("AFDESK_TEST_DISCOVERY_BIN_") {
                cmd.env_remove(k);
            }
        }
        cmd.env(
            "AFDESK_MIGRATIONS_DIR",
            af_desk_db::test_support::migrations_dir(),
        )
        .env("HOME", root.join("home"))
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin", root.join("bin").display()),
        )
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .env_remove("AFDESK_TEST_PROVIDER_BIN")
        .env_remove("AFDESK_MULTI_ACCOUNT_LOGIN_AVAILABLE")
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
            .expect("spawn af-desk-server");
        let mut reader = BufReader::new(child.stdout.take().expect("stdout"));
        let mut line = String::new();
        assert!(reader.read_line(&mut line).expect("ready line") > 0);
        let ready: Value = serde_json::from_str(line.trim()).expect("ready json");
        let port = ready["port"].as_u64().expect("port") as u16;
        std::thread::spawn(move || {
            let _ = std::io::Read::read_to_end(&mut reader, &mut Vec::new());
        });
        let fx = Self {
            child,
            port,
            root,
            token: token.to_string(),
            keep_root_on_drop: false,
        };
        let deadline = tokio::time::Instant::now() + TIMEOUT;
        while tokio::time::Instant::now() < deadline {
            if fx
                .try_api_with_token(Method::GET, "/api/health", None, Some(&fx.token))
                .await
                .is_some_and(|(s, _)| s == StatusCode::OK)
            {
                return fx;
            }
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
        panic!("server did not become healthy");
    }

    async fn try_api_with_token(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        bearer: Option<&str>,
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
        if let Some(tok) = bearer {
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

    async fn api(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        self.try_api_with_token(method, path, body, Some(&self.token))
            .await
            .expect("http")
    }

    async fn api_bearer(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        bearer: &str,
    ) -> (StatusCode, Value) {
        self.try_api_with_token(method, path, body, Some(bearer))
            .await
            .expect("http")
    }

    async fn create_account(&self, id: &str, kind: &str, label: &str) -> Value {
        let pdir = self.sub("data").join("profiles").join(id);
        fs::create_dir_all(&pdir).expect("profile dir");
        fs::write(pdir.join("sentinel.json"), r#"{"sentinel":"preserved"}"#).expect("sentinel");
        let (st, out) = self
            .api(
                Method::POST,
                "/api/provider-accounts",
                Some(json!({
                    "id": id,
                    "providerKind": kind,
                    "label": label,
                    "authMode": "subscription_cli",
                    "profileIsolation": "isolated_dir",
                    "profileDir": format!("profiles/{id}")
                })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{out}");
        out
    }

    async fn create_project(&self, name: &str, dir_name: &str) -> String {
        let (st, out) = self
            .api(
                Method::POST,
                "/api/projects",
                Some(json!({
                    "name": name,
                    "path": self.sub(dir_name).display().to_string()
                })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{out}");
        out["project"]["id"].as_str().expect("proj id").to_string()
    }

    async fn create_session(
        &self,
        project_id: &str,
        provider: &str,
        account_id: Option<&str>,
    ) -> Value {
        let mut payload = json!({
            "projectId": project_id,
            "role": "agent",
            "provider": provider,
            "purpose": "multi-account retention e2e"
        });
        if let Some(aid) = account_id {
            payload["accountId"] = json!(aid);
        }
        let (st, out) = self.api(Method::POST, "/api/sessions", Some(payload)).await;
        assert_eq!(st, StatusCode::CREATED, "{out}");
        out
    }

    async fn send_and_wait(&self, sid: &str, text: &str) -> Value {
        self.post_and_wait(sid, json!({ "text": text })).await
    }

    async fn post_and_wait(&self, sid: &str, message: Value) -> Value {
        let (_, before) = self
            .api(Method::GET, &format!("/api/sessions/{sid}"), None)
            .await;
        let prev = before["turns"].as_array().map_or(0, Vec::len);
        let (st, out) = self
            .api(
                Method::POST,
                &format!("/api/sessions/{sid}/messages"),
                Some(message),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{out}");
        tokio::time::timeout(TIMEOUT, async {
            loop {
                let (st, detail) = self
                    .api(Method::GET, &format!("/api/sessions/{sid}"), None)
                    .await;
                assert_eq!(st, StatusCode::OK, "{detail}");
                let status = detail["session"]["status"].as_str().unwrap_or("");
                let turns = detail["turns"].as_array().map_or(0, Vec::len);
                if turns > prev && status != "running" {
                    return detail;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("turn terminal")
    }

    async fn pair_mobile(
        &self,
        device_id: &str,
        scope: &str,
        project_ids: &[&str],
    ) -> (String, String) {
        let (st, issued) = self
            .api(
                Method::POST,
                "/api/network/mobile-pair",
                Some(json!({
                    "allowLoopback": true,
                    "scope": scope,
                    "projectIds": project_ids
                })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{issued}");
        let (st, exchanged) = self
            .try_api_with_token(
                Method::POST,
                "/api/auth/pair/exchange",
                Some(json!({
                    "code": issued["code"],
                    "env": issued["environmentId"],
                    "deviceId": device_id,
                    "deviceName": device_id,
                    "platform": "ios"
                })),
                None,
            )
            .await
            .expect("exchange");
        assert_eq!(st, StatusCode::OK, "{exchanged}");
        (
            exchanged["sessionToken"]
                .as_str()
                .expect("sessionToken")
                .to_string(),
            exchanged["sessionId"]
                .as_str()
                .expect("sessionId")
                .to_string(),
        )
    }
}

#[tokio::test]
async fn relogin_loop_false_positive_matrix_and_real_expiry_control_group() {
    let fx = ServerFx::start("relogin-matrix", &[]).await;
    let mode_file = fx.sub("logs").join("cli-mode");
    let calls_log = fx.sub("logs").join("claude-calls.log");
    write_exec(
        &fx.sub("bin").join("claude"),
        &format!(
            "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\nset -eu\ncfg=\"${{CLAUDE_CONFIG_DIR:-default}}\"\nid=${{cfg##*/}}\nif [ \"$1\" = \"auth\" ] && [ \"$2\" = \"status\" ]; then\n  case \"$cfg\" in\n    *canary*) printf '{{\"loggedIn\":false}}\\n'; exit 0 ;;\n  esac\n  printf '%s\\n' \"$id\" >> \"{}\"\n  printf '{{\"loggedIn\":true,\"authMethod\":\"claude.ai\",\"apiProvider\":\"firstParty\",\"email\":\"%s@example.com\",\"configDirectory\":\"%s\"}}\\n' \"$id\" \"$cfg\"\n  exit 0\nfi\nprintf '%s\\n' \"$id\" >> \"{}\"\nif [ \"$id\" = \"acc-c2\" ]; then\n  printf '{{\"type\":\"result\",\"result\":\"acc-c2-ok\",\"session_id\":\"s-c2\"}}\\n'\n  exit 0\nfi\nmode=\"\"\nif [ -f \"{}\" ]; then mode=$(cat \"{}\"); fi\ncase \"$mode\" in\n  perm403) echo \"HTTP 403 Forbidden permission_error: workspace write denied\" >&2; exit 1 ;;\n  model_restricted) echo \"HTTP 403 organization does not have access to model claude-opus\" >&2; exit 1 ;;\n  ambig401) echo \"HTTP 401 Unauthorized\" >&2; exit 1 ;;\n  network) echo \"HTTP 503 temporarily unavailable ECONNRESET\" >&2; exit 1 ;;\n  keychain) echo \"SecKeychainCopyMatching user interaction is not allowed\" >&2; exit 1 ;;\n  org_mismatch) echo \"organization mismatch for requested account\" >&2; exit 1 ;;\n  usage_fail) echo \"usage api failed while refreshing quota\" >&2; exit 1 ;;\n  real_expiry) echo \"HTTP 401 token_expired: Please log in again\" >&2; exit 1 ;;\n  *) printf '{{\"type\":\"result\",\"result\":\"acc-c1-ok\",\"session_id\":\"s-c1\"}}\\n' ;;\nesac\n",
            calls_log.display(),
            calls_log.display(),
            mode_file.display(),
            mode_file.display()
        ),
    );

    let (st_set, body_set) = fx
        .api(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "sessions": { "autoRetry": false } })),
        )
        .await;
    assert_eq!(st_set, StatusCode::OK, "{body_set}");
    fx.create_account("acc-c1", "claude", "Claude 1").await;
    fx.create_account("acc-c2", "claude", "Claude 2").await;
    let (st, probed) = fx
        .api(
            Method::POST,
            "/api/provider-accounts/acc-c1/probe",
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{probed}");
    assert_eq!(probed["status"]["verificationState"], "verified");

    let pid = fx.create_project("Matrix Proj", "proj-a").await;
    let sid1 = fx.create_session(&pid, "claude", Some("acc-c1")).await["sessionId"]
        .as_str()
        .unwrap()
        .to_string();
    let sid2 = fx.create_session(&pid, "claude", Some("acc-c2")).await["sessionId"]
        .as_str()
        .unwrap()
        .to_string();

    for (mode, expected_code) in [
        ("perm403", "workspace_permission_denied"),
        ("model_restricted", "model_restricted"),
        ("ambig401", "auth_check_delayed"),
        ("network", "network_error"),
        ("keychain", "os_keychain_locked"),
        ("org_mismatch", "account_org_mismatch"),
        ("usage_fail", "usage_api_failed"),
    ] {
        fs::write(&mode_file, mode).unwrap();
        let detail = fx.send_and_wait(&sid1, &format!("trigger {mode}")).await;
        let last = detail["turns"].as_array().unwrap().last().unwrap();
        assert_eq!(last["status"], "failed", "{mode}: {last}");
        assert_eq!(
            last["error"]["code"], expected_code,
            "{mode} must never be misclassified as auth_required: {last}"
        );
        assert_ne!(last["error"]["code"], "auth_required", "{mode}");
        assert_eq!(detail["session"]["accountId"], "acc-c1");
    }

    fs::write(&mode_file, "real_expiry").unwrap();
    let expiry_detail = fx.send_and_wait(&sid1, "trigger real expiry").await;
    let expiry_turn = expiry_detail["turns"].as_array().unwrap().last().unwrap();
    assert_eq!(expiry_turn["status"], "failed");
    assert_eq!(expiry_turn["error"]["code"], "auth_required");
    assert_eq!(expiry_detail["session"]["accountId"], "acc-c1");

    let c2_detail = fx.send_and_wait(&sid2, "control group acc-c2").await;
    let c2_turn = c2_detail["turns"].as_array().unwrap().last().unwrap();
    assert_eq!(c2_turn["status"], "completed", "{c2_detail}");
    assert_eq!(c2_detail["session"]["accountId"], "acc-c2");
}

#[tokio::test]
async fn auth_probe_coalescing_alias_management_and_zero_model_calls() {
    let fx = ServerFx::start("probe-coalesce", &[]).await;
    let status_log = fx.sub("logs").join("probe-status.log");
    let model_log = fx.sub("logs").join("probe-model.log");
    write_exec(
        &fx.sub("bin").join("claude"),
        &format!(
            "#!/bin/sh\nset -eu\ncfg=\"${{CLAUDE_CONFIG_DIR:-default}}\"\nif [ \"$1\" = \"auth\" ] && [ \"$2\" = \"status\" ]; then\n  case \"$cfg\" in\n    *canary*) printf '{{\"loggedIn\":false}}\\n'; exit 0 ;;\n  esac\n  printf 'status\\n' >> \"{}\"\n  sleep 0.25\n  printf '{{\"loggedIn\":true,\"authMethod\":\"claude.ai\",\"apiProvider\":\"firstParty\",\"email\":\"user1@example.com\",\"configDirectory\":\"%s\"}}\\n' \"$cfg\"\n  exit 0\nfi\nprintf 'MODEL_CALL:%s\\n' \"$*\" >> \"{}\"\nexit 99\n",
            status_log.display(),
            model_log.display()
        ),
    );

    let a1 = fx.create_account("acc-p1", "claude", "Primary").await;
    let a2 = fx.create_account("acc-p2", "claude", "Secondary").await;
    assert_eq!(a1["account"]["defaultDisplayNumber"], 1);
    assert_eq!(a2["account"]["defaultDisplayNumber"], 2);
    assert_eq!(a1["account"]["authGeneration"], 1);

    let (r1, r2, r3, r4) = tokio::join!(
        fx.api(
            Method::POST,
            "/api/provider-accounts/acc-p1/probe",
            Some(json!({}))
        ),
        fx.api(
            Method::POST,
            "/api/provider-accounts/acc-p1/probe",
            Some(json!({}))
        ),
        fx.api(
            Method::POST,
            "/api/provider-accounts/acc-p1/probe",
            Some(json!({}))
        ),
        fx.api(
            Method::POST,
            "/api/provider-accounts/acc-p1/probe",
            Some(json!({}))
        )
    );
    for (st, body) in [&r1, &r2, &r3, &r4] {
        assert_eq!(*st, StatusCode::OK, "{body}");
        assert_eq!(body["status"]["verificationState"], "verified");
    }
    let status_calls = fs::read_to_string(&status_log)
        .unwrap_or_default()
        .lines()
        .count();
    assert_eq!(
        status_calls, 1,
        "4 concurrent probe requests must coalesce to 1 official status check"
    );
    assert!(
        !model_log.exists(),
        "auth/usage probe must trigger 0 model calls"
    );

    let (st, renamed) = fx
        .api(
            Method::PATCH,
            "/api/provider-accounts/acc-p1",
            Some(json!({ "displayAlias": "업무용" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{renamed}");
    assert_eq!(renamed["account"]["displayAlias"], "업무용");
    assert_eq!(renamed["account"]["defaultDisplayNumber"], 1);
    assert_eq!(renamed["account"]["authGeneration"], 1);
    assert_eq!(renamed["status"]["verificationState"], "verified");

    let (dup_st, dup_body) = fx
        .api(
            Method::PATCH,
            "/api/provider-accounts/acc-p2",
            Some(json!({ "displayAlias": "업무용" })),
        )
        .await;
    assert_eq!(dup_st, StatusCode::CONFLICT, "{dup_body}");
    assert_eq!(dup_body["error"]["code"], "account_alias_conflict");

    let (res_st, res_body) = fx
        .api(
            Method::PATCH,
            "/api/provider-accounts/acc-p2",
            Some(json!({ "displayAlias": "계정 1" })),
        )
        .await;
    assert_eq!(res_st, StatusCode::CONFLICT, "{res_body}");
    assert_eq!(res_body["error"]["code"], "account_alias_conflict");

    let (reset_st, reset_body) = fx
        .api(
            Method::PATCH,
            "/api/provider-accounts/acc-p1",
            Some(json!({ "displayAlias": null })),
        )
        .await;
    assert_eq!(reset_st, StatusCode::OK, "{reset_body}");
    assert!(reset_body["account"]["displayAlias"].is_null());
    assert_eq!(reset_body["account"]["defaultDisplayNumber"], 1);
}

#[tokio::test]
async fn impact_seven_items_busy_disconnect_block_and_three_way_separation() {
    let fx = ServerFx::start("impact-sep", &[]).await;
    let started_flag = fx.sub("logs").join("turn-started");
    let release_flag = fx.sub("logs").join("turn-release");
    write_exec(
        &fx.sub("bin").join("claude"),
        &format!(
            "#!/bin/sh\nset -eu\ntouch \"{}\"\ni=0\nwhile [ ! -f \"{}\" ] && [ \"$i\" -lt 100 ]; do sleep 0.05; i=$((i+1)); done\nprintf '{{\"type\":\"result\",\"result\":\"done\",\"session_id\":\"s-1\"}}\\n'\n",
            started_flag.display(),
            release_flag.display()
        ),
    );

    fx.create_account("acc-i1", "claude", "Imp 1").await;
    fx.create_account("acc-i2", "claude", "Imp 2").await;
    let pid = fx.create_project("Impact Proj", "proj-a").await;
    let (st, proj_patched) = fx
        .api(
            Method::PATCH,
            &format!("/api/projects/{pid}"),
            Some(json!({ "defaultAccounts": { "claude": "acc-i1" } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{proj_patched}");
    assert_eq!(proj_patched["defaultAccounts"]["claude"], "acc-i1");

    let created = fx.create_session(&pid, "claude", None).await;
    let sid = created["sessionId"].as_str().unwrap().to_string();
    assert_eq!(
        created["session"]["accountId"], "acc-i1",
        "new conversation must resolve project defaultAccounts when accountId omitted"
    );

    let (st, impact_before) = fx
        .api(Method::GET, "/api/provider-accounts/acc-i1/impact", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{impact_before}");
    assert_eq!(impact_before["accountId"], "acc-i1");
    assert_eq!(impact_before["provider"], "claude");
    assert_eq!(
        impact_before["affectedProjects"].as_array().unwrap().len(),
        1
    );
    assert!(impact_before["affectedScheduledJobs"].is_array());
    assert!(impact_before["affectedAutomations"].is_array());
    assert_eq!(impact_before["blockingWork"]["runningTurns"], 0);
    assert_eq!(impact_before["blockingWork"]["pendingApprovals"], 0);
    assert_eq!(impact_before["preservedRecords"]["sessionCount"], 1);
    assert_eq!(
        impact_before["preservedRecords"]["usageRecordsPreserved"],
        true
    );
    assert_eq!(
        impact_before["capabilities"]["individualLogoutSupported"],
        true
    );
    assert_eq!(impact_before["capabilities"]["disconnectSupported"], true);

    fx.create_account("acc-agy-imp", "agy", "Agy Imp").await;
    let (agy_imp_st, agy_imp_body) = fx
        .api(
            Method::GET,
            "/api/provider-accounts/acc-agy-imp/impact",
            None,
        )
        .await;
    assert_eq!(agy_imp_st, StatusCode::OK, "{agy_imp_body}");
    assert_eq!(
        agy_imp_body["capabilities"]["individualLogoutSupported"],
        false
    );
    let (agy_logout_st, agy_logout_body) = fx
        .api(
            Method::POST,
            "/api/provider-accounts/acc-agy-imp/logout",
            Some(json!({})),
        )
        .await;
    assert_eq!(agy_logout_st, StatusCode::CONFLICT, "{agy_logout_body}");
    assert_eq!(
        agy_logout_body["error"]["code"],
        "account_logout_unsupported"
    );

    let (st, _) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "hold turn open" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    tokio::time::timeout(TIMEOUT, async {
        while !started_flag.exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("turn started");

    let (del_busy_st, del_busy_body) = fx
        .api(Method::DELETE, "/api/provider-accounts/acc-i1", None)
        .await;
    assert_eq!(del_busy_st, StatusCode::CONFLICT, "{del_busy_body}");
    assert_eq!(del_busy_body["error"]["code"], "account_switch_blocked");
    assert_eq!(del_busy_body["error"]["blockReason"], "turn_running");

    let (del_idle_st, del_idle_body) = fx
        .api(Method::DELETE, "/api/provider-accounts/acc-i2", None)
        .await;
    assert_eq!(del_idle_st, StatusCode::OK, "{del_idle_body}");

    fs::write(&release_flag, "go").unwrap();
    tokio::time::timeout(TIMEOUT, async {
        loop {
            let (_, d) = fx
                .api(Method::GET, &format!("/api/sessions/{sid}"), None)
                .await;
            if d["session"]["status"] != "running" {
                break;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("turn finished");

    let (logout_st, logout_body) = fx
        .api(
            Method::POST,
            "/api/provider-accounts/acc-i1/logout",
            Some(json!({})),
        )
        .await;
    assert_eq!(logout_st, StatusCode::CONFLICT, "{logout_body}");
    assert_eq!(logout_body["error"]["code"], "account_logout_unsupported");

    let (del_ok_st, del_ok_body) = fx
        .api(Method::DELETE, "/api/provider-accounts/acc-i1", None)
        .await;
    assert_eq!(del_ok_st, StatusCode::OK, "{del_ok_body}");
    assert!(
        fx.sub("data")
            .join("profiles")
            .join("acc-i1")
            .join("sentinel.json")
            .exists(),
        "disconnecting account from app must NOT delete CLI profile credentials"
    );

    let (_, proj_after) = fx
        .api(Method::GET, &format!("/api/projects/{pid}"), None)
        .await;
    assert!(
        proj_after["project"]["defaultAccounts"]
            .get("claude")
            .or_else(|| proj_after["defaultAccounts"].get("claude"))
            .is_none(),
        "disconnect must clear deleted account from project defaultAccounts: {proj_after}"
    );
    let (sess_st, _) = fx
        .api(Method::GET, &format!("/api/sessions/{sid}"), None)
        .await;
    assert_eq!(sess_st, StatusCode::OK, "session history must be preserved");
}

#[tokio::test]
async fn multi_account_login_gate_concurrent_guard_and_new_session_switch() {
    let fx_default = ServerFx::start("ma-cap-off", &[]).await;
    let (st, caps_off) = fx_default.api(Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK, "{caps_off}");
    assert_eq!(
        caps_off["capabilities"]["items"]["providers.multi_account_login"]["state"],
        "unavailable"
    );
    drop(fx_default);

    let fx = ServerFx::start(
        "ma-cap-on",
        &[("AFDESK_MULTI_ACCOUNT_LOGIN_AVAILABLE", "1")],
    )
    .await;
    let (st, caps_on) = fx.api(Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK, "{caps_on}");
    assert_eq!(
        caps_on["capabilities"]["items"]["providers.multi_account_login"]["state"],
        "available"
    );

    let started_flag = fx.sub("logs").join("c1-started");
    let release_flag = fx.sub("logs").join("c1-release");
    write_exec(
        &fx.sub("bin").join("claude"),
        &format!(
            "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\nset -eu\ncfg=\"${{CLAUDE_CONFIG_DIR:-default}}\"\nid=${{cfg##*/}}\nif [ \"$1\" = \"auth\" ] && [ \"$2\" = \"status\" ]; then\n  case \"$cfg\" in\n    *canary*) printf '{{\"loggedIn\":false}}\\n'; exit 0 ;;\n  esac\n  printf '{{\"loggedIn\":true,\"authMethod\":\"claude.ai\",\"apiProvider\":\"firstParty\",\"email\":\"%s@example.com\",\"configDirectory\":\"%s\"}}\\n' \"$id\" \"$cfg\"\n  exit 0\nfi\nif [ \"$id\" = \"acc-m1\" ]; then\n  touch \"{}\"\n  i=0\n  while [ ! -f \"{}\" ] && [ \"$i\" -lt 100 ]; do sleep 0.05; i=$((i+1)); done\nfi\nprintf '{{\"type\":\"result\",\"result\":\"ok-%s\",\"session_id\":\"s-%s\"}}\\n' \"$id\" \"$id\"\n",
            started_flag.display(),
            release_flag.display()
        ),
    );

    fx.create_account("acc-m1", "claude", "M1").await;
    fx.create_account("acc-m2", "claude", "M2").await;
    for aid in ["acc-m1", "acc-m2"] {
        let (st, p) = fx
            .api(
                Method::POST,
                &format!("/api/provider-accounts/{aid}/probe"),
                Some(json!({})),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{p}");
        assert_eq!(p["status"]["verificationState"], "verified");
    }

    let pid_a = fx.create_project("Proj A", "proj-a").await;
    let pid_b = fx.create_project("Proj B", "proj-b").await;
    let sid_a = fx.create_session(&pid_a, "claude", Some("acc-m1")).await["sessionId"]
        .as_str()
        .unwrap()
        .to_string();
    let sid_b = fx.create_session(&pid_b, "claude", Some("acc-m2")).await["sessionId"]
        .as_str()
        .unwrap()
        .to_string();

    let (st, _) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{sid_a}/messages"),
            Some(json!({ "text": "hold acc-m1" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    tokio::time::timeout(TIMEOUT, async {
        while !started_flag.exists() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("m1 started");

    let (conc_st, conc_body) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{sid_b}/messages"),
            Some(json!({ "text": "concurrent acc-m2 must succeed" })),
        )
        .await;
    assert_eq!(conc_st, StatusCode::OK, "{conc_body}");

    let non_concurrent_allow =
        af_desk_server::providers::account_capabilities_for_provider_id("agy")
            .supports_concurrent_multi_account();
    assert!(!non_concurrent_allow);
    let unknown_allow =
        af_desk_server::providers::account_capabilities_for_provider_id("provider-unconfigured")
            .supports_concurrent_multi_account();
    assert!(!unknown_allow);
    let guard_state = af_desk_server::routes_batch3::Batch3State::default();
    let _held = guard_state
        .try_reserve_active_account_turn("agy", "s-agy-1", "acc-agy-1", non_concurrent_allow)
        .expect("first turn allowed");
    assert_eq!(
        guard_state.try_reserve_active_account_turn(
            "agy",
            "s-agy-2",
            "acc-agy-2",
            non_concurrent_allow
        ),
        Err(af_desk_server::routes_batch3::AccountTurnReserveError::ConcurrentUnsupported)
    );

    let detail_b = tokio::time::timeout(TIMEOUT, async {
        loop {
            let (_, d) = fx
                .api(Method::GET, &format!("/api/sessions/{sid_b}"), None)
                .await;
            if d["session"]["status"] != "running" {
                break d;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("m2 completed concurrently while m1 held");
    assert_eq!(detail_b["turns"][0]["status"], "completed", "{detail_b}");

    fs::write(&release_flag, "go").unwrap();
    let detail_a = tokio::time::timeout(TIMEOUT, async {
        loop {
            let (_, d) = fx
                .api(Method::GET, &format!("/api/sessions/{sid_a}"), None)
                .await;
            if d["session"]["status"] != "running" {
                break d;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("m1 done");
    assert_eq!(detail_a["turns"][0]["status"], "completed", "{detail_a}");

    let (no_new_st, no_new_body) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{sid_a}/switch-account"),
            Some(json!({ "accountId": "acc-m2", "startNewSession": false })),
        )
        .await;
    assert_eq!(no_new_st, StatusCode::CONFLICT, "{no_new_body}");
    assert_eq!(
        no_new_body["error"]["code"],
        "account_switch_new_session_required"
    );

    let (ver_st, ver_body) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{sid_a}/switch-account"),
            Some(json!({ "accountId": "acc-m2", "expectedVersion": 999 })),
        )
        .await;
    assert_eq!(ver_st, StatusCode::CONFLICT, "{ver_body}");
    assert_eq!(ver_body["error"]["code"], "account_switch_blocked");
    assert_eq!(ver_body["error"]["blockReason"], "switch_conflict");

    let (sw_st, sw_body) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{sid_a}/switch-account"),
            Some(json!({ "accountId": "acc-m2", "expectedVersion": 1 })),
        )
        .await;
    assert_eq!(sw_st, StatusCode::OK, "{sw_body}");
    assert_eq!(sw_body["accountId"], "acc-m2");
    assert_eq!(sw_body["preservedSourceSessionId"], sid_a);
    assert_ne!(sw_body["session"]["id"], sid_a);
    assert_eq!(sw_body["session"]["purpose"], "multi-account retention e2e");
    assert_ne!(sw_body["session"]["title"], sw_body["session"]["purpose"]);
    assert_eq!(sw_body["autoSwitchOnLimit"], false);
    assert!(sw_body["turn"].is_null());
}

#[tokio::test]
async fn mobile_section_7_6_403_layers_and_readonly_defense_in_depth() {
    let fx = ServerFx::start("mobile-76", &[]).await;
    fx.create_account("acc-mob-1", "claude", "Mob 1").await;
    fx.create_account("acc-mob-2", "claude", "Mob 2").await;
    let pid_a = fx.create_project("Mobile Allowed", "proj-a").await;
    let pid_b = fx.create_project("Mobile Disallowed", "proj-b").await;
    let sid_a = fx.create_session(&pid_a, "claude", Some("acc-mob-1")).await["sessionId"]
        .as_str()
        .unwrap()
        .to_string();
    let sid_b = fx.create_session(&pid_b, "claude", Some("acc-mob-1")).await["sessionId"]
        .as_str()
        .unwrap()
        .to_string();

    let (std_tok, std_session_id) = fx
        .pair_mobile("dev-std-1", "mobile:standard", &[&pid_a])
        .await;
    let (ro_tok, _ro_session_id) = fx
        .pair_mobile("dev-ro-1", "mobile:readonly", &[&pid_a])
        .await;

    for (tok, expected_write_code) in [(&std_tok, "owner_required"), (&ro_tok, "forbidden")] {
        let (st, list) = fx
            .api_bearer(Method::GET, "/api/provider-accounts", None, tok)
            .await;
        assert_eq!(st, StatusCode::OK, "{list}");

        for (method, path, body) in [
            (
                Method::POST,
                "/api/provider-accounts",
                Some(json!({ "id": "acc-bad", "providerKind": "claude", "label": "X" })),
            ),
            (
                Method::PATCH,
                "/api/provider-accounts/acc-mob-1",
                Some(json!({ "displayAlias": "hacked" })),
            ),
            (Method::DELETE, "/api/provider-accounts/acc-mob-1", None),
            (
                Method::POST,
                "/api/provider-accounts/acc-mob-1/logout",
                Some(json!({})),
            ),
            (
                Method::POST,
                "/api/provider-accounts/acc-mob-1/probe",
                Some(json!({})),
            ),
            (Method::GET, "/api/provider-accounts/acc-mob-1/impact", None),
            (Method::GET, "/api/provider-accounts/active-env", None),
            (Method::GET, "/api/providers/claude/update", None),
        ] {
            let (st, err) = fx.api_bearer(method, path, body, tok).await;
            assert_eq!(st, StatusCode::FORBIDDEN, "{path}: {err}");
            assert_eq!(err["error"]["code"], "forbidden", "{path}: {err}");
        }

        let (proj_st, proj_err) = fx
            .api_bearer(
                Method::PATCH,
                &format!("/api/projects/{pid_a}"),
                Some(json!({ "defaultAccounts": { "claude": "acc-mob-2" } })),
                tok,
            )
            .await;
        assert_eq!(proj_st, StatusCode::FORBIDDEN, "{proj_err}");
        assert_eq!(proj_err["error"]["code"], expected_write_code);

        let (set_st, set_err) = fx
            .api_bearer(
                Method::PATCH,
                "/api/settings",
                Some(json!({ "mobile": { "allowConversationAccountSwitch": true } })),
                tok,
            )
            .await;
        assert_eq!(set_st, StatusCode::FORBIDDEN, "{set_err}");
        assert_eq!(set_err["error"]["code"], expected_write_code);
    }

    let (off_st, off_err) = fx
        .api_bearer(
            Method::POST,
            &format!("/api/sessions/{sid_a}/switch-account"),
            Some(json!({ "accountId": "acc-mob-2" })),
            &std_tok,
        )
        .await;
    assert_eq!(off_st, StatusCode::FORBIDDEN, "{off_err}");
    assert_eq!(off_err["error"]["code"], "mobile_account_switch_forbidden");

    let (en_st, en_body) = fx
        .api(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "mobile": { "allowConversationAccountSwitch": true } })),
        )
        .await;
    assert_eq!(en_st, StatusCode::OK, "{en_body}");
    assert_eq!(en_body["mobile"]["allowConversationAccountSwitch"], true);

    let (other_st, other_err) = fx
        .api_bearer(
            Method::POST,
            &format!("/api/sessions/{sid_b}/switch-account"),
            Some(json!({ "accountId": "acc-mob-2" })),
            &std_tok,
        )
        .await;
    assert_eq!(other_st, StatusCode::FORBIDDEN, "{other_err}");
    assert_eq!(
        other_err["error"]["code"],
        "mobile_account_switch_forbidden"
    );

    let (ro_st, ro_err) = fx
        .api_bearer(
            Method::POST,
            &format!("/api/sessions/{sid_a}/switch-account"),
            Some(json!({ "accountId": "acc-mob-2" })),
            &ro_tok,
        )
        .await;
    assert_eq!(ro_st, StatusCode::FORBIDDEN, "{ro_err}");
    assert_eq!(
        ro_err["error"]["code"], "forbidden",
        "mobile:readonly must always receive 403 forbidden even when allowConversationAccountSwitch is true"
    );

    let (active_env_st, active_env_before) = fx
        .api(Method::GET, "/api/provider-accounts/active-env", None)
        .await;
    assert_eq!(active_env_st, StatusCode::OK, "{active_env_before}");

    let (ok_st, ok_body) = fx
        .api_bearer(
            Method::POST,
            &format!("/api/sessions/{sid_a}/switch-account"),
            Some(json!({ "accountId": "acc-mob-2" })),
            &std_tok,
        )
        .await;
    assert_eq!(ok_st, StatusCode::OK, "{ok_body}");
    assert_eq!(ok_body["accountId"], "acc-mob-2");

    let (active_env_after_st, active_env_after) = fx
        .api(Method::GET, "/api/provider-accounts/active-env", None)
        .await;
    assert_eq!(active_env_after_st, StatusCode::OK, "{active_env_after}");
    assert_eq!(active_env_after, active_env_before);

    let (dis_st, dis_body) = fx
        .api(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "mobile": { "allowConversationAccountSwitch": false } })),
        )
        .await;
    assert_eq!(dis_st, StatusCode::OK, "{dis_body}");
    assert_eq!(dis_body["mobile"]["allowConversationAccountSwitch"], false);

    let (false_st, false_err) = fx
        .api_bearer(
            Method::POST,
            &format!("/api/sessions/{sid_a}/switch-account"),
            Some(json!({ "accountId": "acc-mob-1" })),
            &std_tok,
        )
        .await;
    assert_eq!(false_st, StatusCode::FORBIDDEN, "{false_err}");
    assert_eq!(
        false_err["error"]["code"],
        "mobile_account_switch_forbidden"
    );

    let (rev_st, rev_body) = fx
        .api(
            Method::DELETE,
            &format!("/api/network/devices/{std_session_id}"),
            None,
        )
        .await;
    assert_eq!(rev_st, StatusCode::OK, "{rev_body}");

    let (unauth_st, unauth_body) = fx
        .api_bearer(Method::GET, "/api/provider-accounts", None, &std_tok)
        .await;
    assert_eq!(unauth_st, StatusCode::UNAUTHORIZED, "{unauth_body}");

    let (owner_st, owner_accounts) = fx.api(Method::GET, "/api/provider-accounts", None).await;
    assert_eq!(owner_st, StatusCode::OK, "{owner_accounts}");
    assert_eq!(owner_accounts["accounts"].as_array().unwrap().len(), 2);
}

#[tokio::test]
async fn host_restart_reconnect_and_legacy_backup_restore_zero_auto_switch() {
    let mut fx1 = ServerFx::start("restart-legacy", &[]).await;
    let root = fx1.root.clone();
    let logs = fx1.sub("logs");
    write_exec(
        &fx1.sub("bin").join("claude"),
        &format!(
            "#!/bin/sh\nset -eu\nid=$(basename \"${{CLAUDE_CONFIG_DIR:-default}}\")\nprintf '%s\\n' \"$id\" >> \"{}/claude-$id.log\"\nprintf '%s\\n' '{{\"type\":\"result\",\"is_error\":true,\"result\":\"You'\\''ve hit your limit · resets 2099-01-01T00:00:00Z\"}}'\nexit 0\n",
            logs.display()
        ),
    );

    fx1.create_account("acc-r1", "claude", "R1").await;
    fx1.create_account("acc-r2", "claude", "R2").await;
    let pid = fx1.create_project("Restart Proj", "proj-a").await;
    let sid = fx1.create_session(&pid, "claude", Some("acc-r1")).await["sessionId"]
        .as_str()
        .unwrap()
        .to_string();

    fs::write(
        fx1.sub("data").join("settings.json"),
        serde_json::to_string_pretty(&json!({
            "providers": {
                "autoSwitchOnLimit": true,
                "accountFailover": {
                    "claude": {
                        "autoSwitchOnLimit": true,
                        "backupAccountIds": ["acc-r2"],
                        "autoDowngradeModelOnLimit": true,
                        "fallbackModels": ["claude-sonnet-4-5"]
                    }
                }
            }
        }))
        .unwrap(),
    )
    .unwrap();

    fx1.keep_root_on_drop = true;
    drop(fx1);

    let new_token = "multi-account-retention-rotated-token-9876543210";
    let fx2 = ServerFx::start_in_root(root.clone(), new_token, &[]).await;

    let (old_tok_st, _) = fx2
        .api_bearer(Method::GET, "/api/provider-accounts", None, TEST_TOKEN)
        .await;
    assert_eq!(
        old_tok_st,
        StatusCode::UNAUTHORIZED,
        "stale token from previous launch must fail closed after restart"
    );

    let (set_st, settings) = fx2.api(Method::GET, "/api/settings", None).await;
    assert_eq!(set_st, StatusCode::OK, "{settings}");
    assert_eq!(
        settings["providers"]["accountFailover"]["claude"]["autoSwitchOnLimit"],
        false
    );
    assert_eq!(
        settings["providers"]["accountFailover"]["claude"]["backupAccountIds"],
        json!([])
    );

    let (_, detail_after_restart) = fx2
        .api(Method::GET, &format!("/api/sessions/{sid}"), None)
        .await;
    assert_eq!(
        detail_after_restart["turns"].as_array().unwrap().len(),
        0,
        "host restart must not auto-send any turns"
    );

    let limit_detail = fx2.send_and_wait(&sid, "trigger limit after restore").await;
    assert_eq!(
        limit_detail["turns"].as_array().unwrap().last().unwrap()["status"],
        "failed"
    );
    assert_eq!(limit_detail["session"]["accountId"], "acc-r1");
    assert_eq!(
        fs::read_to_string(logs.join("claude-acc-r1.log"))
            .unwrap_or_default()
            .lines()
            .count(),
        1
    );
    assert!(
        !logs.join("claude-acc-r2.log").exists(),
        "legacy backup restore must produce 0 auto-switches"
    );

    let db = DeskDb::open(&fx2.sub("data").join("agentflow.db"), None).expect("db");
    let events = db.list_events_after(0, 200).expect("events");
    assert!(!events.iter().any(|e| e.event_type == "provider.failover"));
}

const RECORDING_CLI: &str = r##"#!/usr/bin/python3
import json, os, re, sys, time

ROOT = "__ROOT__"
NAME = os.path.basename(sys.argv[0])
ARGS = sys.argv[1:]
HOME_VAR = {"claude": "CLAUDE_CONFIG_DIR", "codex": "CODEX_HOME", "agy": "AGY_HOME"}[NAME]
PLACES = [os.environ.get(HOME_VAR) or ""]
if NAME == "agy":
    PLACES += [os.environ.get("HOME", ""), " ".join(ARGS)]
FOUND = next(filter(None, (re.search(r"/profiles/(acc-[^/ ]+)", place) for place in PLACES)), None)
ACCOUNT = FOUND.group(1) if FOUND else "host"
KNOWN = FOUND or PLACES[0] in ("", os.environ.get("HOME", "") + "/.codex")
LOGGED_OUT = os.path.exists(os.path.join(ROOT, f"logged-out-{ACCOUNT}"))


def record(text):
    with open(os.path.join(ROOT, "calls"), "a+") as log:
        log.write(json.dumps({"cli": NAME, "account": ACCOUNT, "text": text,
                              "key": os.environ.get("ANTHROPIC_API_KEY", "")}) + "\n")
        log.seek(0)
        return len(log.readlines())


def emit(value):
    print(json.dumps(value), flush=True)


def required(sent):
    if not sent:
        sys.stderr.write("fake cli: empty input\n")
        sys.exit(97)
    return sent


def answer(mid, result):
    emit({"jsonrpc": "2.0", "id": mid, "result": result})


def messages():
    for raw in sys.stdin:
        try:
            yield json.loads(raw)
        except ValueError:
            pass


if "--version" in ARGS:
    print({"claude": "2.1.300 (Claude Code)", "codex": "codex-cli 0.179.0", "agy": "agy 1.6.1"}[NAME])
elif NAME == "claude" and ARGS[:2] == ["auth", "status"]:
    signed_out = os.path.exists(os.path.join(ROOT, f"signed-out-{ACCOUNT}"))
    emit({"loggedIn": "canary" not in PLACES[0] and not signed_out, "authMethod": "claude.ai", "apiProvider": "firstParty",
          "email": f"{ACCOUNT}@example.com", "orgId": f"org-{ACCOUNT}", "configDirectory": PLACES[0],
          "subscriptionType": "max"})
elif NAME == "claude" and ARGS[:1] == ["--print"]:
    sys.stdin.readline()
    emit({"type": "control_response", "response": {"subtype": "success", "request_id": "req_1", "response": {
        "models": [{"value": "default", "displayName": "Default"}]}}})
elif NAME == "claude" and ("-p" in ARGS or "--print" in ARGS):
    after = ARGS[ARGS.index("-p") + 1:] if "-p" in ARGS else []
    typed = bool(after) and not after[0].startswith("--")
    number = record(" ".join(ARGS) + ("" if typed else required(sys.stdin.read())))
    while os.path.exists(os.path.join(ROOT, "hold")):
        time.sleep(0.005)
    if os.path.exists(os.path.join(ROOT, f"broken-{ACCOUNT}")):
        sys.stderr.write("fake cli: broken\n")
        sys.exit(1)
    if LOGGED_OUT:
        emit({"type": "assistant", "message": {"id": "m1", "model": "claude", "content": [],
                                               "usage": {"input_tokens": 0, "output_tokens": 0}}})
        sys.stderr.write("HTTP 401 token_expired: Please log in again\n")
        sys.exit(1)
    emit({"type": "result", "subtype": "success", "is_error": False, "result": "answer",
          "session_id": f"claude-{number}"})
elif NAME == "codex" and ARGS[:2] == ["login", "status"]:
    print("Logged in using ChatGPT" if KNOWN else "Not logged in")
    sys.exit(0 if KNOWN else 1)
elif NAME == "codex" and ARGS[:1] == ["app-server"]:
    for message in messages():
        method, mid = message.get("method"), message.get("id")
        if method == "initialize":
            answer(mid, {"codexHome": PLACES[0]})
        elif method == "config/read":
            answer(mid, {"config": {"cli_auth_credentials_store": "file"}})
        elif method == "account/read" and not KNOWN:
            answer(mid, {"requiresOpenaiAuth": True, "account": None})
        elif method == "account/read":
            answer(mid, {"requiresOpenaiAuth": True, "userId": f"user-{ACCOUNT}",
                         "workspaceRouting": {"chatgptAccountId": f"org-{ACCOUNT}"},
                         "account": {"type": "chatgpt", "email": f"{ACCOUNT}@example.com",
                                     "planType": "pro", "workspaceName": "ws"}})
        elif method == "model/list":
            answer(mid, {"data": [{"model": "gpt-5.4", "displayName": "GPT-5.4", "isDefault": True}]})
        elif method == "account/rateLimits/read":
            answer(mid, {"ordinaryUsageAllowed": True, "rateLimits": {"limitId": "codex", "primary": {
                "usedPercent": 1, "windowDurationMins": 300, "resetsAt": 4102444800}}})
elif NAME == "codex" and "exec" in ARGS:
    number = record(" ".join(ARGS) + (required(sys.stdin.read()) if ARGS[-1] == "-" else ""))
    while os.path.exists(os.path.join(ROOT, "hold")):
        time.sleep(0.005)
    if LOGGED_OUT:
        sys.stderr.write("401 Unauthorized: not logged in\n")
        sys.exit(1)
    emit({"type": "thread.started", "thread_id": f"codex-{number}"})
    emit({"type": "item.completed", "item": {"id": "m1", "type": "agent_message", "text": "answer"}})
    emit({"type": "turn.completed", "usage": {"input_tokens": 1, "cached_input_tokens": 0, "output_tokens": 1}})
elif NAME == "agy" and "acp" in ARGS:
    session = None
    for message in messages():
        method, mid = message.get("method"), message.get("id")
        if mid is None or method is None:
            continue
        if method == "initialize":
            answer(mid, {"protocolVersion": 1, "agentCapabilities": {
                "loadSession": True, "sessionCapabilities": {"resume": {}, "close": {}}}})
        elif method in ("session/new", "session/resume", "session/load"):
            session = message["params"].get("sessionId") or f"agy-{os.getpid()}"
            answer(mid, {"sessionId": session})
        elif method == "session/prompt":
            required("".join(part.get("text", "") for part in message["params"]["prompt"]))
            record(json.dumps(message["params"]["prompt"], ensure_ascii=False))
            while os.path.exists(os.path.join(ROOT, "hold")):
                time.sleep(0.005)
            emit({"jsonrpc": "2.0", "method": "session/update", "params": {"sessionId": session, "update": {
                "sessionUpdate": "agent_message_chunk", "content": {"type": "text", "text": "answer"}}}})
            answer(mid, {"stopReason": "end_turn"})
        else:
            answer(mid, {})
            if method == "session/close":
                break
"##;

fn picks_host_login(text: &str) -> Value {
    json!({
        "text": text,
        "modelSelection": {
            "provider": "claude", "accountId": "host:claude", "model": "default"
        }
    })
}

const EARLIER_TEXT: &str = "EARLIER-PRIVATE-TEXT";
const RECORDED_PROVIDERS: [&str; 3] = ["claude", "codex", "agy"];

impl ServerFx {
    async fn start_recording(tag: &str, multi_account: bool) -> Self {
        let multi: &[(&str, &str)] = &[("AFDESK_MULTI_ACCOUNT_LOGIN_AVAILABLE", "1")];
        Self::start_recording_with(tag, if multi_account { multi } else { &[] }).await
    }

    async fn start_recording_with(tag: &str, env: &[(&str, &str)]) -> Self {
        let root = Self::create_root(tag);
        let script = RECORDING_CLI.replace("__ROOT__", &root.display().to_string());
        for name in RECORDED_PROVIDERS {
            write_exec(&root.join("bin").join(name), &script);
        }
        write_exec(&root.join("bin").join("security"), "#!/bin/sh\nexit 44\n");
        let disabled_bin = root.join("disabled-discovery-bin").display().to_string();
        let mut owned_env = vec![(
            "AFDESK_DISABLE_LIVE_MODEL_DISCOVERY".to_string(),
            "0".to_string(),
        )];
        for provider in af_desk_server::providers::SupportedProvider::ALL {
            let key = format!(
                "AFDESK_TEST_DISCOVERY_BIN_{}",
                provider.id().to_ascii_uppercase()
            );
            let value = if RECORDED_PROVIDERS.contains(&provider.id()) {
                root.join("bin")
                    .join(provider.descriptor().binary_name)
                    .display()
                    .to_string()
            } else {
                disabled_bin.clone()
            };
            owned_env.push((key, value));
        }
        let mut env_refs: Vec<(&str, &str)> = owned_env
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        env_refs.extend_from_slice(env);
        Self::start_in_root(root, TEST_TOKEN, &env_refs).await
    }

    fn received(&self) -> Vec<Value> {
        fs::read_to_string(self.sub("calls"))
            .unwrap_or_default()
            .lines()
            .map(|line| serde_json::from_str(line).expect("recorded call"))
            .collect()
    }

    async fn chat_with_earlier_text(&self, project: &str, provider: &str) -> String {
        let made = self.create_session(project, provider, None).await;
        let chat = made["sessionId"].as_str().expect("chat").to_string();
        let first = self.send_and_wait(&chat, EARLIER_TEXT).await;
        assert_eq!(first["turns"][0]["status"], "completed", "{first}");
        chat
    }

    async fn create_helper_bot(&self) {
        let (st, bot) = self
            .api(
                Method::POST,
                "/api/bots",
                Some(json!({
                    "botId": "bot-helper",
                    "slug": "helper",
                    "displayName": "Helper",
                    "role": "assistant",
                    "agentHarness": "codex",
                    "subagentConfig": { "mode": "off" }
                })),
            )
            .await;
        assert!(st.is_success(), "{bot}");
    }

    async fn verify_account(&self, id: &str, provider: &str) {
        self.create_account(id, provider, id).await;
        let (st, probed) = self
            .api(
                Method::POST,
                &format!("/api/provider-accounts/{id}/probe?refresh=manual"),
                Some(json!({ "refresh": "manual" })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{probed}");
    }
}

#[tokio::test]
async fn chat_without_a_chosen_account_keeps_its_login_when_an_account_is_added() {
    let cases: Vec<_> = [false, true]
        .into_iter()
        .flat_map(|multi_account| {
            RECORDED_PROVIDERS
                .into_iter()
                .map(move |provider| (multi_account, provider))
        })
        .collect();
    join_all(
        cases
            .into_iter()
            .map(|(multi_account, provider)| async move {
                let fx = ServerFx::start_recording("keep-login", multi_account).await;
                let project = fx.create_project("Keep", "proj-a").await;
                let chat = fx.chat_with_earlier_text(&project, provider).await;
                let unused = fx.create_session(&project, provider, None).await["sessionId"]
                    .as_str()
                    .expect("unused chat")
                    .to_string();
                fx.create_account("acc-later", provider, "Later").await;

                for text in ["second question", "third question"] {
                    let detail = fx.send_and_wait(&chat, text).await;
                    let last = detail["turns"].as_array().expect("turns").last().cloned();
                    assert_eq!(last.expect("turn")["status"], "completed", "{detail}");
                    assert!(detail["session"]["accountId"].is_null(), "{detail}");
                }
                let received = fx.received();
                assert_eq!(received.len(), 3, "{provider}: {received:?}");
                assert!(
                    received.iter().all(|call| call["account"] == "host"),
                    "{provider} multi={multi_account}: {received:?}"
                );

                if !multi_account {
                    fx.send_and_wait(&unused, "first words").await;
                    let received = fx.received();
                    let first = received.last().expect("first call of the unused chat");
                    assert_eq!(first["account"], "acc-later", "{provider}: {first}");
                }
            }),
    )
    .await;
}

#[tokio::test]
async fn changing_the_provider_by_message_keeps_each_providers_own_login() {
    join_all(
        [("claude", "codex"), ("codex", "agy"), ("agy", "claude")]
            .into_iter()
            .map(|(first, second)| async move {
                let fx = ServerFx::start_recording("provider-trip", false).await;
                let project = fx.create_project("Trip", "proj-a").await;
                let chat = fx.chat_with_earlier_text(&project, first).await;
                fx.create_account("acc-second", second, "Second").await;
                fx.create_account("acc-later", first, "Later").await;
                for (provider, account) in [(second, "acc-second"), (first, "host")] {
                    let detail = fx
                        .post_and_wait(
                            &chat,
                            json!({
                                "text": "next question",
                                "modelSelection": { "provider": provider, "model": "default" }
                            }),
                        )
                        .await;
                    let last = detail["turns"].as_array().expect("turns").last().cloned();
                    assert_eq!(last.expect("turn")["status"], "completed", "{detail}");
                    assert_eq!(detail["session"]["provider"], provider, "{detail}");
                    let received = fx.received();
                    let call = received.last().expect("call");
                    assert_eq!(call["cli"], provider, "{received:?}");
                    assert_eq!(call["account"], account, "{first}: {received:?}");
                }
            }),
    )
    .await;
}

#[tokio::test]
async fn a_logged_out_host_is_not_kept_after_another_provider_answered() {
    let fx = ServerFx::start_recording("logged-out-second", false).await;
    let project = fx.create_project("Second", "proj-a").await;
    let chat = fx.chat_with_earlier_text(&project, "codex").await;
    fs::write(fx.sub("logged-out-host"), "").expect("log out host");
    let choose = json!({ "provider": "claude", "model": "default" });
    let failed = fx
        .post_and_wait(&chat, json!({ "text": "hello", "modelSelection": choose }))
        .await;
    assert_eq!(failed["turns"][1]["error"]["code"], "auth_required");

    fx.create_account("acc-later", "claude", "Later").await;
    let answered = fx.send_and_wait(&chat, "hello again").await;
    assert_eq!(answered["turns"][2]["status"], "completed", "{answered}");
    assert_eq!(fx.received().last().expect("call")["account"], "acc-later");
}

impl ServerFx {
    async fn wait_for_turn(&self, chat: &str, turn: usize, status: &str) -> Value {
        let path = format!("/api/sessions/{chat}");
        tokio::time::timeout(TIMEOUT, async {
            loop {
                let (_, detail) = self.api(Method::GET, &path, None).await;
                if detail["turns"][turn]["status"] == status
                    && detail["session"]["status"] != "running"
                {
                    return detail;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("turn reaches the status")
    }

    async fn wait_for_calls(&self, account: &str, count: usize) {
        tokio::time::timeout(TIMEOUT, async {
            while self
                .received()
                .iter()
                .filter(|call| call["account"] == account)
                .count()
                < count
            {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("provider is called with the account")
    }

    async fn expect_account_unavailable(&self, chat: &str) {
        let path = format!("/api/sessions/{chat}");
        let calls = self.received().len();
        let (_, before) = self.api(Method::GET, &path, None).await;
        for action in ["messages", "respond"] {
            let (st, refused) = self
                .api(
                    Method::POST,
                    &format!("{path}/{action}"),
                    Some(json!({ "text": "must not be kept" })),
                )
                .await;
            assert_eq!(st, StatusCode::CONFLICT, "{refused}");
            assert_eq!(refused["error"]["code"], "account_unavailable", "{refused}");
            assert_eq!(
                refused["error"]
                    .as_object()
                    .map(|error| error.keys().collect::<Vec<_>>()),
                Some(vec![&"code".to_string(), &"message".to_string()])
            );
        }
        let (_, after) = self.api(Method::GET, &path, None).await;
        assert_eq!(after["turns"], before["turns"]);
        assert_eq!(after["items"], before["items"]);
        assert_eq!(self.received().len(), calls, "{:?}", self.received());
    }
}

#[tokio::test]
async fn chat_stops_when_its_account_is_gone_and_continues_on_the_login_the_user_picks() {
    let first = RECORDED_PROVIDERS[0];
    let cases: Vec<_> = RECORDED_PROVIDERS
        .into_iter()
        .map(|provider| (provider, true, false))
        .chain([(first, false, false), (first, false, true)])
        .collect();
    let sem = Arc::new(Semaphore::new(6));
    join_all(cases.into_iter().map(|(provider, removed, pinned)| {
        let sem = Arc::clone(&sem);
        async move {
            let _permit = sem.acquire().await.expect("semaphore");
            let case = format!("{provider} removed={removed} pinned={pinned}");
            let fx = ServerFx::start_recording("account-gone", false).await;
            let project = fx.create_project("Gone", "proj-a").await;
            fx.create_account("acc-used", provider, "Used").await;
            let made = fx
                .create_session(&project, provider, pinned.then_some("acc-used"))
                .await;
            let chat = made["sessionId"].as_str().expect("chat").to_string();
            let first = fx.send_and_wait(&chat, EARLIER_TEXT).await;
            assert_eq!(first["turns"][0]["status"], "completed", "{case}: {first}");
            assert_eq!(fx.received()[0]["account"], "acc-used", "{case}");
            fx.create_account("acc-other", provider, "Other").await;

            let account = "/api/provider-accounts/acc-used";
            let (st, gone) = if removed {
                fx.api(Method::DELETE, account, None).await
            } else {
                fx.api(Method::PATCH, account, Some(json!({ "enabled": false })))
                    .await
            };
            assert_eq!(st, StatusCode::OK, "{case}: {gone}");
            fx.expect_account_unavailable(&chat).await;

            let path = format!("/api/sessions/{chat}");
            let (st, picked) = fx
                .api(
                    Method::PATCH,
                    &path,
                    Some(json!({ "accountId": "acc-other" })),
                )
                .await;
            assert_eq!(st, StatusCode::OK, "{case}: {picked}");
            let answered = fx.send_and_wait(&chat, "second question").await;
            assert_eq!(
                answered["turns"][1]["status"], "completed",
                "{case}: {answered}"
            );
            assert_eq!(fx.received()[1]["account"], "acc-other", "{case}");

            let (st, gone) = fx
                .api(Method::DELETE, "/api/provider-accounts/acc-other", None)
                .await;
            assert_eq!(st, StatusCode::OK, "{case}: {gone}");
            fx.expect_account_unavailable(&chat).await;
            let (st, picked) = fx
                .api(
                    Method::PATCH,
                    &path,
                    Some(json!({ "accountId": format!("default:{provider}") })),
                )
                .await;
            assert_eq!(st, StatusCode::OK, "{case}: {picked}");
            fx.create_account("acc-later", provider, "Later").await;
            let answered = fx.send_and_wait(&chat, "third question").await;
            assert_eq!(
                answered["turns"][2]["status"], "completed",
                "{case}: {answered}"
            );
            assert_eq!(fx.received()[2]["account"], "host", "{case}");
        }
    }))
    .await;
}

#[tokio::test]
async fn chat_whose_only_account_is_gone_continues_on_the_picked_default_login() {
    let fx = ServerFx::start_recording("host-left", true).await;
    let project = fx.create_project("Left", "proj-a").await;
    fx.verify_account("acc-used", "codex").await;
    let chat = fx.chat_with_earlier_text(&project, "codex").await;
    assert_eq!(fx.received()[0]["account"], "acc-used");
    let (st, gone) = fx
        .api(Method::DELETE, "/api/provider-accounts/acc-used", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{gone}");
    fx.expect_account_unavailable(&chat).await;

    let path = format!("/api/sessions/{chat}");
    let (st, sent) = fx
        .api(
            Method::POST,
            &format!("{path}/messages"),
            Some(json!({
                "text": "second question",
                "modelSelection": {
                    "provider": "codex", "accountId": "host:codex", "model": "default"
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{sent}");
    tokio::time::timeout(TIMEOUT, async {
        while fx.api(Method::GET, &path, None).await.1["turns"][1]["status"] != "completed" {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("answer on the default login");
    let answered = fx.send_and_wait(&chat, "third question").await;
    assert_eq!(answered["turns"][2]["status"], "completed", "{answered}");
    let received = fx.received();
    assert_eq!(received.len(), 3, "{received:?}");
    assert!(received[1..].iter().all(|call| call["account"] == "host"));
}

#[tokio::test]
async fn a_called_bot_still_answers_when_the_chat_account_is_gone() {
    let fx = ServerFx::start_recording("bot-call", false).await;
    let project = fx.create_project("Bot", "proj-a").await;
    fx.create_account("acc-used", "claude", "Used").await;
    fx.create_helper_bot().await;
    let chat = fx.chat_with_earlier_text(&project, "claude").await;
    assert_eq!(fx.received()[0]["account"], "acc-used");
    let (st, gone) = fx
        .api(Method::DELETE, "/api/provider-accounts/acc-used", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{gone}");
    fx.expect_account_unavailable(&chat).await;

    let answered = fx.send_and_wait(&chat, "@helper check this").await;
    assert_eq!(answered["turns"][1]["status"], "completed", "{answered}");
    let received = fx.received();
    assert_eq!(received.len(), 2, "{received:?}");
    assert_eq!(received[1]["cli"], "codex", "{received:?}");
    fx.expect_account_unavailable(&chat).await;
}

#[tokio::test]
async fn a_bot_call_with_a_picked_default_login_does_not_change_the_chat_login() {
    let fx = ServerFx::start_recording("bot-pick", false).await;
    let project = fx.create_project("BotPick", "proj-a").await;
    fx.create_account("acc-used", "claude", "Used").await;
    fx.create_helper_bot().await;
    let chat = fx.chat_with_earlier_text(&project, "claude").await;
    let called = fx
        .post_and_wait(&chat, picks_host_login("@helper check this"))
        .await;
    assert_eq!(called["turns"][1]["status"], "completed", "{called}");
    assert_eq!(fx.received()[1]["cli"], "claude", "{:?}", fx.received());
    assert_eq!(fx.received()[1]["account"], "host", "{:?}", fx.received());
    let answered = fx.send_and_wait(&chat, "next question").await;
    assert_eq!(answered["turns"][2]["status"], "completed", "{answered}");
    let received = fx.received();
    assert_eq!(received.len(), 3, "{received:?}");
    assert_eq!(received[2]["account"], "acc-used", "{received:?}");
}

#[tokio::test]
async fn a_bot_call_with_a_picked_default_login_keeps_the_chosen_account() {
    join_all(
        [("claude", false), ("claude", true), ("codex", false)]
            .into_iter()
            .map(|(provider, queued)| async move {
                let fx = ServerFx::start_recording("bot-keeps", false).await;
                let project = fx.create_project("Keeps", "proj-a").await;
                fx.create_account("acc-other", provider, "Other").await;
                fx.create_account("acc-used", provider, "Used").await;
                fx.create_helper_bot().await;
                let made = fx
                    .create_session(&project, provider, Some("acc-used"))
                    .await;
                let chat = made["sessionId"].as_str().expect("chat");
                let path = format!("/api/sessions/{chat}");
                let first = fx.send_and_wait(chat, EARLIER_TEXT).await;
                assert_eq!(first["turns"][0]["status"], "completed", "{first}");
                let call_bot = json!({
                    "text": "@helper check this",
                    "modelSelection": {
                        "provider": provider,
                        "accountId": format!("host:{provider}"),
                        "model": "default"
                    }
                });
                let called = if queued {
                    fs::write(fx.sub("hold"), "").expect("hold the running turn");
                    for message in [json!({ "text": "running question" }), call_bot] {
                        let (st, sent) = fx
                            .api(Method::POST, &format!("{path}/messages"), Some(message))
                            .await;
                        assert_eq!(st, StatusCode::OK, "{sent}");
                    }
                    let (_, waiting) = fx.api(Method::GET, &path, None).await;
                    assert_eq!(waiting["turns"][2]["status"], "queued", "{waiting}");
                    fs::remove_file(fx.sub("hold")).expect("release the running turn");
                    fx.wait_for_turn(chat, 2, "completed").await
                } else {
                    fx.post_and_wait(chat, call_bot).await
                };
                let turns = called["turns"].as_array().expect("turns").len();
                assert_eq!(
                    called["turns"][turns - 1]["status"],
                    "completed",
                    "{called}"
                );
                assert_eq!(
                    called["session"]["accountId"], "acc-used",
                    "{provider} queued={queued}: {called}"
                );
                let answered = fx.send_and_wait(chat, "next question").await;
                assert_eq!(
                    answered["turns"][turns]["status"], "completed",
                    "{answered}"
                );
                let accounts: Vec<_> = fx
                    .received()
                    .iter()
                    .map(|call| call["account"].clone())
                    .collect();
                let mut expected = vec!["acc-used", "host", "acc-used"];
                if queued {
                    expected.insert(1, "acc-used");
                }
                assert_eq!(accounts, expected, "{provider} queued={queued}");
            }),
    )
    .await;
}

#[tokio::test]
async fn a_bot_call_is_tracked_under_the_account_the_bot_runs_with() {
    join_all(["claude", "codex"].into_iter().map(|provider| async move {
        let fx = ServerFx::start_recording("bot-runs", true).await;
        let project = fx.create_project("Runs", "proj-a").await;
        fx.verify_account("acc-used", provider).await;
        fx.verify_account("acc-b", provider).await;
        fx.create_helper_bot().await;
        let made = fx
            .create_session(&project, provider, Some("acc-used"))
            .await;
        let chat = made["sessionId"].as_str().expect("chat");
        let made = fx
            .create_session(&project, provider, Some("acc-used"))
            .await;
        let other = made["sessionId"].as_str().expect("other chat");
        let to_chat = format!("/api/sessions/{chat}/messages");
        let to_other = format!("/api/sessions/{other}/messages");
        let call_bot = json!({
            "text": "@helper check this",
            "modelSelection": { "provider": provider, "accountId": "acc-b", "model": "default" }
        });

        fs::write(fx.sub("hold"), "").expect("hold the bot turn");
        let (st, sent) = fx.api(Method::POST, &to_chat, Some(call_bot.clone())).await;
        assert_eq!(st, StatusCode::OK, "{sent}");
        fx.wait_for_calls("acc-b", 1).await;
        for (account, in_use) in [("acc-b", true), ("acc-used", false)] {
            let path = format!("/api/provider-accounts/{account}/impact");
            let (st, impact) = fx.api(Method::GET, &path, None).await;
            assert_eq!(st, StatusCode::OK, "{impact}");
            assert_eq!(
                impact["blockingWork"]["runningTurns"] != 0,
                in_use,
                "{provider} {account}: {impact}"
            );
        }
        for (method, path, body) in [
            (
                Method::POST,
                "/api/provider-accounts/acc-b/logout",
                Some(json!({})),
            ),
            (Method::DELETE, "/api/provider-accounts/acc-b", None),
        ] {
            let (st, refused) = fx.api(method, path, body).await;
            assert_eq!(st, StatusCode::CONFLICT, "{provider}: {refused}");
            assert_eq!(refused["error"]["code"], "account_switch_blocked");
            assert_eq!(refused["error"]["blockReason"], "turn_running");
        }
        for queued in [false, true] {
            if queued {
                let (st, sent) = fx
                    .api(Method::POST, &to_chat, Some(json!({ "text": "next" })))
                    .await;
                assert_eq!(st, StatusCode::OK, "{sent}");
            }
            let (st, sent) = fx
                .api(Method::POST, &to_other, Some(json!({ "text": "other" })))
                .await;
            assert_eq!(st, StatusCode::OK, "{provider}: {sent}");
        }
        fs::remove_file(fx.sub("hold")).expect("release the bot turn");
        fx.wait_for_turn(chat, 1, "completed").await;
        fx.wait_for_turn(other, 1, "completed").await;

        fs::write(fx.sub("hold"), "").expect("hold the chat turn");
        for message in [json!({ "text": "running question" }), call_bot.clone()] {
            let (st, sent) = fx.api(Method::POST, &to_chat, Some(message)).await;
            assert_eq!(st, StatusCode::OK, "{sent}");
        }
        let (st, refused) = fx
            .api(Method::DELETE, "/api/provider-accounts/acc-b", None)
            .await;
        assert_eq!(st, StatusCode::CONFLICT, "{provider}: {refused}");
        assert_eq!(refused["error"]["code"], "account_switch_blocked");
        let (st, sent) = fx
            .api(Method::POST, &to_other, Some(json!({ "text": "other" })))
            .await;
        assert_eq!(st, StatusCode::OK, "{provider}: {sent}");
        fs::remove_file(fx.sub("hold")).expect("release the chat turn");
        fx.wait_for_turn(chat, 3, "completed").await;
        fx.wait_for_turn(other, 2, "completed").await;

        fs::write(fx.sub("hold"), "").expect("hold the bot turn");
        let (st, sent) = fx.api(Method::POST, &to_chat, Some(call_bot)).await;
        assert_eq!(st, StatusCode::OK, "{sent}");
        fx.wait_for_calls("acc-b", 3).await;
        let (_, unused) = fx
            .api(
                Method::POST,
                "/api/provider-accounts/acc-used/logout",
                Some(json!({})),
            )
            .await;
        assert_ne!(
            unused["error"]["code"], "account_switch_blocked",
            "{provider}: {unused}"
        );
        fs::remove_file(fx.sub("hold")).expect("release the bot turn");
    }))
    .await;
}

#[tokio::test]
async fn a_queued_default_pick_is_kept_when_the_claude_login_check_stops_its_turn() {
    let env = [("AFDESK_CLAUDE_LIVE_PREFLIGHT", "1")];
    join_all([true, false].into_iter().map(|pinned| {
        let env = &env;
        async move {
            let fx = ServerFx::start_recording_with("queued-check", env).await;
            let project = fx.create_project("Queued", "proj-a").await;
            let chat = if pinned {
                fx.create_account("acc-other", "claude", "Other").await;
                fx.create_account("acc-used", "claude", "Used").await;
                let made = fx
                    .create_session(&project, "claude", Some("acc-used"))
                    .await;
                let chat = made["sessionId"].as_str().expect("chat").to_string();
                let first = fx.send_and_wait(&chat, EARLIER_TEXT).await;
                assert_eq!(first["turns"][0]["status"], "completed", "{first}");
                chat
            } else {
                fx.create_account("acc-used", "claude", "Used").await;
                let chat = fx.chat_with_earlier_text(&project, "claude").await;
                fx.create_account("acc-other", "claude", "Other").await;
                chat
            };
            let path = format!("/api/sessions/{chat}");
            fs::write(fx.sub("hold"), "").expect("hold the running turn");
            for message in [
                json!({ "text": "running question" }),
                picks_host_login("picked question"),
            ] {
                let (st, sent) = fx
                    .api(Method::POST, &format!("{path}/messages"), Some(message))
                    .await;
                assert_eq!(st, StatusCode::OK, "{sent}");
            }
            tokio::time::timeout(TIMEOUT, async {
                while fx.received().len() < 2 {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .expect("running turn reaches its CLI");
            fs::write(fx.sub("signed-out-host"), "").expect("sign out host");
            fs::remove_file(fx.sub("hold")).expect("release the running turn");
            let stopped = fx.wait_for_turn(&chat, 2, "failed").await;
            assert_eq!(
                stopped["turns"][2]["error"]["code"], "account_login_required",
                "{stopped}"
            );
            let refused = fx.send_and_wait(&chat, "next question").await;
            assert_eq!(
                refused["turns"][3]["error"]["code"], "account_login_required",
                "pinned={pinned}: {refused}"
            );
            fs::remove_file(fx.sub("signed-out-host")).expect("sign in host");
            let answered = fx.send_and_wait(&chat, "question after login").await;
            assert_eq!(answered["turns"][4]["status"], "completed", "{answered}");
            let accounts: Vec<_> = fx
                .received()
                .iter()
                .map(|call| call["account"].clone())
                .collect();
            assert_eq!(
                accounts,
                ["acc-used", "acc-used", "host"],
                "pinned={pinned}"
            );
        }
    }))
    .await;
}

#[tokio::test]
async fn a_picked_default_login_is_kept_when_its_login_fails() {
    join_all([false, true].into_iter().map(|queued| async move {
        let fx = ServerFx::start_recording("pick-fails", false).await;
        let project = fx.create_project("Pick", "proj-a").await;
        fx.create_account("acc-used", "claude", "Used").await;
        let chat = fx.chat_with_earlier_text(&project, "claude").await;
        fx.create_account("acc-other", "claude", "Other").await;
        fs::write(fx.sub("logged-out-host"), "").expect("log out host");
        let path = format!("/api/sessions/{chat}");
        let failed = if queued {
            fs::write(fx.sub("hold"), "").expect("hold the running turn");
            for message in [
                json!({ "text": "running question" }),
                picks_host_login("picked question"),
            ] {
                let (st, sent) = fx
                    .api(Method::POST, &format!("{path}/messages"), Some(message))
                    .await;
                assert_eq!(st, StatusCode::OK, "{sent}");
            }
            let (_, waiting) = fx.api(Method::GET, &path, None).await;
            assert_eq!(waiting["turns"][2]["status"], "queued", "{waiting}");
            fs::remove_file(fx.sub("hold")).expect("release the running turn");
            tokio::time::timeout(TIMEOUT, async {
                loop {
                    let (_, detail) = fx.api(Method::GET, &path, None).await;
                    if detail["turns"][2]["status"] == "failed" {
                        return detail;
                    }
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            })
            .await
            .expect("picked turn fails")
        } else {
            let (st, gone) = fx
                .api(Method::DELETE, "/api/provider-accounts/acc-used", None)
                .await;
            assert_eq!(st, StatusCode::OK, "{gone}");
            fx.expect_account_unavailable(&chat).await;
            fx.post_and_wait(&chat, picks_host_login("picked question"))
                .await
        };
        let last = failed["turns"].as_array().expect("turns").len();
        let error = &failed["turns"][last - 1]["error"];
        assert_eq!(error["code"], "auth_required", "{failed}");

        let calls = fx.received().len();
        let retried = fx.send_and_wait(&chat, "next question").await;
        assert_eq!(
            retried["turns"][last]["error"]["code"], "auth_required",
            "{retried}"
        );
        fs::remove_file(fx.sub("logged-out-host")).expect("log in host");
        let answered = fx.send_and_wait(&chat, "question after login").await;
        assert_eq!(
            answered["turns"][last + 1]["status"],
            "completed",
            "{answered}"
        );
        let received = fx.received();
        assert!(received.len() > calls, "{received:?}");
        assert!(
            received[calls - 1..]
                .iter()
                .all(|call| call["account"] == "host"),
            "queued={queued}: {received:?}"
        );
    }))
    .await;
}

#[tokio::test]
async fn resending_a_stored_message_is_a_duplicate_after_its_account_is_gone() {
    let fx = ServerFx::start_recording("resend", false).await;
    let project = fx.create_project("Resend", "proj-a").await;
    fx.create_account("acc-used", "claude", "Used").await;
    let made = fx.create_session(&project, "claude", None).await;
    let chat = made["sessionId"].as_str().expect("chat");
    let message = json!({ "text": "stored once", "clientMessageId": "message-1" });
    let first = fx.post_and_wait(chat, message.clone()).await;
    assert_eq!(first["turns"][0]["status"], "completed", "{first}");
    let (st, gone) = fx
        .api(Method::DELETE, "/api/provider-accounts/acc-used", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{gone}");

    let (st, again) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{chat}/messages"),
            Some(message),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{again}");
    assert_eq!(again["duplicate"], true, "{again}");
    assert_eq!(again["turnId"], first["turns"][0]["id"], "{again}");
    assert_eq!(fx.received().len(), 1);
    fx.expect_account_unavailable(chat).await;
}

#[tokio::test]
async fn chat_that_never_got_an_answer_from_a_logged_out_host_uses_the_added_account() {
    let fx = ServerFx::start_recording("logged-out-host", false).await;
    fs::write(fx.sub("logged-out-host"), "").expect("log out host");
    let project = fx.create_project("Out", "proj-a").await;
    let made = fx.create_session(&project, "claude", None).await;
    let chat = made["sessionId"].as_str().expect("chat");
    let failed = fx.send_and_wait(chat, "hello").await;
    assert_eq!(failed["turns"][0]["error"]["code"], "auth_required");

    fx.create_account("acc-later", "claude", "Later").await;
    let answered = fx.send_and_wait(chat, "hello again").await;
    assert_eq!(answered["turns"][1]["status"], "completed", "{answered}");
    assert_eq!(fx.received().last().expect("call")["account"], "acc-later");
}

#[tokio::test]
async fn a_default_login_that_answered_before_the_update_stays_after_a_failed_login() {
    let fx = ServerFx::start_recording("older-host", false).await;
    let project = fx.create_project("Older", "proj-a").await;
    let chat = fx.chat_with_earlier_text(&project, "codex").await;
    let db = DeskDb::open(
        &fx.sub("data").join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db");
    db.with_conn(|conn| {
        conn.execute(
            "DELETE FROM desk_flags WHERE key = ?1",
            [format!("session_login:{chat}:codex")],
        )?;
        Ok(())
    })
    .expect("leave the chat as an older server did");
    db.clear_session_resume_token(&chat)
        .expect("drop the resume record");

    fs::write(fx.sub("logged-out-host"), "").expect("log out host");
    let failed = fx.send_and_wait(&chat, "second question").await;
    assert_eq!(
        failed["turns"][1]["error"]["code"], "auth_required",
        "{failed}"
    );
    fx.create_account("acc-later", "codex", "Later").await;
    fx.send_and_wait(&chat, "third question").await;
    let received = fx.received();
    assert_eq!(received.len(), 3, "{received:?}");
    assert!(
        received.iter().all(|call| call["account"] == "host"),
        "{received:?}"
    );
}

#[tokio::test]
async fn a_login_that_never_answered_is_released_when_the_claude_login_check_fails() {
    let env = [("AFDESK_CLAUDE_LIVE_PREFLIGHT", "1")];
    let fx = ServerFx::start_recording_with("login-check", &env).await;
    let project = fx.create_project("Check", "proj-a").await;
    let made = fx.create_session(&project, "claude", None).await;
    let chat = made["sessionId"].as_str().expect("chat");
    fs::write(fx.sub("broken-host"), "").expect("break host");
    let failed = fx.send_and_wait(chat, "hello").await;
    assert_eq!(failed["turns"][0]["status"], "failed", "{failed}");
    assert_ne!(
        failed["turns"][0]["error"]["code"], "auth_required",
        "{failed}"
    );

    fs::write(fx.sub("signed-out-host"), "").expect("sign out host");
    fx.create_account("acc-later", "claude", "Later").await;
    let refused = fx.send_and_wait(chat, "hello again").await;
    assert_eq!(
        refused["turns"][1]["error"]["code"], "account_login_required",
        "{refused}"
    );
    let answered = fx.send_and_wait(chat, "and again").await;
    assert_eq!(answered["turns"][2]["status"], "completed", "{answered}");
    assert_eq!(fx.received().last().expect("call")["account"], "acc-later");
}

#[tokio::test]
async fn changing_the_account_by_patch_starts_a_new_chat_like_switch_account() {
    join_all(RECORDED_PROVIDERS.into_iter().map(|provider| async move {
        let fx = ServerFx::start_recording("patch-switch", true).await;
        let project = fx.create_project("Patch", "proj-a").await;
        let chat = fx.chat_with_earlier_text(&project, provider).await;
        fx.verify_account("acc-next", provider).await;
        let path = format!("/api/sessions/{chat}");

        let (mixed_st, mixed) = fx
            .api(
                Method::PATCH,
                &path,
                Some(json!({ "accountId": "acc-next", "title": "renamed" })),
            )
            .await;
        assert_eq!(mixed_st, StatusCode::CONFLICT, "{provider}: {mixed}");
        assert_eq!(
            mixed["error"]["code"],
            "account_switch_new_session_required"
        );

        let (switch_st, switched) = fx
            .api(
                Method::POST,
                &format!("{path}/switch-account"),
                Some(json!({ "accountId": "acc-next" })),
            )
            .await;
        let (patch_st, patched) = fx
            .api(
                Method::PATCH,
                &path,
                Some(json!({ "accountId": "acc-next" })),
            )
            .await;
        assert_eq!(patch_st, switch_st, "{provider}: {patched} {switched}");
        let (_, source) = fx.api(Method::GET, &path, None).await;
        assert!(
            source["session"]["accountId"].is_null(),
            "{provider}: {source}"
        );
        assert_ne!(source["session"]["title"], "renamed");
        assert_eq!(source["turns"].as_array().map(Vec::len), Some(1));
        if patch_st != StatusCode::OK {
            assert_eq!(provider, "agy", "{patched}");
            assert_eq!(patched["error"]["code"], switched["error"]["code"]);
            return;
        }

        let opened = patched["id"].as_str().expect("new chat id");
        assert_ne!(opened, chat);
        assert_eq!(patched["accountId"], "acc-next", "{provider}: {patched}");
        assert_eq!(
            patched
                .as_object()
                .map(|session| session.keys().collect::<Vec<_>>()),
            switched["session"]
                .as_object()
                .map(|session| session.keys().collect::<Vec<_>>())
        );
        let answered = fx.send_and_wait(opened, "next question").await;
        assert_eq!(answered["turns"].as_array().map(Vec::len), Some(1));
        let received = fx.received();
        let last = received.last().expect("call on the new account");
        assert_eq!(last["account"], "acc-next", "{provider}: {last}");
        let text = last["text"].as_str().expect("text");
        assert!(text.contains("next question"), "{provider}: {text}");
        assert!(!text.contains(EARLIER_TEXT), "{provider}: {text}");

        let (clear_st, clear) = fx
            .api(
                Method::PATCH,
                &format!("/api/sessions/{opened}"),
                Some(json!({ "accountId": null })),
            )
            .await;
        assert_eq!(clear_st, StatusCode::CONFLICT, "{provider}: {clear}");
        assert_eq!(clear["error"]["code"], "account_auto_switch_forbidden");
        let (same_st, same) = fx
            .api(
                Method::PATCH,
                &format!("/api/sessions/{opened}"),
                Some(json!({ "accountId": "acc-next", "title": "renamed" })),
            )
            .await;
        assert_eq!(same_st, StatusCode::OK, "{provider}: {same}");
        assert_eq!(same["id"], *opened);
        assert_eq!(same["title"], "renamed");
    }))
    .await;
}

#[tokio::test]
async fn patching_to_an_api_key_account_starts_a_new_chat_and_checks_the_provider_first() {
    join_all(RECORDED_PROVIDERS.into_iter().map(|provider| async move {
        let fx = ServerFx::start_recording("patch-key", true).await;
        fs::write(
            fx.sub("data").join("secrets.json"),
            r#"{"test_api_key":"fake-key-value"}"#,
        )
        .expect("secret");
        let project = fx.create_project("Key", "proj-a").await;
        let chat = fx.chat_with_earlier_text(&project, provider).await;
        let (made_st, made) = fx
            .api(
                Method::POST,
                "/api/provider-accounts",
                Some(json!({
                    "id": "acc-key",
                    "providerKind": provider,
                    "label": "Key",
                    "authMode": "api_key",
                    "vaultSecretRef": "vault:test_api_key"
                })),
            )
            .await;
        assert_eq!(made_st, StatusCode::CREATED, "{provider}: {made}");
        let path = format!("/api/sessions/{chat}");

        for unknown in [json!("no-such-provider"), json!(null), json!(7)] {
            let (st, refused) = fx
                .api(
                    Method::PATCH,
                    &path,
                    Some(json!({ "accountId": "acc-key", "provider": unknown })),
                )
                .await;
            assert_eq!(st, StatusCode::BAD_REQUEST, "{provider}: {refused}");
            assert_eq!(
                refused["error"]["code"], "unknown_provider",
                "{provider}: {refused}"
            );
        }

        let (st, patched) = fx
            .api(
                Method::PATCH,
                &path,
                Some(json!({ "accountId": "acc-key", "provider": provider })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{provider}: {patched}");
        let opened = patched["id"].as_str().expect("new chat id");
        assert_ne!(opened, chat);
        assert_eq!(patched["accountId"], "acc-key");
        let (_, source) = fx.api(Method::GET, &path, None).await;
        assert!(
            source["session"]["accountId"].is_null(),
            "{provider}: {source}"
        );

        if provider == "claude" {
            let answered = fx.send_and_wait(opened, "next question").await;
            assert_eq!(answered["turns"][0]["status"], "completed", "{answered}");
            let received = fx.received();
            let last = received.last().expect("call with the key");
            assert_eq!(last["key"], "fake-key-value", "{last}");
            let text = last["text"].as_str().expect("text");
            assert!(text.contains("next question"), "{text}");
            assert!(!text.contains(EARLIER_TEXT), "{text}");
        }
    }))
    .await;
}

#[tokio::test]
async fn patching_to_the_default_login_id_stays_refused_while_multi_account_is_on() {
    join_all(RECORDED_PROVIDERS.into_iter().map(|provider| async move {
        let fx = ServerFx::start_recording("patch-default", true).await;
        let project = fx.create_project("Default", "proj-a").await;
        let chat = fx.chat_with_earlier_text(&project, provider).await;
        let path = format!("/api/sessions/{chat}");
        let (_, before) = fx.api(Method::GET, &path, None).await;
        let (st, refused) = fx
            .api(
                Method::PATCH,
                &path,
                Some(json!({ "accountId": format!("default:{provider}") })),
            )
            .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{provider}: {refused}");
        assert_eq!(refused["error"]["code"], "invalid_account_id", "{refused}");
        let (_, after) = fx.api(Method::GET, &path, None).await;
        assert_eq!(
            after["session"]["accountId"], before["session"]["accountId"],
            "{provider}: {after}"
        );
        assert_eq!(after["turns"], before["turns"]);
    }))
    .await;
}

impl ServerFx {
    async fn allow_only_the_default_login(&self, provider: &str, model: &str) {
        let (st, out) = self
            .api(
                Method::PATCH,
                "/api/settings",
                Some(json!({ "providers": { "allowlist": [
                    { "provider": provider, "model": model, "account": "default" }
                ] } })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{out}");
    }
}

#[tokio::test]
async fn a_stored_account_named_like_the_default_login_is_not_opened_by_the_default_entry() {
    join_all(RECORDED_PROVIDERS.into_iter().map(|provider| async move {
        let fx = ServerFx::start_recording("stored-default-id", false).await;
        let project = fx.create_project("Stored", "proj-a").await;
        fx.allow_only_the_default_login(provider, "default").await;
        let named = format!("default:{provider}");
        let picked = json!({ "accountId": named });

        let host_chat = fx.chat_with_earlier_text(&project, provider).await;
        let host_path = format!("/api/sessions/{host_chat}");
        let (st, out) = fx
            .api(Method::PATCH, &host_path, Some(picked.clone()))
            .await;
        assert_eq!(st, StatusCode::OK, "{provider}: {out}");
        let answered = fx.send_and_wait(&host_chat, "second question").await;
        assert_eq!(answered["turns"][1]["status"], "completed", "{answered}");
        assert_eq!(fx.received()[1]["account"], "host", "{provider}");

        fs::write(fx.sub("hold"), "").expect("hold running turn");
        let (st, held) = fx
            .api(
                Method::POST,
                &format!("{host_path}/messages"),
                Some(json!({ "text": "holding question" })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{provider}: {held}");
        fx.wait_for_calls("host", 3).await;
        let (st, queued) = fx
            .api(
                Method::POST,
                &format!("{host_path}/queue"),
                Some(json!({ "text": "queued question" })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{provider}: {queued}");
        let queued_id = queued["message"]["id"].as_str().expect("queued id");
        let (st, sent) = fx
            .api(
                Method::POST,
                &format!("{host_path}/queue/{queued_id}/send-now"),
                Some(json!({})),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{provider}: {sent}");
        fs::remove_file(fx.sub("hold")).expect("release running turn");
        tokio::time::timeout(TIMEOUT, async {
            loop {
                let (_, detail) = fx.api(Method::GET, &host_path, None).await;
                if detail["turns"][3]["status"] == "completed"
                    && detail["session"]["status"] != "running"
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
        })
        .await
        .expect("queued turn completes");
        assert_eq!(fx.received()[3]["account"], "host", "{provider}");

        let made = fx.create_session(&project, provider, None).await;
        let waiting = made["sessionId"].as_str().expect("chat").to_string();
        let pdir = fx.sub("data").join("profiles").join(&named);
        fs::create_dir_all(&pdir).expect("profile dir");
        fs::write(pdir.join("sentinel.json"), r#"{"sentinel":"preserved"}"#).expect("sentinel");
        let (res_st, res_err) = fx
            .api(
                Method::POST,
                "/api/provider-accounts",
                Some(json!({
                    "id": named,
                    "providerKind": provider,
                    "label": "Named",
                    "authMode": "subscription_cli",
                    "profileIsolation": "isolated_dir",
                    "profileDir": format!("profiles/{named}")
                })),
            )
            .await;
        assert_eq!(res_st, StatusCode::BAD_REQUEST, "{provider}: {res_err}");
        assert_eq!(
            res_err["error"]["code"], "reserved_account_id",
            "{provider}: {res_err}"
        );
        {
            let db = DeskDb::open(&fx.sub("data/agentflow.db"), None).expect("open db");
            db.with_conn(|conn| {
                conn.execute(
                    "INSERT INTO provider_accounts (
                        id, provider_kind, label, auth_mode, profile_isolation, profile_dir,
                        enabled, priority, auth_generation, default_display_number, created_at, updated_at
                    ) VALUES (?1, ?2, 'Named', 'subscription_cli', 'isolated_dir', ?3, 1, 0, 1, 1, '2026-12-20T00:00:00Z', '2026-12-20T00:00:00Z')",
                    af_desk_db::rusqlite::params![named, provider, format!("profiles/{named}")],
                )?;
                Ok(())
            })
            .expect("seed legacy reserved account row");
        }
        fx.allow_only_the_default_login(provider, "default").await;
        let calls = fx.received().len();

        let (st, refused) = fx
            .api(
                Method::POST,
                &format!("{host_path}/messages"),
                Some(json!({ "text": "third question" })),
            )
            .await;
        assert_eq!(st, StatusCode::CONFLICT, "{provider}: {refused}");
        assert_eq!(refused["error"]["code"], "model_not_allowed", "{refused}");

        let made = fx.create_session(&project, provider, None).await;
        let chat = made["sessionId"].as_str().expect("chat").to_string();
        let path = format!("/api/sessions/{chat}");
        let (st, refused) = fx.api(Method::PATCH, &path, Some(picked)).await;
        assert_eq!(st, StatusCode::CONFLICT, "{provider}: {refused}");
        assert_eq!(refused["error"]["code"], "model_not_allowed", "{refused}");

        let (st, refused) = fx
            .api(
                Method::POST,
                &format!("{path}/messages"),
                Some(json!({ "text": "first message" })),
            )
            .await;
        assert_eq!(st, StatusCode::CONFLICT, "{provider}: {refused}");
        assert_eq!(refused["error"]["code"], "model_not_allowed", "{refused}");

        let stopped = fx.send_and_wait(&waiting, "picked by the server").await;
        assert_ne!(stopped["turns"][0]["status"], "completed", "{stopped}");
        assert!(
            stopped.to_string().contains("model_not_allowed"),
            "{provider}: {stopped}"
        );
        assert_eq!(fx.received().len(), calls, "{:?}", fx.received());
    }))
    .await;
}

#[tokio::test]
async fn an_unstored_default_login_id_is_refused_by_the_account_rules_while_multi_account_is_on() {
    join_all(RECORDED_PROVIDERS.into_iter().map(|provider| async move {
        let fx = ServerFx::start_recording("default-on", true).await;
        let project = fx.create_project("Default", "proj-a").await;
        let chat = fx.chat_with_earlier_text(&project, provider).await;
        fx.allow_only_the_default_login(provider, "listed-model")
            .await;
        let named = format!("default:{provider}");

        let (st, refused) = fx
            .api(
                Method::PATCH,
                &format!("/api/sessions/{chat}"),
                Some(json!({ "accountId": named, "model": "listed-model" })),
            )
            .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{provider}: {refused}");
        assert_eq!(refused["error"]["code"], "invalid_account_id", "{refused}");

        let (st, refused) = fx
            .api(
                Method::POST,
                "/api/sessions",
                Some(json!({
                    "projectId": project,
                    "role": "agent",
                    "provider": provider,
                    "model": "listed-model",
                    "accountId": named,
                    "text": "first question"
                })),
            )
            .await;
        assert_eq!(st, StatusCode::CONFLICT, "{provider}: {refused}");
        assert_eq!(refused["error"]["code"], "account_unavailable", "{refused}");
    }))
    .await;
}

#[tokio::test]
async fn changing_the_account_by_patch_keeps_the_chat_while_multi_account_is_off() {
    let fx = ServerFx::start_recording("patch-off", false).await;
    let project = fx.create_project("Off", "proj-a").await;
    let chat = fx.chat_with_earlier_text(&project, "claude").await;
    fx.create_account("acc-next", "claude", "Next").await;
    let (st, patched) = fx
        .api(
            Method::PATCH,
            &format!("/api/sessions/{chat}"),
            Some(json!({ "accountId": "acc-next", "title": "renamed" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{patched}");
    assert_eq!(patched["id"], *chat);
    assert_eq!(patched["accountId"], "acc-next");
    assert_eq!(patched["title"], "renamed");
}

#[tokio::test]
async fn d20_s3_unlimited_n_accounts_and_adapter_login_execution_e2e() {
    let fx = ServerFx::start("d20-s3", &[("AFDESK_MULTI_ACCOUNT_LOGIN_AVAILABLE", "1")]).await;
    let secret_tok = "sk-ant-api03-e2esecrettoken01234567890123456789";
    let mode_file = fx.sub("claude-mode");
    let pid_dir = fx.sub("pids");
    fs::create_dir_all(&pid_dir).expect("mkdir pids");
    let cwd_log = fx.sub("claude-cwd.log");
    let agy_marker = fx.sub("agy-spawned");
    let gemini_dir = fx.sub("home/.gemini");
    fs::create_dir_all(&gemini_dir).expect("mkdir gemini");
    let gemini_canary = gemini_dir.join("canary.txt");
    fs::write(&gemini_canary, "untouched-host-state").expect("canary");

    write_exec(
        &fx.sub("bin/claude"),
        &format!(
            r#"#!/bin/sh
set -eu
CFG="${{CLAUDE_CONFIG_DIR:-}}"
MODE="ok"
if [ -f "{mode_file}" ]; then
  MODE="$(cat "{mode_file}")"
fi
if [ "$1" = "auth" ] && [ "$2" = "login" ]; then
  printf '%s|%s\n' "$(pwd)" "$CFG" >> "{cwd_log}"
  if [ "$MODE" = "hang" ]; then
    /bin/sleep 60 &
    printf '%s %s\n' "$$" "$!" > "{pid_dir}/$(basename "$CFG").pid"
    echo "Open https://auth.example.test/device?tok={secret_tok}"
    echo "User code: D20S-3344"
    wait
  elif [ "$MODE" = "fail" ]; then
    echo "login rejected token={secret_tok}" >&2
    exit 1
  else
    echo "Open https://auth.example.test/device?tok={secret_tok}"
    echo "User code: D20S-1122"
    /bin/sleep 0.25
    exit 0
  fi
fi
if [ "$1" = "auth" ] && [ "$2" = "status" ]; then
  case "$CFG" in
    */profiles/acc-claude-*)
      if [ "$MODE" = "unverified" ]; then
        echo '{{"loggedIn":false,"authMethod":"none","apiProvider":"firstParty","configDirectory":"'"$CFG"'"}}'
        exit 0
      fi
      NAME="$(basename "$CFG")"
      if [ "$MODE" = "wrong_org" ]; then
        echo '{{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty","email":"'"$NAME"'@example.test","orgId":"org-mismatch-999","configDirectory":"'"$CFG"'"}}'
        exit 0
      fi
      echo '{{"loggedIn":true,"authMethod":"claude.ai","apiProvider":"firstParty","email":"'"$NAME"'@example.test","orgId":"org-'"$NAME"'","configDirectory":"'"$CFG"'"}}'
      exit 0
      ;;
  esac
  echo '{{"loggedIn":false,"authMethod":"none","apiProvider":"firstParty","configDirectory":"'"$CFG"'"}}'
  exit 0
fi
exit 0
"#,
            mode_file = mode_file.display(),
            cwd_log = cwd_log.display(),
            pid_dir = pid_dir.display(),
            secret_tok = secret_tok,
        ),
    );
    write_exec(
        &fx.sub("bin/agy"),
        &format!(
            "#!/bin/sh\necho spawned >> '{}'\nexit 0\n",
            agy_marker.display()
        ),
    );

    #[cfg(feature = "synthetic-provider")]
    let providers_for_n = ["claude", "codex", "synthetic"];
    #[cfg(not(feature = "synthetic-provider"))]
    let providers_for_n = ["claude", "codex"];

    for provider in &providers_for_n {
        for idx in 1..=3 {
            let id = format!("acc-{provider}-{idx}");
            let (st, created) = fx
                .api(
                    Method::POST,
                    "/api/provider-accounts",
                    Some(json!({
                        "id": id,
                        "providerKind": provider,
                        "label": format!("{provider} #{idx}"),
                        "authMode": "subscription_cli",
                        "profileIsolation": "isolated_dir",
                        "profileDir": format!("profiles/{id}"),
                        "enabled": true
                    })),
                )
                .await;
            assert_eq!(st, StatusCode::CREATED, "{provider} #{idx}: {created}");
            let pdir = fx.sub(&format!("data/profiles/{id}"));
            assert_eq!(
                fs::metadata(&pdir)
                    .expect("profile meta")
                    .permissions()
                    .mode()
                    & 0o777,
                0o700
            );
        }
    }

    let (st_list, list_body) = fx.api(Method::GET, "/api/provider-accounts", None).await;
    assert_eq!(st_list, StatusCode::OK, "{list_body}");
    let accounts = list_body["accounts"].as_array().expect("accounts");
    for provider in &providers_for_n {
        let count = accounts
            .iter()
            .filter(|row| row["account"]["providerKind"] == *provider)
            .count();
        assert!(
            count >= 3,
            "expected >=3 accounts for {provider}, got {count}"
        );
    }
    let caps_by_provider = list_body["accountCapabilitiesByProvider"]
        .as_object()
        .expect("accountCapabilitiesByProvider");
    for provider in &providers_for_n {
        let wire_caps: af_protocol::ProviderAccountCapabilities =
            serde_json::from_value(caps_by_provider[*provider].clone()).expect("caps");
        assert_eq!(
            wire_caps,
            af_desk_server::providers::account_capabilities_for_provider_id(provider)
        );
    }

    let (st_start, start_body) = fx
        .api(
            Method::POST,
            "/api/provider-accounts/acc-claude-1/login-command",
            Some(json!({"action": "start", "requestId": "d20-s3-ok-1"})),
        )
        .await;
    assert_eq!(st_start, StatusCode::OK, "{start_body}");
    let attempt_id = start_body["attemptId"].as_str().expect("attemptId");
    let mut saw_device_code = false;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let final_ok = loop {
        let (st, poll) = fx
            .api(
                Method::POST,
                "/api/provider-accounts/acc-claude-1/login-command",
                Some(json!({"action": "status", "attemptId": attempt_id})),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{poll}");
        let raw = poll.to_string();
        assert!(!raw.contains(secret_tok), "secret leaked in poll: {raw}");
        assert!(poll.get("authUrl").is_none());
        if poll.get("deviceUserCode").and_then(Value::as_str) == Some("D20S-1122") {
            saw_device_code = true;
        }
        let state = poll["state"].as_str().unwrap_or("");
        if matches!(state, "succeeded" | "failed" | "cancelled" | "expired") {
            break poll;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "login timed out: {poll}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    assert!(saw_device_code, "expected deviceUserCode during login");
    assert_eq!(final_ok["state"], "succeeded", "{final_ok}");
    assert_eq!(final_ok["verificationState"], "verified", "{final_ok}");
    assert_eq!(final_ok["recheckRequired"], false, "{final_ok}");

    let logged_cwd = fs::read_to_string(&cwd_log).expect("cwd log");
    let expected_profile =
        fs::canonicalize(fx.sub("data/profiles/acc-claude-1")).expect("canonical profile");
    assert!(
        logged_cwd.lines().any(|line| {
            let mut parts = line.splitn(2, '|');
            let (Some(cwd_raw), Some(cfg_raw)) = (parts.next(), parts.next()) else {
                return false;
            };
            let cwd_ok = fs::canonicalize(cwd_raw).ok().as_ref() == Some(&expected_profile);
            let cfg_ok = fs::canonicalize(cfg_raw).ok().as_ref() == Some(&expected_profile);
            cwd_ok && cfg_ok
        }),
        "unexpected cwd/env log: {logged_cwd}"
    );

    let (st_after, after_list) = fx.api(Method::GET, "/api/provider-accounts", None).await;
    assert_eq!(st_after, StatusCode::OK);
    let acc1_row = after_list["accounts"]
        .as_array()
        .expect("accounts")
        .iter()
        .find(|row| row["account"]["id"] == "acc-claude-1")
        .expect("acc-claude-1 row");
    assert_eq!(acc1_row["status"]["authState"], "ready", "{acc1_row}");
    assert_eq!(
        acc1_row["status"]["verificationState"], "verified",
        "{acc1_row}"
    );
    let gen_before_rebind = acc1_row["account"]["authGeneration"].as_u64().expect("gen");

    let (st_rebind, rebind_body) = fx
        .api(
            Method::POST,
            "/api/provider-accounts/acc-claude-1/login-command",
            Some(json!({"action": "start", "requestId": "d20-s3-rebind-1", "rebind": true})),
        )
        .await;
    assert_eq!(st_rebind, StatusCode::OK, "{rebind_body}");
    let rebind_gen = rebind_body["authGeneration"].as_u64().expect("rebind gen");
    assert!(rebind_gen > gen_before_rebind);
    let rebind_attempt = rebind_body["attemptId"].as_str().expect("attemptId");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let rebind_final = loop {
        let (_, poll) = fx
            .api(
                Method::POST,
                "/api/provider-accounts/acc-claude-1/login-command",
                Some(json!({"action": "status", "attemptId": rebind_attempt})),
            )
            .await;
        if matches!(
            poll["state"].as_str(),
            Some("succeeded" | "failed" | "cancelled" | "expired")
        ) {
            break poll;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "rebind timed out: {poll}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    assert_eq!(rebind_final["state"], "succeeded", "{rebind_final}");
    assert_eq!(rebind_final["authGeneration"], rebind_gen, "{rebind_final}");

    fs::write(&mode_file, "wrong_org").expect("set wrong_org");
    let (st_org, org_start) = fx
        .api(
            Method::POST,
            "/api/provider-accounts/acc-claude-1/login-command",
            Some(json!({"action": "start", "requestId": "d20-s3-wrong-org-1", "rebind": false})),
        )
        .await;
    assert_eq!(st_org, StatusCode::OK, "{org_start}");
    let org_attempt = org_start["attemptId"].as_str().expect("attemptId");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let org_final = loop {
        let (_, poll) = fx
            .api(
                Method::POST,
                "/api/provider-accounts/acc-claude-1/login-command",
                Some(json!({"action": "status", "attemptId": org_attempt})),
            )
            .await;
        if matches!(
            poll["state"].as_str(),
            Some("succeeded" | "failed" | "cancelled" | "expired")
        ) {
            break poll;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "wrong_org timed out: {poll}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    assert_eq!(org_final["state"], "failed", "{org_final}");
    assert_eq!(org_final["verificationState"], "unverified", "{org_final}");
    assert_eq!(
        org_final["reasonCode"], "account_org_mismatch",
        "{org_final}"
    );
    assert_eq!(org_final["recheckRequired"], true, "{org_final}");

    fs::write(&mode_file, "unverified").expect("set unverified");
    let (st_unv, unv_start) = fx
        .api(
            Method::POST,
            "/api/provider-accounts/acc-claude-2/login-command",
            Some(json!({"action": "start", "requestId": "d20-s3-unv-1"})),
        )
        .await;
    assert_eq!(st_unv, StatusCode::OK, "{unv_start}");
    let unv_attempt = unv_start["attemptId"].as_str().expect("attemptId");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let unv_final = loop {
        let (_, poll) = fx
            .api(
                Method::POST,
                "/api/provider-accounts/acc-claude-2/login-command",
                Some(json!({"action": "status", "attemptId": unv_attempt})),
            )
            .await;
        if matches!(
            poll["state"].as_str(),
            Some("succeeded" | "failed" | "cancelled" | "expired")
        ) {
            break poll;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "unverified timed out: {poll}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    assert_eq!(unv_final["state"], "failed", "{unv_final}");
    assert_ne!(unv_final["verificationState"], "verified", "{unv_final}");
    assert_eq!(unv_final["recheckRequired"], true, "{unv_final}");

    fs::write(&mode_file, "fail").expect("set fail");
    let (st_fail, fail_start) = fx
        .api(
            Method::POST,
            "/api/provider-accounts/acc-claude-3/login-command",
            Some(json!({"action": "start", "requestId": "d20-s3-fail-1"})),
        )
        .await;
    assert_eq!(st_fail, StatusCode::OK, "{fail_start}");
    let fail_attempt = fail_start["attemptId"].as_str().expect("attemptId");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    let fail_final = loop {
        let (_, poll) = fx
            .api(
                Method::POST,
                "/api/provider-accounts/acc-claude-3/login-command",
                Some(json!({"action": "status", "attemptId": fail_attempt})),
            )
            .await;
        if matches!(
            poll["state"].as_str(),
            Some("succeeded" | "failed" | "cancelled" | "expired")
        ) {
            break poll;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "fail timed out: {poll}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    assert_eq!(fail_final["state"], "failed", "{fail_final}");
    assert!(!fail_final.to_string().contains(secret_tok), "{fail_final}");

    fs::write(&mode_file, "hang").expect("set hang");
    let mut concurrent_attempts = Vec::new();
    for idx in 1..=3 {
        let acc_id = format!("acc-claude-{idx}");
        let req_id = format!("d20-s3-concurrent-{idx}");
        let (st, resp) = fx
            .api(
                Method::POST,
                &format!("/api/provider-accounts/{acc_id}/login-command"),
                Some(json!({"action": "start", "requestId": req_id})),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{acc_id}: {resp}");
        concurrent_attempts.push((
            acc_id,
            resp["attemptId"].as_str().expect("attemptId").to_string(),
        ));
    }
    let pid_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let mut tracked_pids = Vec::new();
    for (acc_id, _) in &concurrent_attempts {
        let pfile = pid_dir.join(format!("{acc_id}.pid"));
        let pair = loop {
            if let Ok(raw) = fs::read_to_string(&pfile) {
                let mut parts = raw.split_whitespace();
                if let (Some(pg), Some(sp)) = (
                    parts.next().and_then(|s| s.parse::<u32>().ok()),
                    parts.next().and_then(|s| s.parse::<u32>().ok()),
                ) {
                    break (pg, sp);
                }
            }
            assert!(
                tokio::time::Instant::now() < pid_deadline,
                "hang pid missing for {acc_id}"
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        };
        tracked_pids.push((acc_id.clone(), pair));
    }
    for (acc_id, att_id) in concurrent_attempts {
        let (st, cancel) = fx
            .api(
                Method::POST,
                &format!("/api/provider-accounts/{acc_id}/login-command"),
                Some(json!({"action": "cancel", "attemptId": att_id})),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{acc_id}: {cancel}");
        assert_eq!(cancel["state"], "cancelled", "{cancel}");
        assert_eq!(cancel["recheckRequired"], true, "{cancel}");
        assert!(!cancel.to_string().contains(secret_tok), "{cancel}");
    }
    let reap_deadline = tokio::time::Instant::now() + Duration::from_secs(2);
    for (acc_id, (shell_pgid, sleep_pid)) in tracked_pids {
        while (af_desk_routes::process_group::is_process_group_alive(shell_pgid)
            || af_desk_routes::process_group::signal_process(sleep_pid, "0"))
            && tokio::time::Instant::now() < reap_deadline
        {
            tokio::time::sleep(Duration::from_millis(25)).await;
        }
        assert!(
            !af_desk_routes::process_group::is_process_group_alive(shell_pgid),
            "{acc_id}: process group {shell_pgid} still alive after cancel"
        );
        assert!(
            !af_desk_routes::process_group::signal_process(sleep_pid, "0"),
            "{acc_id}: grandchild pid {sleep_pid} still alive after cancel"
        );
    }

    let (st_agy_create, agy_created) = fx
        .api(
            Method::POST,
            "/api/provider-accounts",
            Some(json!({
                "id": "acc-agy-iso",
                "providerKind": "agy",
                "label": "Agy Isolated",
                "authMode": "subscription_cli",
                "profileIsolation": "isolated_dir",
                "profileDir": "profiles/acc-agy-iso",
                "enabled": true
            })),
        )
        .await;
    assert_eq!(st_agy_create, StatusCode::CREATED, "{agy_created}");
    let (st_agy_start, agy_start) = fx
        .api(
            Method::POST,
            "/api/provider-accounts/acc-agy-iso/login-command",
            Some(json!({"action": "start", "requestId": "d20-s3-agy-iso"})),
        )
        .await;
    assert_eq!(st_agy_start, StatusCode::CONFLICT, "{agy_start}");
    assert_eq!(
        agy_start["error"]["code"], "login_unsupported",
        "{agy_start}"
    );
    assert!(!agy_marker.exists(), "agy binary must not spawn");
    assert_eq!(
        fs::read_to_string(&gemini_canary).expect("canary"),
        "untouched-host-state"
    );

    #[cfg(feature = "synthetic-provider")]
    {
        let (st_syn_start, syn_start) = fx
            .api(
                Method::POST,
                "/api/provider-accounts/acc-synthetic-1/login-command",
                Some(json!({"action": "start", "requestId": "d20-s3-syn-1"})),
            )
            .await;
        assert_eq!(st_syn_start, StatusCode::CONFLICT, "{syn_start}");
        assert_eq!(
            syn_start["error"]["code"], "login_unsupported",
            "{syn_start}"
        );

        let (st_loc_create, loc_created) = fx
            .api(
                Method::POST,
                "/api/provider-accounts",
                Some(json!({
                    "id": "acc-syn-local-1",
                    "providerKind": "synthetic-local",
                    "label": "Synthetic Local",
                    "authMode": "subscription_cli",
                    "profileIsolation": "isolated_dir",
                    "profileDir": "profiles/acc-syn-local-1",
                    "enabled": true
                })),
            )
            .await;
        assert_eq!(st_loc_create, StatusCode::CREATED, "{loc_created}");
        let (st_loc_start, loc_start) = fx
            .api(
                Method::POST,
                "/api/provider-accounts/acc-syn-local-1/login-command",
                Some(json!({"action": "start", "requestId": "d20-s3-syn-local-1"})),
            )
            .await;
        assert_eq!(st_loc_start, StatusCode::CONFLICT, "{loc_start}");
        assert_eq!(
            loc_start["error"]["code"], "login_unsupported",
            "{loc_start}"
        );
    }

    let server_stderr = fs::read_to_string(fx.sub("server.stderr")).unwrap_or_default();
    assert!(
        !server_stderr.contains(secret_tok),
        "secret leaked in server stderr"
    );
}

#[tokio::test]
async fn mobile_m_acc_02_permission_gate_and_session_create_bypass_fix() {
    use af_desk_server::providers::SupportedProvider;

    let fx = ServerFx::start("m-acc-02-gate", &[]).await;
    let pid_a = fx.create_project("Mobile Acc A", "proj-a").await;
    let _pid_b = fx.create_project("Mobile Acc B", "proj-b").await;

    let providers: Vec<&str> = SupportedProvider::ALL.iter().map(|p| p.id()).collect();
    assert!(providers.len() >= 3, "expected all registered providers");

    let mut primary_sessions = Vec::new();
    for prov in &providers {
        let a1 = format!("acc-{prov}-p1");
        let a2 = format!("acc-{prov}-p2");
        fx.create_account(&a1, prov, &format!("{prov} One")).await;
        fx.create_account(&a2, prov, &format!("{prov} Two")).await;

        let (ro_st, reordered) = fx
            .api(
                Method::POST,
                "/api/provider-accounts/reorder",
                Some(json!({ "orderedIds": [a2, a1] })),
            )
            .await;
        assert_eq!(ro_st, StatusCode::OK, "{prov}: {reordered}");
        let matching_ids: Vec<&str> = reordered["accounts"]
            .as_array()
            .expect("accounts")
            .iter()
            .filter(|row| row["account"]["providerKind"] == *prov)
            .filter_map(|row| row["account"]["id"].as_str())
            .collect();
        assert_eq!(matching_ids, vec![a2.as_str(), a1.as_str()], "{prov}");

        let sid = fx.create_session(&pid_a, prov, Some(&a1)).await["sessionId"]
            .as_str()
            .expect("sessionId")
            .to_string();
        primary_sessions.push((*prov, a1, a2, sid));
    }

    let (std_tok, _) = fx
        .pair_mobile("m-acc-std", "mobile:standard", &[&pid_a])
        .await;
    let (ro_tok, _) = fx
        .pair_mobile("m-acc-ro", "mobile:readonly", &[&pid_a])
        .await;

    let (s_st, s_body) = fx
        .api_bearer(Method::GET, "/api/settings", None, &std_tok)
        .await;
    assert_eq!(s_st, StatusCode::OK, "{s_body}");
    assert_eq!(s_body["mobile"]["allowAccountManagement"], false);
    assert_eq!(s_body["mobile"]["allowConversationAccountSwitch"], false);

    let (dev_st, dev_body) = fx
        .api_bearer(Method::GET, "/api/mobile/devices", None, &std_tok)
        .await;
    assert_eq!(dev_st, StatusCode::OK, "{dev_body}");
    assert_eq!(dev_body["mobile"]["allowAccountManagement"], false);
    assert_eq!(dev_body["mobile"]["allowConversationAccountSwitch"], false);

    let (list_st, list_body) = fx
        .api_bearer(Method::GET, "/api/provider-accounts", None, &std_tok)
        .await;
    assert_eq!(list_st, StatusCode::OK, "{list_body}");
    assert_eq!(list_body["mobileAllowAccountManagement"], false);

    let (self_en_st, self_en_err) = fx
        .api_bearer(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "mobile": { "allowAccountManagement": true } })),
            &std_tok,
        )
        .await;
    assert_eq!(self_en_st, StatusCode::FORBIDDEN, "{self_en_err}");
    assert_eq!(self_en_err["error"]["code"], "owner_required");

    for (prov, _a1, a2, sid) in &primary_sessions {
        let (cr_st, cr_err) = fx
            .api_bearer(
                Method::POST,
                "/api/sessions",
                Some(json!({
                    "projectId": pid_a,
                    "role": "agent",
                    "provider": prov,
                    "accountId": a2,
                    "purpose": "bypass check"
                })),
                &std_tok,
            )
            .await;
        assert_eq!(cr_st, StatusCode::FORBIDDEN, "{prov}: {cr_err}");
        assert_eq!(cr_err["error"]["code"], "mobile_account_switch_forbidden");

        let (sw_st, sw_err) = fx
            .api_bearer(
                Method::POST,
                &format!("/api/sessions/{sid}/switch-account"),
                Some(json!({ "accountId": a2 })),
                &std_tok,
            )
            .await;
        assert_eq!(sw_st, StatusCode::FORBIDDEN, "{prov}: {sw_err}");
        assert_eq!(sw_err["error"]["code"], "mobile_account_switch_forbidden");
    }

    let (cb_off_st, cb_off_err) = fx
        .api_bearer(
            Method::POST,
            "/api/provider-accounts/login-sessions/att-missing/callback",
            Some(json!({ "code": "blocked-code" })),
            &std_tok,
        )
        .await;
    assert_eq!(cb_off_st, StatusCode::FORBIDDEN, "{cb_off_err}");
    assert_eq!(cb_off_err["error"]["code"], "forbidden");

    let (en_sw_st, en_sw_body) = fx
        .api(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "mobile": { "allowConversationAccountSwitch": true } })),
        )
        .await;
    assert_eq!(en_sw_st, StatusCode::OK, "{en_sw_body}");
    assert_eq!(en_sw_body["mobile"]["allowConversationAccountSwitch"], true);

    for (prov, _a1, a2, sid) in &primary_sessions {
        let (cr_st, cr_body) = fx
            .api_bearer(
                Method::POST,
                "/api/sessions",
                Some(json!({
                    "projectId": pid_a,
                    "role": "agent",
                    "provider": prov,
                    "accountId": a2,
                    "purpose": "allowed explicit create"
                })),
                &std_tok,
            )
            .await;
        assert_eq!(cr_st, StatusCode::CREATED, "{prov}: {cr_body}");

        let (sw_st, sw_body) = fx
            .api_bearer(
                Method::POST,
                &format!("/api/sessions/{sid}/switch-account"),
                Some(json!({ "accountId": a2 })),
                &std_tok,
            )
            .await;
        assert_eq!(sw_st, StatusCode::OK, "{prov}: {sw_body}");
        assert_eq!(sw_body["accountId"], *a2);

        let (ro_sw_st, ro_sw_err) = fx
            .api_bearer(
                Method::POST,
                &format!("/api/sessions/{sid}/switch-account"),
                Some(json!({ "accountId": a2 })),
                &ro_tok,
            )
            .await;
        assert_eq!(ro_sw_st, StatusCode::FORBIDDEN, "{prov}: {ro_sw_err}");
        assert_eq!(ro_sw_err["error"]["code"], "forbidden");
    }

    let (en_am_st, en_am_body) = fx
        .api(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "mobile": { "allowAccountManagement": true } })),
        )
        .await;
    assert_eq!(en_am_st, StatusCode::OK, "{en_am_body}");
    assert_eq!(en_am_body["mobile"]["allowAccountManagement"], true);

    let (dev2_st, dev2_body) = fx
        .api_bearer(Method::GET, "/api/mobile/devices", None, &std_tok)
        .await;
    assert_eq!(dev2_st, StatusCode::OK, "{dev2_body}");
    assert_eq!(dev2_body["mobile"]["allowAccountManagement"], true);

    let (list2_st, list2_body) = fx
        .api_bearer(Method::GET, "/api/provider-accounts", None, &std_tok)
        .await;
    assert_eq!(list2_st, StatusCode::OK, "{list2_body}");
    assert_eq!(list2_body["mobileAllowAccountManagement"], true);

    let first_prov = providers[0];
    let mob_acc_id = format!("acc-mob-created-{first_prov}");
    let (mc_dir_st, mc_dir_err) = fx
        .api_bearer(
            Method::POST,
            "/api/provider-accounts",
            Some(json!({
                "id": mob_acc_id,
                "providerKind": first_prov,
                "label": "Mobile Created",
                "authMode": "subscription_cli",
                "profileIsolation": "isolated_dir",
                "profileDir": format!("profiles/{mob_acc_id}")
            })),
            &std_tok,
        )
        .await;
    assert_eq!(mc_dir_st, StatusCode::FORBIDDEN, "{mc_dir_err}");
    assert_eq!(
        mc_dir_err["error"]["code"], "owner_required",
        "{mc_dir_err}"
    );

    let (mc_st, mc_body) = fx
        .api_bearer(
            Method::POST,
            "/api/provider-accounts",
            Some(json!({
                "id": mob_acc_id,
                "providerKind": first_prov,
                "label": "Mobile Created",
                "authMode": "subscription_cli",
                "profileIsolation": "isolated_dir"
            })),
            &std_tok,
        )
        .await;
    assert_eq!(mc_st, StatusCode::CREATED, "{mc_body}");
    assert_eq!(
        mc_body["account"]["profileDir"],
        format!("profiles/{mob_acc_id}")
    );

    let (mp_st, mp_body) = fx
        .api_bearer(
            Method::PATCH,
            &format!("/api/provider-accounts/{mob_acc_id}"),
            Some(json!({ "label": "Mobile Updated" })),
            &std_tok,
        )
        .await;
    assert_eq!(mp_st, StatusCode::OK, "{mp_body}");

    let (imp_st, imp_body) = fx
        .api_bearer(
            Method::GET,
            &format!("/api/provider-accounts/{mob_acc_id}/impact"),
            None,
            &std_tok,
        )
        .await;
    assert_eq!(imp_st, StatusCode::OK, "{imp_body}");

    let (mr_st, mr_body) = fx
        .api_bearer(
            Method::POST,
            "/api/provider-accounts/reorder",
            Some(json!({ "orderedIds": [mob_acc_id] })),
            &std_tok,
        )
        .await;
    assert_eq!(mr_st, StatusCode::OK, "{mr_body}");

    let (md_st, md_body) = fx
        .api_bearer(
            Method::DELETE,
            &format!("/api/provider-accounts/{mob_acc_id}"),
            None,
            &std_tok,
        )
        .await;
    assert_eq!(md_st, StatusCode::OK, "{md_body}");

    for (method, path, body) in [
        (Method::GET, "/api/provider-accounts/active-env", None),
        (
            Method::GET,
            &format!("/api/providers/{first_prov}/update"),
            None,
        ),
    ] {
        let (st, err) = fx.api_bearer(method, path, body, &std_tok).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{path}: {err}");
        assert_eq!(err["error"]["code"], "forbidden");
    }

    let (proj_st, proj_err) = fx
        .api_bearer(
            Method::PATCH,
            &format!("/api/projects/{pid_a}"),
            Some(json!({ "defaultAccounts": { first_prov: primary_sessions[0].1 } })),
            &std_tok,
        )
        .await;
    assert_eq!(proj_st, StatusCode::FORBIDDEN, "{proj_err}");
    assert_eq!(proj_err["error"]["code"], "owner_required");

    let (dup_st, dup_err) = fx
        .api_bearer(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": pid_a,
                "role": "agent",
                "provider": first_prov,
                "accountId": Value::Null,
                "account_id": primary_sessions[0].2,
                "purpose": "conflict key bypass"
            })),
            &std_tok,
        )
        .await;
    assert_eq!(dup_st, StatusCode::BAD_REQUEST, "{dup_err}");
    assert_eq!(dup_err["error"]["code"], "invalid_request");

    let (unavail_st, unavail_err) = fx
        .api_bearer(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": pid_a,
                "role": "agent",
                "provider": first_prov,
                "accountId": "acc-does-not-exist",
                "purpose": "unavailable account check"
            })),
            &std_tok,
        )
        .await;
    assert_eq!(unavail_st, StatusCode::CONFLICT, "{unavail_err}");
    assert_eq!(unavail_err["error"]["code"], "account_unavailable");

    let (off_sw_st, off_sw_body) = fx
        .api(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "mobile": { "allowConversationAccountSwitch": false } })),
        )
        .await;
    assert_eq!(off_sw_st, StatusCode::OK, "{off_sw_body}");

    let (patch_bp_st, patch_bp_err) = fx
        .api_bearer(
            Method::PATCH,
            &format!("/api/sessions/{}", primary_sessions[0].3),
            Some(json!({
                "provider": providers[1],
                "accountId": primary_sessions[1].2
            })),
            &std_tok,
        )
        .await;
    assert_eq!(patch_bp_st, StatusCode::FORBIDDEN, "{patch_bp_err}");
    assert_eq!(
        patch_bp_err["error"]["code"],
        "mobile_account_switch_forbidden"
    );

    let owner_api_key_id = "acc-owner-secret-key-1";
    let (oak_st, oak_body) = fx
        .api(
            Method::POST,
            "/api/provider-accounts",
            Some(json!({
                "id": owner_api_key_id,
                "providerKind": first_prov,
                "label": "Owner Secret Key",
                "authMode": "api_key",
                "apiKey": "sk-owner-keep-intact-0001"
            })),
        )
        .await;
    assert_eq!(oak_st, StatusCode::CREATED, "{oak_body}");

    for (method, path, body) in [
        (
            Method::POST,
            "/api/provider-accounts".to_string(),
            Some(json!({
                "id": "acc-mob-apikey",
                "providerKind": first_prov,
                "label": "Mob API",
                "authMode": "api_key",
                "apiKey": "sk-mob-forbidden-9999"
            })),
        ),
        (
            Method::POST,
            "/api/provider-accounts".to_string(),
            Some(json!({
                "id": "acc-mob-vaultref",
                "providerKind": first_prov,
                "label": "Mob Vault",
                "vaultSecretRef": "vault:anthropic.apiKey"
            })),
        ),
        (
            Method::PATCH,
            format!("/api/provider-accounts/{}", primary_sessions[0].1),
            Some(json!({ "apiKey": "sk-mob-inject-9999" })),
        ),
        (
            Method::PATCH,
            format!("/api/provider-accounts/{owner_api_key_id}"),
            Some(json!({ "label": "hijacked" })),
        ),
        (
            Method::DELETE,
            format!("/api/provider-accounts/{owner_api_key_id}"),
            None,
        ),
        (
            Method::POST,
            "/api/provider-accounts/reorder".to_string(),
            Some(json!({ "orderedIds": [owner_api_key_id] })),
        ),
        (
            Method::POST,
            format!("/api/provider-accounts/{owner_api_key_id}/probe"),
            Some(json!({ "refreshToken": true })),
        ),
        (
            Method::GET,
            format!("/api/provider-accounts/{owner_api_key_id}/impact"),
            None,
        ),
        (
            Method::POST,
            format!("/api/provider-accounts/{owner_api_key_id}/logout"),
            Some(json!({})),
        ),
        (
            Method::POST,
            format!("/api/provider-accounts/{owner_api_key_id}/login-command"),
            Some(json!({})),
        ),
        (
            Method::POST,
            format!("/api/provider-accounts/{owner_api_key_id}/login-command"),
            Some(json!({ "action": "start", "requestId": "mob-secret-start" })),
        ),
    ] {
        let (st, err) = fx.api_bearer(method, &path, body, &std_tok).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{path}: {err}");
        assert_eq!(err["error"]["code"], "owner_required", "{path}: {err}");
    }

    let (en_sw_again_st, _) = fx
        .api(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "mobile": { "allowConversationAccountSwitch": true } })),
        )
        .await;
    assert_eq!(en_sw_again_st, StatusCode::OK);
    let (patch_bad_acc_st, patch_bad_acc_err) = fx
        .api_bearer(
            Method::PATCH,
            &format!("/api/sessions/{}", primary_sessions[0].3),
            Some(json!({
                "provider": providers[1],
                "accountId": primary_sessions[0].1
            })),
            &std_tok,
        )
        .await;
    assert_eq!(
        patch_bad_acc_st,
        StatusCode::CONFLICT,
        "{patch_bad_acc_err}"
    );
    assert_eq!(patch_bad_acc_err["error"]["code"], "account_unavailable");

    let (dis_st, dis_body) = fx
        .api(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": { "disabled": [providers[1]] } })),
        )
        .await;
    assert_eq!(dis_st, StatusCode::OK, "{dis_body}");
    let target_sid_dis = &primary_sessions[0].3;
    let target_acc_dis = &primary_sessions[1].1;
    let (patch_dis_st, patch_dis_err) = fx
        .api_bearer(
            Method::PATCH,
            &format!("/api/sessions/{target_sid_dis}"),
            Some(json!({
                "provider": providers[1],
                "accountId": target_acc_dis
            })),
            &std_tok,
        )
        .await;
    assert_eq!(patch_dis_st, StatusCode::CONFLICT, "{patch_dis_err}");
    assert_eq!(patch_dis_err["error"]["code"], "provider_disabled");
    {
        let db = DeskDb::open(&fx.sub("data/agentflow.db"), None).expect("open db");
        let audits = db
            .list_account_audit_events(Some(target_acc_dis), 20)
            .expect("audits");
        assert!(
            !audits.iter().any(|a| {
                a.action == "session_switch_account"
                    && a.outcome == "allowed"
                    && a.session_id.as_deref() == Some(target_sid_dis.as_str())
            }),
            "failed PATCH must not record allowed audit: {audits:?}"
        );
    }
    let (redis_st, _) = fx
        .api(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": { "disabled": [] } })),
        )
        .await;
    assert_eq!(redis_st, StatusCode::OK);

    let fx_ma = ServerFx::start(
        "m-acc-02-unver",
        &[("AFDESK_MULTI_ACCOUNT_LOGIN_AVAILABLE", "1")],
    )
    .await;
    let pid_ma = fx_ma.create_project("Mobile Unver", "proj-a").await;
    let sid_ma = fx_ma.create_session(&pid_ma, providers[0], None).await["sessionId"]
        .as_str()
        .expect("sessionId")
        .to_string();
    let unver_acc = format!("acc-unver-{}", providers[1]);
    fx_ma
        .create_account(&unver_acc, providers[1], "Unverified Acc")
        .await;
    let (en_ma_st, _) = fx_ma
        .api(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "mobile": { "allowConversationAccountSwitch": true } })),
        )
        .await;
    assert_eq!(en_ma_st, StatusCode::OK);
    let (tok_ma, _) = fx_ma
        .pair_mobile("m-unver-std", "mobile:standard", &[&pid_ma])
        .await;
    let (unver_st, unver_err) = fx_ma
        .api_bearer(
            Method::PATCH,
            &format!("/api/sessions/{sid_ma}"),
            Some(json!({
                "provider": providers[1],
                "accountId": unver_acc
            })),
            &tok_ma,
        )
        .await;
    assert_eq!(unver_st, StatusCode::CONFLICT, "{unver_err}");
    assert_eq!(unver_err["error"]["code"], "account_identity_unverified");
    {
        let db = DeskDb::open(&fx_ma.sub("data/agentflow.db"), None).expect("open db");
        let audits = db
            .list_account_audit_events(Some(&unver_acc), 20)
            .expect("audits");
        assert!(
            !audits
                .iter()
                .any(|a| a.action == "session_switch_account" && a.outcome == "allowed"),
            "unverified PATCH must not record allowed audit: {audits:?}"
        );
        assert!(
            audits.iter().any(|a| {
                a.action == "session_switch_account"
                    && a.outcome == "denied"
                    && a.reason_code.as_deref() == Some("account_identity_unverified")
            }),
            "unverified PATCH must record denied audit: {audits:?}"
        );
    }

    let (auto_st, auto_body) = fx
        .api(
            Method::POST,
            "/api/automations",
            Some(json!({
                "name": "SecretProjBAuto",
                "trigger": { "kind": "schedule", "cron": "0 * * * *" },
                "action": { "kind": "prompt", "text": "noop", "accountId": primary_sessions[0].1 },
                "target": { "projectId": _pid_b, "accountId": primary_sessions[0].1 }
            })),
        )
        .await;
    assert!(
        auto_st == StatusCode::CREATED || auto_st == StatusCode::OK,
        "automation create must succeed: status={auto_st}, body={auto_body}"
    );
    let (owner_imp_st, owner_imp_body) = fx
        .api(
            Method::GET,
            &format!("/api/provider-accounts/{}/impact", primary_sessions[0].1),
            None,
        )
        .await;
    assert_eq!(owner_imp_st, StatusCode::OK, "{owner_imp_body}");
    let owner_imp_raw = serde_json::to_string(&owner_imp_body).unwrap_or_default();
    assert!(
        owner_imp_raw.contains("SecretProjBAuto"),
        "owner impact must contain created automation: {owner_imp_raw}"
    );
    assert!(
        owner_imp_body["affectedScheduledJobs"]
            .as_array()
            .is_some_and(|arr| !arr.is_empty()),
        "owner impact must contain scheduled job: {owner_imp_body}"
    );
    let (imp_sc_st, imp_sc_body) = fx
        .api_bearer(
            Method::GET,
            &format!("/api/provider-accounts/{}/impact", primary_sessions[0].1),
            None,
            &std_tok,
        )
        .await;
    assert_eq!(imp_sc_st, StatusCode::OK, "{imp_sc_body}");
    let imp_raw = serde_json::to_string(&imp_sc_body).unwrap_or_default();
    assert!(
        !imp_raw.contains("SecretProjBAuto"),
        "foreign project automation leaked: {imp_raw}"
    );
    assert!(
        !imp_raw.contains("Mobile Acc B"),
        "foreign project name leaked: {imp_raw}"
    );
    assert!(
        !imp_raw.contains(&_pid_b),
        "foreign project id leaked: {imp_raw}"
    );

    let target_acc = &primary_sessions[0].1;
    for (method, path, body) in [
        (
            Method::POST,
            "/api/provider-accounts",
            Some(json!({ "id": "acc-ro-denied", "providerKind": first_prov, "label": "No" })),
        ),
        (
            Method::PATCH,
            &format!("/api/provider-accounts/{target_acc}"),
            Some(json!({ "label": "No" })),
        ),
        (
            Method::DELETE,
            &format!("/api/provider-accounts/{target_acc}"),
            None,
        ),
        (
            Method::POST,
            "/api/provider-accounts/reorder",
            Some(json!({ "orderedIds": [target_acc] })),
        ),
        (
            Method::GET,
            &format!("/api/provider-accounts/{target_acc}/impact"),
            None,
        ),
        (
            Method::POST,
            &format!("/api/provider-accounts/{target_acc}/login-command"),
            Some(json!({ "action": "start", "requestId": "ro-req-1" })),
        ),
        (
            Method::POST,
            "/api/provider-accounts/login-sessions/att-missing/callback",
            Some(json!({ "code": "ro-code" })),
        ),
    ] {
        let (st, err) = fx.api_bearer(method, path, body, &ro_tok).await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{path}: {err}");
        assert_eq!(err["error"]["code"], "forbidden");
    }
}

#[tokio::test]
async fn mobile_m_acc_02_loopback_oauth_callback_relay_and_ssrf_guards() {
    use af_desk_server::providers::SupportedProvider;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    let provider = SupportedProvider::ALL
        .into_iter()
        .find(|p| {
            p.account_capabilities().official_login
                && !p.descriptor().setup.oauth_origins.is_empty()
        })
        .expect("at least one official_login provider with oauth_origins");
    let pid = provider.id();
    let bin_name = provider.descriptor().binary_name;
    let oauth_origin = provider.descriptor().setup.oauth_origins[0];
    let oauth_url = format!(
        "https://{}{}?client_id=test&redirect_uri=",
        oauth_origin.host, oauth_origin.path_prefix
    );

    let fx = ServerFx::start("m-acc-02-relay", &[]).await;
    let project_id = fx.create_project("Relay Proj", "proj-a").await;
    let acc_id = format!("acc-relay-{pid}");
    fx.create_account(&acc_id, pid, "Relay Acc").await;

    let listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let cb_port = listener.local_addr().expect("addr").port();
    let wrong_port = cb_port.saturating_add(1).max(1025);
    let jwt_canary = "secret-jwt-canary-99";

    let success_marker = fx.sub("relay-success-received");
    let started_marker = fx.sub("relay-attempt1-started");
    let release_marker = fx.sub("relay-attempt1-release");
    let success_marker_bg = success_marker.clone();
    let login_args_joined = provider.descriptor().setup.login_args.join(" ");

    let received = Arc::new(tokio::sync::Mutex::new(Vec::<String>::new()));
    let received_bg = Arc::clone(&received);
    let listener_task = tokio::spawn(async move {
        let mut idx = 0_usize;
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let mut buf = [0_u8; 2048];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            let req_text = String::from_utf8_lossy(&buf[..n]).into_owned();
            let first_line = req_text.lines().next().unwrap_or("").to_owned();
            received_bg.lock().await.push(first_line.clone());
            let resp = if idx == 0 {
                format!(
                    "HTTP/1.1 302 Found\r\nLocation: http://localhost:{cb_port}/success?id_token={jwt_canary}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                )
            } else if idx == 1 {
                "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok".to_owned()
            } else if idx == 2 || idx == 3 {
                "HTTP/1.1 200 OK\r\nContent-Length: 10\r\nConnection: close\r\n\r\nretry-page"
                    .to_owned()
            } else {
                "HTTP/1.1 302 Found\r\nLocation: http://169.254.169.254/latest/meta-data/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_owned()
            };
            let _ = sock.write_all(resp.as_bytes()).await;
            if idx == 1 {
                let _ = fs::write(&success_marker_bg, b"ok");
            }
            idx += 1;
        }
    });

    write_exec(
        &fx.sub(&format!("bin/{bin_name}")),
        &format!(
            "#!/bin/sh\ncase \"$*\" in\n  *\"{login_args_joined}\"*) \n    echo 'Starting local login server on http://localhost:{cb_port}'\n    echo '{oauth_url}http%3A%2F%2Flocalhost%3A{cb_port}%2Fauth%2Fcallback'\n    if [ ! -f '{}' ]; then\n      : > '{}'\n      while [ ! -f '{}' ] || [ ! -f '{}' ]; do\n        sleep 0.05\n      done\n      exit 0\n    fi\n    sleep 30\n    ;;\n  *)\n    exit 0\n    ;;\nesac\n",
            started_marker.display(),
            started_marker.display(),
            success_marker.display(),
            release_marker.display(),
        ),
    );

    let (en_st, en_body) = fx
        .api(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "mobile": { "allowAccountManagement": true } })),
        )
        .await;
    assert_eq!(en_st, StatusCode::OK, "{en_body}");

    let (std_tok, std_dev_a) = fx
        .pair_mobile("m-relay-std-a", "mobile:standard", &[&project_id])
        .await;
    let (std_tok_b, _) = fx
        .pair_mobile("m-relay-std-b", "mobile:standard", &[&project_id])
        .await;
    let (ro_tok, _) = fx
        .pair_mobile("m-relay-ro", "mobile:readonly", &[&project_id])
        .await;

    let (st_start, started) = fx
        .api_bearer(
            Method::POST,
            &format!("/api/provider-accounts/{acc_id}/login-command"),
            Some(json!({ "action": "start", "requestId": "relay-req-1" })),
            &std_tok,
        )
        .await;
    assert_eq!(st_start, StatusCode::OK, "{started}");
    let attempt_id = started["attemptId"]
        .as_str()
        .expect("attemptId")
        .to_string();

    let relay_path = format!("/api/provider-accounts/login-sessions/{attempt_id}/callback");

    let mut auth_url_seen = false;
    let deadline_url = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline_url {
        let (st_status, status_body) = fx
            .api_bearer(
                Method::POST,
                &format!("/api/provider-accounts/{acc_id}/login-command"),
                Some(json!({ "action": "status", "attemptId": attempt_id })),
                &std_tok,
            )
            .await;
        assert_eq!(st_status, StatusCode::OK, "{status_body}");
        if let Some(url) = status_body["authorizationUrl"].as_str() {
            assert!(url.starts_with(&format!(
                "https://{}{}",
                oauth_origin.host, oauth_origin.path_prefix
            )));
            auth_url_seen = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        auth_url_seen,
        "owning mobile device did not receive authorizationUrl"
    );

    let (b_stat_st, b_stat_err) = fx
        .api_bearer(
            Method::POST,
            &format!("/api/provider-accounts/{acc_id}/login-command"),
            Some(json!({ "action": "status", "attemptId": attempt_id })),
            &std_tok_b,
        )
        .await;
    assert_eq!(b_stat_st, StatusCode::FORBIDDEN, "{b_stat_err}");
    assert_eq!(b_stat_err["error"]["code"], "forbidden");

    let (b_cancel_st, b_cancel_err) = fx
        .api_bearer(
            Method::POST,
            &format!("/api/provider-accounts/{acc_id}/login-command"),
            Some(json!({ "action": "cancel", "attemptId": attempt_id })),
            &std_tok_b,
        )
        .await;
    assert_eq!(b_cancel_st, StatusCode::FORBIDDEN, "{b_cancel_err}");
    assert_eq!(b_cancel_err["error"]["code"], "forbidden");

    let (b_cb_st, b_cb_err) = fx
        .api_bearer(
            Method::POST,
            &relay_path,
            Some(json!({ "code": "phone-b-hijack-99" })),
            &std_tok_b,
        )
        .await;
    assert_eq!(b_cb_st, StatusCode::FORBIDDEN, "{b_cb_err}");
    assert_eq!(b_cb_err["error"]["code"], "forbidden");

    let secret_code_1 = "fake-secret-code-relay-1";
    let secret_state_1 = "fake-secret-state-relay-1";

    for (payload, expected_status, expected_code, secret_probe) in [
        (
            json!({ "callbackUrl": format!("http://169.254.169.254:{cb_port}/auth/callback?code=ssrf-probe-99") }),
            StatusCode::BAD_REQUEST,
            "callback_host_forbidden",
            "ssrf-probe-99",
        ),
        (
            json!({ "callbackUrl": format!("http://127.0.0.1:{wrong_port}/auth/callback?code=wrong-port-99") }),
            StatusCode::BAD_REQUEST,
            "callback_port_mismatch",
            "wrong-port-99",
        ),
        (
            json!({ "callbackUrl": format!("https://127.0.0.1:{cb_port}/auth/callback?code=scheme-probe-99") }),
            StatusCode::BAD_REQUEST,
            "callback_scheme_forbidden",
            "scheme-probe-99",
        ),
        (
            json!({ "callbackUrl": format!("http://127.0.0.1:{cb_port}/auth/../auth/callback?code=trav-probe-99") }),
            StatusCode::BAD_REQUEST,
            "invalid_callback_input",
            "trav-probe-99",
        ),
        (
            json!({ "callbackUrl": format!("http://127.0.0.1:{cb_port}/auth/%2e%2e/auth/callback?code=enc-trav-99") }),
            StatusCode::BAD_REQUEST,
            "invalid_callback_input",
            "enc-trav-99",
        ),
    ] {
        let (st, err) = fx
            .api_bearer(Method::POST, &relay_path, Some(payload), &std_tok)
            .await;
        assert_eq!(st, expected_status, "{err}");
        assert_eq!(err["error"]["code"], expected_code, "{err}");
        let raw = serde_json::to_string(&err).unwrap_or_default();
        assert!(!raw.contains(secret_probe), "secret echoed in error: {raw}");
    }

    let (st_ok_1, body_ok_1) = fx
        .api_bearer(
            Method::POST,
            &relay_path,
            Some(json!({
                "callbackUrl": format!("http://localhost:{cb_port}/auth/callback?code={secret_code_1}&state={secret_state_1}")
            })),
            &std_tok,
        )
        .await;
    assert_eq!(st_ok_1, StatusCode::OK, "{body_ok_1}");
    assert_eq!(body_ok_1["ok"], true);
    assert_eq!(body_ok_1["outcome"], "relayed");
    assert_eq!(body_ok_1["forwardedStatus"], 200);
    let raw_1 = serde_json::to_string(&body_ok_1).unwrap_or_default();
    assert!(!raw_1.contains(secret_code_1));
    assert!(!raw_1.contains(secret_state_1));
    assert!(!raw_1.contains(jwt_canary));

    let (st_replay, err_replay) = fx
        .api_bearer(
            Method::POST,
            &relay_path,
            Some(json!({ "code": "replay-probe-99" })),
            &std_tok,
        )
        .await;
    assert_eq!(st_replay, StatusCode::CONFLICT, "{err_replay}");
    assert_eq!(err_replay["error"]["code"], "callback_already_relayed");

    assert!(
        success_marker.exists(),
        "listener must have received GET /success before releasing fake CLI"
    );
    fs::write(&release_marker, b"go").expect("write release marker");
    let mut final_state = String::new();
    let mut settled = false;
    let deadline_done = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline_done {
        let (st_done, done_body) = fx
            .api_bearer(
                Method::POST,
                &format!("/api/provider-accounts/{acc_id}/login-command"),
                Some(json!({ "action": "status", "attemptId": attempt_id })),
                &std_tok,
            )
            .await;
        assert_eq!(st_done, StatusCode::OK, "{done_body}");
        final_state = done_body["state"].as_str().unwrap_or("").to_string();
        if !matches!(
            final_state.as_str(),
            "starting" | "awaiting_user" | "verifying"
        ) {
            settled = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(
        settled && final_state != "cancelled",
        "attempt 1 must settle after GET /success CLI exit without cancel, got={final_state}"
    );

    let (st_start_2, started_2) = fx
        .api_bearer(
            Method::POST,
            &format!("/api/provider-accounts/{acc_id}/login-command"),
            Some(json!({ "action": "start", "requestId": "relay-req-2" })),
            &std_tok,
        )
        .await;
    assert_eq!(st_start_2, StatusCode::OK, "{started_2}");
    let attempt_id_2 = started_2["attemptId"]
        .as_str()
        .expect("attemptId")
        .to_string();
    let relay_path_2 = format!("/api/provider-accounts/login-sessions/{attempt_id_2}/callback");

    let secret_code_2 = "fake-secret-code-relay-2";
    let secret_state_2 = "fake-secret-state-relay-2";
    let mut delivered_2 = false;
    let deadline_2 = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline_2 {
        let (st_code, body_code) = fx
            .api_bearer(
                Method::POST,
                &relay_path_2,
                Some(json!({ "code": secret_code_2, "state": secret_state_2 })),
                &std_tok,
            )
            .await;
        if st_code == StatusCode::OK {
            assert_eq!(body_code["outcome"], "forwarded");
            assert_eq!(body_code["forwardedStatus"], 200);
            delivered_2 = true;
            break;
        }
        assert_eq!(
            body_code["error"]["code"], "callback_listener_unavailable",
            "unexpected status={st_code}: {body_code}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(delivered_2, "second attempt callback not delivered");

    let (st_retry_2, body_retry_2) = fx
        .api_bearer(
            Method::POST,
            &relay_path_2,
            Some(json!({ "code": "retry-after-200-code", "state": "retry-state" })),
            &std_tok,
        )
        .await;
    assert_eq!(st_retry_2, StatusCode::OK, "{body_retry_2}");
    assert_eq!(body_retry_2["outcome"], "forwarded");

    let (st_cancel_2, _) = fx
        .api_bearer(
            Method::POST,
            &format!("/api/provider-accounts/{acc_id}/login-command"),
            Some(json!({ "action": "cancel", "attemptId": attempt_id_2 })),
            &std_tok,
        )
        .await;
    assert_eq!(st_cancel_2, StatusCode::OK);

    let (st_start_3, started_3) = fx
        .api_bearer(
            Method::POST,
            &format!("/api/provider-accounts/{acc_id}/login-command"),
            Some(json!({ "action": "start", "requestId": "relay-req-3" })),
            &std_tok,
        )
        .await;
    assert_eq!(st_start_3, StatusCode::OK, "{started_3}");
    let attempt_id_3 = started_3["attemptId"]
        .as_str()
        .expect("attemptId")
        .to_string();
    let relay_path_3 = format!("/api/provider-accounts/login-sessions/{attempt_id_3}/callback");

    let (st_unk, err_unk) = fx
        .api_bearer(
            Method::POST,
            "/api/provider-accounts/login-sessions/att-does-not-exist/callback",
            Some(json!({ "code": "unknown-probe-99" })),
            &std_tok,
        )
        .await;
    assert_eq!(st_unk, StatusCode::NOT_FOUND, "{err_unk}");
    assert_eq!(err_unk["error"]["code"], "login_attempt_not_found");

    let (st_ro, err_ro) = fx
        .api_bearer(
            Method::POST,
            &relay_path_3,
            Some(json!({ "code": "ro-probe-99" })),
            &ro_tok,
        )
        .await;
    assert_eq!(st_ro, StatusCode::FORBIDDEN, "{err_ro}");
    assert_eq!(err_ro["error"]["code"], "forbidden");

    let mut redir_checked = false;
    let deadline_3 = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline_3 {
        let (st_redir, err_redir) = fx
            .api_bearer(
                Method::POST,
                &relay_path_3,
                Some(json!({ "code": "redir-probe-99" })),
                &std_tok,
            )
            .await;
        if st_redir == StatusCode::BAD_GATEWAY {
            assert_eq!(err_redir["error"]["code"], "callback_relay_failed");
            assert_eq!(err_redir["forwardedStatus"], 302);
            redir_checked = true;
            break;
        }
        assert_eq!(
            err_redir["error"]["code"], "callback_listener_unavailable",
            "unexpected status={st_redir}: {err_redir}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(redir_checked, "redirect block check did not run");

    let (st_cancel_3, _) = fx
        .api_bearer(
            Method::POST,
            &format!("/api/provider-accounts/{acc_id}/login-command"),
            Some(json!({ "action": "cancel", "attemptId": attempt_id_3 })),
            &std_tok,
        )
        .await;
    assert_eq!(st_cancel_3, StatusCode::OK);

    let (del_st, del_body) = fx
        .api_bearer(
            Method::DELETE,
            &format!("/api/provider-accounts/{acc_id}"),
            None,
            &std_tok,
        )
        .await;
    assert_eq!(del_st, StatusCode::OK, "{del_body}");
    {
        let db = DeskDb::open(&fx.sub("data/agentflow.db"), None).expect("open db");
        let audits = db
            .list_account_audit_events(Some(&acc_id), 20)
            .expect("audits");
        assert!(
            audits.iter().any(|a| {
                a.action == "account_disconnect"
                    && a.outcome == "allowed"
                    && a.device_id.as_deref() == Some(std_dev_a.as_str())
            }),
            "expected mobile device_id on account_disconnect audit: {audits:?}"
        );
        for action in [
            "login_session_start",
            "login_callback_relay",
            "login_session_cancel",
        ] {
            assert!(
                audits.iter().any(|a| {
                    a.action == action && a.device_id.as_deref() == Some(std_dev_a.as_str())
                }),
                "expected mobile device_id on {action} audit: {audits:?}"
            );
        }
    }

    listener_task.abort();
    let seen = received.lock().await.clone();
    assert!(
        seen.iter()
            .any(|l| l.starts_with(&format!("GET /auth/callback?code={secret_code_1}"))),
        "first callback missing: {seen:?}"
    );
    assert!(
        seen.iter().any(|l| l.starts_with("GET /success?id_token=")),
        "single-hop /success ping missing: {seen:?}"
    );
    assert!(
        seen.iter()
            .any(|l| l.starts_with(&format!("GET /auth/callback?code={secret_code_2}"))),
        "second callback missing: {seen:?}"
    );

    let server_stderr = fs::read_to_string(fx.sub("server.stderr")).unwrap_or_default();
    for secret in [
        secret_code_1,
        secret_state_1,
        secret_code_2,
        secret_state_2,
        jwt_canary,
        "phone-b-hijack-99",
        "ssrf-probe-99",
        "wrong-port-99",
        "scheme-probe-99",
        "trav-probe-99",
        "enc-trav-99",
        "replay-probe-99",
        "unknown-probe-99",
        "redir-probe-99",
    ] {
        assert!(
            !server_stderr.contains(secret),
            "secret leaked in server stderr: {secret}"
        );
    }

    let fx_boff = ServerFx::start("m-acc-02-boff", &[("AFDESK_B_OFF", "1")]).await;
    let proj_boff = fx_boff.create_project("BOff Proj", "proj-a").await;
    let (en_boff, _) = fx_boff
        .api(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "mobile": { "allowAccountManagement": true } })),
        )
        .await;
    assert_eq!(en_boff, StatusCode::OK);
    let (tok_boff, _) = fx_boff
        .pair_mobile("m-boff-std", "mobile:standard", &[&proj_boff])
        .await;
    let (st_boff, body_boff) = fx_boff
        .api_bearer(
            Method::POST,
            "/api/provider-accounts/login-sessions/att-boff/callback",
            Some(json!({ "code": "boff-probe" })),
            &tok_boff,
        )
        .await;
    assert_eq!(st_boff, StatusCode::SERVICE_UNAVAILABLE, "{body_boff}");
    assert_eq!(body_boff["error"]["code"], "feature_disabled");
}

#[tokio::test]
async fn remote_owner_ssh_attach_login_session_device_auth_state_binding_and_permissions_e2e() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn http_json(
        port: u16,
        method: Method,
        path: &str,
        body: Option<Value>,
        headers: &[(&str, &str)],
    ) -> (StatusCode, http::HeaderMap, Value) {
        let stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        let (mut tx, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .expect("handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let bytes = body
            .map(|v| serde_json::to_vec(&v).unwrap())
            .unwrap_or_default();
        let host_hdr = format!("127.0.0.1:{port}");
        let mut req = Request::builder().method(method).uri(path);
        let mut has_host = false;
        for (k, v) in headers {
            if k.eq_ignore_ascii_case("host") {
                has_host = true;
            }
            req = req.header(*k, *v);
        }
        if !has_host {
            req = req.header("host", host_hdr);
        }
        if !bytes.is_empty() {
            req = req.header("content-type", "application/json");
        }
        let resp = tx
            .send_request(req.body(Full::new(Bytes::from(bytes))).unwrap())
            .await
            .expect("send");
        let st = resp.status();
        let resp_headers = resp.headers().clone();
        let raw = resp.into_body().collect().await.expect("body").to_bytes();
        let json = serde_json::from_slice(&raw).unwrap_or(Value::Null);
        (st, resp_headers, json)
    }

    async fn attach_cookie(local_port: u16, attach_port: u16, label: &str) -> String {
        let local_auth = format!("Bearer {TEST_TOKEN}");
        let attach_host = format!("127.0.0.1:{attach_port}");
        let attach_origin = format!("http://127.0.0.1:{attach_port}");
        let (health_st, _, health) = http_json(
            attach_port,
            Method::GET,
            "/api/health",
            None,
            &[("host", &attach_host), ("origin", &attach_origin)],
        )
        .await;
        assert_eq!(health_st, StatusCode::OK, "{health}");
        let instance_id = health["instanceId"].as_str().expect("instanceId");
        let (issue_st, _, issue) = http_json(
            local_port,
            Method::POST,
            "/api/auth/device/issue",
            Some(json!({ "label": label })),
            &[("authorization", &local_auth)],
        )
        .await;
        assert_eq!(issue_st, StatusCode::OK, "{issue}");
        let code = issue["code"].as_str().expect("code");
        let (ex_st, ex_headers, ex_body) = http_json(
            attach_port,
            Method::POST,
            "/api/auth/device/exchange",
            Some(json!({
                "code": code,
                "deviceLabel": label,
                "instanceId": instance_id,
            })),
            &[("host", &attach_host), ("origin", &attach_origin)],
        )
        .await;
        assert_eq!(ex_st, StatusCode::OK, "{ex_body}");
        let expected_name = format!("codeden_attach_{attach_port}=");
        for val in ex_headers.get_all(http::header::SET_COOKIE) {
            if let Ok(raw) = val.to_str()
                && raw.starts_with(&expected_name)
            {
                return raw.split(';').next().unwrap_or("").to_string();
            }
        }
        panic!("missing attach cookie");
    }

    let root = std::env::temp_dir().join(format!("af-remote-owner-e2e-{}", uuid::Uuid::new_v4()));
    for d in ["bin", "home", "lock", "data", "proj-a"] {
        fs::create_dir_all(root.join(d)).expect("mkdir");
    }
    let attach_probe = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let attach_port = attach_probe.local_addr().expect("addr").port();
    drop(attach_probe);

    let cb_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind cb");
    let cb_port = cb_listener.local_addr().expect("cb addr").port();
    let seen_cb = Arc::new(tokio::sync::Mutex::new(Vec::<String>::new()));
    let seen_cb_bg = Arc::clone(&seen_cb);
    let cb_task = tokio::spawn(async move {
        while let Ok((mut sock, _)) = cb_listener.accept().await {
            let mut buf = [0_u8; 2048];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            let first = String::from_utf8_lossy(&buf[..n])
                .lines()
                .next()
                .unwrap_or("")
                .to_owned();
            seen_cb_bg.lock().await.push(first.clone());
            let resp = if first.starts_with("GET /success") {
                "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok".to_owned()
            } else {
                format!(
                    "HTTP/1.1 302 Found\r\nLocation: http://localhost:{cb_port}/success\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                )
            };
            let _ = sock.write_all(resp.as_bytes()).await;
        }
    });

    let expected_state = "rfc9700-e2e-state-1";
    let mobile_state = "rfc9700-mobile-state-2";
    let codex_args_log = root.join("codex-args.log");
    write_exec(
        &root.join("bin/codex"),
        &format!(
            "#!/bin/sh\necho \"$*\" >> '{}'\ncase \"$*\" in\n  *\"--device-auth\"*)\n    echo 'Open https://auth.openai.com/codex/device'\n    echo ''\n    echo 'Enter this one-time code'\n    echo '   QWER-67890'\n    sleep 5\n    ;;\n  *\"login\"*)\n    echo 'https://auth.openai.com/oauth/authorize?client_id=test&state={mobile_state}&redirect_uri=http%3A%2F%2F127.0.0.1%3A{cb_port}%2Fauth%2Fcallback'\n    sleep 5\n    ;;\n  *)\n    exit 0\n    ;;\nesac\n",
            codex_args_log.display(),
        ),
    );
    write_exec(
        &root.join("bin/claude"),
        &format!(
            "#!/bin/sh\ncase \"$*\" in\n  *\"auth login\"*)\n    echo 'https://claude.ai/oauth/authorize?client_id=test&state={expected_state}&redirect_uri=http%3A%2F%2F127.0.0.1%3A{cb_port}%2Fauth%2Fcallback'\n    sleep 5\n    ;;\n  *)\n    exit 0\n    ;;\nesac\n"
        ),
    );

    let token_path = root.join("token.txt");
    fs::write(&token_path, format!("{TEST_TOKEN}\n")).expect("token");
    fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod");
    let stderr = fs::File::create(root.join("server.stderr")).expect("stderr");
    let mut cmd =
        af_desk_server::git_env::command_std_without_git_env(env!("CARGO_BIN_EXE_af-desk-server"));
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
    .env_remove("AFDESK_HOST_KIND")
    .env_remove("AFDESK_B_OFF");
    let mut child = cmd
        .args(["--host", "127.0.0.1", "--port", "0"])
        .args(["--enable-ssh-attach", "--attach-port"])
        .arg(attach_port.to_string())
        .args(["--token-file", token_path.to_str().unwrap()])
        .args(["--lock-home", root.join("lock").to_str().unwrap()])
        .args(["--data-dir", root.join("data").to_str().unwrap()])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::from(stderr))
        .spawn()
        .expect("spawn af-desk-server");
    let mut reader = BufReader::new(child.stdout.take().expect("stdout"));
    let mut line = String::new();
    assert!(reader.read_line(&mut line).expect("ready line") > 0);
    let ready: Value = serde_json::from_str(line.trim()).expect("ready json");
    let local_port = ready["port"].as_u64().expect("port") as u16;
    std::thread::spawn(move || {
        let _ = std::io::Read::read_to_end(&mut reader, &mut Vec::new());
    });
    let fx = ServerFx {
        child,
        port: local_port,
        root: root.clone(),
        token: TEST_TOKEN.to_string(),
        keep_root_on_drop: false,
    };
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    while tokio::time::Instant::now() < deadline {
        if fx
            .try_api_with_token(Method::GET, "/api/health", None, Some(&fx.token))
            .await
            .is_some_and(|(s, _)| s == StatusCode::OK)
        {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    let proj_id = fx.create_project("Remote Owner Proj", "proj-a").await;
    let codex_acc = "acc-remote-codex";
    let claude_acc = "acc-remote-claude";
    fx.create_account(codex_acc, "codex", "Remote Codex").await;
    fx.create_account(claude_acc, "claude", "Remote Claude")
        .await;

    let attach_host = format!("127.0.0.1:{attach_port}");
    let attach_origin = format!("http://127.0.0.1:{attach_port}");
    let cookie_a = attach_cookie(local_port, attach_port, "Mac A").await;
    let cookie_b = attach_cookie(local_port, attach_port, "Mac B").await;
    let (std_tok, _) = fx
        .pair_mobile("m-remote-std", "mobile:standard", &[&proj_id])
        .await;
    let (ro_tok, _) = fx
        .pair_mobile("m-remote-ro", "mobile:readonly", &[&proj_id])
        .await;

    let (_, local_list) = fx.api(Method::GET, "/api/provider-accounts", None).await;
    assert_eq!(local_list["loginSessionSupported"], true);

    let (ssh_list_st, _, ssh_list) = http_json(
        attach_port,
        Method::GET,
        "/api/provider-accounts",
        None,
        &[
            ("host", attach_host.as_str()),
            ("origin", attach_origin.as_str()),
            ("cookie", &cookie_a),
        ],
    )
    .await;
    assert_eq!(ssh_list_st, StatusCode::OK, "{ssh_list}");
    assert_eq!(ssh_list["loginSessionSupported"], true);

    let (_, std_off_list) = fx
        .api_bearer(Method::GET, "/api/provider-accounts", None, &std_tok)
        .await;
    assert_eq!(std_off_list["loginSessionSupported"], false);

    let (_, ro_list) = fx
        .api_bearer(Method::GET, "/api/provider-accounts", None, &ro_tok)
        .await;
    assert_eq!(ro_list["loginSessionSupported"], false);

    let (en_st, _) = fx
        .api(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "mobile": { "allowAccountManagement": true } })),
        )
        .await;
    assert_eq!(en_st, StatusCode::OK);

    let (_, std_on_list) = fx
        .api_bearer(Method::GET, "/api/provider-accounts", None, &std_tok)
        .await;
    assert_eq!(std_on_list["loginSessionSupported"], true);

    let (_, ro_on_list) = fx
        .api_bearer(Method::GET, "/api/provider-accounts", None, &ro_tok)
        .await;
    assert_eq!(ro_on_list["loginSessionSupported"], false);

    let (codex_st, _, codex_start) = http_json(
        attach_port,
        Method::POST,
        &format!("/api/provider-accounts/{codex_acc}/login-command"),
        Some(json!({ "action": "start", "requestId": "ssh-codex-1" })),
        &[
            ("host", attach_host.as_str()),
            ("origin", attach_origin.as_str()),
            ("cookie", &cookie_a),
        ],
    )
    .await;
    assert_eq!(codex_st, StatusCode::OK, "{codex_start}");
    assert_eq!(codex_start["interaction"], "device_code");
    let codex_att = codex_start["attemptId"].as_str().expect("codex attemptId");
    let mut saw_device = false;
    let poll_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < poll_deadline {
        let (st, _, body) = http_json(
            attach_port,
            Method::POST,
            &format!("/api/provider-accounts/{codex_acc}/login-command"),
            Some(json!({ "action": "status", "attemptId": codex_att })),
            &[
                ("host", attach_host.as_str()),
                ("origin", attach_origin.as_str()),
                ("cookie", &cookie_a),
            ],
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{body}");
        if body["deviceUserCode"] == "QWER-67890"
            && body["deviceVerificationUrl"] == "https://auth.openai.com/codex/device"
        {
            saw_device = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    assert!(saw_device, "ssh_attach owner missing device code/url");
    let (cancel_st, _, _) = http_json(
        attach_port,
        Method::POST,
        &format!("/api/provider-accounts/{codex_acc}/login-command"),
        Some(json!({ "action": "cancel", "attemptId": codex_att })),
        &[
            ("host", attach_host.as_str()),
            ("origin", attach_origin.as_str()),
            ("cookie", &cookie_a),
        ],
    )
    .await;
    assert_eq!(cancel_st, StatusCode::OK);
    let ssh_codex_args = fs::read_to_string(&codex_args_log).expect("codex args");
    assert!(ssh_codex_args.contains("--device-auth"), "{ssh_codex_args}");

    let (cl_st, _, cl_start) = http_json(
        attach_port,
        Method::POST,
        &format!("/api/provider-accounts/{claude_acc}/login-command"),
        Some(json!({ "action": "start", "requestId": "ssh-claude-1" })),
        &[
            ("host", attach_host.as_str()),
            ("origin", attach_origin.as_str()),
            ("cookie", &cookie_a),
        ],
    )
    .await;
    assert_eq!(cl_st, StatusCode::OK, "{cl_start}");
    let cl_att = cl_start["attemptId"].as_str().expect("claude attemptId");
    let mut saw_auth_url = false;
    let poll_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < poll_deadline {
        let (st, _, body) = http_json(
            attach_port,
            Method::POST,
            &format!("/api/provider-accounts/{claude_acc}/login-command"),
            Some(json!({ "action": "status", "attemptId": cl_att })),
            &[
                ("host", attach_host.as_str()),
                ("origin", attach_origin.as_str()),
                ("cookie", &cookie_a),
            ],
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{body}");
        if body["authorizationUrl"]
            .as_str()
            .is_some_and(|u| u.starts_with("https://claude.ai/oauth/authorize"))
        {
            saw_auth_url = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    assert!(saw_auth_url, "ssh_attach owner missing authorizationUrl");

    let relay_path = format!("/api/provider-accounts/login-sessions/{cl_att}/callback");
    for (path, body) in [
        (
            format!("/api/provider-accounts/{claude_acc}/login-command"),
            json!({ "action": "status", "attemptId": cl_att }),
        ),
        (
            format!("/api/provider-accounts/{claude_acc}/login-command"),
            json!({ "action": "cancel", "attemptId": cl_att }),
        ),
        (
            relay_path.clone(),
            json!({ "code": "hijack", "state": expected_state }),
        ),
    ] {
        let (st, _, err) = http_json(
            attach_port,
            Method::POST,
            &path,
            Some(body),
            &[
                ("host", attach_host.as_str()),
                ("origin", attach_origin.as_str()),
                ("cookie", &cookie_b),
            ],
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{path} {err}");
        assert_eq!(err["error"]["code"], "forbidden");
    }

    for bad_cb in [
        json!({ "code": "no-state" }),
        json!({ "code": "wrong-state", "state": "mismatch-state" }),
    ] {
        let (st, _, err) = http_json(
            attach_port,
            Method::POST,
            &relay_path,
            Some(bad_cb),
            &[
                ("host", attach_host.as_str()),
                ("origin", attach_origin.as_str()),
                ("cookie", &cookie_a),
            ],
        )
        .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{err}");
        assert_eq!(err["error"]["code"], "invalid_callback_input");
    }
    assert!(
        seen_cb.lock().await.is_empty(),
        "bad state must not hit loopback listener"
    );

    let (ok_cb_st, _, ok_cb_body) = http_json(
        attach_port,
        Method::POST,
        &relay_path,
        Some(json!({ "code": "good-code", "state": expected_state })),
        &[
            ("host", attach_host.as_str()),
            ("origin", attach_origin.as_str()),
            ("cookie", &cookie_a),
        ],
    )
    .await;
    assert_eq!(ok_cb_st, StatusCode::OK, "{ok_cb_body}");
    assert_eq!(ok_cb_body["outcome"], "relayed");
    let _ = http_json(
        attach_port,
        Method::POST,
        &format!("/api/provider-accounts/{claude_acc}/login-command"),
        Some(json!({ "action": "cancel", "attemptId": cl_att })),
        &[
            ("host", attach_host.as_str()),
            ("origin", attach_origin.as_str()),
            ("cookie", &cookie_a),
        ],
    )
    .await;

    let _ = fs::remove_file(&codex_args_log);
    let (m_st, m_start) = fx
        .api_bearer(
            Method::POST,
            &format!("/api/provider-accounts/{codex_acc}/login-command"),
            Some(json!({ "action": "start", "requestId": "mobile-codex-1" })),
            &std_tok,
        )
        .await;
    assert_eq!(m_st, StatusCode::OK, "{m_start}");
    assert_eq!(m_start["interaction"], "host_browser");
    let m_att = m_start["attemptId"].as_str().expect("mobile attemptId");
    let mut m_saw_url = false;
    let poll_deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < poll_deadline {
        let (st, body) = fx
            .api_bearer(
                Method::POST,
                &format!("/api/provider-accounts/{codex_acc}/login-command"),
                Some(json!({ "action": "status", "attemptId": m_att })),
                &std_tok,
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{body}");
        if body["authorizationUrl"]
            .as_str()
            .is_some_and(|u| u.starts_with("https://auth.openai.com/oauth/authorize"))
        {
            m_saw_url = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
    assert!(m_saw_url, "mobile:standard codex missing authorizationUrl");
    let m_args = fs::read_to_string(&codex_args_log).expect("mobile codex args");
    assert!(!m_args.contains("--device-auth"), "{m_args}");
    let (m_cb_st, m_cb_body) = fx
        .api_bearer(
            Method::POST,
            &format!("/api/provider-accounts/login-sessions/{m_att}/callback"),
            Some(json!({ "code": "mobile-code", "state": mobile_state })),
            &std_tok,
        )
        .await;
    assert_eq!(m_cb_st, StatusCode::OK, "{m_cb_body}");
    let _ = fx
        .api_bearer(
            Method::POST,
            &format!("/api/provider-accounts/{codex_acc}/login-command"),
            Some(json!({ "action": "cancel", "attemptId": m_att })),
            &std_tok,
        )
        .await;

    cb_task.abort();
}

#[tokio::test]
async fn disabled_archived_or_mismatched_project_default_returns_account_unavailable_without_fallback()
 {
    let fx = ServerFx::start(
        "proj-default-unavail",
        &[("AFDESK_MULTI_ACCOUNT_LOGIN_AVAILABLE", "1")],
    )
    .await;
    fx.create_account("acc-codex-def", "codex", "Codex Default")
        .await;
    fx.create_account("acc-codex-1", "codex", "Codex Active 1")
        .await;
    fx.create_account("acc-codex-2", "codex", "Codex Active 2")
        .await;
    fx.create_account("acc-codex-arch", "codex", "Codex Archived")
        .await;
    fx.create_account("acc-claude-wrong", "claude", "Claude Wrong")
        .await;

    let pid = fx.create_project("Default Guard E2E", "proj-a").await;
    let (st, patched) = fx
        .api(
            Method::PATCH,
            &format!("/api/projects/{pid}"),
            Some(json!({ "defaultAccounts": { "codex": "acc-codex-def" } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{patched}");

    let (st, dis_body) = fx
        .api(
            Method::PATCH,
            "/api/provider-accounts/acc-codex-def",
            Some(json!({ "enabled": false })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{dis_body}");

    let (st, body_two_active) = fx
        .api(
            Method::POST,
            "/api/sessions",
            Some(json!({ "projectId": pid, "role": "agent", "provider": "codex" })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{body_two_active}");
    assert_eq!(body_two_active["error"]["code"], "account_unavailable");

    let (st, _) = fx
        .api(
            Method::PATCH,
            "/api/provider-accounts/acc-codex-2",
            Some(json!({ "enabled": false })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let (st, _) = fx
        .api(
            Method::PATCH,
            "/api/provider-accounts/acc-codex-arch",
            Some(json!({ "enabled": false })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    let (st, body_one_active) = fx
        .api(
            Method::POST,
            "/api/sessions",
            Some(json!({ "projectId": pid, "role": "agent", "provider": "codex" })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{body_one_active}");
    assert_eq!(body_one_active["error"]["code"], "account_unavailable");

    let (st, body_with_turn) = fx
        .api(
            Method::POST,
            "/api/sessions",
            Some(json!({ "projectId": pid, "role": "agent", "provider": "codex", "text": "hi" })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{body_with_turn}");
    assert_eq!(body_with_turn["error"]["code"], "account_unavailable");

    {
        let db = DeskDb::open(&fx.sub("data/agentflow.db"), None).expect("open db");
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE provider_accounts SET archived_at = '2026-12-29T00:00:00Z' WHERE id = 'acc-codex-arch'",
                [],
            )?;
            let enc_arch = serde_json::to_string(&json!({ "codex": "acc-codex-arch" })).unwrap();
            conn.execute(
                "UPDATE projects SET default_accounts_json = ?1 WHERE id = ?2",
                af_desk_db::rusqlite::params![enc_arch, pid],
            )?;
            Ok(())
        })
        .expect("set archived default");
    }
    let (st, body_archived) = fx
        .api(
            Method::POST,
            "/api/sessions",
            Some(json!({ "projectId": pid, "role": "agent", "provider": "codex" })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{body_archived}");
    assert_eq!(body_archived["error"]["code"], "account_unavailable");

    let (st, rot_settings) = fx
        .api(
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "providers": { "accountFailover": { "codex": { "ownerAutoRotate": true } } }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{rot_settings}");
    {
        let db = DeskDb::open(&fx.sub("data/agentflow.db"), None).expect("open db");
        db.with_conn(|conn| {
            let enc_mismatch =
                serde_json::to_string(&json!({ "codex": "acc-claude-wrong" })).unwrap();
            conn.execute(
                "UPDATE projects SET default_accounts_json = ?1 WHERE id = ?2",
                af_desk_db::rusqlite::params![enc_mismatch, pid],
            )?;
            Ok(())
        })
        .expect("set mismatched default");
    }
    let (st, body_mismatch) = fx
        .api(
            Method::POST,
            "/api/sessions",
            Some(json!({ "projectId": pid, "role": "agent", "provider": "codex" })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{body_mismatch}");
    assert_eq!(body_mismatch["error"]["code"], "account_unavailable");
}
