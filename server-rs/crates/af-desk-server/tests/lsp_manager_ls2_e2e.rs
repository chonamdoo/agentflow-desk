#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use af_desk_db::DeskDb;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::lsp_manager::bridge::{
    LSP_BRIDGE_SERVER_NAME, LSP_BRIDGE_TOKEN_ENV_VAR, LSP_BRIDGE_TOOLS, SessionLspBridgeInput,
    cleanup_stale_lsp_bridge_mcp_files, maybe_prepare_session_lsp_bridge_mcp,
};
use af_desk_server::lsp_manager::install::{
    ApprovalOrigin, BinaryOrigin, CompatibilityState, InstallApprovalRequest,
    InstallArtifactSource, InstallBinding, InstallLifecycleState, InstallPreviewInput,
    InstallSourceSpec, LspInstallCoordinator, LspLanguage, StrictOfflineRejectSource,
    TsServerProbe, cleanup_stale_partials_on_boot, probe_server_host,
    probe_workspace_typescript_tsserver, typescript_incompatible_error,
    validate_archive_entry_path,
};
use af_desk_server::lsp_manager::process::{
    EnforcementGrade, MemoryEnforcementPolicy, SystemRssSampler,
};
use af_desk_server::lsp_manager::routes::{
    LspRouteContext, try_handle_lsp, try_handle_lsp_with_query,
};
use af_desk_server::lsp_manager::{BinarySpec, LspError, LspManager, LspManagerConfig};
use af_desk_server::providers::{
    AccountRuntimeEnv, IsolationScope, ResolvedPermission, SupportedProvider, TurnInstructions,
    TurnRequest, TurnTransport,
};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use af_desk_server::session_runner::{ToolProfile, TurnPermissionPolicy};
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::net::TcpStream;
use tokio::sync::{Notify, watch};
use uuid::Uuid;

const TOKEN: &str = "lsp-ls2-real-server-e2e-token-0123456789";
const REQ_TIMEOUT: Duration = Duration::from_secs(10);

const FAKE_LSP_JS: &str = r#"
const fs = require("fs");
let buf = Buffer.alloc(0);

function send(obj) {
  const raw = Buffer.from(JSON.stringify(obj), "utf8");
  process.stdout.write(`Content-Length: ${raw.length}\r\n\r\n`);
  process.stdout.write(raw);
}

function handle(msg) {
  const { id, method, params = {} } = msg;
  if (method === "initialize") {
    send({
      jsonrpc: "2.0",
      id,
      result: {
        capabilities: {
          positionEncoding: "utf-16",
          definitionProvider: true,
          referencesProvider: true,
          hoverProvider: true,
          documentSymbolProvider: true,
          workspaceSymbolProvider: true
        }
      }
    });
  } else if (method === "textDocument/didOpen") {
    const uri = params.textDocument && params.textDocument.uri;
    if (uri) {
      send({
        jsonrpc: "2.0",
        method: "textDocument/publishDiagnostics",
        params: {
          uri,
          diagnostics: [
            {
              range: {
                start: { line: 0, character: 0 },
                end: { line: 0, character: 3 }
              },
              severity: 2,
              source: "fake-lsp",
              message: "sample diagnostic"
            }
          ]
        }
      });
    }
  } else if (method === "textDocument/definition") {
    const uri = params.textDocument && params.textDocument.uri;
    send({
      jsonrpc: "2.0",
      id,
      result: [
        {
          uri,
          range: {
            start: { line: 0, character: 7 },
            end: { line: 0, character: 14 }
          }
        }
      ]
    });
  } else if (method === "textDocument/hover") {
    send({
      jsonrpc: "2.0",
      id,
      result: {
        contents: { kind: "markdown", value: "pub fn lsp_ls2()" }
      }
    });
  } else if (method === "textDocument/references") {
    const uri = params.textDocument && params.textDocument.uri;
    send({
      jsonrpc: "2.0",
      id,
      result: [
        {
          uri,
          range: {
            start: { line: 0, character: 7 },
            end: { line: 0, character: 14 }
          }
        }
      ]
    });
  } else if (method === "textDocument/documentSymbol") {
    send({
      jsonrpc: "2.0",
      id,
      result: [
        {
          name: "lsp_ls2",
          kind: 12,
          range: {
            start: { line: 0, character: 0 },
            end: { line: 0, character: 18 }
          },
          selectionRange: {
            start: { line: 0, character: 7 },
            end: { line: 0, character: 14 }
          }
        }
      ]
    });
  } else if (method === "workspace/symbol") {
    send({
      jsonrpc: "2.0",
      id,
      result: [
        {
          name: "lsp_ls2",
          kind: 12,
          location: {
            uri: "file:///workspace/src/lib.rs",
            range: {
              start: { line: 0, character: 0 },
              end: { line: 0, character: 18 }
            }
          }
        }
      ]
    });
  } else if (method === "shutdown") {
    send({ jsonrpc: "2.0", id, result: null });
  } else if (method === "exit") {
    process.exit(0);
  } else if (id !== undefined) {
    send({
      jsonrpc: "2.0",
      id,
      error: { code: -32601, message: `unknown method ${method}` }
    });
  }
}

process.stdin.on("data", (chunk) => {
  buf = Buffer.concat([buf, chunk]);
  while (true) {
    const idx = buf.indexOf("\r\n\r\n");
    if (idx === -1) break;
    const header = buf.slice(0, idx).toString("ascii");
    const m = /content-length:\s*(\d+)/i.exec(header);
    if (!m) {
      buf = buf.slice(idx + 4);
      continue;
    }
    const len = parseInt(m[1], 10);
    if (buf.length < idx + 4 + len) break;
    const body = buf.slice(idx + 4, idx + 4 + len).toString("utf8");
    buf = buf.slice(idx + 4 + len);
    handle(JSON.parse(body));
  }
});
"#;

fn make_executable(path: &Path, contents: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("mkdir executable parent");
    }
    fs::write(path, contents).expect("write executable");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(path).expect("stat").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(path, perms).expect("chmod");
    }
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    format!("{:x}", hasher.finalize())
}

fn open_test_db(root: &Path) -> Arc<DeskDb> {
    let db = DeskDb::open(
        &root.join("desk.sqlite"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db");
    Arc::new(db)
}

async fn write_partial_cancellable(
    bytes: &[u8],
    partial_path: &Path,
    cancel_rx: &mut watch::Receiver<bool>,
) -> Result<u64, LspError> {
    if *cancel_rx.borrow() {
        return Err(LspError::new(
            StatusCode::CONFLICT,
            "install_cancelled",
            "LSP installation was cancelled",
        ));
    }
    tokio::fs::write(partial_path, bytes).await.map_err(|_| {
        LspError::new(
            StatusCode::INTERNAL_SERVER_ERROR,
            "install_write_failed",
            "Failed writing partial artifact",
        )
    })?;
    Ok(bytes.len() as u64)
}

async fn send_http(
    port: u16,
    method: Method,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> (StatusCode, Value) {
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
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"));
    for (k, v) in headers {
        builder = builder.header(*k, *v);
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
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let val = serde_json::from_slice(&raw).unwrap_or(Value::Null);
    (status, val)
}

struct Ls2ServerFixture {
    srv: Option<RunningServer>,
    root: PathBuf,
    data: PathBuf,
}

impl Ls2ServerFixture {
    async fn start() -> Self {
        let root = std::env::temp_dir().join(format!("af-ls2-e2e-{}", Uuid::new_v4()));
        let data = root.join("data");
        let lock = root.join("lock");
        let home = root.join("home");
        let bin = root.join("bin");
        for dir in [&data, &lock, &home, &bin] {
            fs::create_dir_all(dir).expect("mkdir");
        }
        let cfg = Config {
            port: 0,
            host: "127.0.0.1".into(),
            token: TOKEN.into(),
            allowed_origins: vec![],
            legacy_upstream: None,
            shadow_log: None,
            lock_home: lock,
            data_dir: Some(data.clone()),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            version: "lsp-ls2-test".into(),
            instance_id: format!("inst-ls2-{}", Uuid::new_v4()),
            attach_port: Some(0),
            headless_host: true,
            enable_ssh_attach: false,
            host_mode: HostMode::Normal,
            resume_cmd: None,
        };
        let srv = spawn_server_with_isolated_discovery(cfg, home, bin, true)
            .await
            .expect("spawn server");
        Self {
            srv: Some(srv),
            root,
            data,
        }
    }

    fn port(&self) -> u16 {
        self.srv.as_ref().expect("srv running").port()
    }

    async fn owner_req(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let auth = format!("Bearer {TOKEN}");
        send_http(self.port(), method, path, &[("authorization", &auth)], body).await
    }

    async fn shutdown(mut self) {
        if let Some(srv) = self.srv.take() {
            srv.shutdown().await;
        }
        let _ = fs::remove_dir_all(&self.root);
    }
}

struct PayloadArtifactSource {
    payloads: BTreeMap<String, Vec<u8>>,
    fetches: AtomicUsize,
}

impl InstallArtifactSource for PayloadArtifactSource {
    fn fetch_to_partial<'a>(
        &'a self,
        source: &'a InstallSourceSpec,
        partial_path: &'a Path,
        cancel_rx: &'a mut watch::Receiver<bool>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<u64, LspError>> + Send + 'a>>
    {
        self.fetches.fetch_add(1, Ordering::AcqRel);
        let bytes = self
            .payloads
            .iter()
            .find(|(ver, _)| source.https_url.contains(ver.as_str()))
            .map(|(_, data)| data.clone())
            .unwrap_or_else(|| b"#!/bin/sh\necho fallback\n".to_vec());
        let partial = partial_path.to_path_buf();
        Box::pin(async move { write_partial_cancellable(&bytes, &partial, cancel_rx).await })
    }
}

struct GatedArtifactSource {
    payload: Vec<u8>,
    fetches: Arc<AtomicUsize>,
    entered: Arc<Notify>,
    release: Arc<Notify>,
}

impl InstallArtifactSource for GatedArtifactSource {
    fn fetch_to_partial<'a>(
        &'a self,
        _source: &'a InstallSourceSpec,
        partial_path: &'a Path,
        cancel_rx: &'a mut watch::Receiver<bool>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<u64, LspError>> + Send + 'a>>
    {
        self.fetches.fetch_add(1, Ordering::AcqRel);
        let payload = self.payload.clone();
        let partial = partial_path.to_path_buf();
        let entered = Arc::clone(&self.entered);
        let release = Arc::clone(&self.release);
        Box::pin(async move {
            entered.notify_waiters();
            tokio::select! {
                biased;
                changed = cancel_rx.changed() => {
                    if changed.is_ok() && *cancel_rx.borrow() {
                        return Err(LspError::new(
                            StatusCode::CONFLICT,
                            "install_cancelled",
                            "LSP installation was cancelled",
                        ));
                    }
                }
                _ = release.notified() => {}
            }
            write_partial_cancellable(&payload, &partial, cancel_rx).await
        })
    }
}

#[test]
fn kotlin_launch_uses_standard_io_instead_of_opening_a_socket() {
    assert_eq!(LspLanguage::Kotlin.default_args(), ["--stdio"]);
}

#[tokio::test]
async fn ls2_discovery_compatibility_manual_guide_and_rediscover() {
    let root = std::env::temp_dir().join(format!("af-ls2-discover-{}", Uuid::new_v4()));
    let data = root.join("data");
    let fake_bin = root.join("bin");
    fs::create_dir_all(&data).expect("mkdir data");
    fs::create_dir_all(&fake_bin).expect("mkdir bin");
    let path_override = OsString::from(fake_bin.as_os_str());

    make_executable(
        &fake_bin.join("rust-analyzer"),
        "#!/bin/sh\necho \"error: Unknown binary 'rust-analyzer' in official toolchain\" >&2\nexit 1\n",
    );
    make_executable(
        &fake_bin.join("typescript-language-server"),
        "#!/bin/sh\necho 4.3.3\n",
    );
    make_executable(&fake_bin.join("kotlin-lsp"), "#!/bin/sh\necho 0.252.0\n");

    let ra = probe_server_host(&data, LspLanguage::Rust, Some(&path_override), None);
    assert_eq!(ra.compatibility, CompatibilityState::Incompatible);
    assert!(ra.compatibility_reason.is_some());

    let ts = probe_server_host(&data, LspLanguage::TypeScript, Some(&path_override), None);
    assert_eq!(ts.compatibility, CompatibilityState::Incompatible);
    assert_eq!(
        ts.compatibility_reason.as_deref(),
        Some("missing_runtime:node")
    );
    assert_eq!(ts.required_runtime.as_deref(), Some("node"));
    assert!(!ts.runtime_available);
    let install = &ts.manual_guide.recommended_command;
    assert!(install.contains("typescript@6.0.3"));
    assert!(install.contains("typescript-language-server@6.0.2"));
    assert!(install.contains("--prefix"));
    assert!(install.contains("--ignore-scripts"));
    assert!(
        !install
            .split_whitespace()
            .any(|arg| matches!(arg, "-g" | "--global"))
    );
    assert!(ts.manual_guide.reason.contains("tsserver.js"));
    assert!(ts.manual_guide.reason.contains("node_modules/.bin"));

    let kt = probe_server_host(&data, LspLanguage::Kotlin, Some(&path_override), None);
    assert_eq!(kt.compatibility, CompatibilityState::Incompatible);
    assert_eq!(
        kt.compatibility_reason.as_deref(),
        Some("missing_runtime:java")
    );
    assert_eq!(kt.required_runtime.as_deref(), Some("java"));
    assert!(!kt.runtime_available);

    let swift_absent = probe_server_host(&data, LspLanguage::Swift, Some(&path_override), None);
    assert!(!swift_absent.installed);
    assert!(!swift_absent.direct_install_supported);
    assert!(!swift_absent.manual_guide.official_url.is_empty());
    assert!(!swift_absent.manual_guide.recommended_command.is_empty());
    assert_eq!(
        swift_absent.manual_guide.rediscover_endpoint,
        "/api/lsp/rediscover"
    );

    let manual_coord = LspInstallCoordinator::new(
        data.clone(),
        None,
        Some(path_override.clone()),
        Arc::new(StrictOfflineRejectSource),
    );
    let manual_binding = InstallBinding {
        owner: "desktop_owner:local".into(),
        host: "host-ls2-manual".into(),
        root: fs::canonicalize(&data).unwrap().display().to_string(),
        policy_generation: 1,
    };
    let manual_err = manual_coord
        .preview_install(
            &manual_binding,
            InstallPreviewInput {
                language: LspLanguage::Swift,
                version: "6.0.0".into(),
                source: InstallSourceSpec {
                    official_provider: "swift.org".into(),
                    https_url: "https://download.swift.org/swift-6.0-release/sourcekit-lsp".into(),
                    sha256: "a".repeat(64),
                    size_bytes: 1024,
                },
            },
        )
        .expect_err("swift direct download must require manual install");
    assert_eq!(manual_err.code, "manual_install_required");

    make_executable(
        &fake_bin.join("sourcekit-lsp"),
        "#!/bin/sh\necho \"sourcekit-lsp 6.0\"\n",
    );
    let swift_found = probe_server_host(&data, LspLanguage::Swift, Some(&path_override), None);
    if cfg!(target_os = "macos") {
        assert!(swift_found.installed);
        assert_eq!(swift_found.origin, Some(BinaryOrigin::HostPath));
        assert_eq!(swift_found.compatibility, CompatibilityState::Compatible);
    }

    let fixture = Ls2ServerFixture::start().await;
    let (unauth_st, _) = send_http(
        fixture.port(),
        Method::POST,
        "/api/lsp/rediscover",
        &[],
        None,
    )
    .await;
    assert_eq!(unauth_st, StatusCode::UNAUTHORIZED);

    let (disabled_st, disabled_body) = fixture
        .owner_req(Method::POST, "/api/lsp/rediscover", None)
        .await;
    assert_eq!(
        disabled_st,
        StatusCode::SERVICE_UNAVAILABLE,
        "{disabled_body}"
    );
    assert_eq!(disabled_body["error"]["code"], "capability_unavailable");
    assert_eq!(disabled_body["error"]["capability"], "lsp.manager");
    assert_eq!(disabled_body["error"]["reason"], "disabled");

    fs::write(
        fixture.data.join("settings.json"),
        serde_json::to_vec_pretty(&json!({ "lsp": { "enabled": true } })).expect("settings"),
    )
    .expect("write settings");

    let (st, rediscovered) = fixture
        .owner_req(Method::POST, "/api/lsp/rediscover", None)
        .await;
    assert_eq!(st, StatusCode::OK, "{rediscovered}");
    let servers = rediscovered["servers"].as_array().expect("servers array");
    assert_eq!(servers.len(), 4);
    for srv in servers {
        assert!(srv["compatibility"].is_string(), "{srv}");
        assert!(srv["manualGuide"]["officialUrl"].is_string(), "{srv}");
        assert!(srv["directInstallSupported"].is_boolean(), "{srv}");
    }
    assert!(
        !fixture.data.join("lsp").join("bin").exists(),
        "discovery must never auto-download binaries"
    );
    fixture.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn ls2_verified_install_preserves_previous_version_on_corruption_cancel_and_restart() {
    assert!(validate_archive_entry_path(Path::new("bin/rust-analyzer"), false, 1024).is_ok());
    assert_eq!(
        validate_archive_entry_path(Path::new("bin/rust-analyzer"), true, 1024)
            .expect_err("symlink entry must fail")
            .code,
        "archive_symlink_forbidden"
    );
    assert_eq!(
        validate_archive_entry_path(Path::new("bin/rust-analyzer"), false, u64::MAX)
            .expect_err("oversized entry must fail")
            .code,
        "archive_size_limit_exceeded"
    );
    for bad in ["../escape", "/etc/passwd", "a/../../b"] {
        assert_eq!(
            validate_archive_entry_path(Path::new(bad), false, 1024)
                .expect_err("traversal entry must fail")
                .code,
            "archive_path_traversal_forbidden"
        );
    }

    let root = std::env::temp_dir().join(format!("af-ls2-recovery-{}", Uuid::new_v4()));
    let data = root.join("data");
    let empty_bin = root.join("empty-bin");
    fs::create_dir_all(&data).expect("mkdir data");
    fs::create_dir_all(&empty_bin).expect("mkdir empty bin");
    let db = open_test_db(&root);

    let v1_bytes = b"#!/bin/sh\necho rust-analyzer-v1\n".to_vec();
    let v1_sha = sha256_hex(&v1_bytes);
    let v2_corrupt_bytes = b"#!/bin/sh\necho CORRUPT_V2\n".to_vec();
    let v2_corrupt_len = v2_corrupt_bytes.len() as u64;
    let v2_expected_sha = sha256_hex(b"#!/bin/sh\necho EXPECTED_2\n");

    let mut payloads = BTreeMap::new();
    payloads.insert("2026-01-01".to_string(), v1_bytes.clone());
    payloads.insert("2026-02-01".to_string(), v2_corrupt_bytes);
    let source = Arc::new(PayloadArtifactSource {
        payloads,
        fetches: AtomicUsize::new(0),
    });
    let coord = LspInstallCoordinator::new(
        data.clone(),
        Some(Arc::clone(&db)),
        Some(OsString::from(empty_bin.as_os_str())),
        source.clone(),
    );
    let binding = InstallBinding {
        owner: "desktop_owner:local".into(),
        host: "host-ls2".into(),
        root: fs::canonicalize(&data).unwrap().display().to_string(),
        policy_generation: 1,
    };

    let intent_v1 = coord
        .preview_install(
            &binding,
            InstallPreviewInput {
                language: LspLanguage::Rust,
                version: "2026-01-01".into(),
                source: InstallSourceSpec {
                    official_provider: "rust-lang".into(),
                    https_url: "https://github.com/rust-lang/rust-analyzer/releases/download/2026-01-01/rust-analyzer".into(),
                    sha256: v1_sha,
                    size_bytes: v1_bytes.len() as u64,
                },
            },
        )
        .expect("preview v1");
    let res_v1 = coord
        .approve_and_install(
            &binding,
            InstallApprovalRequest {
                approval_id: intent_v1.approval_id,
                intent_hash: intent_v1.intent_hash,
                origin: ApprovalOrigin::Owner,
            },
        )
        .await
        .expect("install v1");
    assert_eq!(res_v1.state, InstallLifecycleState::Installed);
    let v1_bin_path = res_v1.installed_path.clone();
    assert!(v1_bin_path.is_file());
    assert_eq!(fs::read(&v1_bin_path).expect("read v1"), v1_bytes);

    let intent_v2 = coord
        .preview_install(
            &binding,
            InstallPreviewInput {
                language: LspLanguage::Rust,
                version: "2026-02-01".into(),
                source: InstallSourceSpec {
                    official_provider: "rust-lang".into(),
                    https_url: "https://github.com/rust-lang/rust-analyzer/releases/download/2026-02-01/rust-analyzer".into(),
                    sha256: v2_expected_sha,
                    size_bytes: v2_corrupt_len,
                },
            },
        )
        .expect("preview v2");
    let corrupt_err = coord
        .approve_and_install(
            &binding,
            InstallApprovalRequest {
                approval_id: intent_v2.approval_id,
                intent_hash: intent_v2.intent_hash,
                origin: ApprovalOrigin::Owner,
            },
        )
        .await
        .expect_err("corrupt v2 must fail");
    assert_eq!(corrupt_err.code, "checksum_mismatch");
    assert_eq!(
        coord.state_for(LspLanguage::Rust),
        InstallLifecycleState::Installed
    );
    assert!(v1_bin_path.is_file(), "v1 binary must remain intact");
    assert_eq!(
        fs::read(&v1_bin_path).expect("read v1 after corrupt"),
        v1_bytes
    );

    let cancel_entered = Arc::new(Notify::new());
    let cancel_release = Arc::new(Notify::new());
    let gated_source = Arc::new(GatedArtifactSource {
        payload: b"#!/bin/sh\necho v3\n".to_vec(),
        fetches: Arc::new(AtomicUsize::new(0)),
        entered: Arc::clone(&cancel_entered),
        release: Arc::clone(&cancel_release),
    });
    let cancel_coord = Arc::new(LspInstallCoordinator::new(
        data.clone(),
        Some(Arc::clone(&db)),
        Some(OsString::from(empty_bin.as_os_str())),
        gated_source,
    ));
    let v3_sha = sha256_hex(b"#!/bin/sh\necho v3\n");
    let intent_v3 = cancel_coord
        .preview_install(
            &binding,
            InstallPreviewInput {
                language: LspLanguage::Rust,
                version: "2026-03-01".into(),
                source: InstallSourceSpec {
                    official_provider: "rust-lang".into(),
                    https_url: "https://github.com/rust-lang/rust-analyzer/releases/download/2026-03-01/rust-analyzer".into(),
                    sha256: v3_sha,
                    size_bytes: 18,
                },
            },
        )
        .expect("preview v3");
    let cancel_id = intent_v3.approval_id.clone();
    let c_clone = Arc::clone(&cancel_coord);
    let b_clone = binding.clone();
    let install_task = tokio::spawn(async move {
        c_clone
            .approve_and_install(
                &b_clone,
                InstallApprovalRequest {
                    approval_id: intent_v3.approval_id,
                    intent_hash: intent_v3.intent_hash,
                    origin: ApprovalOrigin::Owner,
                },
            )
            .await
    });
    cancel_entered.notified().await;
    let cancel_state = cancel_coord
        .cancel_install(&cancel_id)
        .expect("cancel active install");
    assert!(matches!(
        cancel_state,
        InstallLifecycleState::Installed | InstallLifecycleState::Cancelled
    ));
    let cancel_err = install_task
        .await
        .expect("join")
        .expect_err("cancelled install must err");
    assert_eq!(cancel_err.code, "install_cancelled");
    assert_eq!(
        cancel_coord.state_for(LspLanguage::Rust),
        InstallLifecycleState::Installed
    );
    assert!(v1_bin_path.is_file(), "v1 must survive mid-download cancel");

    let stale_partial = data
        .join("tools")
        .join("lsp")
        .join("rust-analyzer")
        .join("2026-04-01");
    fs::create_dir_all(&stale_partial).expect("create stale partial dir");
    fs::write(stale_partial.join("rust-analyzer.partial"), b"half").expect("write stale partial");
    let cleaned = cleanup_stale_partials_on_boot(&data);
    assert!(cleaned >= 1);
    assert!(!stale_partial.exists());
    assert!(
        v1_bin_path.is_file(),
        "v1 must survive restart partial cleanup"
    );

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn ls2_concurrent_install_deduplicates_to_single_download() {
    let root = std::env::temp_dir().join(format!("af-ls2-dedup-{}", Uuid::new_v4()));
    let data = root.join("data");
    let empty_bin = root.join("empty-bin");
    fs::create_dir_all(&data).expect("mkdir data");
    fs::create_dir_all(&empty_bin).expect("mkdir empty bin");
    let db = open_test_db(&root);

    let payload = b"#!/bin/sh\necho dedup-ok\n".to_vec();
    let sha = sha256_hex(&payload);
    let fetches = Arc::new(AtomicUsize::new(0));
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let source = Arc::new(GatedArtifactSource {
        payload: payload.clone(),
        fetches: Arc::clone(&fetches),
        entered: Arc::clone(&entered),
        release: Arc::clone(&release),
    });
    let coord = Arc::new(LspInstallCoordinator::new(
        data.clone(),
        Some(Arc::clone(&db)),
        Some(OsString::from(empty_bin.as_os_str())),
        source,
    ));
    let binding = InstallBinding {
        owner: "desktop_owner:local".into(),
        host: "host-ls2-dedup".into(),
        root: fs::canonicalize(&data).unwrap().display().to_string(),
        policy_generation: 1,
    };

    let intent_a = coord
        .preview_install(
            &binding,
            InstallPreviewInput {
                language: LspLanguage::Rust,
                version: "2026-05-01".into(),
                source: InstallSourceSpec {
                    official_provider: "rust-lang".into(),
                    https_url: "https://github.com/rust-lang/rust-analyzer/releases/download/2026-05-01/rust-analyzer".into(),
                    sha256: sha.clone(),
                    size_bytes: payload.len() as u64,
                },
            },
        )
        .expect("preview a");
    let intent_b = coord
        .preview_install(
            &binding,
            InstallPreviewInput {
                language: LspLanguage::Rust,
                version: "2026-05-01".into(),
                source: InstallSourceSpec {
                    official_provider: "rust-lang".into(),
                    https_url: "https://github.com/rust-lang/rust-analyzer/releases/download/2026-05-01/rust-analyzer".into(),
                    sha256: sha,
                    size_bytes: payload.len() as u64,
                },
            },
        )
        .expect("preview b");

    let c1 = Arc::clone(&coord);
    let b1 = binding.clone();
    let task_a = tokio::spawn(async move {
        c1.approve_and_install(
            &b1,
            InstallApprovalRequest {
                approval_id: intent_a.approval_id,
                intent_hash: intent_a.intent_hash,
                origin: ApprovalOrigin::Owner,
            },
        )
        .await
    });
    entered.notified().await;

    let dup_err = coord
        .approve_and_install(
            &binding,
            InstallApprovalRequest {
                approval_id: intent_b.approval_id,
                intent_hash: intent_b.intent_hash,
                origin: ApprovalOrigin::Owner,
            },
        )
        .await
        .expect_err("second concurrent install must be deduplicated");
    assert_eq!(dup_err.code, "install_already_in_progress");

    release.notify_waiters();
    let ok = task_a
        .await
        .expect("join task a")
        .expect("winner must succeed");
    assert_eq!(ok.state, InstallLifecycleState::Installed);
    assert_eq!(fetches.load(Ordering::Acquire), 1);

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn ls2_capabilities_default_disabled_not_built_zero_and_opt_in() {
    let fixture = Ls2ServerFixture::start().await;

    let (st, snap) = fixture.owner_req(Method::GET, "/api/snapshot", None).await;
    assert_eq!(st, StatusCode::OK, "{snap}");
    let caps = &snap["capabilities"]["items"];
    assert_eq!(
        caps["lsp.manager"],
        json!({ "state": "unavailable", "reason": "disabled" })
    );
    assert_eq!(
        caps["lsp.bridge"],
        json!({ "state": "unavailable", "reason": "disabled" })
    );

    fs::write(
        fixture.data.join("settings.json"),
        serde_json::to_vec_pretty(&json!({ "lsp": { "enabled": true } })).expect("json"),
    )
    .expect("write settings");

    let (st2, snap2) = fixture.owner_req(Method::GET, "/api/snapshot", None).await;
    assert_eq!(st2, StatusCode::OK, "{snap2}");
    let caps2 = &snap2["capabilities"]["items"];
    assert_eq!(caps2["lsp.manager"], json!({ "state": "available" }));
    assert_eq!(caps2["lsp.bridge"], json!({ "state": "available" }));

    fixture.shutdown().await;
}

#[tokio::test]
async fn ls2_class_b_afdesk_lsp_bridge_readonly_allowlist_worktree_estop_and_provider_matrix() {
    let root = std::env::temp_dir().join(format!("af-ls2-bridge-{}", Uuid::new_v4()));
    let data = root.join("data");
    let worktree = root.join("worktree");
    fs::create_dir_all(worktree.join("src")).expect("mkdir src");
    fs::create_dir_all(worktree.join(".gemini")).expect("mkdir .gemini");
    fs::create_dir_all(worktree.join(".git")).expect("mkdir .git");
    fs::create_dir_all(&data).expect("mkdir data");
    fs::write(worktree.join("src/lib.rs"), "pub fn lsp_ls2() {}\n").expect("write lib.rs");
    fs::write(worktree.join(".gemini/secret.txt"), "secret\n").expect("write .gemini");
    fs::write(worktree.join(".git/config"), "[core]\n").expect("write .git");
    fs::write(root.join("outside.rs"), "outside\n").expect("write outside.rs");

    let fake_script = root.join("fake-lsp.js");
    fs::write(&fake_script, FAKE_LSP_JS).expect("write fake-lsp.js");

    let db = open_test_db(&root);
    let (shutdown_tx, shutdown_rx) = watch::channel(false);
    let mut cfg = LspManagerConfig::default();
    cfg.binary_overrides.insert(
        LspLanguage::Rust,
        BinarySpec {
            binary: PathBuf::from("node"),
            args: vec![fake_script.display().to_string()],
        },
    );
    fs::write(
        data.join("settings.json"),
        serde_json::to_vec(&json!({ "lsp": { "enabled": true } })).expect("settings"),
    )
    .expect("write settings.json");
    let manager = LspManager::start_with_options(
        data.clone(),
        "host-ls2-bridge".into(),
        cfg,
        Arc::new(SystemRssSampler),
        Arc::new(StrictOfflineRejectSource),
        shutdown_rx,
        Some(Arc::clone(&db)),
    );

    let writable = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::WorkspaceAutoEdit,
        false,
    );
    let no_tools =
        ResolvedPermission::from_parts(ToolProfile::NoTools, TurnPermissionPolicy::ReadOnly, false);
    let unattended_reject = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::UnattendedReject,
        false,
    );
    let disabled_settings = json!({});
    let enabled_settings = json!({ "lsp": { "enabled": true } });

    assert!(
        maybe_prepare_session_lsp_bridge_mcp(SessionLspBridgeInput {
            manager: &manager,
            data_dir: &data,
            settings: Some(&disabled_settings),
            session_id: "sess-1",
            project_id: Some("proj-1"),
            worktree_root: &worktree,
            provider: SupportedProvider::Claude,
            isolation: IsolationScope::Session,
            permission: writable,
        })
        .await
        .is_none(),
        "default disabled settings must NOT attach bridge"
    );

    for (iso, perm) in [
        (IsolationScope::AfWorker, writable),
        (IsolationScope::Bot, writable),
        (IsolationScope::Session, no_tools),
        (IsolationScope::Session, unattended_reject),
    ] {
        assert!(
            maybe_prepare_session_lsp_bridge_mcp(SessionLspBridgeInput {
                manager: &manager,
                data_dir: &data,
                settings: Some(&enabled_settings),
                session_id: "sess-blocked",
                project_id: Some("proj-1"),
                worktree_root: &worktree,
                provider: SupportedProvider::Claude,
                isolation: iso,
                permission: perm,
            })
            .await
            .is_none(),
            "forbidden scope/permission must NOT attach bridge"
        );
    }

    let claude_bridge = maybe_prepare_session_lsp_bridge_mcp(SessionLspBridgeInput {
        manager: &manager,
        data_dir: &data,
        settings: Some(&enabled_settings),
        session_id: "sess-claude",
        project_id: Some("proj-1"),
        worktree_root: &worktree,
        provider: SupportedProvider::Claude,
        isolation: IsolationScope::Session,
        permission: writable,
    })
    .await
    .expect("claude bridge active");
    let claude_cfg_path = claude_bridge
        .attachment
        .mcp_config_path
        .clone()
        .expect("claude config path");
    assert!(claude_cfg_path.is_file());

    let account_env = AccountRuntimeEnv::default();
    let instructions = TurnInstructions::empty();

    let claude_session = SupportedProvider::Claude.launch(&TurnRequest {
        prompt: "inspect symbols",
        resume_token: None,
        model: None,
        effort: None,
        service_tier: None,
        instructions: &instructions,
        handoff_context: None,
        permission: writable,
        isolation: IsolationScope::Session,
        account_env: &account_env,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        lsp_bridge_mcp: Some(claude_bridge.attachment.clone()),
        inline_report_mcp: None,
        fallback_todo_mcp: None,
        secret_request_mcp: None,
        skill_mcp: None,
        external_mcp: None,
        attachments: &[],
        extra_readable_dirs: &[],
        cwd: Some(&worktree),
    });
    match claude_session {
        TurnTransport::OneShotCli { spawn, .. } => {
            assert!(
                spawn
                    .args
                    .iter()
                    .any(|a| a == &claude_cfg_path.display().to_string())
            );
            assert!(
                spawn
                    .args
                    .iter()
                    .any(|a| a.contains("mcp__afdesk_lsp__lsp_definition"))
            );
        }
        other => panic!("expected claude one-shot, got {other:?}"),
    }

    let claude_af_worker = SupportedProvider::Claude.launch(&TurnRequest {
        prompt: "af worker",
        resume_token: None,
        model: None,
        effort: None,
        service_tier: None,
        instructions: &instructions,
        handoff_context: None,
        permission: writable,
        isolation: IsolationScope::AfWorker,
        account_env: &account_env,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        lsp_bridge_mcp: Some(claude_bridge.attachment.clone()),
        inline_report_mcp: None,
        fallback_todo_mcp: None,
        secret_request_mcp: None,
        skill_mcp: None,
        external_mcp: None,
        attachments: &[],
        extra_readable_dirs: &[],
        cwd: Some(&worktree),
    });
    match claude_af_worker {
        TurnTransport::OneShotCli { spawn, .. } => {
            assert!(
                !spawn
                    .args
                    .iter()
                    .any(|a| a.contains(LSP_BRIDGE_SERVER_NAME))
            );
        }
        other => panic!("expected claude one-shot, got {other:?}"),
    }

    let codex_session = SupportedProvider::Codex.launch(&TurnRequest {
        prompt: "inspect codex",
        resume_token: None,
        model: None,
        effort: None,
        service_tier: None,
        instructions: &instructions,
        handoff_context: None,
        permission: writable,
        isolation: IsolationScope::Session,
        account_env: &account_env,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        lsp_bridge_mcp: Some(claude_bridge.attachment.clone()),
        inline_report_mcp: None,
        fallback_todo_mcp: None,
        secret_request_mcp: None,
        skill_mcp: None,
        external_mcp: None,
        attachments: &[],
        extra_readable_dirs: &[],
        cwd: Some(&worktree),
    });
    match codex_session {
        TurnTransport::OneShotCli { spawn, .. } => {
            assert!(
                spawn
                    .args
                    .iter()
                    .any(|a| a.contains("mcp_servers.afdesk_lsp.url="))
            );
            assert_eq!(
                spawn.env.get(LSP_BRIDGE_TOKEN_ENV_VAR),
                Some(&claude_bridge.attachment.token)
            );
        }
        other => panic!("expected codex one-shot, got {other:?}"),
    }

    let agy_session = SupportedProvider::Agy.launch(&TurnRequest {
        prompt: "inspect agy",
        resume_token: None,
        model: None,
        effort: None,
        service_tier: None,
        instructions: &instructions,
        handoff_context: None,
        permission: writable,
        isolation: IsolationScope::Session,
        account_env: &account_env,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        lsp_bridge_mcp: Some(claude_bridge.attachment.clone()),
        inline_report_mcp: None,
        fallback_todo_mcp: None,
        secret_request_mcp: None,
        skill_mcp: None,
        external_mcp: None,
        attachments: &[],
        extra_readable_dirs: &[],
        cwd: Some(&worktree),
    });
    match agy_session {
        TurnTransport::AcpSession { plan, .. } => {
            let lsp = plan
                .lsp_bridge_mcp
                .expect("agy session carries lsp_bridge_mcp");
            assert_eq!(lsp.server_name, LSP_BRIDGE_SERVER_NAME);
        }
        other => panic!("expected agy acp, got {other:?}"),
    }

    let agy_bot = SupportedProvider::Agy.launch(&TurnRequest {
        prompt: "bot turn",
        resume_token: None,
        model: None,
        effort: None,
        service_tier: None,
        instructions: &instructions,
        handoff_context: None,
        permission: writable,
        isolation: IsolationScope::Bot,
        account_env: &account_env,
        routing: None,
        readonly_mcp: None,
        session_work_items_mcp: None,
        lsp_bridge_mcp: Some(claude_bridge.attachment.clone()),
        inline_report_mcp: None,
        fallback_todo_mcp: None,
        secret_request_mcp: None,
        skill_mcp: None,
        external_mcp: None,
        attachments: &[],
        extra_readable_dirs: &[],
        cwd: Some(&worktree),
    });
    match agy_bot {
        TurnTransport::AcpSession { plan, .. } => {
            assert!(plan.lsp_bridge_mcp.is_none());
        }
        other => panic!("expected agy acp, got {other:?}"),
    }

    let url = &claude_bridge.attachment.url;
    let port: u16 = url
        .strip_prefix("http://127.0.0.1:")
        .and_then(|s| s.split('/').next())
        .expect("bridge port")
        .parse()
        .expect("parse port");
    let bearer = format!("Bearer {}", claude_bridge.attachment.token);

    let (unauth_st, _) = send_http(
        port,
        Method::POST,
        "/mcp",
        &[],
        Some(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })),
    )
    .await;
    assert_eq!(unauth_st, StatusCode::UNAUTHORIZED);

    let (init_st, init_val) = send_http(
        port,
        Method::POST,
        "/mcp",
        &[("authorization", &bearer)],
        Some(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "initialize",
            "params": { "protocolVersion": "2025-03-26" }
        })),
    )
    .await;
    assert_eq!(init_st, StatusCode::OK, "{init_val}");
    assert_eq!(
        init_val["result"]["serverInfo"]["name"],
        LSP_BRIDGE_SERVER_NAME
    );

    let (list_st, list_val) = send_http(
        port,
        Method::POST,
        "/mcp",
        &[("authorization", &bearer)],
        Some(json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" })),
    )
    .await;
    assert_eq!(list_st, StatusCode::OK, "{list_val}");
    let tool_names: Vec<&str> = list_val["result"]["tools"]
        .as_array()
        .expect("tools array")
        .iter()
        .filter_map(|t| t["name"].as_str())
        .collect();
    assert_eq!(tool_names, LSP_BRIDGE_TOOLS.to_vec());

    let (def_st, def_val) = send_http(
        port,
        Method::POST,
        "/mcp",
        &[("authorization", &bearer)],
        Some(json!({
            "jsonrpc": "2.0",
            "id": 3,
            "method": "tools/call",
            "params": {
                "name": "lsp_definition",
                "arguments": { "language": "rust", "path": "src/lib.rs", "line": 0, "character": 7 }
            }
        })),
    )
    .await;
    assert_eq!(def_st, StatusCode::OK, "{def_val}");
    assert_eq!(def_val["result"]["isError"], json!(false), "{def_val}");
    let def_payload: Value = serde_json::from_str(
        def_val["result"]["content"][0]["text"]
            .as_str()
            .expect("text"),
    )
    .expect("json");
    assert_eq!(
        def_payload["result"]["locations"].as_array().map(Vec::len),
        Some(1),
        "{def_payload}"
    );

    let (hover_st, hover_val) = send_http(
        port,
        Method::POST,
        "/mcp",
        &[("authorization", &bearer)],
        Some(json!({
            "jsonrpc": "2.0",
            "id": 4,
            "method": "tools/call",
            "params": {
                "name": "lsp_hover",
                "arguments": { "language": "rust", "path": "src/lib.rs", "line": 0, "character": 7 }
            }
        })),
    )
    .await;
    assert_eq!(hover_st, StatusCode::OK, "{hover_val}");
    assert_eq!(hover_val["result"]["isError"], json!(false), "{hover_val}");
    let hover_payload: Value = serde_json::from_str(
        hover_val["result"]["content"][0]["text"]
            .as_str()
            .expect("text"),
    )
    .expect("json");
    assert_eq!(
        hover_payload["result"]["hover"],
        json!("pub fn lsp_ls2()"),
        "{hover_payload}"
    );

    let (mismatch_st, mismatch_val) = send_http(
        port,
        Method::POST,
        "/mcp",
        &[("authorization", &bearer)],
        Some(json!({
            "jsonrpc": "2.0",
            "id": 44,
            "method": "tools/call",
            "params": {
                "name": "lsp_hover",
                "arguments": {
                    "language": "rust",
                    "worktreeRoot": "/tmp/other-worktree",
                    "path": "src/lib.rs",
                    "line": 0,
                    "character": 0
                }
            }
        })),
    )
    .await;
    assert_eq!(mismatch_st, StatusCode::OK, "{mismatch_val}");
    assert_eq!(
        mismatch_val["error"]["data"]["code"],
        json!("worktree_scope_mismatch")
    );

    for bad_tool in [
        "workspace/applyEdit",
        "textDocument/rename",
        "workspace/executeCommand",
        "lsp_install",
    ] {
        let (st, val) = send_http(
            port,
            Method::POST,
            "/mcp",
            &[("authorization", &bearer)],
            Some(json!({
                "jsonrpc": "2.0",
                "id": 5,
                "method": "tools/call",
                "params": { "name": bad_tool, "arguments": {} }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{val}");
        assert_eq!(
            val["error"]["data"]["code"],
            json!("lsp_write_forbidden"),
            "{val}"
        );
    }

    let (raw_write_st, raw_write_val) = send_http(
        port,
        Method::POST,
        "/mcp",
        &[("authorization", &bearer)],
        Some(json!({ "jsonrpc": "2.0", "id": 6, "method": "workspace/applyEdit", "params": {} })),
    )
    .await;
    assert_eq!(raw_write_st, StatusCode::OK, "{raw_write_val}");
    assert_eq!(
        raw_write_val["error"]["data"]["code"],
        json!("lsp_write_forbidden")
    );

    for bad_path in ["../outside.rs", ".gemini/secret.txt", ".git/config"] {
        let (st, val) = send_http(
            port,
            Method::POST,
            "/mcp",
            &[("authorization", &bearer)],
            Some(json!({
                "jsonrpc": "2.0",
                "id": 7,
                "method": "tools/call",
                "params": {
                    "name": "lsp_hover",
                    "arguments": { "language": "rust", "path": bad_path, "line": 0, "character": 0 }
                }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{val}");
        assert_eq!(
            val["result"]["isError"],
            json!(true),
            "bad_path={bad_path} val={val}"
        );
    }

    db.set_estop(true).expect("activate estop");
    let (estop_st, estop_val) = send_http(
        port,
        Method::POST,
        "/mcp",
        &[("authorization", &bearer)],
        Some(json!({
            "jsonrpc": "2.0",
            "id": 8,
            "method": "tools/call",
            "params": {
                "name": "lsp_hover",
                "arguments": { "language": "rust", "path": "src/lib.rs", "line": 0, "character": 7 }
            }
        })),
    )
    .await;
    assert_eq!(estop_st, StatusCode::OK, "{estop_val}");
    assert_eq!(estop_val["error"]["data"]["code"], json!("estop_active"));
    assert!(
        maybe_prepare_session_lsp_bridge_mcp(SessionLspBridgeInput {
            manager: &manager,
            data_dir: &data,
            settings: Some(&enabled_settings),
            session_id: "sess-after-estop",
            project_id: Some("proj-1"),
            worktree_root: &worktree,
            provider: SupportedProvider::Claude,
            isolation: IsolationScope::Session,
            permission: writable,
        })
        .await
        .is_none()
    );

    drop(claude_bridge);
    assert!(!claude_cfg_path.exists());

    let stale_file = data.join("tmp").join("afdesk-lsp-bridge-mcp-stale.json");
    fs::create_dir_all(data.join("tmp")).expect("mkdir tmp");
    fs::write(&stale_file, "{}").expect("write stale");
    assert_eq!(cleanup_stale_lsp_bridge_mcp_files(&data), 1);
    assert!(!stale_file.exists());

    let _ = shutdown_tx.send(true);
    manager.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn ls2_r2_probe_env_scrub_pgid_reap_and_large_output_no_deadlock() {
    if std::env::var("AFDESK_PROBE_CANARY").ok().as_deref() != Some("secret-canary-do-not-leak") {
        let exe = std::env::current_exe().expect("current test exe");
        let output = std::process::Command::new(exe)
            .args([
                "--exact",
                "ls2_r2_probe_env_scrub_pgid_reap_and_large_output_no_deadlock",
                "--nocapture",
            ])
            .env("AFDESK_PROBE_CANARY", "secret-canary-do-not-leak")
            .env("AFDESK_VAULT_KEY", "vault-canary-do-not-leak")
            .output()
            .expect("spawn canary child test");
        assert!(
            output.status.success(),
            "canary child test failed: stdout={} stderr={}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        return;
    }

    assert_eq!(
        std::env::var("AFDESK_PROBE_CANARY").as_deref(),
        Ok("secret-canary-do-not-leak")
    );
    assert_eq!(
        std::env::var("AFDESK_VAULT_KEY").as_deref(),
        Ok("vault-canary-do-not-leak")
    );

    let root = std::env::temp_dir().join(format!("af-ls2-r2-probe-{}", Uuid::new_v4()));
    let data = root.join("data");
    let fake_bin = root.join("bin");
    fs::create_dir_all(&data).expect("mkdir data");
    fs::create_dir_all(&fake_bin).expect("mkdir bin");
    let env_dump = root.join("probed-env.txt");
    let big_script = format!(
        "#!/bin/sh\n/usr/bin/env > '{}'\ni=0\nwhile [ \"$i\" -lt 1600 ]; do\n  echo \"0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef\"\n  echo \"err0123456789abcdef0123456789abcdef0123456789abcdef0123456789abc\" >&2\n  i=$((i + 1))\ndone\nexit 0\n",
        env_dump.display()
    );
    make_executable(&fake_bin.join("rust-analyzer"), &big_script);
    let path_override = OsString::from(fake_bin.as_os_str());
    let report = probe_server_host(&data, LspLanguage::Rust, Some(&path_override), None);
    assert!(report.installed, "{report:?}");
    assert_eq!(report.compatibility, CompatibilityState::Compatible);

    let dumped = fs::read_to_string(&env_dump).expect("read probed env dump");
    assert!(
        !dumped.contains("AFDESK_PROBE_CANARY"),
        "canary env leaked: {dumped}"
    );
    assert!(
        !dumped.contains("secret-canary-do-not-leak"),
        "canary value leaked: {dumped}"
    );
    assert!(
        !dumped.contains("AFDESK_VAULT_KEY"),
        "vault key env leaked: {dumped}"
    );
    assert!(
        !dumped.contains("vault-canary-do-not-leak"),
        "vault key value leaked: {dumped}"
    );

    let child_pid_file = root.join("orphan-child.pid");
    let hang_script = format!(
        "#!/bin/sh\n/bin/sleep 30 &\necho $! > '{}'\nwait\n",
        child_pid_file.display()
    );
    make_executable(&fake_bin.join("rust-analyzer"), &hang_script);
    let hang_report = probe_server_host(&data, LspLanguage::Rust, Some(&path_override), None);
    assert!(!hang_report.installed);
    assert_eq!(hang_report.compatibility, CompatibilityState::Incompatible);
    assert_eq!(
        hang_report.compatibility_reason.as_deref(),
        Some("binary_probe_timeout")
    );
    tokio::time::sleep(Duration::from_millis(350)).await;
    if let Ok(pid_txt) = fs::read_to_string(&child_pid_file)
        && let Ok(pid) = pid_txt.trim().parse::<u32>()
    {
        let alive = std::process::Command::new("/bin/kill")
            .args(["-0", &pid.to_string()])
            .status()
            .is_ok_and(|s| s.success());
        assert!(
            !alive,
            "timed-out probe descendant pid={pid} must be reaped"
        );
    }

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn ls2_r2_rediscover_operational_gates_zero_probes_and_non_blocking_status() {
    if let Ok(mode) = std::env::var("AFDESK_R2_ENV_BLOCK_MODE") {
        let root = std::env::temp_dir().join(format!("af-ls2-r2-env-{mode}-{}", Uuid::new_v4()));
        let data = root.join("data");
        let fake_bin = root.join("bin");
        fs::create_dir_all(&data).expect("mkdir data");
        fs::create_dir_all(&fake_bin).expect("mkdir bin");
        fs::write(
            data.join("settings.json"),
            serde_json::to_vec(&json!({ "lsp": { "enabled": true } })).expect("settings"),
        )
        .expect("write settings.json");
        let marker = root.join("probe-count.log");
        make_executable(
            &fake_bin.join("rust-analyzer"),
            &format!(
                "#!/bin/sh\necho hit >> '{}'\necho 'rust-analyzer 1.0'\n",
                marker.display()
            ),
        );
        let (_tx, rx) = watch::channel(false);
        let cfg = LspManagerConfig {
            path_override: Some(OsString::from(fake_bin.as_os_str())),
            ..Default::default()
        };
        let mgr = LspManager::start_with_options(
            data.clone(),
            format!("host-r2-{mode}"),
            cfg,
            Arc::new(SystemRssSampler),
            Arc::new(StrictOfflineRejectSource),
            rx,
            None,
        );
        let st = mgr.status().await;
        assert!(!st.enabled);
        let err = mgr
            .rediscover()
            .await
            .expect_err("must block under off env");
        assert_eq!(err.code, "lsp_disabled");
        assert!(!marker.exists(), "0 probes allowed under {mode}");
        mgr.shutdown().await;
        let _ = fs::remove_dir_all(&root);
        return;
    }

    for (mode, env_key) in [("b_off", "AFDESK_B_OFF"), ("lsp_off", "AFDESK_LSP_OFF")] {
        let exe = std::env::current_exe().expect("current exe");
        let out = std::process::Command::new(exe)
            .args([
                "--exact",
                "ls2_r2_rediscover_operational_gates_zero_probes_and_non_blocking_status",
                "--nocapture",
            ])
            .env("AFDESK_R2_ENV_BLOCK_MODE", mode)
            .env(env_key, "1")
            .output()
            .expect("spawn env-off child");
        assert!(
            out.status.success(),
            "env-off child {mode} failed: {}",
            String::from_utf8_lossy(&out.stderr)
        );
    }

    let root = std::env::temp_dir().join(format!("af-ls2-r2-gates-{}", Uuid::new_v4()));
    let data = root.join("data");
    let fake_bin = root.join("bin");
    fs::create_dir_all(&data).expect("mkdir data");
    fs::create_dir_all(&fake_bin).expect("mkdir bin");
    let marker = root.join("probe-count.log");
    make_executable(
        &fake_bin.join("rust-analyzer"),
        &format!(
            "#!/bin/sh\necho hit >> '{}'\n/bin/sleep 0.25\necho 'rust-analyzer 1.0'\n",
            marker.display()
        ),
    );
    let path_override = OsString::from(fake_bin.as_os_str());
    let db = open_test_db(&root);
    fs::write(
        data.join("settings.json"),
        serde_json::to_vec(&json!({ "lsp": { "enabled": true } })).expect("settings"),
    )
    .expect("write settings.json");

    let (_tx_pol, rx_pol) = watch::channel(false);
    let pol_cfg = LspManagerConfig {
        path_override: Some(path_override.clone()),
        memory_policy: MemoryEnforcementPolicy::RequireHardCap,
        enforcement_grade_override: Some(EnforcementGrade::MacOsBestEffortPgid),
        ..Default::default()
    };
    let pol_mgr = LspManager::start_with_options(
        data.clone(),
        "host-r2-policy".into(),
        pol_cfg,
        Arc::new(SystemRssSampler),
        Arc::new(StrictOfflineRejectSource),
        rx_pol,
        Some(Arc::clone(&db)),
    );
    assert!(!pol_mgr.status().await.enabled);
    let pol_err = pol_mgr
        .rediscover()
        .await
        .expect_err("policy disabled must reject rediscover");
    assert_eq!(pol_err.code, "lsp_policy_disabled");
    assert!(!marker.exists(), "0 probes under memory policy disable");
    pol_mgr.shutdown().await;

    let (_tx, rx) = watch::channel(false);
    let cfg = LspManagerConfig {
        path_override: Some(path_override),
        ..Default::default()
    };
    let mgr = LspManager::start_with_options(
        data.clone(),
        "host-r2-op".into(),
        cfg,
        Arc::new(SystemRssSampler),
        Arc::new(StrictOfflineRejectSource),
        rx,
        Some(Arc::clone(&db)),
    );

    let hold_resp = try_handle_lsp(
        &Method::POST,
        "/api/lsp/rediscover",
        &LspRouteContext {
            manager: &mgr,
            host_mode: HostMode::BootHold,
            ingress_mode: &af_desk_server::auth::IngressMode::Local,
            actor: "desktop_owner:local",
            body: &[],
            csp_host: None,
            skip_csp: true,
        },
    )
    .await
    .expect("boot hold matches");
    assert_eq!(hold_resp.status(), StatusCode::CONFLICT);
    assert!(!marker.exists(), "0 probes under BootHold");

    db.set_estop(true).expect("enable estop");
    assert!(!mgr.status().await.enabled);
    let estop_err = mgr
        .rediscover()
        .await
        .expect_err("estop must reject rediscover");
    assert_eq!(estop_err.code, "estop_active");
    assert!(!marker.exists(), "0 probes under E-STOP");
    db.set_estop(false).expect("clear estop");

    let mgr_clone = Arc::clone(&mgr);
    let rediscover_task = tokio::spawn(async move { mgr_clone.rediscover().await });
    tokio::time::sleep(Duration::from_millis(40)).await;
    let t0 = std::time::Instant::now();
    let _mid_status = mgr.status().await;
    assert!(
        t0.elapsed() < Duration::from_millis(120),
        "status() must not block on in-flight rediscover (elapsed={:?})",
        t0.elapsed()
    );
    let ok_status = rediscover_task
        .await
        .expect("join rediscover")
        .expect("operational rediscover succeeds");
    assert!(ok_status.enabled);
    assert!(
        marker.exists(),
        "positive operational rediscover must run probe"
    );
    mgr.shutdown().await;

    let fixture = Ls2ServerFixture::start().await;
    let (snap_st, snap) = fixture.owner_req(Method::GET, "/api/snapshot", None).await;
    assert_eq!(snap_st, StatusCode::OK);
    assert_eq!(
        snap["capabilities"]["items"]["lsp.manager"],
        json!({ "state": "unavailable", "reason": "disabled" })
    );
    for route_path in [
        "/api/lsp/query",
        "/api/lsp/rediscover",
        "/api/lsp/install/preview",
        "/api/lsp/install/approve",
        "/api/lsp/install/cancel",
    ] {
        let (st, body) = fixture
            .owner_req(Method::POST, route_path, Some(json!({})))
            .await;
        assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{route_path}: {body}");
        assert_eq!(body["error"]["code"], "capability_unavailable");
        assert_eq!(body["error"]["capability"], "lsp.manager");
        assert_eq!(body["error"]["reason"], "disabled");
    }
    let (status_st, _) = fixture
        .owner_req(Method::GET, "/api/lsp/status", None)
        .await;
    assert_eq!(status_st, StatusCode::OK);
    fixture.shutdown().await;

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn ls2_r2_broken_host_proxy_falls_back_to_managed_and_raii_drop_cleans_install() {
    let root = std::env::temp_dir().join(format!("af-ls2-r2-fallback-{}", Uuid::new_v4()));
    let data = root.join("data");
    let fake_bin = root.join("bin");
    fs::create_dir_all(&data).expect("mkdir data");
    fs::create_dir_all(&fake_bin).expect("mkdir bin");
    let db = open_test_db(&root);

    make_executable(
        &fake_bin.join("rust-analyzer"),
        "#!/bin/sh\necho \"error: Unknown binary 'rust-analyzer' in official toolchain\" >&2\nexit 1\n",
    );
    let path_override = OsString::from(fake_bin.as_os_str());

    let v1_bytes = b"#!/bin/sh\necho 'rust-analyzer 2026-01-01'\n".to_vec();
    let v1_sha = sha256_hex(&v1_bytes);
    let mut payloads = BTreeMap::new();
    payloads.insert("2026-01-01".to_string(), v1_bytes.clone());
    let source = Arc::new(PayloadArtifactSource {
        payloads,
        fetches: AtomicUsize::new(0),
    });
    let coord = LspInstallCoordinator::new(
        data.clone(),
        Some(Arc::clone(&db)),
        Some(path_override.clone()),
        source,
    );

    coord.rediscover_all().await;
    let broken_report = coord.discovery_report_for(LspLanguage::Rust, None);
    assert!(!broken_report.installed);
    assert_eq!(
        broken_report.compatibility,
        CompatibilityState::Incompatible
    );
    assert_eq!(
        coord.state_for(LspLanguage::Rust),
        InstallLifecycleState::NotInstalled
    );

    let binding = InstallBinding {
        owner: "desktop_owner:local".into(),
        host: "host-r2-fallback".into(),
        root: fs::canonicalize(&data).unwrap().display().to_string(),
        policy_generation: 1,
    };
    let intent_v1 = coord
        .preview_install(
            &binding,
            InstallPreviewInput {
                language: LspLanguage::Rust,
                version: "2026-01-01".into(),
                source: InstallSourceSpec {
                    official_provider: "rust-lang".into(),
                    https_url: "https://github.com/rust-lang/rust-analyzer/releases/download/2026-01-01/rust-analyzer".into(),
                    sha256: v1_sha,
                    size_bytes: v1_bytes.len() as u64,
                },
            },
        )
        .expect("preview v1");
    let res_v1 = coord
        .approve_and_install(
            &binding,
            InstallApprovalRequest {
                approval_id: intent_v1.approval_id,
                intent_hash: intent_v1.intent_hash,
                origin: ApprovalOrigin::Owner,
            },
        )
        .await
        .expect("install v1");
    assert_eq!(res_v1.state, InstallLifecycleState::Installed);

    let unpinned_dir = data
        .join("tools")
        .join("lsp")
        .join("rust-analyzer")
        .join("2099-01-01");
    make_executable(
        &unpinned_dir.join("rust-analyzer"),
        "#!/bin/sh\necho unpinned\n",
    );

    coord.rediscover_all().await;
    let fallback_report = coord.discovery_report_for(LspLanguage::Rust, None);
    assert!(fallback_report.installed, "{fallback_report:?}");
    assert_eq!(fallback_report.origin, Some(BinaryOrigin::ManagedToolDir));
    assert_eq!(
        fallback_report.compatibility,
        CompatibilityState::Compatible
    );
    assert_eq!(
        fallback_report.binary_path.as_deref(),
        Some(res_v1.installed_path.display().to_string().as_str())
    );
    assert_eq!(
        coord.state_for(LspLanguage::Rust),
        InstallLifecycleState::Installed
    );
    let launch_bin = coord
        .resolve_launch_binary(LspLanguage::Rust)
        .expect("resolve launch binary");
    assert_eq!(launch_bin.origin, BinaryOrigin::ManagedToolDir);
    assert_eq!(launch_bin.path, res_v1.installed_path);

    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let drop_source = Arc::new(GatedArtifactSource {
        payload: b"#!/bin/sh\necho dropped\n".to_vec(),
        fetches: Arc::new(AtomicUsize::new(0)),
        entered: Arc::clone(&entered),
        release: Arc::clone(&release),
    });
    let drop_coord = Arc::new(LspInstallCoordinator::new(
        data.clone(),
        Some(Arc::clone(&db)),
        Some(path_override),
        drop_source,
    ));
    let drop_intent = drop_coord
        .preview_install(
            &binding,
            InstallPreviewInput {
                language: LspLanguage::Rust,
                version: "2026-06-01".into(),
                source: InstallSourceSpec {
                    official_provider: "rust-lang".into(),
                    https_url: "https://github.com/rust-lang/rust-analyzer/releases/download/2026-06-01/rust-analyzer".into(),
                    sha256: sha256_hex(b"#!/bin/sh\necho dropped\n"),
                    size_bytes: 23,
                },
            },
        )
        .expect("preview dropped");
    let c_drop = Arc::clone(&drop_coord);
    let b_drop = binding.clone();
    let handle = tokio::spawn(async move {
        let _ = c_drop
            .approve_and_install(
                &b_drop,
                InstallApprovalRequest {
                    approval_id: drop_intent.approval_id,
                    intent_hash: drop_intent.intent_hash,
                    origin: ApprovalOrigin::Owner,
                },
            )
            .await;
    });
    entered.notified().await;
    handle.abort();
    let _ = handle.await;
    assert_eq!(
        drop_coord.state_for(LspLanguage::Rust),
        InstallLifecycleState::Installed
    );
    let retry_intent = drop_coord
        .preview_install(
            &binding,
            InstallPreviewInput {
                language: LspLanguage::Rust,
                version: "2026-07-01".into(),
                source: InstallSourceSpec {
                    official_provider: "rust-lang".into(),
                    https_url: "https://github.com/rust-lang/rust-analyzer/releases/download/2026-07-01/rust-analyzer".into(),
                    sha256: sha256_hex(b"#!/bin/sh\necho dropped\n"),
                    size_bytes: 23,
                },
            },
        )
        .expect("preview retry after abort");
    release.notify_one();
    let retry_res = drop_coord
        .approve_and_install(
            &binding,
            InstallApprovalRequest {
                approval_id: retry_intent.approval_id,
                intent_hash: retry_intent.intent_hash,
                origin: ApprovalOrigin::Owner,
            },
        )
        .await
        .expect("subsequent install succeeds after dropped future RAII cleanup");
    assert_eq!(retry_res.state, InstallLifecycleState::Installed);

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn ls2_typescript_7_without_tsserver_reports_incompatible_while_ts6_projects_work() {
    let root = std::env::temp_dir().join(format!("af-ls2-ts702-{}", Uuid::new_v4()));
    let data = root.join("data");
    let global_prefix = root.join("global-node");
    let global_bin = global_prefix.join("bin");
    let ts_lsp_pkg = global_prefix
        .join("lib")
        .join("node_modules")
        .join("typescript-language-server");
    let global_ts_pkg = global_prefix
        .join("lib")
        .join("node_modules")
        .join("typescript");
    fs::create_dir_all(&data).expect("mkdir data");
    fs::create_dir_all(&global_bin).expect("mkdir global bin");
    fs::create_dir_all(ts_lsp_pkg.join("lib")).expect("mkdir ts lsp lib");
    fs::create_dir_all(global_ts_pkg.join("lib")).expect("mkdir global ts lib");

    make_executable(&global_bin.join("node"), "#!/bin/sh\necho v24.14.1\n");
    fs::write(
        ts_lsp_pkg.join("package.json"),
        r#"{"name":"typescript-language-server","version":"6.0.2"}"#,
    )
    .expect("write ts lsp package.json");
    let cli_mjs = ts_lsp_pkg.join("lib").join("cli.mjs");
    make_executable(&cli_mjs, "#!/bin/sh\necho 6.0.2\n");
    #[cfg(unix)]
    std::os::unix::fs::symlink(&cli_mjs, global_bin.join("typescript-language-server"))
        .expect("symlink ts lsp");
    fs::write(
        global_ts_pkg.join("package.json"),
        r#"{"name":"typescript","version":"7.0.2"}"#,
    )
    .expect("write global ts 7.0.2 package.json");

    let ws_ts7 = root.join("ws-ts7");
    fs::create_dir_all(ws_ts7.join("node_modules/typescript/lib")).expect("mkdir ws7 ts");
    fs::create_dir_all(ws_ts7.join("src")).expect("mkdir ws7 src");
    fs::write(
        ws_ts7.join("node_modules/typescript/package.json"),
        r#"{"name":"typescript","version":"7.0.2"}"#,
    )
    .expect("write ws7 package.json");
    fs::write(ws_ts7.join("src/index.ts"), "export const x: number = 1;\n").expect("write ws7 ts");

    let ws_ts6 = root.join("ws-ts6");
    fs::create_dir_all(ws_ts6.join("node_modules/typescript/lib")).expect("mkdir ws6 ts");
    fs::create_dir_all(ws_ts6.join("src")).expect("mkdir ws6 src");
    fs::write(
        ws_ts6.join("node_modules/typescript/package.json"),
        r#"{"name":"typescript","version":"6.0.3"}"#,
    )
    .expect("write ws6 package.json");
    fs::write(
        ws_ts6.join("node_modules/typescript/lib/tsserver.js"),
        "module.exports = {};\n",
    )
    .expect("write ws6 tsserver.js");
    fs::write(ws_ts6.join("src/index.ts"), "export const y: number = 2;\n").expect("write ws6 ts");

    let path_override = OsString::from(global_bin.as_os_str());
    let host_report = probe_server_host(&data, LspLanguage::TypeScript, Some(&path_override), None);
    assert!(!host_report.installed);
    assert_eq!(host_report.compatibility, CompatibilityState::Incompatible);
    assert_eq!(
        host_report.compatibility_reason.as_deref(),
        Some("missing_tsserver:typescript_7.0.2")
    );
    assert_eq!(host_report.detected_version.as_deref(), Some("6.0.2"));
    assert!(host_report.runtime_available);
    assert!(
        host_report
            .manual_guide
            .recommended_command
            .contains("typescript@6.0.3")
    );

    let (_shutdown_tx, shutdown_rx) = watch::channel(false);
    let cfg = LspManagerConfig {
        path_override: Some(path_override.clone()),
        ..Default::default()
    };
    fs::write(
        data.join("settings.json"),
        serde_json::to_vec(&json!({ "lsp": { "enabled": true } })).expect("settings"),
    )
    .expect("write settings.json");
    let manager = LspManager::start_with_options(
        data.clone(),
        "host-ls2-ts702".into(),
        cfg,
        Arc::new(SystemRssSampler),
        Arc::new(StrictOfflineRejectSource),
        shutdown_rx,
        None,
    );

    let ctx_empty = LspRouteContext {
        manager: &manager,
        host_mode: HostMode::Normal,
        ingress_mode: &af_desk_server::auth::IngressMode::Local,
        actor: "desktop_owner:local",
        body: &[],
        csp_host: None,
        skip_csp: true,
    };

    let ws7_query = format!(
        "worktreeRoot={}",
        url::form_urlencoded::byte_serialize(ws_ts7.to_string_lossy().as_bytes())
            .collect::<String>()
    );
    let ws6_query = format!(
        "worktreeRoot={}",
        url::form_urlencoded::byte_serialize(ws_ts6.to_string_lossy().as_bytes())
            .collect::<String>()
    );

    let resp_ts7 = try_handle_lsp_with_query(
        &Method::GET,
        "/api/lsp/status",
        Some(&ws7_query),
        &ctx_empty,
    )
    .await
    .expect("status ws7");
    assert_eq!(resp_ts7.status(), StatusCode::OK);
    let body_ts7: Value =
        serde_json::from_slice(&resp_ts7.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let ts_entry_7 = body_ts7["servers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["language"] == "type_script")
        .unwrap();
    assert_eq!(ts_entry_7["installed"], false);
    assert_eq!(ts_entry_7["compatibility"], "incompatible");
    assert_eq!(
        ts_entry_7["compatibilityReason"],
        "missing_tsserver:typescript_7.0.2"
    );
    assert!(
        ts_entry_7["manualGuide"]["recommendedCommand"]
            .as_str()
            .unwrap()
            .contains("typescript@6.0.3")
    );

    let rediscover_ts7 = try_handle_lsp_with_query(
        &Method::POST,
        "/api/lsp/rediscover",
        Some(&ws7_query),
        &ctx_empty,
    )
    .await
    .expect("rediscover ws7");
    assert_eq!(rediscover_ts7.status(), StatusCode::OK);
    let rediscover_body_7: Value = serde_json::from_slice(
        &rediscover_ts7
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes(),
    )
    .unwrap();
    let ts_rediscover_7 = rediscover_body_7["servers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["language"] == "type_script")
        .unwrap();
    assert_eq!(ts_rediscover_7["installed"], false);
    assert_eq!(ts_rediscover_7["compatibility"], "incompatible");
    assert_eq!(
        ts_rediscover_7["compatibilityReason"],
        "missing_tsserver:typescript_7.0.2"
    );

    let query_payload = serde_json::to_vec(&json!({
        "language": "type_script",
        "worktreeRoot": ws_ts7.display().to_string(),
        "operation": "diagnostics",
        "path": "src/index.ts",
    }))
    .unwrap();
    let ctx_query = LspRouteContext {
        manager: &manager,
        host_mode: HostMode::Normal,
        ingress_mode: &af_desk_server::auth::IngressMode::Local,
        actor: "desktop_owner:local",
        body: &query_payload,
        csp_host: None,
        skip_csp: true,
    };
    let query_resp = try_handle_lsp_with_query(&Method::POST, "/api/lsp/query", None, &ctx_query)
        .await
        .expect("query ws7");
    assert_eq!(query_resp.status(), StatusCode::SERVICE_UNAVAILABLE);
    let query_body: Value =
        serde_json::from_slice(&query_resp.into_body().collect().await.unwrap().to_bytes())
            .unwrap();
    assert_eq!(query_body["error"]["code"], "lsp_incompatible");
    assert_eq!(query_body["error"]["fallback"], "Read/Grep/Glob");
    let err_msg = query_body["error"]["message"].as_str().unwrap();
    assert!(err_msg.contains("7.0.2"));
    assert!(err_msg.contains("tsserver.js"));
    assert!(err_msg.contains("typescript@6.0.3"));

    let resp_ts6 = try_handle_lsp_with_query(
        &Method::GET,
        "/api/lsp/status",
        Some(&ws6_query),
        &ctx_empty,
    )
    .await
    .expect("status ws6");
    assert_eq!(resp_ts6.status(), StatusCode::OK);
    let body_ts6: Value =
        serde_json::from_slice(&resp_ts6.into_body().collect().await.unwrap().to_bytes()).unwrap();
    let ts_entry_6 = body_ts6["servers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["language"] == "type_script")
        .unwrap();
    assert_eq!(ts_entry_6["installed"], true);
    assert_eq!(ts_entry_6["compatibility"], "compatible");
    assert!(ts_entry_6["compatibilityReason"].is_null());

    let resolved_ts6 = manager
        .installs()
        .resolve_launch_binary_for_worktree(LspLanguage::TypeScript, &ws_ts6)
        .expect("ts6 launch binary resolves");
    assert!(resolved_ts6.is_some());

    fs::write(
        global_ts_pkg.join("package.json"),
        r#"{"name":"typescript","version":"6.0.3"}"#,
    )
    .expect("upgrade global ts to 6.0.3");
    fs::write(
        global_ts_pkg.join("lib").join("tsserver.js"),
        "module.exports = {};\n",
    )
    .expect("write global tsserver.js");
    let rediscover_isolated = try_handle_lsp_with_query(
        &Method::POST,
        "/api/lsp/rediscover",
        Some(&ws7_query),
        &ctx_empty,
    )
    .await
    .expect("rediscover after ts6 bundled install");
    let rediscover_iso_body: Value = serde_json::from_slice(
        &rediscover_isolated
            .into_body()
            .collect()
            .await
            .unwrap()
            .to_bytes(),
    )
    .unwrap();
    let ts_iso = rediscover_iso_body["servers"]
        .as_array()
        .unwrap()
        .iter()
        .find(|s| s["language"] == "type_script")
        .unwrap();
    assert_eq!(ts_iso["installed"], true);
    assert_eq!(ts_iso["compatibility"], "compatible");

    manager.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn ls2_typescript_broken_host_falls_back_to_managed_and_rejects_invalid_worktree_query() {
    let root = std::env::temp_dir().join(format!("af-ls2-ts-fallback-{}", Uuid::new_v4()));
    let data = root.join("data");
    let host_bin = root.join("host-bin");
    let managed_ver_dir = data
        .join("tools")
        .join("lsp")
        .join("typescript-language-server")
        .join("6.0.2");
    let ws = root.join("ws");
    fs::create_dir_all(&host_bin).expect("mkdir host-bin");
    fs::create_dir_all(&managed_ver_dir).expect("mkdir managed");
    fs::create_dir_all(&ws).expect("mkdir ws");

    make_executable(&host_bin.join("node"), "#!/bin/sh\necho v24.14.1\n");
    make_executable(
        &host_bin.join("typescript-language-server"),
        "#!/bin/sh\necho 'broken host shim' >&2\nexit 1\n",
    );
    let managed_bin = managed_ver_dir.join("typescript-language-server");
    let managed_body = "#!/bin/sh\necho 6.0.2\n";
    make_executable(&managed_bin, managed_body);
    fs::write(
        managed_ver_dir.join("typescript-language-server.sha256"),
        format!("{}\n", sha256_hex(managed_body.as_bytes())),
    )
    .expect("write managed sha256 pin");

    let db = open_test_db(&root);
    let (_tx, rx) = watch::channel(false);
    let cfg = LspManagerConfig {
        path_override: Some(OsString::from(host_bin.as_os_str())),
        ..Default::default()
    };
    let manager = LspManager::start_with_options(
        data.clone(),
        "host-ts-fallback".into(),
        cfg,
        Arc::new(SystemRssSampler),
        Arc::new(StrictOfflineRejectSource),
        rx,
        Some(Arc::clone(&db)),
    );

    let uncached = manager
        .installs()
        .resolve_launch_binary_for_worktree(LspLanguage::TypeScript, &ws)
        .expect("uncached broken host should fall back to managed")
        .expect("managed binary must be selected");
    assert_eq!(uncached.origin, BinaryOrigin::ManagedToolDir);
    assert_eq!(uncached.path, managed_bin);

    manager.installs().rediscover_all().await;
    let report =
        manager
            .installs()
            .discovery_report_for_worktree(LspLanguage::TypeScript, None, Some(&ws));
    assert!(report.installed);
    assert_eq!(report.origin, Some(BinaryOrigin::ManagedToolDir));
    assert_eq!(report.compatibility, CompatibilityState::Compatible);

    let cached = manager
        .installs()
        .resolve_launch_binary_for_worktree(LspLanguage::TypeScript, &ws)
        .expect("cached managed fallback should resolve")
        .expect("managed binary must remain selected");
    assert_eq!(cached.origin, BinaryOrigin::ManagedToolDir);
    assert_eq!(cached.path, managed_bin);

    let ctx_empty = LspRouteContext {
        manager: &manager,
        host_mode: HostMode::Normal,
        ingress_mode: &af_desk_server::auth::IngressMode::Local,
        actor: "desktop_owner:local",
        body: &[],
        csp_host: None,
        skip_csp: true,
    };
    let invalid_status = try_handle_lsp_with_query(
        &Method::GET,
        "/api/lsp/status",
        Some("worktreeRoot=relative/invalid/path"),
        &ctx_empty,
    )
    .await
    .expect("invalid status worktreeRoot");
    assert_eq!(invalid_status.status(), StatusCode::BAD_REQUEST);

    let invalid_rediscover = try_handle_lsp_with_query(
        &Method::POST,
        "/api/lsp/rediscover",
        Some("worktreeRoot=relative/invalid/path"),
        &ctx_empty,
    )
    .await
    .expect("invalid rediscover worktreeRoot");
    assert_eq!(invalid_rediscover.status(), StatusCode::BAD_REQUEST);

    manager.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn ls2_typescript_package_json_bounds_sanitization_and_real_query_execution() {
    let root = std::env::temp_dir().join(format!("af-ls2-ts-bounds-{}", Uuid::new_v4()));
    let ws_oversize = root.join("ws-oversize");
    let oversize_ts = ws_oversize.join("node_modules").join("typescript");
    fs::create_dir_all(oversize_ts.join("lib")).expect("mkdir oversize");
    let big_pad = "x".repeat(70 * 1024);
    fs::write(
        oversize_ts.join("package.json"),
        format!(r#"{{"name":"typescript","version":"7.0.2","pad":"{big_pad}"}}"#),
    )
    .expect("write oversized package.json");
    assert_eq!(
        probe_workspace_typescript_tsserver(&ws_oversize),
        TsServerProbe::Missing {
            detected_ts_version: None
        }
    );

    let ws_newline = root.join("ws-newline");
    let newline_ts = ws_newline.join("node_modules").join("typescript");
    fs::create_dir_all(newline_ts.join("lib")).expect("mkdir newline");
    fs::write(
        newline_ts.join("package.json"),
        r#"{"name":"typescript","version":"7.0.2\nINJECTED_LINE"}"#,
    )
    .expect("write newline version");
    assert_eq!(
        probe_workspace_typescript_tsserver(&ws_newline),
        TsServerProbe::Missing {
            detected_ts_version: Some("7.0.2".to_string())
        }
    );

    let ws_traversal = root.join("ws-traversal");
    let traversal_ts = ws_traversal.join("node_modules").join("typescript");
    fs::create_dir_all(traversal_ts.join("lib")).expect("mkdir traversal");
    fs::write(
        traversal_ts.join("package.json"),
        r#"{"name":"typescript","version":"../../etc/passwd"}"#,
    )
    .expect("write traversal version");
    assert_eq!(
        probe_workspace_typescript_tsserver(&ws_traversal),
        TsServerProbe::Missing {
            detected_ts_version: None
        }
    );
    let err_traversal = typescript_incompatible_error(Some("../../etc/passwd"));
    assert!(!err_traversal.message.contains("etc/passwd"));

    let ws_long = root.join("ws-long");
    let long_ts = ws_long.join("node_modules").join("typescript");
    fs::create_dir_all(long_ts.join("lib")).expect("mkdir long");
    let long_ver = "9".repeat(60);
    fs::write(
        long_ts.join("package.json"),
        format!(r#"{{"name":"typescript","version":"{long_ver}"}}"#),
    )
    .expect("write long version");
    assert_eq!(
        probe_workspace_typescript_tsserver(&ws_long),
        TsServerProbe::Missing {
            detected_ts_version: Some("9".repeat(32))
        }
    );

    let data = root.join("data");
    let global_prefix = root.join("global-node");
    let global_bin = global_prefix.join("bin");
    let global_ts_lsp_pkg = global_prefix
        .join("lib")
        .join("node_modules")
        .join("typescript-language-server");
    let global_ts_pkg = global_prefix
        .join("lib")
        .join("node_modules")
        .join("typescript");
    fs::create_dir_all(&data).expect("mkdir data");
    fs::create_dir_all(&global_bin).expect("mkdir global bin");
    fs::create_dir_all(global_ts_lsp_pkg.join("lib")).expect("mkdir ts-lsp");
    fs::create_dir_all(global_ts_pkg.join("lib")).expect("mkdir global ts");
    make_executable(&global_bin.join("node"), "#!/bin/sh\necho v24.14.1\n");
    fs::write(
        global_ts_lsp_pkg.join("package.json"),
        r#"{"name":"typescript-language-server","version":"6.0.2"}"#,
    )
    .expect("write ts-lsp pkg");
    fs::write(
        global_ts_pkg.join("package.json"),
        r#"{"name":"typescript","version":"7.0.2"}"#,
    )
    .expect("write global ts 7.0.2 pkg");

    let cli_path = global_ts_lsp_pkg.join("lib").join("cli.mjs");
    make_executable(
        &cli_path,
        r#"#!/usr/bin/env python3
import json, sys
if "--version" in sys.argv:
    print("6.0.2")
    sys.exit(0)
buf = b""
def send(msg):
    body = json.dumps(msg).encode("utf-8")
    sys.stdout.buffer.write(f"Content-Length: {len(body)}\r\n\r\n".encode("ascii") + body)
    sys.stdout.buffer.flush()
while True:
    chunk = sys.stdin.buffer.read(1)
    if not chunk:
        break
    buf += chunk
    if buf.endswith(b"\r\n\r\n"):
        length = 0
        for line in buf.decode("ascii", "ignore").split("\r\n"):
            if line.lower().startswith("content-length:"):
                length = int(line.split(":", 1)[1].strip())
        body = sys.stdin.buffer.read(length)
        buf = b""
        msg = json.loads(body.decode("utf-8"))
        method = msg.get("method")
        req_id = msg.get("id")
        if method == "initialize":
            send({"jsonrpc": "2.0", "id": req_id, "result": {"capabilities": {"diagnosticProvider": {"interFileDependencies": False, "workspaceDiagnostics": False}}}})
        elif method == "textDocument/diagnostic":
            send({"jsonrpc": "2.0", "id": req_id, "result": {"kind": "full", "items": []}})
        elif method == "shutdown":
            send({"jsonrpc": "2.0", "id": req_id, "result": None})
        elif method == "exit":
            break
"#,
    );
    #[cfg(unix)]
    std::os::unix::fs::symlink(&cli_path, global_bin.join("typescript-language-server"))
        .expect("symlink ts-lsp");

    let ws_ts6 = root.join("ws-ts6-query");
    fs::create_dir_all(ws_ts6.join("src")).expect("mkdir ws6 src");
    fs::create_dir_all(ws_ts6.join("node_modules/typescript/lib")).expect("mkdir ws6 ts");
    fs::write(
        ws_ts6.join("src/index.ts"),
        "export const ok: number = 1;\n",
    )
    .expect("write ts");
    fs::write(
        ws_ts6.join("node_modules/typescript/package.json"),
        r#"{"name":"typescript","version":"6.0.3"}"#,
    )
    .expect("write ws6 pkg");
    fs::write(
        ws_ts6.join("node_modules/typescript/lib/tsserver.js"),
        "module.exports = {};\n",
    )
    .expect("write ws6 tsserver.js");

    let db = open_test_db(&root);
    let (_tx, rx) = watch::channel(false);
    let cfg = LspManagerConfig {
        path_override: Some(OsString::from(global_bin.as_os_str())),
        ..Default::default()
    };
    fs::write(
        data.join("settings.json"),
        serde_json::to_vec(&json!({ "lsp": { "enabled": true } })).expect("settings"),
    )
    .expect("write settings.json");
    let manager = LspManager::start_with_options(
        data.clone(),
        "host-ts6-query".into(),
        cfg,
        Arc::new(SystemRssSampler),
        Arc::new(StrictOfflineRejectSource),
        rx,
        Some(Arc::clone(&db)),
    );

    let ws6_canon = fs::canonicalize(&ws_ts6).expect("canon ws6");
    let query_payload = serde_json::to_vec(&json!({
        "language": "type_script",
        "worktreeRoot": ws6_canon.display().to_string(),
        "operation": "diagnostics",
        "path": "src/index.ts",
    }))
    .unwrap();
    let ctx_query = LspRouteContext {
        manager: &manager,
        host_mode: HostMode::Normal,
        ingress_mode: &af_desk_server::auth::IngressMode::Local,
        actor: "desktop_owner:local",
        body: &query_payload,
        csp_host: None,
        skip_csp: true,
    };
    let query_resp = try_handle_lsp_with_query(&Method::POST, "/api/lsp/query", None, &ctx_query)
        .await
        .expect("ts6 query response");
    assert_eq!(query_resp.status(), StatusCode::OK);
    let query_body: Value =
        serde_json::from_slice(&query_resp.into_body().collect().await.unwrap().to_bytes())
            .unwrap();
    assert_eq!(query_body["diagnostics"], json!([]));
    manager.shutdown().await;

    let fail_bin = root.join("fail-bin");
    fs::create_dir_all(&fail_bin).expect("mkdir fail-bin");
    make_executable(&fail_bin.join("node"), "#!/bin/sh\necho v24.14.1\n");
    make_executable(
        &fail_bin.join("typescript-language-server"),
        r#"#!/usr/bin/env python3
import json, sys
if "--version" in sys.argv:
    print("6.0.2")
    sys.exit(0)
buf = b""
while True:
    chunk = sys.stdin.buffer.read(1)
    if not chunk:
        break
    buf += chunk
    if buf.endswith(b"\r\n\r\n"):
        length = 0
        for line in buf.decode("ascii", "ignore").split("\r\n"):
            if line.lower().startswith("content-length:"):
                length = int(line.split(":", 1)[1].strip())
        body = sys.stdin.buffer.read(length)
        msg = json.loads(body.decode("utf-8"))
        resp = json.dumps({
            "jsonrpc": "2.0",
            "id": msg.get("id"),
            "error": {"code": -32603, "message": "Request initialize failed with message: Could not find a valid TypeScript installation."}
        }).encode("utf-8")
        sys.stdout.buffer.write(f"Content-Length: {len(resp)}\r\n\r\n".encode("ascii") + resp)
        sys.stdout.buffer.flush()
        break
"#,
    );
    let ws_hs = root.join("ws-handshake-fallback");
    fs::create_dir_all(ws_hs.join("src")).expect("mkdir ws_hs");
    fs::create_dir_all(ws_hs.join("node_modules/typescript/lib")).expect("mkdir ws_hs ts");
    fs::write(ws_hs.join("src/index.ts"), "export const x = 1;\n").expect("write ws_hs ts");
    fs::write(
        ws_hs.join("node_modules/typescript/package.json"),
        r#"{"name":"typescript","version":"7.0.2"}"#,
    )
    .expect("write ws_hs pkg");

    let (_tx2, rx2) = watch::channel(false);
    let fail_mgr = LspManager::start_with_options(
        data,
        "host-ts-handshake".into(),
        LspManagerConfig {
            path_override: Some(OsString::from(fail_bin.as_os_str())),
            ..Default::default()
        },
        Arc::new(SystemRssSampler),
        Arc::new(StrictOfflineRejectSource),
        rx2,
        Some(db),
    );
    let ws_hs_canon = fs::canonicalize(&ws_hs).expect("canon ws_hs");
    let hs_payload = serde_json::to_vec(&json!({
        "language": "type_script",
        "worktreeRoot": ws_hs_canon.display().to_string(),
        "operation": "diagnostics",
        "path": "src/index.ts",
    }))
    .unwrap();
    let hs_resp = try_handle_lsp_with_query(
        &Method::POST,
        "/api/lsp/query",
        None,
        &LspRouteContext {
            manager: &fail_mgr,
            host_mode: HostMode::Normal,
            ingress_mode: &af_desk_server::auth::IngressMode::Local,
            actor: "desktop_owner:local",
            body: &hs_payload,
            csp_host: None,
            skip_csp: true,
        },
    )
    .await
    .expect("handshake fallback response");
    assert_eq!(hs_resp.status(), StatusCode::SERVICE_UNAVAILABLE);
    let hs_body: Value =
        serde_json::from_slice(&hs_resp.into_body().collect().await.unwrap().to_bytes()).unwrap();
    assert_eq!(hs_body["error"]["code"], "lsp_incompatible");
    assert!(
        hs_body["error"]["message"]
            .as_str()
            .unwrap()
            .contains("typescript@6.0.3")
    );
    fail_mgr.shutdown().await;

    let _ = fs::remove_dir_all(&root);
}
