#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::time::Duration;

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use bytes::Bytes;
use http::header::SET_COOKIE;
use http::{HeaderMap, Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TOKEN: &str = "lsp-manager-real-server-e2e-token-0123456789";
const REQ_TIMEOUT: Duration = Duration::from_secs(10);

struct LspE2eFixture {
    srv: Option<RunningServer>,
    root: PathBuf,
    worktree: PathBuf,
}

impl LspE2eFixture {
    async fn start() -> Self {
        let root = std::env::temp_dir().join(format!("af-lsp-e2e-{}", uuid::Uuid::new_v4()));
        let data = root.join("data");
        let lock = root.join("lock");
        let home = root.join("home");
        let bin = root.join("bin");
        let worktree = root.join("worktree");
        for dir in [&data, &lock, &home, &bin, &worktree] {
            fs::create_dir_all(dir).expect("mkdir fixture");
        }
        fs::write(
            data.join("settings.json"),
            serde_json::to_vec_pretty(&json!({ "lsp": { "enabled": true } })).expect("settings"),
        )
        .expect("write settings.json");
        fs::create_dir_all(worktree.join("src")).expect("mkdir src");
        fs::create_dir_all(worktree.join(".gemini")).expect("mkdir .gemini");
        fs::create_dir_all(worktree.join(".git")).expect("mkdir .git");
        fs::write(worktree.join("src/lib.rs"), "pub fn lsp_e2e() {}\n").expect("write lib.rs");
        fs::write(worktree.join(".gemini/secret.txt"), "secret\n").expect("write .gemini");
        fs::write(worktree.join(".git/config"), "[core]\n").expect("write .git/config");
        fs::write(root.join("outside.rs"), "secret\n").expect("write outside.rs");

        let cfg = Config {
            port: 0,
            host: "127.0.0.1".into(),
            token: TOKEN.into(),
            allowed_origins: vec![],
            legacy_upstream: None,
            shadow_log: None,
            lock_home: lock,
            data_dir: Some(data),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            version: "lsp-e2e-test".into(),
            instance_id: format!("inst-lsp-e2e-{}", uuid::Uuid::new_v4()),
            attach_port: Some(0),
            headless_host: true,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let srv = spawn_server_with_isolated_discovery(cfg, home, bin, true)
            .await
            .expect("spawn real af-desk-server");
        Self {
            srv: Some(srv),
            root,
            worktree,
        }
    }

    fn srv(&self) -> &RunningServer {
        self.srv.as_ref().expect("server still running")
    }

    async fn shutdown(mut self) {
        if let Some(srv) = self.srv.take() {
            srv.shutdown().await;
        }
    }

    async fn send(
        &self,
        port: u16,
        method: Method,
        path: &str,
        headers: &[(&str, &str)],
        body: Option<Value>,
    ) -> (StatusCode, HeaderMap, Value) {
        let io = TokioIo::new(
            TcpStream::connect(("127.0.0.1", port))
                .await
                .expect("connect tcp"),
        );
        let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
            .await
            .expect("http1 handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });

        let mut builder = Request::builder().method(method).uri(path);
        let mut has_host = false;
        for (k, v) in headers {
            if k.eq_ignore_ascii_case("host") {
                has_host = true;
            }
            builder = builder.header(*k, *v);
        }
        if !has_host {
            builder = builder.header("host", format!("127.0.0.1:{port}"));
        }
        let payload = if let Some(val) = body {
            builder = builder.header("content-type", "application/json");
            Bytes::from(serde_json::to_vec(&val).expect("serialize body"))
        } else {
            Bytes::new()
        };
        let req = builder.body(Full::new(payload)).expect("build request");
        let resp = tokio::time::timeout(REQ_TIMEOUT, sender.send_request(req))
            .await
            .expect("http timeout")
            .expect("http response");
        let status = resp.status();
        let resp_headers = resp.headers().clone();
        let raw = resp
            .into_body()
            .collect()
            .await
            .expect("collect body")
            .to_bytes();
        let json_val = serde_json::from_slice(&raw).unwrap_or(Value::Null);
        (status, resp_headers, json_val)
    }

    async fn owner_req(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let auth = format!("Bearer {TOKEN}");
        let (status, _, val) = self
            .send(
                self.srv().port(),
                method,
                path,
                &[("authorization", &auth)],
                body,
            )
            .await;
        (status, val)
    }

    async fn pair_mobile_token(&self, scope: &str, device_id: &str) -> String {
        let (st, pair) = self
            .owner_req(
                Method::POST,
                "/api/network/mobile-pair",
                Some(json!({ "allowLoopback": true, "scope": scope })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "pair failed: {pair}");
        let (st, _, exchanged) = self
            .send(
                self.srv().port(),
                Method::POST,
                "/api/auth/pair/exchange",
                &[],
                Some(json!({
                    "code": pair["code"],
                    "env": pair["environmentId"],
                    "deviceId": device_id,
                    "deviceName": device_id,
                    "platform": "ios",
                })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "exchange failed: {exchanged}");
        exchanged["sessionToken"]
            .as_str()
            .or_else(|| exchanged["accessToken"].as_str())
            .or_else(|| exchanged["token"].as_str())
            .expect("mobile token")
            .to_string()
    }

    async fn exchange_ssh_attach_cookie(&self) -> (u16, String, String, String) {
        let attach_port = self.srv().ssh_attach_port().expect("ssh attach active");
        let (st, issued) = self
            .owner_req(
                Method::POST,
                "/api/auth/device/issue",
                Some(json!({ "label": "E2E GPUI" })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "device issue: {issued}");
        let code = issued["code"].as_str().expect("device code");
        let host = format!("127.0.0.1:{attach_port}");
        let origin = format!("http://{host}");
        let (st, headers, exchanged) = self
            .send(
                attach_port,
                Method::POST,
                "/api/auth/device/exchange",
                &[("host", &host), ("origin", &origin)],
                Some(json!({
                    "code": code,
                    "deviceLabel": "E2E GPUI",
                    "instanceId": self.srv().instance_id(),
                })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "device exchange: {exchanged}");
        let cookie_prefix = format!("codeden_attach_{attach_port}=");
        let cookie_pair = headers
            .get_all(SET_COOKIE)
            .iter()
            .filter_map(|v| v.to_str().ok())
            .find_map(|raw| {
                let first = raw.split(';').next()?.trim();
                first.starts_with(&cookie_prefix).then(|| first.to_string())
            })
            .expect("attach cookie");
        (attach_port, host, origin, cookie_pair)
    }
}

impl Drop for LspE2eFixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[tokio::test]
async fn real_server_lsp_owner_lifecycle_and_ssh_mobile_denials() {
    let fx = LspE2eFixture::start().await;

    let (st, _, _) = fx
        .send(fx.srv().port(), Method::GET, "/api/lsp/status", &[], None)
        .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    let (st, status_json) = fx.owner_req(Method::GET, "/api/lsp/status", None).await;
    assert_eq!(st, StatusCode::OK, "status: {status_json}");
    assert_eq!(status_json["afWorkerConnected"], Value::Bool(false));
    assert_eq!(status_json["activeInstances"], json!(0));

    let (st, _) = fx.owner_req(Method::GET, "/api/lsp-other", None).await;
    assert_eq!(st, StatusCode::NOT_FOUND);

    for protected in [".gemini/secret.txt", ".git/config"] {
        let (st, prot_err) = fx
            .owner_req(
                Method::POST,
                "/api/lsp/query",
                Some(json!({
                    "language": "rust",
                    "worktreeRoot": fx.worktree.display().to_string(),
                    "operation": "definition",
                    "path": protected,
                    "line": 0,
                    "character": 0
                })),
            )
            .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "protected {protected}");
        assert_eq!(prot_err["error"]["code"], "protected_path_blocked");
    }

    let (st, trav_err) = fx
        .owner_req(
            Method::POST,
            "/api/lsp/query",
            Some(json!({
                "language": "rust",
                "worktreeRoot": fx.worktree.display().to_string(),
                "operation": "definition",
                "path": "../outside.rs",
                "line": 0,
                "character": 0
            })),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(trav_err["error"]["code"], "path_traversal_blocked");

    let (st, write_err) = fx
        .owner_req(
            Method::POST,
            "/api/lsp/query",
            Some(json!({
                "language": "rust",
                "worktreeRoot": fx.worktree.display().to_string(),
                "operation": "definition",
                "rawMethod": "workspace/applyEdit",
                "path": "src/lib.rs",
                "line": 0,
                "character": 0
            })),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(write_err["error"]["code"], "lsp_write_forbidden");

    let valid_sha = "a".repeat(64);
    let (st, attacker_err) = fx
        .owner_req(
            Method::POST,
            "/api/lsp/install/preview",
            Some(json!({
                "language": "rust",
                "version": "2026-03-01",
                "source": {
                    "officialProvider": "attacker/evil",
                    "httpsUrl": "https://github.com/attacker/evil/releases/download/v1/rust-analyzer",
                    "sha256": valid_sha,
                    "sizeBytes": 128
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(attacker_err["error"]["code"], "untrusted_source_host");

    let (st, preview_resp) = fx
        .owner_req(
            Method::POST,
            "/api/lsp/install/preview",
            Some(json!({
                "language": "rust",
                "version": "2026-03-01",
                "source": {
                    "officialProvider": "rust-lang/rust-analyzer",
                    "httpsUrl": "https://github.com/rust-lang/rust-analyzer/releases/download/2026-03-01/rust-analyzer",
                    "sha256": valid_sha,
                    "sizeBytes": 128
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "preview: {preview_resp}");
    let approval_id = preview_resp["proposal"]["approvalId"]
        .as_str()
        .expect("approvalId")
        .to_string();
    let intent_hash = preview_resp["proposal"]["intentHash"]
        .as_str()
        .expect("intentHash")
        .to_string();

    let (st, model_err) = fx
        .owner_req(
            Method::POST,
            "/api/lsp/install/approve",
            Some(json!({
                "approvalId": approval_id,
                "intentHash": intent_hash,
                "origin": "model"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(model_err["error"]["code"], "owner_approval_required");

    let (st, mismatch_err) = fx
        .owner_req(
            Method::POST,
            "/api/lsp/install/approve",
            Some(json!({
                "approvalId": approval_id,
                "intentHash": "b".repeat(64),
                "origin": "owner"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(
        mismatch_err["error"]["code"],
        "install_intent_hash_mismatch"
    );

    let (st, cancel_resp) = fx
        .owner_req(
            Method::POST,
            "/api/lsp/install/cancel",
            Some(json!({ "approvalId": approval_id })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "cancel: {cancel_resp}");
    assert_eq!(cancel_resp["cancelled"], Value::Bool(true));

    let (st, cancelled_status) = fx.owner_req(Method::GET, "/api/lsp/status", None).await;
    assert_eq!(
        st,
        StatusCode::OK,
        "status after cancel: {cancelled_status}"
    );
    let rust_server = cancelled_status["servers"]
        .as_array()
        .and_then(|arr| arr.iter().find(|s| s["language"] == "rust"))
        .expect("rust server entry in status");
    assert_eq!(rust_server["installState"], json!("cancelled"));

    let (st, replay_err) = fx
        .owner_req(
            Method::POST,
            "/api/lsp/install/approve",
            Some(json!({
                "approvalId": approval_id,
                "intentHash": intent_hash,
                "origin": "owner"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(
        replay_err["error"]["code"],
        "install_intent_expired_or_used"
    );

    let (st, preview_cas) = fx
        .owner_req(
            Method::POST,
            "/api/lsp/install/preview",
            Some(json!({
                "language": "rust",
                "version": "2026-03-02",
                "source": {
                    "officialProvider": "rust-lang/rust-analyzer",
                    "httpsUrl": "https://github.com/rust-lang/rust-analyzer/releases/download/2026-03-02/rust-analyzer",
                    "sha256": valid_sha,
                    "sizeBytes": 128
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "preview cas: {preview_cas}");
    let cas_id = preview_cas["proposal"]["approvalId"]
        .as_str()
        .expect("cas approvalId")
        .to_string();
    let cas_hash = preview_cas["proposal"]["intentHash"]
        .as_str()
        .expect("cas intentHash")
        .to_string();

    let (st, offline_err) = fx
        .owner_req(
            Method::POST,
            "/api/lsp/install/approve",
            Some(json!({
                "approvalId": cas_id,
                "intentHash": cas_hash,
                "origin": "owner"
            })),
        )
        .await;
    assert_eq!(
        st,
        StatusCode::SERVICE_UNAVAILABLE,
        "offline: {offline_err}"
    );
    assert_eq!(
        offline_err["error"]["code"],
        "network_download_not_configured"
    );

    let (st, second_approve_err) = fx
        .owner_req(
            Method::POST,
            "/api/lsp/install/approve",
            Some(json!({
                "approvalId": cas_id,
                "intentHash": cas_hash,
                "origin": "owner"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(
        second_approve_err["error"]["code"],
        "install_intent_expired_or_used"
    );

    let (attach_port, attach_host, attach_origin, attach_cookie) =
        fx.exchange_ssh_attach_cookie().await;
    for (method, path, body) in [
        (Method::GET, "/api/lsp/status", None),
        (
            Method::POST,
            "/api/lsp/query",
            Some(json!({
                "language": "rust",
                "worktreeRoot": fx.worktree.display().to_string(),
                "operation": "workspace_symbols",
                "query": ""
            })),
        ),
        (Method::POST, "/api/lsp/install/preview", Some(json!({}))),
        (Method::POST, "/api/lsp/install/approve", Some(json!({}))),
        (Method::POST, "/api/lsp/install/cancel", Some(json!({}))),
        (Method::POST, "/api/lsp/shutdown", None),
    ] {
        let (st, _, _) = fx
            .send(
                attach_port,
                method,
                path,
                &[
                    ("host", &attach_host),
                    ("origin", &attach_origin),
                    ("cookie", &attach_cookie),
                ],
                body,
            )
            .await;
        assert_eq!(
            st,
            StatusCode::NOT_FOUND,
            "ssh-attach must hide {path} with 404"
        );
    }

    for (scope, dev) in [
        ("mobile:readonly", "dev-lsp-ro"),
        ("mobile:standard", "dev-lsp-std"),
    ] {
        let token = fx.pair_mobile_token(scope, dev).await;
        let auth = format!("Bearer {token}");
        for (method, path, body) in [
            (Method::GET, "/api/lsp/status", None),
            (
                Method::POST,
                "/api/lsp/query",
                Some(json!({
                    "language": "rust",
                    "worktreeRoot": fx.worktree.display().to_string(),
                    "operation": "workspace_symbols",
                    "query": ""
                })),
            ),
            (Method::POST, "/api/lsp/install/preview", Some(json!({}))),
            (Method::POST, "/api/lsp/install/approve", Some(json!({}))),
            (Method::POST, "/api/lsp/install/cancel", Some(json!({}))),
            (Method::POST, "/api/lsp/shutdown", None),
        ] {
            let (st, _, _) = fx
                .send(
                    fx.srv().port(),
                    method,
                    path,
                    &[("authorization", &auth)],
                    body,
                )
                .await;
            assert_eq!(st, StatusCode::FORBIDDEN, "{scope} must reject {path}");
        }
    }

    let (st, shut) = fx.owner_req(Method::POST, "/api/lsp/shutdown", None).await;
    assert_eq!(st, StatusCode::OK, "shutdown: {shut}");
    assert_eq!(shut["stoppedAll"], Value::Bool(true));

    fx.shutdown().await;
}
