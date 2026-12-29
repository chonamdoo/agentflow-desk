#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use bytes::Bytes;
use http::header::SET_COOKIE;
use http::{HeaderMap, Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::net::TcpStream;

const TOKEN: &str = "lsp-manager-real-server-e2e-token-0123456789";
const REQ_TIMEOUT: Duration = Duration::from_secs(10);

async fn send_http(
    port: u16,
    method: Method,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> (StatusCode, HeaderMap, Value) {
    let body = body.map(|value| Bytes::from(value.to_string()));
    send_http_bytes(port, method, path, headers, body).await
}

async fn send_http_bytes(
    port: u16,
    method: Method,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<Bytes>,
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
    let payload = if let Some(bytes) = body {
        builder = builder.header("content-type", "application/json");
        bytes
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
            enable_ssh_attach: false,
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
        send_http(port, method, path, headers, body).await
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
    assert_eq!(cancelled_status["totalSpawns"], json!(0));
    assert_eq!(cancelled_status["activeInstances"], json!(0));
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
        (Method::POST, "/api/lsp/document/verify", Some(json!({}))),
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
            (Method::POST, "/api/lsp/document/verify", Some(json!({}))),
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

const RECORDING_LSP_JS: &str = r#"
const fs = require("fs");
const path = require("path");
if (process.argv.includes("--version")) {
  console.log("rust-analyzer 1.0.0");
  process.exit(0);
}
const log = path.join(__dirname, "received.log");
let buf = Buffer.alloc(0);
function reply(id, result) {
  const body = Buffer.from(JSON.stringify({ jsonrpc: "2.0", id, result }), "utf8");
  process.stdout.write(`Content-Length: ${body.length}\r\n\r\n`);
  process.stdout.write(body);
}
function handle({ id, method, params }) {
  const version = params && params.textDocument && params.textDocument.version;
  fs.appendFileSync(log, version ? `${method}@${version}\n` : `${method}\n`);
  if (method === "initialize") {
    reply(id, { capabilities: { positionEncoding: "utf-8", diagnosticProvider: {} } });
  } else if (method === "textDocument/diagnostic") {
    reply(id, { kind: "full", items: [] });
  } else if (method === "exit") {
    process.exit(0);
  } else if (id !== undefined) {
    reply(id, null);
  }
}
process.stdin.on("data", (chunk) => {
  buf = Buffer.concat([buf, chunk]);
  while (true) {
    const sep = buf.indexOf("\r\n\r\n");
    if (sep < 0) break;
    const len = parseInt(/Content-Length:\s*(\d+)/i.exec(buf.slice(0, sep).toString())[1], 10);
    const total = sep + 4 + len;
    if (buf.length < total) break;
    const body = buf.slice(sep + 4, total).toString("utf8");
    buf = buf.slice(total);
    handle(JSON.parse(body));
  }
});
"#;

const VERIFY: &str = "/api/lsp/document/verify";
const ON_DISK: &str = "pub fn on_disk() {}\n";

struct HeldDocumentServer {
    child: Child,
    port: u16,
    root: PathBuf,
}

impl Drop for HeldDocumentServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl HeldDocumentServer {
    fn start() -> Self {
        let root = std::env::temp_dir()
            .canonicalize()
            .expect("canonical temp dir")
            .join(format!("af-lsp-held-{}", uuid::Uuid::new_v4()));
        for dir in ["bin", "data", "home", "lock", "other/src", "repo/src"] {
            fs::create_dir_all(root.join(dir)).expect("mkdir fixture");
        }
        for file in [
            "repo/src/lib.rs",
            "repo/src/unopened.rs",
            "other/src/lib.rs",
            "outside.rs",
        ] {
            fs::write(root.join(file), ON_DISK).expect("write source");
        }
        fs::write(
            root.join("data/settings.json"),
            json!({ "lsp": { "enabled": true } }).to_string(),
        )
        .expect("write settings");

        let node = Command::new("node")
            .args(["-p", "process.execPath"])
            .output()
            .expect("locate node");
        assert!(node.status.success());
        let node = String::from_utf8(node.stdout).expect("node path");
        let language_server = root.join("bin/rust-analyzer");
        fs::write(
            &language_server,
            format!("#!{}\n{RECORDING_LSP_JS}", node.trim()),
        )
        .expect("write language server");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&language_server, fs::Permissions::from_mode(0o755))
                .expect("chmod language server");
            std::os::unix::fs::symlink("lib.rs", root.join("repo/src/link.rs"))
                .expect("symlink source");
        }

        let mut command = af_desk_server::git_env::command_std_without_git_env(env!(
            "CARGO_BIN_EXE_af-desk-server"
        ));
        let mut child = command
            .current_dir(&root)
            .env("HOME", root.join("home"))
            .env("AFDESK_HOME", root.join("home"))
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", root.join("bin").display()),
            )
            .env("AFDESK_TOKEN", TOKEN)
            .env("AFDESK_ISOLATED_BIN_DIR", root.join("bin"))
            .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
            .env_remove("AFDESK_B_OFF")
            .env_remove("AFDESK_LSP_OFF")
            .args(["--host", "127.0.0.1", "--port", "0", "--attach-port", "0"])
            .arg("--data-dir")
            .arg(root.join("data"))
            .arg("--lock-home")
            .arg(root.join("lock"))
            .arg("--migrations-dir")
            .arg(af_desk_db::test_support::migrations_dir())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .expect("spawn af-desk-server");
        let stdout = child.stdout.take().expect("server stdout");
        let mut server = Self {
            child,
            port: 0,
            root,
        };
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        reader.read_line(&mut line).expect("ready line");
        let ready: Value = serde_json::from_str(line.trim()).expect("ready json");
        server.port = ready["port"]
            .as_u64()
            .and_then(|port| u16::try_from(port).ok())
            .expect("ready port");
        std::thread::spawn(move || {
            let _ = std::io::copy(&mut reader, &mut std::io::sink());
        });
        server
    }

    fn worktree(&self, name: &str) -> String {
        self.root.join(name).display().to_string()
    }

    fn received(&self) -> Vec<String> {
        fs::read_to_string(self.root.join("bin/received.log"))
            .unwrap_or_default()
            .lines()
            .map(str::to_owned)
            .collect()
    }

    async fn owner(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let auth = format!("Bearer {TOKEN}");
        let headers = [("authorization", auth.as_str())];
        let (status, _, value) = send_http(self.port, method, path, &headers, body).await;
        (status, value)
    }

    async fn hold(&self, text: &str) -> Value {
        let (status, reply) = self
            .owner(
                Method::POST,
                "/api/lsp/query",
                Some(json!({
                    "language": "rust",
                    "worktreeRoot": self.worktree("repo"),
                    "operation": "diagnostics",
                    "path": "src/lib.rs",
                    "bufferText": text,
                })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "hold: {reply}");
        json!({
            "language": "rust",
            "worktreeRoot": self.worktree("repo"),
            "path": "src/lib.rs",
            "pid": reply["pid"],
            "documentVersion": reply["documentVersion"],
            "contentSha256": sha256_hex(text),
        })
    }

    async fn assert_verified(&self, identity: &Value) {
        let (status, body) = self
            .owner(Method::POST, VERIFY, Some(identity.clone()))
            .await;
        assert_eq!((status, &body), (StatusCode::OK, identity));
    }

    async fn assert_refused(
        &self,
        identity: &Value,
        patch: Value,
        status: StatusCode,
        code: &str,
    ) -> Value {
        let mut request = identity.clone();
        for (key, value) in patch.as_object().expect("patch object") {
            request[key] = value.clone();
        }
        let (actual, body) = self.owner(Method::POST, VERIFY, Some(request)).await;
        assert_eq!(actual, status, "{patch}: {body}");
        assert_eq!(body["error"]["code"], code, "{patch}: {body}");
        body
    }

    async fn assert_unverified(&self, identity: &Value, patch: Value) {
        self.assert_refused(
            identity,
            patch,
            StatusCode::CONFLICT,
            "lsp_document_unverified",
        )
        .await;
    }
}

fn sha256_hex(text: &str) -> String {
    format!("{:x}", Sha256::digest(text.as_bytes()))
}

#[tokio::test]
async fn real_server_verifies_only_the_document_its_language_server_holds() {
    let server = HeldDocumentServer::start();
    let unopened = json!({
        "language": "rust",
        "worktreeRoot": server.worktree("repo"),
        "path": "src/lib.rs",
        "pid": 1,
        "documentVersion": 1,
        "contentSha256": sha256_hex(ON_DISK),
    });
    let (refused, body) = server.owner(Method::POST, VERIFY, Some(unopened)).await;
    assert_eq!(refused, StatusCode::CONFLICT, "unopened: {body}");
    assert_eq!(body["error"]["code"], "lsp_document_unverified");
    let (_, status) = server.owner(Method::GET, "/api/lsp/status", None).await;
    assert_eq!(status["totalSpawns"], 0, "verify must not spawn: {status}");
    assert!(server.received().is_empty());

    let held = "pub fn 한글() {}\r\n";
    let first = server.hold(held).await;
    assert_eq!(first["documentVersion"], 1);
    let opened = [
        "initialize",
        "initialized",
        "textDocument/didOpen@1",
        "textDocument/diagnostic",
    ];
    assert_eq!(server.received(), opened);
    server.assert_verified(&first).await;

    let pid = first["pid"].as_u64().expect("pid");
    for patch in [
        json!({ "documentVersion": 2 }),
        json!({ "contentSha256": sha256_hex(ON_DISK) }),
        json!({ "contentSha256": sha256_hex("pub fn 한글() {}\n") }),
        json!({ "pid": pid + 1 }),
        json!({ "path": "src/unopened.rs", "contentSha256": sha256_hex(ON_DISK) }),
        json!({ "worktreeRoot": server.worktree("other") }),
        json!({ "language": "swift" }),
    ] {
        server.assert_unverified(&first, patch).await;
    }
    for patch in [
        json!({ "pid": 0 }),
        json!({ "documentVersion": 0 }),
        json!({ "contentSha256": "draft-marker" }),
        json!({ "language": "draft-marker" }),
        json!({ "bufferText": "draft-marker" }),
        json!({ "documentVersion": "draft-marker" }),
    ] {
        let body = server
            .assert_refused(
                &first,
                patch,
                StatusCode::BAD_REQUEST,
                "invalid_lsp_request",
            )
            .await;
        assert!(!body.to_string().contains("draft-marker"), "{body}");
    }
    let positional = json!([
        first["language"],
        first["worktreeRoot"],
        first["path"],
        first["pid"],
        first["documentVersion"],
        first["contentSha256"],
    ])
    .to_string();
    let object = first.to_string();
    let duplicated = object.replacen('{', &format!("{{\"pid\":{pid},"), 1);
    let auth = format!("Bearer {TOKEN}");
    let owner = [("authorization", auth.as_str())];
    for (raw, expected) in [
        (format!(" \r\n\t{object}"), StatusCode::OK),
        (format!(" \r\n\t{positional}"), StatusCode::BAD_REQUEST),
        (positional, StatusCode::BAD_REQUEST),
        (duplicated, StatusCode::BAD_REQUEST),
    ] {
        let payload = Some(Bytes::from(raw.clone()));
        let (status, _, body) =
            send_http_bytes(server.port, Method::POST, VERIFY, &owner, payload).await;
        assert_eq!(status, expected, "{raw}: {body}");
        if expected == StatusCode::BAD_REQUEST {
            assert_eq!(body["error"]["code"], "invalid_lsp_request", "{raw}");
        }
    }
    for (path, status, code) in [
        (
            "../outside.rs",
            StatusCode::FORBIDDEN,
            "path_traversal_blocked",
        ),
        (
            "src/missing.rs",
            StatusCode::NOT_FOUND,
            "document_not_found",
        ),
        #[cfg(unix)]
        (
            "src/link.rs",
            StatusCode::FORBIDDEN,
            "symlink_escape_blocked",
        ),
    ] {
        server
            .assert_refused(&first, json!({ "path": path }), status, code)
            .await;
    }
    let wrong_token = [("authorization", "Bearer not-the-owner")];
    for headers in [&wrong_token[..0], &wrong_token[..]] {
        let (status, _, body) = send_http(
            server.port,
            Method::POST,
            VERIFY,
            headers,
            Some(first.clone()),
        )
        .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED, "{body}");
    }

    let source = server.root.join("repo/src/lib.rs");
    assert_eq!(fs::read_to_string(&source).expect("read source"), ON_DISK);
    fs::write(&source, "changed on disk\n").expect("change source");
    server.assert_verified(&first).await;
    server
        .assert_unverified(
            &first,
            json!({ "contentSha256": sha256_hex("changed on disk\n") }),
        )
        .await;
    assert_eq!(server.received(), opened);

    let newer = server.hold("pub fn newer() {}\n").await;
    assert_eq!(newer["documentVersion"], 2);
    assert_eq!(newer["pid"], first["pid"]);
    server.assert_unverified(&first, json!({})).await;
    server
        .assert_unverified(&newer, json!({ "contentSha256": first["contentSha256"] }))
        .await;
    server
        .assert_unverified(&newer, json!({ "documentVersion": 1 }))
        .await;
    server.assert_verified(&newer).await;
    let mut synced = opened.to_vec();
    synced.extend(["textDocument/didChange@2", "textDocument/diagnostic"]);
    assert_eq!(server.received(), synced);

    let (status, stopped) = server
        .owner(
            Method::POST,
            "/api/lsp/shutdown",
            Some(json!({ "language": "rust", "worktreeRoot": server.worktree("repo") })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{stopped}");
    assert_eq!(stopped["stopped"], true);
    server.assert_unverified(&newer, json!({})).await;
    let (_, status) = server.owner(Method::GET, "/api/lsp/status", None).await;
    assert_eq!(status["activeInstances"], 0, "{status}");
    assert_eq!(status["totalSpawns"], 1, "{status}");
}

const INDEXING_LSP_JS: &str = r#"
const fs = require("fs");
const path = require("path");
if (process.argv.includes("--version")) {
  console.log("rust-analyzer 1.94.1");
  process.exit(0);
}
const mode = "__INDEXING_LSP_MODE__";
const readyFile = path.join(__dirname, "index-ready");
const logFile = path.join(__dirname, "indexing-received.log");
let buf = Buffer.alloc(0);
let docs = new Map();
let pullCounts = new Map();
let finishedSent = false;

function writeMsg(obj) {
  const body = Buffer.from(JSON.stringify(obj), "utf8");
  process.stdout.write(`Content-Length: ${body.length}\r\n\r\n`);
  process.stdout.write(body);
}

function maybeFinishIndexing() {
  if (finishedSent || mode !== "rust_analyzer") return;
  if (!fs.existsSync(readyFile)) return;
  finishedSent = true;
  writeMsg({ jsonrpc: "2.0", id: 101, method: "workspace/diagnostic/refresh", params: null });
  writeMsg({
    jsonrpc: "2.0",
    method: "$/progress",
    params: { token: "rustAnalyzer/Fetching", value: { kind: "end" } },
  });
  writeMsg({
    jsonrpc: "2.0",
    method: "experimental/serverStatus",
    params: { health: "ok", quiescent: true, message: null },
  });
}

setInterval(maybeFinishIndexing, 25).unref();

function handle(msg) {
  const { id, method, params } = msg;
  if (!method) {
    fs.appendFileSync(logFile, `response:${id}:${msg.error ? "err" : "ok"}\n`);
    return;
  }
  const version = params && params.textDocument && params.textDocument.version;
  fs.appendFileSync(logFile, version ? `${method}@${version}\n` : `${method}\n`);
  if (method === "initialize") {
    const result = {
      capabilities: {
        positionEncoding: "utf-8",
        textDocumentSync: { openClose: true, change: 1 },
        diagnosticProvider: { interFileDependencies: true, workspaceDiagnostics: false },
      },
    };
    if (mode === "rust_analyzer") {
      result.serverInfo = { name: "rust-analyzer", version: "1.94.1" };
    }
    writeMsg({ jsonrpc: "2.0", id, result });
  } else if (method === "initialized") {
    if (mode === "rust_analyzer") {
      writeMsg({
        jsonrpc: "2.0",
        method: "experimental/serverStatus",
        params: { health: "ok", quiescent: false, message: null },
      });
      writeMsg({
        jsonrpc: "2.0",
        id: 100,
        method: "window/workDoneProgress/create",
        params: { token: "rustAnalyzer/Fetching" },
      });
      writeMsg({
        jsonrpc: "2.0",
        method: "$/progress",
        params: {
          token: "rustAnalyzer/Fetching",
          value: { kind: "begin", title: "Fetching", cancellable: false },
        },
      });
    }
  } else if (method === "textDocument/didOpen") {
    const td = params.textDocument || {};
    docs.set(td.uri, { version: td.version || 1, text: td.text || "" });
  } else if (method === "textDocument/didChange") {
    const td = params.textDocument || {};
    const text = (params.contentChanges && params.contentChanges[0] && params.contentChanges[0].text) || "";
    docs.set(td.uri, { version: td.version || 1, text });
  } else if (method === "textDocument/diagnostic") {
    maybeFinishIndexing();
    const uri = (params && params.textDocument && params.textDocument.uri) || "";
    const doc = docs.get(uri) || { version: 1, text: "" };
    const count = (pullCounts.get(uri) || 0) + 1;
    pullCounts.set(uri, count);
    const ready = mode === "rust_analyzer" ? fs.existsSync(readyFile) : count >= 2;
    const items = ready && doc.text.includes("BROKEN_TYPE")
      ? [{
          range: { start: { line: 0, character: 25 }, end: { line: 0, character: 38 } },
          severity: 1,
          code: "E0308",
          source: "rust-analyzer",
          message: "mismatched types",
        }]
      : [];
    writeMsg({
      jsonrpc: "2.0",
      id,
      result: { kind: "full", resultId: "rust-analyzer", items },
    });
  } else if (method === "shutdown") {
    writeMsg({ jsonrpc: "2.0", id, result: null });
  } else if (method === "exit") {
    process.exit(0);
  } else if (id !== undefined) {
    writeMsg({ jsonrpc: "2.0", id, result: null });
  }
}

process.stdin.on("data", (chunk) => {
  buf = Buffer.concat([buf, chunk]);
  while (true) {
    const sep = buf.indexOf("\r\n\r\n");
    if (sep < 0) break;
    const len = parseInt(/Content-Length:\s*(\d+)/i.exec(buf.slice(0, sep).toString())[1], 10);
    const total = sep + 4 + len;
    if (buf.length < total) break;
    const body = buf.slice(sep + 4, total).toString("utf8");
    buf = buf.slice(total);
    handle(JSON.parse(body));
  }
});
"#;

impl HeldDocumentServer {
    fn start_with_script(script: &str) -> Self {
        let root = std::env::temp_dir()
            .canonicalize()
            .expect("canonical temp dir")
            .join(format!("af-lsp-idx-{}", uuid::Uuid::new_v4()));
        for dir in ["bin", "data", "home", "lock", "other/src", "repo/src"] {
            fs::create_dir_all(root.join(dir)).expect("mkdir fixture");
        }
        for file in ["repo/src/lib.rs", "repo/src/clean.rs", "other/src/lib.rs"] {
            fs::write(root.join(file), ON_DISK).expect("write source");
        }
        fs::write(
            root.join("data/settings.json"),
            json!({ "lsp": { "enabled": true } }).to_string(),
        )
        .expect("write settings");

        let node = Command::new("node")
            .args(["-p", "process.execPath"])
            .output()
            .expect("locate node");
        assert!(node.status.success());
        let node = String::from_utf8(node.stdout).expect("node path");
        let language_server = root.join("bin/rust-analyzer");
        fs::write(&language_server, format!("#!{}\n{script}", node.trim()))
            .expect("write language server");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&language_server, fs::Permissions::from_mode(0o755))
                .expect("chmod language server");
        }

        let mut command = af_desk_server::git_env::command_std_without_git_env(env!(
            "CARGO_BIN_EXE_af-desk-server"
        ));
        command
            .current_dir(&root)
            .env("HOME", root.join("home"))
            .env("AFDESK_HOME", root.join("home"))
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", root.join("bin").display()),
            )
            .env("AFDESK_TOKEN", TOKEN)
            .env("AFDESK_ISOLATED_BIN_DIR", root.join("bin"))
            .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
            .env_remove("AFDESK_B_OFF")
            .env_remove("AFDESK_LSP_OFF")
            .args(["--host", "127.0.0.1", "--port", "0", "--attach-port", "0"])
            .arg("--data-dir")
            .arg(root.join("data"))
            .arg("--lock-home")
            .arg(root.join("lock"))
            .arg("--migrations-dir")
            .arg(af_desk_db::test_support::migrations_dir())
            .stdin(Stdio::null())
            .stdout(Stdio::piped());
        let mut child = command.spawn().expect("spawn af-desk-server");
        let stdout = child.stdout.take().expect("server stdout");
        let mut server = Self {
            child,
            port: 0,
            root,
        };
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        reader.read_line(&mut line).expect("ready line");
        let ready: Value = serde_json::from_str(line.trim()).expect("ready json");
        server.port = ready["port"]
            .as_u64()
            .and_then(|port| u16::try_from(port).ok())
            .expect("ready port");
        std::thread::spawn(move || {
            let _ = std::io::copy(&mut reader, &mut std::io::sink());
        });
        server
    }
}

#[tokio::test]
async fn real_server_indexing_empty_diagnostics_distinguished_and_requeried_for_same_version() {
    let server = HeldDocumentServer::start_with_script(
        &INDEXING_LSP_JS.replace("__INDEXING_LSP_MODE__", "rust_analyzer"),
    );
    let broken_src = "pub fn broken() -> i32 { \"BROKEN_TYPE\" }\n";
    let clean_src = "pub fn clean() -> i32 { 42 }\n";

    let (st_broken_idx, broken_idx) = server
        .owner(
            Method::POST,
            "/api/lsp/query",
            Some(json!({
                "language": "rust",
                "worktreeRoot": server.worktree("repo"),
                "operation": "diagnostics",
                "path": "src/lib.rs",
                "bufferText": broken_src,
            })),
        )
        .await;
    assert_eq!(
        st_broken_idx,
        StatusCode::OK,
        "broken indexing: {broken_idx}"
    );
    assert_eq!(broken_idx["diagnostics"].as_array().map(Vec::len), Some(0));
    assert_eq!(broken_idx["documentVersion"], 1);
    assert_eq!(broken_idx["diagnosticsState"], "indexing", "{broken_idx}");
    assert!(
        broken_idx["diagnosticsGeneration"].is_null(),
        "indexing empty diagnostics must not emit a settled generation: {broken_idx}"
    );

    let (st_clean_idx, clean_idx) = server
        .owner(
            Method::POST,
            "/api/lsp/query",
            Some(json!({
                "language": "rust",
                "worktreeRoot": server.worktree("repo"),
                "operation": "diagnostics",
                "path": "src/clean.rs",
                "bufferText": clean_src,
            })),
        )
        .await;
    assert_eq!(st_clean_idx, StatusCode::OK, "clean indexing: {clean_idx}");
    assert_eq!(clean_idx["diagnostics"].as_array().map(Vec::len), Some(0));
    assert_eq!(clean_idx["documentVersion"], 1);
    assert_eq!(clean_idx["diagnosticsState"], "indexing", "{clean_idx}");
    assert!(clean_idx["diagnosticsGeneration"].is_null(), "{clean_idx}");

    fs::write(server.root.join("bin/index-ready"), "ready\n").expect("write ready marker");

    let mut broken_after = Value::Null;
    for _ in 0..40 {
        let (st, reply) = server
            .owner(
                Method::POST,
                "/api/lsp/query",
                Some(json!({
                    "language": "rust",
                    "worktreeRoot": server.worktree("repo"),
                    "operation": "diagnostics",
                    "path": "src/lib.rs",
                    "bufferText": broken_src,
                })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "broken retry: {reply}");
        if reply["diagnosticsState"] == "complete" {
            broken_after = reply;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        broken_after["diagnosticsState"], "complete",
        "re-querying identical content after indexing must yield real diagnostics: {broken_after}"
    );
    assert_eq!(broken_after["documentVersion"], 1);
    assert!(
        broken_after["diagnosticsGeneration"].as_u64().unwrap_or(0) >= 1,
        "{broken_after}"
    );
    let broken_diags = broken_after["diagnostics"]
        .as_array()
        .expect("diagnostics array");
    assert_eq!(broken_diags.len(), 1, "{broken_after}");
    assert_eq!(broken_diags[0]["code"], "E0308");
    assert_eq!(broken_diags[0]["documentVersion"], 1);

    let (st_clean_after, clean_after) = server
        .owner(
            Method::POST,
            "/api/lsp/query",
            Some(json!({
                "language": "rust",
                "worktreeRoot": server.worktree("repo"),
                "operation": "diagnostics",
                "path": "src/clean.rs",
                "bufferText": clean_src,
            })),
        )
        .await;
    assert_eq!(st_clean_after, StatusCode::OK, "clean after: {clean_after}");
    assert_eq!(clean_after["diagnostics"].as_array().map(Vec::len), Some(0));
    assert_eq!(clean_after["documentVersion"], 1);
    assert_eq!(clean_after["diagnosticsState"], "complete", "{clean_after}");
    assert!(
        clean_after["diagnosticsGeneration"].as_u64().unwrap_or(0) >= 1,
        "{clean_after}"
    );
    assert_ne!(
        clean_idx["diagnosticsState"], clean_after["diagnosticsState"],
        "indexing empty must be distinct from clean no-errors"
    );
    assert_ne!(
        clean_idx["diagnosticsGeneration"], clean_after["diagnosticsGeneration"],
        "indexing generation must be distinct from clean no-errors"
    );

    let (st_status, lsp_status) = server.owner(Method::GET, "/api/lsp/status", None).await;
    assert_eq!(st_status, StatusCode::OK, "{lsp_status}");
    assert_eq!(
        lsp_status["blockedServerEdits"], 0,
        "read-only progress and diagnostic refresh requests must not count as blocked edits: {lsp_status}"
    );

    let log_text =
        fs::read_to_string(server.root.join("bin/indexing-received.log")).unwrap_or_default();
    assert!(
        log_text.contains("response:100:ok"),
        "window/workDoneProgress/create must receive ok response: {log_text}"
    );
    assert!(
        log_text.contains("response:101:ok"),
        "workspace/diagnostic/refresh must receive ok response: {log_text}"
    );

    let silent_server = HeldDocumentServer::start_with_script(
        &INDEXING_LSP_JS.replace("__INDEXING_LSP_MODE__", "silent_pull"),
    );
    let (st_first, first_pull) = silent_server
        .owner(
            Method::POST,
            "/api/lsp/query",
            Some(json!({
                "language": "rust",
                "worktreeRoot": silent_server.worktree("repo"),
                "operation": "diagnostics",
                "path": "src/lib.rs",
                "bufferText": broken_src,
            })),
        )
        .await;
    assert_eq!(st_first, StatusCode::OK, "{first_pull}");
    assert_eq!(first_pull["diagnostics"].as_array().map(Vec::len), Some(0));
    assert_eq!(first_pull["documentVersion"], 1);

    let (st_second, second_pull) = silent_server
        .owner(
            Method::POST,
            "/api/lsp/query",
            Some(json!({
                "language": "rust",
                "worktreeRoot": silent_server.worktree("repo"),
                "operation": "diagnostics",
                "path": "src/lib.rs",
                "bufferText": broken_src,
            })),
        )
        .await;
    assert_eq!(st_second, StatusCode::OK, "{second_pull}");
    assert_eq!(second_pull["documentVersion"], 1);
    let second_diags = second_pull["diagnostics"]
        .as_array()
        .expect("diagnostics array");
    assert_eq!(
        second_diags.len(),
        1,
        "second pull for identical document version must re-query server: {second_pull}"
    );
    assert_eq!(second_diags[0]["code"], "E0308");
}

const KOTLIN_E2E_LSP_JS: &str = r#"
if (process.argv.includes("--version")) {
  console.log("kotlin-lsp 271.3588.0-EAP");
  process.exit(0);
}
let buf = Buffer.alloc(0);
const docs = new Map();
function reply(id, result) {
  const body = Buffer.from(JSON.stringify({ jsonrpc: "2.0", id, result }), "utf8");
  process.stdout.write(`Content-Length: ${body.length}\r\n\r\n`);
  process.stdout.write(body);
}
function handle({ id, method, params }) {
  if (method === "initialize") {
    reply(id, {
      capabilities: {
        positionEncoding: "utf-16",
        definitionProvider: true,
        referencesProvider: true,
        diagnosticProvider: {},
      },
    });
  } else if (method === "textDocument/didOpen") {
    const td = params.textDocument || {};
    docs.set(td.uri, td.text || "");
  } else if (method === "textDocument/didChange") {
    const td = params.textDocument || {};
    const changes = params.contentChanges || [];
    if (changes.length > 0) docs.set(td.uri, changes[0].text || "");
  } else if (method === "textDocument/definition") {
    const uri = (params.textDocument || {}).uri;
    reply(id, [{ uri, range: { start: { line: 0, character: 4 }, end: { line: 0, character: 8 } } }]);
  } else if (method === "textDocument/references") {
    const uri = (params.textDocument || {}).uri;
    reply(id, [{ uri, range: { start: { line: 1, character: 4 }, end: { line: 1, character: 8 } } }]);
  } else if (method === "textDocument/diagnostic") {
    const uri = (params.textDocument || {}).uri;
    const text = docs.get(uri) || "";
    const items = text.includes("UNRESOLVED")
      ? [{
          range: { start: { line: 0, character: 0 }, end: { line: 0, character: 10 } },
          severity: 1,
          source: "kotlin-lsp",
          message: "미정의 심볼",
        }]
      : [];
    reply(id, { kind: "full", items });
  } else if (method === "exit") {
    process.exit(0);
  } else if (id !== undefined) {
    reply(id, null);
  }
}
process.stdin.on("data", (chunk) => {
  buf = Buffer.concat([buf, chunk]);
  while (true) {
    const sep = buf.indexOf("\r\n\r\n");
    if (sep < 0) break;
    const len = parseInt(/Content-Length:\s*(\d+)/i.exec(buf.slice(0, sep).toString())[1], 10);
    const total = sep + 4 + len;
    if (buf.length < total) break;
    const body = buf.slice(sep + 4, total).toString("utf8");
    buf = buf.slice(total);
    handle(JSON.parse(body));
  }
});
"#;

#[tokio::test]
async fn real_server_kotlin_project_model_queries_and_dynamic_memory_budget() {
    let root = std::env::temp_dir()
        .canonicalize()
        .expect("canonical temp dir")
        .join(format!("af-lsp-kotlin-1883-{}", uuid::Uuid::new_v4()));
    for dir in ["bin", "data", "home", "lock", "kt-repo/src"] {
        fs::create_dir_all(root.join(dir)).expect("mkdir fixture");
    }
    fs::write(
        root.join("kt-repo/workspace.json"),
        json!({ "modules": [{ "name": "app", "sourceRoots": ["src"] }] }).to_string(),
    )
    .expect("write workspace.json");
    fs::write(
        root.join("kt-repo/src/Main.kt"),
        "fun greet() = 1\nfun main() { greet() }\n",
    )
    .expect("write Main.kt");
    fs::write(
        root.join("data/settings.json"),
        json!({ "lsp": { "enabled": true } }).to_string(),
    )
    .expect("write settings");

    let node = Command::new("node")
        .args(["-p", "process.execPath"])
        .output()
        .expect("locate node");
    assert!(node.status.success());
    let node = String::from_utf8(node.stdout).expect("node path");
    let kotlin_bin = root.join("bin/kotlin-lsp");
    fs::write(
        &kotlin_bin,
        format!("#!{}\n{KOTLIN_E2E_LSP_JS}", node.trim()),
    )
    .expect("write kotlin-lsp");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&kotlin_bin, fs::Permissions::from_mode(0o755))
            .expect("chmod kotlin-lsp");
    }

    let mut command =
        af_desk_server::git_env::command_std_without_git_env(env!("CARGO_BIN_EXE_af-desk-server"));
    let mut child = command
        .current_dir(&root)
        .env("HOME", root.join("home"))
        .env("AFDESK_HOME", root.join("home"))
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin", root.join("bin").display()),
        )
        .env("AFDESK_TOKEN", TOKEN)
        .env("AFDESK_ISOLATED_BIN_DIR", root.join("bin"))
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .env_remove("AFDESK_B_OFF")
        .env_remove("AFDESK_LSP_OFF")
        .args(["--host", "127.0.0.1", "--port", "0", "--attach-port", "0"])
        .arg("--data-dir")
        .arg(root.join("data"))
        .arg("--lock-home")
        .arg(root.join("lock"))
        .arg("--migrations-dir")
        .arg(af_desk_db::test_support::migrations_dir())
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn af-desk-server");
    let stdout = child.stdout.take().expect("server stdout");
    let mut server = HeldDocumentServer {
        child,
        port: 0,
        root,
    };
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    reader.read_line(&mut line).expect("ready line");
    let ready: Value = serde_json::from_str(line.trim()).expect("ready json");
    server.port = ready["port"]
        .as_u64()
        .and_then(|port| u16::try_from(port).ok())
        .expect("ready port");
    std::thread::spawn(move || {
        let _ = std::io::copy(&mut reader, &mut std::io::sink());
    });

    let one_gib = 1024u64 * 1024 * 1024;
    let (st_before, before) = server.owner(Method::GET, "/api/lsp/status", None).await;
    assert_eq!(st_before, StatusCode::OK, "{before}");
    assert_eq!(before["maxConcurrentInstances"], 4, "{before}");
    assert_eq!(before["perInstanceRssLimitBytes"], one_gib, "{before}");
    assert_eq!(
        before["perLanguageRssLimits"]["kotlin"],
        4 * one_gib,
        "{before}"
    );
    assert_eq!(before["perLanguageRssLimits"]["rust"], one_gib, "{before}");
    assert_eq!(before["globalRssLimitBytes"], 2 * one_gib, "{before}");

    let kt_root = server.worktree("kt-repo");
    let (st_def, def_body) = server
        .owner(
            Method::POST,
            "/api/lsp/query",
            Some(json!({
                "language": "kotlin",
                "worktreeRoot": kt_root,
                "operation": "definition",
                "path": "src/Main.kt",
                "line": 1,
                "character": 13,
            })),
        )
        .await;
    assert_eq!(st_def, StatusCode::OK, "{def_body}");
    assert_eq!(def_body["locations"].as_array().map(Vec::len), Some(1));

    let (st_ref, ref_body) = server
        .owner(
            Method::POST,
            "/api/lsp/query",
            Some(json!({
                "language": "kotlin",
                "worktreeRoot": kt_root,
                "operation": "references",
                "path": "src/Main.kt",
                "line": 0,
                "character": 4,
            })),
        )
        .await;
    assert_eq!(st_ref, StatusCode::OK, "{ref_body}");
    assert_eq!(ref_body["locations"].as_array().map(Vec::len), Some(1));

    let (st_diag, diag_body) = server
        .owner(
            Method::POST,
            "/api/lsp/query",
            Some(json!({
                "language": "kotlin",
                "worktreeRoot": kt_root,
                "operation": "diagnostics",
                "path": "src/Main.kt",
                "bufferText": "val broken = UNRESOLVED\n",
            })),
        )
        .await;
    assert_eq!(st_diag, StatusCode::OK, "{diag_body}");
    assert_eq!(diag_body["diagnostics"][0]["message"], "미정의 심볼");

    let (st_active, active) = server.owner(Method::GET, "/api/lsp/status", None).await;
    assert_eq!(st_active, StatusCode::OK, "{active}");
    assert_eq!(active["activeInstances"], 1, "{active}");
    assert_eq!(active["globalRssLimitBytes"], 5 * one_gib, "{active}");
    assert_eq!(active["degradedKeys"], json!([]), "{active}");

    let (st_shut, shut_body) = server
        .owner(
            Method::POST,
            "/api/lsp/shutdown",
            Some(json!({ "language": "kotlin", "worktreeRoot": kt_root })),
        )
        .await;
    assert_eq!(st_shut, StatusCode::OK, "{shut_body}");
    assert_eq!(shut_body["stopped"], true);

    let (st_after, after) = server.owner(Method::GET, "/api/lsp/status", None).await;
    assert_eq!(st_after, StatusCode::OK, "{after}");
    assert_eq!(after["activeInstances"], 0, "{after}");
    assert_eq!(after["globalRssLimitBytes"], 2 * one_gib, "{after}");
}

const FAKE_SOURCEKIT_LSP_JS: &str = r#"
const fs = require("node:fs");
const path = require("node:path");

const args = process.argv.slice(2);
const scratchIdx = args.indexOf("--scratch-path");
const scratchPath = scratchIdx >= 0 ? args[scratchIdx + 1] : null;
fs.writeFileSync(
  path.join(__dirname, "spawn-meta.json"),
  JSON.stringify({ args, cwd: process.cwd(), scratchPath })
);

const buildDir = scratchPath ? path.join(scratchPath, "index-build") : path.join(process.cwd(), ".build", "index-build");
fs.mkdirSync(buildDir, { recursive: true });
fs.writeFileSync(path.join(buildDir, "marker.txt"), "indexed\n");

let buf = Buffer.alloc(0);
function send(obj) {
  const body = Buffer.from(JSON.stringify(obj), "utf8");
  process.stdout.write(`Content-Length: ${body.length}\r\n\r\n`);
  process.stdout.write(body);
}

function handle(msg) {
  const { id, method, params } = msg;
  if (method === "initialize") {
    send({
      jsonrpc: "2.0",
      id,
      result: {
        capabilities: {
          positionEncoding: "utf-16",
          definitionProvider: true,
          referencesProvider: true,
          diagnosticProvider: { interFileDependencies: false, workspaceDiagnostics: false },
          textDocumentSync: 1
        }
      }
    });
  } else if (method === "textDocument/definition") {
    const uri = params.textDocument.uri;
    const base = uri.slice(0, uri.lastIndexOf("/"));
    send({
      jsonrpc: "2.0",
      id,
      result: [
        {
          uri: `${base}/Helper.swift`,
          range: { start: { line: 0, character: 14 }, end: { line: 0, character: 21 } }
        }
      ]
    });
  } else if (method === "textDocument/references") {
    const uri = params.textDocument.uri;
    const base = uri.slice(0, uri.lastIndexOf("/"));
    send({
      jsonrpc: "2.0",
      id,
      result: [
        {
          uri: `${base}/Helper.swift`,
          range: { start: { line: 2, character: 16 }, end: { line: 2, character: 21 } }
        },
        {
          uri,
          range: { start: { line: 3, character: 13 }, end: { line: 3, character: 18 } }
        }
      ]
    });
  } else if (method === "textDocument/diagnostic") {
    send({
      jsonrpc: "2.0",
      id,
      result: {
        kind: "full",
        items: [
          {
            range: { start: { line: 2, character: 22 }, end: { line: 2, character: 29 } },
            severity: 1,
            source: "SourceKit",
            message: "Cannot convert value of type 'String' to specified type 'Int'"
          }
        ]
      }
    });
  } else if (method === "shutdown") {
    send({ jsonrpc: "2.0", id, result: null });
  } else if (method === "exit") {
    process.exit(0);
  }
}

process.stdin.on("data", (chunk) => {
  buf = Buffer.concat([buf, chunk]);
  while (true) {
    const sep = buf.indexOf("\r\n\r\n");
    if (sep < 0) break;
    const header = buf.slice(0, sep).toString("utf8");
    const match = /Content-Length:\s*(\d+)/i.exec(header);
    if (!match) break;
    const len = parseInt(match[1], 10);
    const total = sep + 4 + len;
    if (buf.length < total) break;
    const body = buf.slice(sep + 4, total).toString("utf8");
    buf = buf.slice(total);
    try { handle(JSON.parse(body)); } catch (_) {}
  }
});
"#;

fn collect_tree_digest(root: &Path, current: &Path, out: &mut Vec<(String, Option<String>)>) {
    let mut entries: Vec<_> = fs::read_dir(current)
        .expect("read dir")
        .map(|entry| entry.expect("dir entry"))
        .collect();
    entries.sort_by_key(|entry| entry.file_name());
    for entry in entries {
        let path = entry.path();
        let rel = path
            .strip_prefix(root)
            .expect("strip prefix")
            .to_string_lossy()
            .into_owned();
        if path.is_dir() {
            out.push((rel, None));
            collect_tree_digest(root, &path, out);
        } else {
            let bytes = fs::read(&path).expect("read snapshot file");
            let hash = format!("{:x}", Sha256::digest(&bytes));
            out.push((rel, Some(hash)));
        }
    }
}

fn snapshot_tree(root: &Path) -> Vec<(String, Option<String>)> {
    let mut entries = Vec::new();
    collect_tree_digest(root, root, &mut entries);
    entries
}

struct SwiftLspTestServer {
    child: Child,
    port: u16,
    root: PathBuf,
}

impl SwiftLspTestServer {
    fn start() -> Self {
        let root = std::env::temp_dir().join(format!("af-swift-lsp-e2e-{}", uuid::Uuid::new_v4()));
        for dir in [
            "data/lsp-cache/swift-stale-orphan/scratch",
            "lock",
            "home",
            "bin",
            "pkg/Sources/Demo",
        ] {
            fs::create_dir_all(root.join(dir)).expect("mkdir fixture");
        }
        fs::write(
            root.join("data/lsp-cache/swift-stale-orphan/scratch/stale.txt"),
            "orphan\n",
        )
        .expect("write stale orphan");
        fs::write(
            root.join("data/settings.json"),
            serde_json::to_vec_pretty(&json!({ "lsp": { "enabled": true } })).expect("settings"),
        )
        .expect("write settings.json");
        fs::write(
            root.join("pkg/Package.swift"),
            "import PackageDescription\nlet package = Package(name: \"Demo\", targets: [.target(name: \"Demo\")])\n",
        )
        .expect("write Package.swift");
        fs::write(
            root.join("pkg/Sources/Demo/Helper.swift"),
            "public struct Greeter {\n    public init() {}\n    public func greet() -> String { \"hi\" }\n}\n",
        )
        .expect("write Helper.swift");
        fs::write(
            root.join("pkg/Sources/Demo/Main.swift"),
            "public func run() -> String {\n    let g = Greeter()\n    let broken: Int = \"wrong\"\n    return g.greet()\n}\n",
        )
        .expect("write Main.swift");

        let node = Command::new("which")
            .arg("node")
            .output()
            .expect("locate node");
        assert!(node.status.success(), "node must be on PATH");
        let node = String::from_utf8(node.stdout).expect("node path");
        let fake_sourcekit = root.join("bin/sourcekit-lsp");
        fs::write(
            &fake_sourcekit,
            format!("#!{}\n{FAKE_SOURCEKIT_LSP_JS}", node.trim()),
        )
        .expect("write fake sourcekit-lsp");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&fake_sourcekit, fs::Permissions::from_mode(0o755))
                .expect("chmod fake sourcekit-lsp");
        }

        let mut command = af_desk_server::git_env::command_std_without_git_env(env!(
            "CARGO_BIN_EXE_af-desk-server"
        ));
        let mut child = command
            .current_dir(&root)
            .env("HOME", root.join("home"))
            .env("AFDESK_HOME", root.join("home"))
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", root.join("bin").display()),
            )
            .env("AFDESK_TOKEN", TOKEN)
            .env("AFDESK_ISOLATED_BIN_DIR", root.join("bin"))
            .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
            .env_remove("AFDESK_B_OFF")
            .env_remove("AFDESK_LSP_OFF")
            .args(["--host", "127.0.0.1", "--port", "0", "--attach-port", "0"])
            .arg("--data-dir")
            .arg(root.join("data"))
            .arg("--lock-home")
            .arg(root.join("lock"))
            .arg("--migrations-dir")
            .arg(af_desk_db::test_support::migrations_dir())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .expect("spawn af-desk-server");
        let stdout = child.stdout.take().expect("server stdout");
        let mut server = Self {
            child,
            port: 0,
            root,
        };
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        reader.read_line(&mut line).expect("ready line");
        let ready: Value = serde_json::from_str(line.trim()).expect("ready json");
        server.port = ready["port"]
            .as_u64()
            .and_then(|port| u16::try_from(port).ok())
            .expect("ready port");
        std::thread::spawn(move || {
            let _ = std::io::copy(&mut reader, &mut std::io::sink());
        });
        server
    }

    async fn owner(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        let auth = format!("Bearer {TOKEN}");
        let headers = [("authorization", auth.as_str())];
        let (status, _, value) = send_http(self.port, method, path, &headers, body).await;
        (status, value)
    }
}

impl Drop for SwiftLspTestServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[cfg(unix)]
#[tokio::test]
async fn swift_lsp_queries_isolate_scratch_path_and_leave_zero_files_in_worktree() {
    use std::os::unix::fs::PermissionsExt;

    let server = SwiftLspTestServer::start();
    assert!(
        !server
            .root
            .join("data/lsp-cache/swift-stale-orphan")
            .exists(),
        "stale lsp-cache orphan must be swept on startup"
    );
    let worktree = server.root.join("pkg");
    let before = snapshot_tree(&worktree);
    let worktree_str = worktree.display().to_string();

    let (def_status, def_body) = server
        .owner(
            Method::POST,
            "/api/lsp/query",
            Some(json!({
                "language": "swift",
                "worktreeRoot": worktree_str,
                "operation": "definition",
                "path": "Sources/Demo/Main.swift",
                "line": 1,
                "character": 12
            })),
        )
        .await;
    assert_eq!(def_status, StatusCode::OK, "definition: {def_body}");
    assert_eq!(
        def_body["locations"][0]["path"], "Sources/Demo/Helper.swift",
        "definition locations: {def_body}"
    );

    let (ref_status, ref_body) = server
        .owner(
            Method::POST,
            "/api/lsp/query",
            Some(json!({
                "language": "swift",
                "worktreeRoot": worktree_str,
                "operation": "references",
                "path": "Sources/Demo/Main.swift",
                "line": 3,
                "character": 13,
                "includeDeclaration": true
            })),
        )
        .await;
    assert_eq!(ref_status, StatusCode::OK, "references: {ref_body}");
    assert_eq!(
        ref_body["locations"].as_array().map(Vec::len),
        Some(2),
        "reference locations: {ref_body}"
    );

    let (diag_status, diag_body) = server
        .owner(
            Method::POST,
            "/api/lsp/query",
            Some(json!({
                "language": "swift",
                "worktreeRoot": worktree_str,
                "operation": "diagnostics",
                "path": "Sources/Demo/Main.swift"
            })),
        )
        .await;
    assert_eq!(diag_status, StatusCode::OK, "diagnostics: {diag_body}");
    assert_eq!(
        diag_body["diagnostics"][0]["message"],
        "Cannot convert value of type 'String' to specified type 'Int'",
        "diagnostics: {diag_body}"
    );

    let after = snapshot_tree(&worktree);
    assert_eq!(before, after, "worktree must have zero new files");
    assert!(!worktree.join(".build").exists());

    let meta_raw =
        fs::read_to_string(server.root.join("bin/spawn-meta.json")).expect("read spawn-meta.json");
    let meta: Value = serde_json::from_str(&meta_raw).expect("parse spawn-meta.json");
    let args: Vec<&str> = meta["args"]
        .as_array()
        .expect("args array")
        .iter()
        .map(|v| v.as_str().expect("arg str"))
        .collect();
    let scratch_path = PathBuf::from(meta["scratchPath"].as_str().expect("scratchPath"));
    let expected_cache_root = fs::canonicalize(server.root.join("data"))
        .unwrap_or_else(|_| server.root.join("data"))
        .join("lsp-cache");
    let canonical_scratch = fs::canonicalize(&scratch_path).expect("canonical scratch");
    let canonical_worktree = fs::canonicalize(&worktree).expect("canonical worktree");

    assert_eq!(args.len(), 2, "expected --scratch-path <dir>: {args:?}");
    assert_eq!(args[0], "--scratch-path");
    assert_eq!(Path::new(args[1]), scratch_path.as_path());
    assert!(canonical_scratch.starts_with(&expected_cache_root));
    assert!(!canonical_scratch.starts_with(&canonical_worktree));
    assert!(scratch_path.join("index-build/marker.txt").is_file());
    let mode = fs::metadata(&scratch_path)
        .expect("scratch metadata")
        .permissions()
        .mode()
        & 0o777;
    assert_eq!(mode, 0o700);
    let cache_dir = scratch_path.parent().expect("cache dir").to_path_buf();
    let (_, status_before_crash) = server.owner(Method::GET, "/api/lsp/status", None).await;
    let first_pid = status_before_crash["instances"][0]["pid"]
        .as_u64()
        .expect("first swift lsp pid");
    let kill_status = Command::new("/bin/kill")
        .args(["-9", &first_pid.to_string()])
        .status()
        .expect("kill crashed swift lsp");
    assert!(kill_status.success(), "kill -9 first swift lsp");
    let deadline = std::time::Instant::now() + Duration::from_secs(3);
    while std::time::Instant::now() < deadline {
        let probe = Command::new("/bin/ps")
            .args(["-o", "state=", "-p", &first_pid.to_string()])
            .output()
            .expect("probe pid state");
        let state = String::from_utf8_lossy(&probe.stdout);
        let state = state.trim();
        if !probe.status.success() || state.is_empty() || state.starts_with('Z') {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }

    let (respawn_status, respawn_body) = server
        .owner(
            Method::POST,
            "/api/lsp/query",
            Some(json!({
                "language": "swift",
                "worktreeRoot": worktree_str,
                "operation": "definition",
                "path": "Sources/Demo/Main.swift",
                "line": 1,
                "character": 12
            })),
        )
        .await;
    assert_eq!(respawn_status, StatusCode::OK, "respawn: {respawn_body}");
    let (_, status_after_crash) = server.owner(Method::GET, "/api/lsp/status", None).await;
    let second_pid = status_after_crash["instances"][0]["pid"]
        .as_u64()
        .expect("second swift lsp pid");
    let second_cache_dir = PathBuf::from(
        status_after_crash["instances"][0]["cacheDir"]
            .as_str()
            .expect("second cacheDir"),
    );
    let second_scratch_path = second_cache_dir.join("scratch");
    assert_ne!(second_pid, first_pid);
    assert_ne!(second_cache_dir, cache_dir);
    assert!(second_scratch_path.is_dir());

    let reclaim_deadline = std::time::Instant::now() + Duration::from_secs(3);
    while cache_dir.exists() && std::time::Instant::now() < reclaim_deadline {
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert!(
        !cache_dir.exists(),
        "crashed instance cache dir must be reclaimed on replacement"
    );
    assert!(
        second_scratch_path.is_dir(),
        "replacement instance scratch dir must remain intact"
    );

    let (shut_status, shut_body) = server
        .owner(
            Method::POST,
            "/api/lsp/shutdown",
            Some(json!({ "language": "swift", "worktreeRoot": worktree_str })),
        )
        .await;
    assert_eq!(shut_status, StatusCode::OK, "shutdown: {shut_body}");
    assert_eq!(shut_body["stopped"], true);
    assert!(
        !second_scratch_path.exists(),
        "scratch dir must be reclaimed"
    );
    assert!(
        !second_cache_dir.exists(),
        "isolated cache dir must be reclaimed"
    );
    assert_eq!(before, snapshot_tree(&worktree));
}
