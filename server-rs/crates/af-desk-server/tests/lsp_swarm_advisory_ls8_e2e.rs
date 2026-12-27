#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use af_desk_db::DeskDb;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::lsp_manager::install::{LspLanguage, StrictOfflineRejectSource};
use af_desk_server::lsp_manager::process::SystemRssSampler;
use af_desk_server::lsp_manager::routes::{LspRouteContext, try_handle_lsp};
use af_desk_server::lsp_manager::swarm_advisory::{
    AnalysisCompleteness, SWARM_ADVISORY_SCHEMA, SwarmAdvisoryRequest, SwarmPairAdvisoryKind,
    SwarmTaskSnapshotInput, UNSHIP_TRIGGER, evaluate_swarm_advisory,
};
use af_desk_server::lsp_manager::{BinarySpec, LspManager, LspManagerConfig};
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio::sync::watch;
use uuid::Uuid;

const TOKEN: &str = "lsp-ls8-swarm-advisory-token-0123456789";
const REQ_TIMEOUT: Duration = Duration::from_secs(10);

const FAKE_SWARM_LSP_JS: &str = r#"
const path = require("path");
let buf = Buffer.alloc(0);
let rootUri = "";
const openDocs = new Map();

function send(obj) {
  const raw = Buffer.from(JSON.stringify(obj), "utf8");
  process.stdout.write(`Content-Length: ${raw.length}\r\n\r\n`);
  process.stdout.write(raw);
}

function uriForRel(rel) {
  const base = rootUri.endsWith("/") ? rootUri.slice(0, -1) : rootUri;
  return `${base}/${rel}`;
}

function parseFnSymbols(text) {
  const syms = [];
  const lines = String(text || "").split("\n");
  for (let i = 0; i < lines.length; i++) {
    const m = /pub\s+fn\s+([A-Za-z0-9_]+)/.exec(lines[i]);
    if (m) {
      const col = lines[i].indexOf(m[1]);
      syms.push({
        name: m[1],
        kind: 12,
        range: {
          start: { line: i, character: 0 },
          end: { line: i, character: lines[i].length }
        },
        selectionRange: {
          start: { line: i, character: col },
          end: { line: i, character: col + m[1].length }
        }
      });
    }
  }
  return syms;
}

function handle(msg) {
  const { id, method, params = {} } = msg;
  if (method === "initialize") {
    rootUri = params.rootUri || "";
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
    const td = params.textDocument || {};
    if (td.uri) openDocs.set(td.uri, td.text || "");
  } else if (method === "textDocument/didChange") {
    const td = params.textDocument || {};
    const changes = params.contentChanges || [];
    if (td.uri && changes.length > 0) {
      openDocs.set(td.uri, changes[changes.length - 1].text || "");
    }
  } else if (method === "textDocument/documentSymbol") {
    const uri = (params.textDocument && params.textDocument.uri) || "";
    const text = openDocs.get(uri) || "";
    const syms = parseFnSymbols(text);
    send({ jsonrpc: "2.0", id, result: syms });
  } else if (method === "textDocument/references") {
    const uri = (params.textDocument && params.textDocument.uri) || "";
    const pos = params.position || { line: 0, character: 0 };
    const text = openDocs.get(uri) || "";
    const lineText = (String(text).split("\n")[pos.line]) || "";
    let result = [
      {
        uri,
        range: {
          start: { line: pos.line, character: pos.character },
          end: { line: pos.line, character: pos.character + 10 }
        }
      }
    ];
    if (uri.endsWith("/src/shared.rs") && lineText.includes("pub fn shared_api(")) {
      result.push({
        uri: uriForRel("src/consumer.rs"),
        range: {
          start: { line: 1, character: 4 },
          end: { line: 1, character: 14 }
        }
      });
    }
    send({ jsonrpc: "2.0", id, result });
  } else if (method === "shutdown") {
    send({ jsonrpc: "2.0", id, result: null });
  } else if (method === "exit") {
    process.exit(0);
  } else if (id !== undefined) {
    send({ jsonrpc: "2.0", id, result: null });
  }
}

process.stdin.on("data", (chunk) => {
  buf = Buffer.concat([buf, chunk]);
  while (true) {
    const headerEnd = buf.indexOf("\r\n\r\n");
    if (headerEnd === -1) break;
    const headerStr = buf.slice(0, headerEnd).toString("utf8");
    const match = /Content-Length:\s*(\d+)/i.exec(headerStr);
    if (!match) break;
    const len = parseInt(match[1], 10);
    const bodyStart = headerEnd + 4;
    if (buf.length < bodyStart + len) break;
    const bodyRaw = buf.slice(bodyStart, bodyStart + len).toString("utf8");
    buf = buf.slice(bodyStart + len);
    handle(JSON.parse(bodyRaw));
  }
});
"#;

fn run_git(dir: &Path, args: &[&str]) -> String {
    let out = af_desk_server::git_env::git_std_command()
        .arg("-C")
        .arg(dir)
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_AUTHOR_NAME", "af-test")
        .env("GIT_AUTHOR_EMAIL", "af-test@example.com")
        .env("GIT_COMMITTER_NAME", "af-test")
        .env("GIT_COMMITTER_EMAIL", "af-test@example.com")
        .args(args)
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {:?} failed in {}: {}",
        args,
        dir.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn init_base_repo(repo: &Path) -> String {
    fs::create_dir_all(repo.join("src")).expect("mkdir src");
    run_git(repo, &["init", "-b", "main"]);
    fs::write(
        repo.join("src/shared.rs"),
        "pub fn shared_api() -> i32 {\n    1\n}\n",
    )
    .expect("write shared.rs");
    fs::write(
        repo.join("src/consumer.rs"),
        "pub fn consume_shared() -> i32 {\n    shared_api()\n}\n",
    )
    .expect("write consumer.rs");
    fs::write(
        repo.join("src/alpha.rs"),
        "pub fn alpha_only() -> i32 {\n    10\n}\n",
    )
    .expect("write alpha.rs");
    fs::write(
        repo.join("src/beta.rs"),
        "pub fn beta_only() -> i32 {\n    20\n}\n",
    )
    .expect("write beta.rs");
    fs::write(
        repo.join("src/common.rs"),
        "pub fn common_fn() -> i32 {\n    0\n}\n",
    )
    .expect("write common.rs");
    run_git(repo, &["add", "."]);
    run_git(repo, &["commit", "-m", "base"]);
    run_git(repo, &["rev-parse", "HEAD"])
}

fn add_worktree(repo: &Path, dest: &Path, branch: &str, oid: &str) {
    run_git(
        repo,
        &[
            "worktree",
            "add",
            "-b",
            branch,
            dest.to_str().expect("wt str"),
            oid,
        ],
    );
}

fn open_test_db(root: &Path) -> Arc<DeskDb> {
    let db = DeskDb::open(
        &root.join("desk.sqlite"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db");
    Arc::new(db)
}

fn build_manager_with_fake_lsp(
    root: &Path,
    db: Option<Arc<DeskDb>>,
    with_rust_lsp: bool,
) -> (Arc<LspManager>, watch::Sender<bool>) {
    let data = root.join("data");
    fs::create_dir_all(&data).expect("mkdir data");
    fs::write(
        data.join("settings.json"),
        serde_json::to_vec(&json!({ "lsp": { "enabled": true } })).expect("settings"),
    )
    .expect("write settings.json");
    let mut cfg = LspManagerConfig {
        path_override: Some(OsString::new()),
        ..Default::default()
    };
    if with_rust_lsp {
        let script = root.join("fake-swarm-lsp.js");
        fs::write(&script, FAKE_SWARM_LSP_JS).expect("write fake lsp");
        let mut overrides = BTreeMap::new();
        overrides.insert(
            LspLanguage::Rust,
            BinarySpec {
                binary: PathBuf::from("node"),
                args: vec![script.display().to_string()],
            },
        );
        cfg.binary_overrides = overrides;
    }
    let (tx, rx) = watch::channel(false);
    let mgr = LspManager::start_with_options(
        data,
        "host-ls8-test".into(),
        cfg,
        Arc::new(SystemRssSampler),
        Arc::new(StrictOfflineRejectSource),
        rx,
        db,
    );
    (mgr, tx)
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

struct Ls8ServerFixture {
    srv: Option<RunningServer>,
    root: PathBuf,
}

impl Ls8ServerFixture {
    async fn start() -> Self {
        let root = std::env::temp_dir().join(format!("af-ls8-e2e-{}", Uuid::new_v4()));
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
            data_dir: Some(data),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
            version: "lsp-ls8-test".into(),
            instance_id: format!("inst-ls8-{}", Uuid::new_v4()),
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

#[tokio::test]
async fn ls8_shared_symbol_ref_and_unrelated_edit_on_real_git_worktrees() {
    assert!(!UNSHIP_TRIGGER.is_empty());
    let root = std::env::temp_dir().join(format!("af-ls8-sym-{}", Uuid::new_v4()));
    let repo = root.join("repo");
    let wt_a = root.join("wt-a");
    let wt_b = root.join("wt-b");
    let wt_c = root.join("wt-c");
    let wt_d = root.join("wt-d");
    let base_oid = init_base_repo(&repo);
    add_worktree(&repo, &wt_a, "slice-a", &base_oid);
    add_worktree(&repo, &wt_b, "slice-b", &base_oid);
    add_worktree(&repo, &wt_c, "slice-c", &base_oid);
    add_worktree(&repo, &wt_d, "slice-d", &base_oid);

    fs::write(
        wt_a.join("src/shared.rs"),
        "pub fn shared_api() -> i32 {\n    2\n}\n",
    )
    .expect("edit shared.rs");
    fs::write(
        wt_b.join("src/consumer.rs"),
        "pub fn consume_shared() -> i32 {\n    shared_api() + 1\n}\n",
    )
    .expect("edit consumer.rs");
    fs::write(
        wt_c.join("src/alpha.rs"),
        "pub fn alpha_only() -> i32 {\n    11\n}\n",
    )
    .expect("edit alpha.rs");
    fs::write(
        wt_d.join("src/beta.rs"),
        "pub fn beta_only() -> i32 {\n    21\n}\n",
    )
    .expect("edit beta.rs");

    let db = open_test_db(&root);
    let (mgr, _tx) = build_manager_with_fake_lsp(&root, Some(db), true);

    let sym_advisory = evaluate_swarm_advisory(
        &mgr,
        SwarmAdvisoryRequest {
            expected_base_oid: Some(base_oid.clone()),
            tasks: vec![
                SwarmTaskSnapshotInput {
                    task_id: "task-a".into(),
                    language: Some(LspLanguage::Rust),
                    worktree_root: wt_a.display().to_string(),
                    base_oid: base_oid.clone(),
                    expected_head_oid: Some(base_oid.clone()),
                    declared_scopes: vec!["src/shared.rs".into()],
                    modified_paths: vec![],
                },
                SwarmTaskSnapshotInput {
                    task_id: "task-b".into(),
                    language: Some(LspLanguage::Rust),
                    worktree_root: wt_b.display().to_string(),
                    base_oid: base_oid.clone(),
                    expected_head_oid: Some(base_oid.clone()),
                    declared_scopes: vec!["src/consumer.rs".into()],
                    modified_paths: vec![],
                },
            ],
            timeout_ms: Some(5_000),
        },
    )
    .await
    .expect("evaluate shared symbol ref");

    assert_eq!(sym_advisory.schema, SWARM_ADVISORY_SCHEMA);
    assert!(sym_advisory.advisory_only);
    assert!(!sym_advisory.mutates_ledger);
    assert!(!sym_advisory.auto_merge);
    assert!(!sym_advisory.af_worker_attached);
    assert_eq!(sym_advisory.base_oid.as_deref(), Some(base_oid.as_str()));
    assert!(!sym_advisory.recheck_required);
    assert_eq!(sym_advisory.completeness, AnalysisCompleteness::Complete);
    assert!(sym_advisory.partial_reasons.is_empty());
    assert_eq!(sym_advisory.pairs.len(), 1);
    let pair = &sym_advisory.pairs[0];
    assert_eq!(pair.kind, SwarmPairAdvisoryKind::SharedSymbolRef);
    assert_eq!(pair.shared_symbols.len(), 1);
    assert_eq!(pair.shared_symbols[0].symbol_name, "shared_api");
    assert_eq!(pair.shared_symbols[0].defined_in_task, "task-a");
    assert_eq!(pair.shared_symbols[0].defined_path, "src/shared.rs");
    assert_eq!(pair.shared_symbols[0].referenced_in_task, "task-b");
    assert_eq!(pair.shared_symbols[0].referenced_path, "src/consumer.rs");
    assert_eq!(pair.shared_symbols[0].line, 1);

    let unrelated = evaluate_swarm_advisory(
        &mgr,
        SwarmAdvisoryRequest {
            expected_base_oid: Some(base_oid.clone()),
            tasks: vec![
                SwarmTaskSnapshotInput {
                    task_id: "task-c".into(),
                    language: Some(LspLanguage::Rust),
                    worktree_root: wt_c.display().to_string(),
                    base_oid: base_oid.clone(),
                    expected_head_oid: Some(base_oid.clone()),
                    declared_scopes: vec!["src/alpha.rs".into()],
                    modified_paths: vec![],
                },
                SwarmTaskSnapshotInput {
                    task_id: "task-d".into(),
                    language: Some(LspLanguage::Rust),
                    worktree_root: wt_d.display().to_string(),
                    base_oid: base_oid.clone(),
                    expected_head_oid: Some(base_oid.clone()),
                    declared_scopes: vec!["src/beta.rs".into()],
                    modified_paths: vec![],
                },
            ],
            timeout_ms: Some(5_000),
        },
    )
    .await
    .expect("evaluate unrelated edit");

    assert_eq!(unrelated.completeness, AnalysisCompleteness::Complete);
    assert!(!unrelated.recheck_required);
    assert_eq!(unrelated.pairs.len(), 1);
    assert_eq!(
        unrelated.pairs[0].kind,
        SwarmPairAdvisoryKind::UnrelatedEdit
    );
    assert!(unrelated.pairs[0].shared_symbols.is_empty());
    assert!(unrelated.pairs[0].partial_reasons.is_empty());
    assert!(!mgr.status().await.af_worker_connected);

    mgr.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn ls8_scope_overlap_detected_without_spawning_lsp() {
    let root = std::env::temp_dir().join(format!("af-ls8-overlap-{}", Uuid::new_v4()));
    let repo = root.join("repo");
    let wt_a = root.join("wt-a");
    let wt_b = root.join("wt-b");
    let base_oid = init_base_repo(&repo);
    add_worktree(&repo, &wt_a, "slice-a", &base_oid);
    add_worktree(&repo, &wt_b, "slice-b", &base_oid);

    fs::write(
        wt_a.join("src/common.rs"),
        "pub fn common_fn() -> i32 {\n    1\n}\n",
    )
    .expect("edit common a");
    fs::write(
        wt_b.join("src/common.rs"),
        "pub fn common_fn() -> i32 {\n    2\n}\n",
    )
    .expect("edit common b");

    let (mgr, _tx) = build_manager_with_fake_lsp(&root, None, true);
    let advisory = evaluate_swarm_advisory(
        &mgr,
        SwarmAdvisoryRequest {
            expected_base_oid: Some(base_oid.clone()),
            tasks: vec![
                SwarmTaskSnapshotInput {
                    task_id: "task-a".into(),
                    language: Some(LspLanguage::Rust),
                    worktree_root: wt_a.display().to_string(),
                    base_oid: base_oid.clone(),
                    expected_head_oid: Some(base_oid.clone()),
                    declared_scopes: vec!["src/**".into()],
                    modified_paths: vec![],
                },
                SwarmTaskSnapshotInput {
                    task_id: "task-b".into(),
                    language: Some(LspLanguage::Rust),
                    worktree_root: wt_b.display().to_string(),
                    base_oid: base_oid.clone(),
                    expected_head_oid: Some(base_oid.clone()),
                    declared_scopes: vec!["src/common.rs".into()],
                    modified_paths: vec![],
                },
            ],
            timeout_ms: Some(5_000),
        },
    )
    .await
    .expect("evaluate scope overlap");

    assert_eq!(advisory.pairs.len(), 1);
    assert_eq!(advisory.pairs[0].kind, SwarmPairAdvisoryKind::ScopeOverlap);
    assert!(
        advisory.pairs[0]
            .overlapping_paths
            .contains(&"src/common.rs".to_string())
    );
    assert!(!advisory.pairs[0].declared_overlaps.is_empty());
    assert_eq!(mgr.status().await.total_spawns, 0);

    mgr.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn ls8_diverged_base_and_stale_head_require_recheck_never_unrelated() {
    let root = std::env::temp_dir().join(format!("af-ls8-diverged-{}", Uuid::new_v4()));
    let repo = root.join("repo");
    let wt_a = root.join("wt-a");
    let wt_b = root.join("wt-b");
    let base_c1 = init_base_repo(&repo);
    add_worktree(&repo, &wt_a, "slice-a", &base_c1);
    add_worktree(&repo, &wt_b, "slice-b", &base_c1);

    fs::write(
        wt_b.join("src/beta.rs"),
        "pub fn beta_only() -> i32 {\n    99\n}\n",
    )
    .expect("edit beta");
    run_git(&wt_b, &["add", "src/beta.rs"]);
    run_git(&wt_b, &["commit", "-m", "advance beta"]);
    let base_c2 = run_git(&wt_b, &["rev-parse", "HEAD"]);

    let (mgr, _tx) = build_manager_with_fake_lsp(&root, None, true);

    let diverged = evaluate_swarm_advisory(
        &mgr,
        SwarmAdvisoryRequest {
            expected_base_oid: None,
            tasks: vec![
                SwarmTaskSnapshotInput {
                    task_id: "task-a".into(),
                    language: Some(LspLanguage::Rust),
                    worktree_root: wt_a.display().to_string(),
                    base_oid: base_c1.clone(),
                    expected_head_oid: None,
                    declared_scopes: vec!["src/alpha.rs".into()],
                    modified_paths: vec!["src/alpha.rs".into()],
                },
                SwarmTaskSnapshotInput {
                    task_id: "task-b".into(),
                    language: Some(LspLanguage::Rust),
                    worktree_root: wt_b.display().to_string(),
                    base_oid: base_c2.clone(),
                    expected_head_oid: None,
                    declared_scopes: vec!["src/beta.rs".into()],
                    modified_paths: vec!["src/beta.rs".into()],
                },
            ],
            timeout_ms: Some(5_000),
        },
    )
    .await
    .expect("evaluate diverged base");

    assert!(diverged.recheck_required);
    assert_eq!(diverged.completeness, AnalysisCompleteness::Partial);
    assert_eq!(diverged.base_oid, None);
    assert_eq!(diverged.pairs[0].kind, SwarmPairAdvisoryKind::DivergedBase);
    assert!(diverged.pairs[0].recheck_required);
    assert!(
        diverged.pairs[0]
            .stale_reason
            .as_deref()
            .is_some_and(|s| s.contains("base_oid mismatch"))
    );
    assert_eq!(mgr.status().await.total_spawns, 0);

    let stale_head = evaluate_swarm_advisory(
        &mgr,
        SwarmAdvisoryRequest {
            expected_base_oid: Some(base_c1.clone()),
            tasks: vec![
                SwarmTaskSnapshotInput {
                    task_id: "task-a".into(),
                    language: Some(LspLanguage::Rust),
                    worktree_root: wt_a.display().to_string(),
                    base_oid: base_c1.clone(),
                    expected_head_oid: Some(base_c1.clone()),
                    declared_scopes: vec!["src/alpha.rs".into()],
                    modified_paths: vec!["src/alpha.rs".into()],
                },
                SwarmTaskSnapshotInput {
                    task_id: "task-b".into(),
                    language: Some(LspLanguage::Rust),
                    worktree_root: wt_b.display().to_string(),
                    base_oid: base_c1.clone(),
                    expected_head_oid: Some(base_c1.clone()),
                    declared_scopes: vec!["src/beta.rs".into()],
                    modified_paths: vec!["src/beta.rs".into()],
                },
            ],
            timeout_ms: Some(5_000),
        },
    )
    .await
    .expect("evaluate stale head");

    assert!(stale_head.recheck_required);
    assert_eq!(stale_head.completeness, AnalysisCompleteness::Partial);
    assert_eq!(
        stale_head.pairs[0].kind,
        SwarmPairAdvisoryKind::DivergedBase
    );
    assert!(
        stale_head.pairs[0]
            .stale_reason
            .as_deref()
            .is_some_and(|s| s.contains("HEAD moved"))
    );
    assert_eq!(mgr.status().await.total_spawns, 0);

    let rebased = evaluate_swarm_advisory(
        &mgr,
        SwarmAdvisoryRequest {
            expected_base_oid: None,
            tasks: vec![
                SwarmTaskSnapshotInput {
                    task_id: "task-a".into(),
                    language: Some(LspLanguage::Rust),
                    worktree_root: wt_a.display().to_string(),
                    base_oid: base_c2.clone(),
                    expected_head_oid: None,
                    declared_scopes: vec!["src/alpha.rs".into()],
                    modified_paths: vec!["src/alpha.rs".into()],
                },
                SwarmTaskSnapshotInput {
                    task_id: "task-b".into(),
                    language: Some(LspLanguage::Rust),
                    worktree_root: wt_b.display().to_string(),
                    base_oid: base_c2.clone(),
                    expected_head_oid: None,
                    declared_scopes: vec!["src/beta.rs".into()],
                    modified_paths: vec!["src/beta.rs".into()],
                },
            ],
            timeout_ms: Some(5_000),
        },
    )
    .await
    .expect("evaluate fork-point divergence");

    assert!(rebased.recheck_required);
    assert_eq!(rebased.pairs[0].kind, SwarmPairAdvisoryKind::DivergedBase);
    assert!(
        rebased.pairs[0]
            .stale_reason
            .as_deref()
            .is_some_and(|s| s.contains("diverged from base_oid"))
    );
    assert_eq!(mgr.status().await.total_spawns, 0);

    mgr.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn ls8_partial_analysis_on_missing_lsp_and_real_env_kill_switches() {
    if std::env::var("AFDESK_LS8_KILL_SWITCH_CHILD").as_deref() == Ok("1") {
        let root = std::env::temp_dir().join(format!("af-ls8-b-off-{}", Uuid::new_v4()));
        let repo = root.join("repo");
        let wt_a = root.join("wt-a");
        let wt_b = root.join("wt-b");
        let wt_c = root.join("wt-c");
        let base_oid = init_base_repo(&repo);
        add_worktree(&repo, &wt_a, "slice-a", &base_oid);
        add_worktree(&repo, &wt_b, "slice-b", &base_oid);
        add_worktree(&repo, &wt_c, "slice-c", &base_oid);
        fs::write(
            wt_a.join("src/alpha.rs"),
            "pub fn alpha_only() -> i32 { 1 }\n",
        )
        .expect("edit alpha");
        fs::write(
            wt_b.join("src/beta.rs"),
            "pub fn beta_only() -> i32 { 2 }\n",
        )
        .expect("edit beta");
        fs::write(
            wt_c.join("src/alpha.rs"),
            "pub fn alpha_only() -> i32 { 3 }\n",
        )
        .expect("edit alpha overlap");

        let (mgr, _tx) = build_manager_with_fake_lsp(&root, None, true);
        let advisory = evaluate_swarm_advisory(
            &mgr,
            SwarmAdvisoryRequest {
                expected_base_oid: Some(base_oid.clone()),
                tasks: vec![
                    SwarmTaskSnapshotInput {
                        task_id: "task-a".into(),
                        language: Some(LspLanguage::Rust),
                        worktree_root: wt_a.display().to_string(),
                        base_oid: base_oid.clone(),
                        expected_head_oid: Some(base_oid.clone()),
                        declared_scopes: vec!["src/alpha.rs".into()],
                        modified_paths: vec![],
                    },
                    SwarmTaskSnapshotInput {
                        task_id: "task-b".into(),
                        language: Some(LspLanguage::Rust),
                        worktree_root: wt_b.display().to_string(),
                        base_oid: base_oid.clone(),
                        expected_head_oid: Some(base_oid.clone()),
                        declared_scopes: vec!["src/beta.rs".into()],
                        modified_paths: vec![],
                    },
                    SwarmTaskSnapshotInput {
                        task_id: "task-c".into(),
                        language: Some(LspLanguage::Rust),
                        worktree_root: wt_c.display().to_string(),
                        base_oid: base_oid.clone(),
                        expected_head_oid: Some(base_oid.clone()),
                        declared_scopes: vec!["src/alpha.rs".into()],
                        modified_paths: vec![],
                    },
                ],
                timeout_ms: Some(5_000),
            },
        )
        .await
        .expect("evaluate under env kill-switch");

        assert_eq!(advisory.completeness, AnalysisCompleteness::Partial);
        assert!(
            advisory
                .partial_reasons
                .contains(&"lsp_disabled".to_string())
        );
        let ab = advisory
            .pairs
            .iter()
            .find(|p| p.task_a == "task-a" && p.task_b == "task-b")
            .expect("a-b pair");
        assert_eq!(ab.kind, SwarmPairAdvisoryKind::PartialAnalysis);
        let ac = advisory
            .pairs
            .iter()
            .find(|p| p.task_a == "task-a" && p.task_b == "task-c")
            .expect("a-c pair");
        assert_eq!(ac.kind, SwarmPairAdvisoryKind::ScopeOverlap);
        assert_eq!(mgr.status().await.total_spawns, 0);
        mgr.shutdown().await;
        let _ = fs::remove_dir_all(&root);
        return;
    }

    let root = std::env::temp_dir().join(format!("af-ls8-partial-{}", Uuid::new_v4()));
    let repo = root.join("repo");
    let wt_a = root.join("wt-a");
    let wt_b = root.join("wt-b");
    let wt_c = root.join("wt-c");
    let base_oid = init_base_repo(&repo);
    add_worktree(&repo, &wt_a, "slice-a", &base_oid);
    add_worktree(&repo, &wt_b, "slice-b", &base_oid);
    add_worktree(&repo, &wt_c, "slice-c", &base_oid);
    fs::write(
        wt_a.join("src/alpha.rs"),
        "pub fn alpha_only() -> i32 { 1 }\n",
    )
    .expect("edit alpha");
    fs::write(
        wt_b.join("src/beta.rs"),
        "pub fn beta_only() -> i32 { 2 }\n",
    )
    .expect("edit beta");
    fs::write(
        wt_c.join("src/alpha.rs"),
        "pub fn alpha_only() -> i32 { 3 }\n",
    )
    .expect("edit alpha overlap");

    let (mgr, _tx) = build_manager_with_fake_lsp(&root, None, false);
    let advisory = evaluate_swarm_advisory(
        &mgr,
        SwarmAdvisoryRequest {
            expected_base_oid: Some(base_oid.clone()),
            tasks: vec![
                SwarmTaskSnapshotInput {
                    task_id: "task-a".into(),
                    language: Some(LspLanguage::Rust),
                    worktree_root: wt_a.display().to_string(),
                    base_oid: base_oid.clone(),
                    expected_head_oid: Some(base_oid.clone()),
                    declared_scopes: vec!["src/alpha.rs".into()],
                    modified_paths: vec![],
                },
                SwarmTaskSnapshotInput {
                    task_id: "task-b".into(),
                    language: Some(LspLanguage::Rust),
                    worktree_root: wt_b.display().to_string(),
                    base_oid: base_oid.clone(),
                    expected_head_oid: Some(base_oid.clone()),
                    declared_scopes: vec!["src/beta.rs".into()],
                    modified_paths: vec![],
                },
                SwarmTaskSnapshotInput {
                    task_id: "task-c".into(),
                    language: Some(LspLanguage::Rust),
                    worktree_root: wt_c.display().to_string(),
                    base_oid: base_oid.clone(),
                    expected_head_oid: Some(base_oid.clone()),
                    declared_scopes: vec!["src/alpha.rs".into()],
                    modified_paths: vec![],
                },
            ],
            timeout_ms: Some(5_000),
        },
    )
    .await
    .expect("evaluate with missing lsp");

    assert_eq!(advisory.completeness, AnalysisCompleteness::Partial);
    assert!(!advisory.partial_reasons.is_empty());
    let ab = advisory
        .pairs
        .iter()
        .find(|p| p.task_a == "task-a" && p.task_b == "task-b")
        .expect("a-b pair");
    assert_eq!(ab.kind, SwarmPairAdvisoryKind::PartialAnalysis);
    let ac = advisory
        .pairs
        .iter()
        .find(|p| p.task_a == "task-a" && p.task_b == "task-c")
        .expect("a-c pair");
    assert_eq!(ac.kind, SwarmPairAdvisoryKind::ScopeOverlap);
    mgr.shutdown().await;
    let _ = fs::remove_dir_all(&root);

    let exe = std::env::current_exe().expect("current exe");
    for env_key in ["AFDESK_B_OFF", "AFDESK_LSP_OFF"] {
        let out = Command::new(&exe)
            .args([
                "--exact",
                "ls8_partial_analysis_on_missing_lsp_and_real_env_kill_switches",
                "--nocapture",
            ])
            .env("AFDESK_LS8_KILL_SWITCH_CHILD", "1")
            .env_remove("AFDESK_B_OFF")
            .env_remove("AFDESK_LSP_OFF")
            .env(env_key, "1")
            .output()
            .expect("spawn child test");
        assert!(
            out.status.success(),
            "child test under {env_key}=1 failed:\nstdout:\n{}\nstderr:\n{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
    }
}

#[tokio::test]
async fn ls8_http_route_capability_auth_boot_hold_estop_and_validation_gates() {
    let fixture = Ls8ServerFixture::start().await;
    let repo = fixture.root.join("repo");
    let wt_a = fixture.root.join("wt-a");
    let wt_b = fixture.root.join("wt-b");
    let base_oid = init_base_repo(&repo);
    add_worktree(&repo, &wt_a, "slice-a", &base_oid);
    add_worktree(&repo, &wt_b, "slice-b", &base_oid);
    fs::write(
        wt_a.join("src/common.rs"),
        "pub fn common_fn() -> i32 { 10 }\n",
    )
    .expect("edit common a");
    fs::write(
        wt_b.join("src/common.rs"),
        "pub fn common_fn() -> i32 { 20 }\n",
    )
    .expect("edit common b");

    let (snap_st, snap) = fixture.owner_req(Method::GET, "/api/snapshot", None).await;
    assert_eq!(snap_st, StatusCode::OK);
    assert_eq!(
        snap["capabilities"]["items"]["lsp.manager"],
        json!({ "state": "unavailable", "reason": "disabled" })
    );

    let (disabled_st, disabled_body) = fixture
        .owner_req(Method::POST, "/api/lsp/swarm-advisory", Some(json!({})))
        .await;
    assert_eq!(disabled_st, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(disabled_body["error"]["code"], "capability_unavailable");
    assert_eq!(disabled_body["error"]["capability"], "lsp.manager");
    assert_eq!(disabled_body["error"]["reason"], "disabled");

    let (patch_st, _) = fixture
        .owner_req(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "lsp": { "enabled": true } })),
        )
        .await;
    assert_eq!(patch_st, StatusCode::OK);

    let (unauth_st, _) = send_http(
        fixture.port(),
        Method::POST,
        "/api/lsp/swarm-advisory",
        &[],
        Some(json!({})),
    )
    .await;
    assert_eq!(unauth_st, StatusCode::UNAUTHORIZED);

    let (bad_json_st, bad_json) = send_http(
        fixture.port(),
        Method::POST,
        "/api/lsp/swarm-advisory",
        &[("authorization", &format!("Bearer {TOKEN}"))],
        Some(json!({ "tasks": "not-an-array" })),
    )
    .await;
    assert_eq!(bad_json_st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_json["error"]["code"], "invalid_lsp_request");

    let (one_task_st, one_task) = fixture
        .owner_req(
            Method::POST,
            "/api/lsp/swarm-advisory",
            Some(json!({
                "tasks": [
                    {
                        "taskId": "only-one",
                        "worktreeRoot": wt_a.display().to_string(),
                        "baseOid": base_oid,
                        "declaredScopes": ["src/common.rs"]
                    }
                ]
            })),
        )
        .await;
    assert_eq!(one_task_st, StatusCode::BAD_REQUEST);
    assert_eq!(one_task["error"]["code"], "invalid_swarm_advisory_request");

    let (dup_id_st, dup_id) = fixture
        .owner_req(
            Method::POST,
            "/api/lsp/swarm-advisory",
            Some(json!({
                "tasks": [
                    {
                        "taskId": "dup",
                        "worktreeRoot": wt_a.display().to_string(),
                        "baseOid": base_oid
                    },
                    {
                        "taskId": "dup",
                        "worktreeRoot": wt_b.display().to_string(),
                        "baseOid": base_oid
                    }
                ]
            })),
        )
        .await;
    assert_eq!(dup_id_st, StatusCode::BAD_REQUEST);
    assert_eq!(dup_id["error"]["code"], "invalid_swarm_advisory_request");

    let (bad_oid_st, bad_oid) = fixture
        .owner_req(
            Method::POST,
            "/api/lsp/swarm-advisory",
            Some(json!({
                "tasks": [
                    {
                        "taskId": "a",
                        "worktreeRoot": wt_a.display().to_string(),
                        "baseOid": "not-hex-oid!"
                    },
                    {
                        "taskId": "b",
                        "worktreeRoot": wt_b.display().to_string(),
                        "baseOid": base_oid
                    }
                ]
            })),
        )
        .await;
    assert_eq!(bad_oid_st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_oid["error"]["code"], "invalid_swarm_advisory_request");

    let (prot_st, prot) = fixture
        .owner_req(
            Method::POST,
            "/api/lsp/swarm-advisory",
            Some(json!({
                "tasks": [
                    {
                        "taskId": "a",
                        "worktreeRoot": wt_a.display().to_string(),
                        "baseOid": base_oid,
                        "declaredScopes": [".git/config"]
                    },
                    {
                        "taskId": "b",
                        "worktreeRoot": wt_b.display().to_string(),
                        "baseOid": base_oid,
                        "declaredScopes": ["src/common.rs"]
                    }
                ]
            })),
        )
        .await;
    assert_eq!(prot_st, StatusCode::FORBIDDEN);
    assert_eq!(prot["error"]["code"], "protected_path_blocked");

    let (trav_st, trav) = fixture
        .owner_req(
            Method::POST,
            "/api/lsp/swarm-advisory",
            Some(json!({
                "tasks": [
                    {
                        "taskId": "a",
                        "worktreeRoot": format!("{}/../wt-a", wt_a.display()),
                        "baseOid": base_oid
                    },
                    {
                        "taskId": "b",
                        "worktreeRoot": wt_b.display().to_string(),
                        "baseOid": base_oid
                    }
                ]
            })),
        )
        .await;
    assert_eq!(trav_st, StatusCode::FORBIDDEN);
    assert_eq!(trav["error"]["code"], "path_traversal_blocked");

    let valid_payload = json!({
        "expectedBaseOid": base_oid,
        "tasks": [
            {
                "taskId": "task-a",
                "language": "rust",
                "worktreeRoot": wt_a.display().to_string(),
                "baseOid": base_oid,
                "expectedHeadOid": base_oid,
                "declaredScopes": ["src/common.rs"]
            },
            {
                "taskId": "task-b",
                "language": "rust",
                "worktreeRoot": wt_b.display().to_string(),
                "baseOid": base_oid,
                "expectedHeadOid": base_oid,
                "declaredScopes": ["src/common.rs"]
            }
        ]
    });

    let (ok_st, ok_body) = fixture
        .owner_req(
            Method::POST,
            "/api/lsp/swarm-advisory",
            Some(valid_payload.clone()),
        )
        .await;
    assert_eq!(ok_st, StatusCode::OK, "body={ok_body}");
    assert_eq!(ok_body["schema"], SWARM_ADVISORY_SCHEMA);
    assert_eq!(ok_body["advisoryOnly"], true);
    assert_eq!(ok_body["mutatesLedger"], false);
    assert_eq!(ok_body["autoMerge"], false);
    assert_eq!(ok_body["afWorkerAttached"], false);
    assert_eq!(ok_body["pairs"][0]["kind"], "scope_overlap");

    let (set_estop_st, _) = fixture
        .owner_req(
            Method::POST,
            "/api/bots/estop",
            Some(json!({ "active": true })),
        )
        .await;
    assert_eq!(set_estop_st, StatusCode::OK);
    let (estop_st, estop_body) = fixture
        .owner_req(Method::POST, "/api/lsp/swarm-advisory", Some(valid_payload))
        .await;
    assert_eq!(estop_st, StatusCode::FORBIDDEN);
    assert_eq!(estop_body["error"]["code"], "estop_active");

    let unit_root = fixture.root.join("unit");
    fs::create_dir_all(&unit_root).expect("mkdir unit");
    let unit_db = open_test_db(&unit_root);
    unit_db.set_estop(true).expect("enable unit estop");
    let (mgr, _tx) = build_manager_with_fake_lsp(&unit_root, Some(unit_db), true);
    let direct_estop = evaluate_swarm_advisory(
        &mgr,
        SwarmAdvisoryRequest {
            expected_base_oid: Some(base_oid.clone()),
            tasks: vec![
                SwarmTaskSnapshotInput {
                    task_id: "a".into(),
                    language: Some(LspLanguage::Rust),
                    worktree_root: wt_a.display().to_string(),
                    base_oid: base_oid.clone(),
                    expected_head_oid: None,
                    declared_scopes: vec!["src/alpha.rs".into()],
                    modified_paths: vec!["src/alpha.rs".into()],
                },
                SwarmTaskSnapshotInput {
                    task_id: "b".into(),
                    language: Some(LspLanguage::Rust),
                    worktree_root: wt_b.display().to_string(),
                    base_oid: base_oid.clone(),
                    expected_head_oid: None,
                    declared_scopes: vec!["src/beta.rs".into()],
                    modified_paths: vec!["src/beta.rs".into()],
                },
            ],
            timeout_ms: Some(5_000),
        },
    )
    .await
    .expect_err("estop blocks direct advisory");
    assert_eq!(direct_estop.code, "estop_active");
    assert_eq!(mgr.status().await.total_spawns, 0);

    for non_owner in ["mobile:readonly", "ssh-attach:remote", "mobile:device-1"] {
        let resp = try_handle_lsp(
            &Method::POST,
            "/api/lsp/swarm-advisory",
            &LspRouteContext {
                manager: &mgr,
                host_mode: HostMode::Normal,
                ingress_mode: &af_desk_server::auth::IngressMode::Local,
                actor: non_owner,
                body: b"{}",
                csp_host: None,
                skip_csp: true,
            },
        )
        .await
        .expect("non-owner handled");
        assert_eq!(resp.status(), StatusCode::FORBIDDEN, "actor={non_owner}");
    }

    let hold_resp = try_handle_lsp(
        &Method::POST,
        "/api/lsp/swarm-advisory",
        &LspRouteContext {
            manager: &mgr,
            host_mode: HostMode::BootHold,
            ingress_mode: &af_desk_server::auth::IngressMode::Local,
            actor: "desktop_owner:local",
            body: b"{}",
            csp_host: None,
            skip_csp: true,
        },
    )
    .await
    .expect("boot hold handled");
    assert_eq!(hold_resp.status(), StatusCode::CONFLICT);
    assert_eq!(mgr.status().await.total_spawns, 0);

    mgr.shutdown().await;
    fixture.shutdown().await;
}

#[tokio::test]
async fn ls8_r2_non_git_fail_closed_protected_symlinks_bounds_and_deadline() {
    let root = std::env::temp_dir().join(format!("af-ls8-r2-guards-{}", Uuid::new_v4()));
    let non_git_a = root.join("non-git-a");
    let non_git_b = root.join("non-git-b");
    fs::create_dir_all(non_git_a.join("src")).expect("mkdir non-git a");
    fs::create_dir_all(non_git_b.join("src")).expect("mkdir non-git b");
    fs::write(non_git_a.join("src/alpha.rs"), "pub fn a() {}\n").expect("write a");
    fs::write(non_git_b.join("src/beta.rs"), "pub fn b() {}\n").expect("write b");

    let (mgr, _tx) = build_manager_with_fake_lsp(&root, None, true);
    let fake_oid = "0123456789abcdef0123456789abcdef01234567";

    let non_git_adv = evaluate_swarm_advisory(
        &mgr,
        SwarmAdvisoryRequest {
            expected_base_oid: None,
            tasks: vec![
                SwarmTaskSnapshotInput {
                    task_id: "ng-a".into(),
                    language: Some(LspLanguage::Rust),
                    worktree_root: non_git_a.display().to_string(),
                    base_oid: fake_oid.into(),
                    expected_head_oid: None,
                    declared_scopes: vec!["src/alpha.rs".into()],
                    modified_paths: vec!["src/alpha.rs".into()],
                },
                SwarmTaskSnapshotInput {
                    task_id: "ng-b".into(),
                    language: Some(LspLanguage::Rust),
                    worktree_root: non_git_b.display().to_string(),
                    base_oid: fake_oid.into(),
                    expected_head_oid: None,
                    declared_scopes: vec!["src/beta.rs".into()],
                    modified_paths: vec!["src/beta.rs".into()],
                },
            ],
            timeout_ms: Some(5_000),
        },
    )
    .await
    .expect("non-git advisory returns diverged_base");

    assert!(non_git_adv.recheck_required);
    assert_eq!(non_git_adv.completeness, AnalysisCompleteness::Partial);
    assert_eq!(non_git_adv.pairs.len(), 1);
    assert_eq!(
        non_git_adv.pairs[0].kind,
        SwarmPairAdvisoryKind::DivergedBase
    );
    assert!(non_git_adv.pairs[0].recheck_required);
    assert!(
        non_git_adv.pairs[0]
            .stale_reason
            .as_deref()
            .is_some_and(|s| s.contains("not a valid git repository"))
    );
    assert_eq!(mgr.status().await.total_spawns, 0);

    let repo = root.join("repo");
    let wt_a = root.join("wt-a");
    let wt_b = root.join("wt-b");
    let base_oid = init_base_repo(&repo);
    add_worktree(&repo, &wt_a, "slice-a", &base_oid);
    add_worktree(&repo, &wt_b, "slice-b", &base_oid);

    for bad_scope in [
        ".ssh/*",
        ".env*",
        ".env.local",
        ".aws/credentials",
        ".kube/config",
    ] {
        let err = evaluate_swarm_advisory(
            &mgr,
            SwarmAdvisoryRequest {
                expected_base_oid: Some(base_oid.clone()),
                tasks: vec![
                    SwarmTaskSnapshotInput {
                        task_id: "a".into(),
                        language: Some(LspLanguage::Rust),
                        worktree_root: wt_a.display().to_string(),
                        base_oid: base_oid.clone(),
                        expected_head_oid: Some(base_oid.clone()),
                        declared_scopes: vec![bad_scope.into()],
                        modified_paths: vec![],
                    },
                    SwarmTaskSnapshotInput {
                        task_id: "b".into(),
                        language: Some(LspLanguage::Rust),
                        worktree_root: wt_b.display().to_string(),
                        base_oid: base_oid.clone(),
                        expected_head_oid: Some(base_oid.clone()),
                        declared_scopes: vec!["src/beta.rs".into()],
                        modified_paths: vec![],
                    },
                ],
                timeout_ms: Some(5_000),
            },
        )
        .await
        .expect_err("protected scope must be rejected");
        assert_eq!(err.status, StatusCode::FORBIDDEN, "scope={bad_scope}");
        assert_eq!(err.code, "protected_path_blocked", "scope={bad_scope}");
    }

    for bad_mod in [".ssh/id_rsa", ".env", ".env.production", ".npmrc", ".netrc"] {
        let err = evaluate_swarm_advisory(
            &mgr,
            SwarmAdvisoryRequest {
                expected_base_oid: Some(base_oid.clone()),
                tasks: vec![
                    SwarmTaskSnapshotInput {
                        task_id: "a".into(),
                        language: Some(LspLanguage::Rust),
                        worktree_root: wt_a.display().to_string(),
                        base_oid: base_oid.clone(),
                        expected_head_oid: Some(base_oid.clone()),
                        declared_scopes: vec!["src/alpha.rs".into()],
                        modified_paths: vec![bad_mod.into()],
                    },
                    SwarmTaskSnapshotInput {
                        task_id: "b".into(),
                        language: Some(LspLanguage::Rust),
                        worktree_root: wt_b.display().to_string(),
                        base_oid: base_oid.clone(),
                        expected_head_oid: Some(base_oid.clone()),
                        declared_scopes: vec!["src/beta.rs".into()],
                        modified_paths: vec![],
                    },
                ],
                timeout_ms: Some(5_000),
            },
        )
        .await
        .expect_err("protected modifiedPath must be rejected");
        assert_eq!(err.status, StatusCode::FORBIDDEN, "mod={bad_mod}");
        assert_eq!(err.code, "protected_path_blocked", "mod={bad_mod}");
    }

    #[cfg(unix)]
    {
        let outside_secret = root.join("outside-secret.rs");
        fs::write(&outside_secret, "pub fn secret() {}\n").expect("write outside");
        let symlink_path = wt_a.join("src/escape_link.rs");
        std::os::unix::fs::symlink(&outside_secret, &symlink_path).expect("create symlink");

        let sym_err = evaluate_swarm_advisory(
            &mgr,
            SwarmAdvisoryRequest {
                expected_base_oid: Some(base_oid.clone()),
                tasks: vec![
                    SwarmTaskSnapshotInput {
                        task_id: "a".into(),
                        language: Some(LspLanguage::Rust),
                        worktree_root: wt_a.display().to_string(),
                        base_oid: base_oid.clone(),
                        expected_head_oid: Some(base_oid.clone()),
                        declared_scopes: vec!["src/escape_link.rs".into()],
                        modified_paths: vec!["src/escape_link.rs".into()],
                    },
                    SwarmTaskSnapshotInput {
                        task_id: "b".into(),
                        language: Some(LspLanguage::Rust),
                        worktree_root: wt_b.display().to_string(),
                        base_oid: base_oid.clone(),
                        expected_head_oid: Some(base_oid.clone()),
                        declared_scopes: vec!["src/beta.rs".into()],
                        modified_paths: vec!["src/beta.rs".into()],
                    },
                ],
                timeout_ms: Some(5_000),
            },
        )
        .await
        .expect_err("symlink modifiedPath must be rejected before LSP spawn");
        assert_eq!(sym_err.status, StatusCode::FORBIDDEN);
        assert_eq!(sym_err.code, "symlink_escape_blocked");
        assert_eq!(mgr.status().await.total_spawns, 0);

        let _ = fs::remove_file(&symlink_path);
    }

    let too_many_scopes: Vec<String> = (0..65).map(|i| format!("src/f{i}.rs")).collect();
    let scope_bound_err = evaluate_swarm_advisory(
        &mgr,
        SwarmAdvisoryRequest {
            expected_base_oid: Some(base_oid.clone()),
            tasks: vec![
                SwarmTaskSnapshotInput {
                    task_id: "a".into(),
                    language: Some(LspLanguage::Rust),
                    worktree_root: wt_a.display().to_string(),
                    base_oid: base_oid.clone(),
                    expected_head_oid: Some(base_oid.clone()),
                    declared_scopes: too_many_scopes,
                    modified_paths: vec![],
                },
                SwarmTaskSnapshotInput {
                    task_id: "b".into(),
                    language: Some(LspLanguage::Rust),
                    worktree_root: wt_b.display().to_string(),
                    base_oid: base_oid.clone(),
                    expected_head_oid: Some(base_oid.clone()),
                    declared_scopes: vec!["src/beta.rs".into()],
                    modified_paths: vec![],
                },
            ],
            timeout_ms: Some(5_000),
        },
    )
    .await
    .expect_err("excessive declaredScopes must be rejected");
    assert_eq!(scope_bound_err.status, StatusCode::BAD_REQUEST);
    assert_eq!(scope_bound_err.code, "invalid_swarm_advisory_request");

    let too_many_mods: Vec<String> = (0..65).map(|i| format!("src/m{i}.rs")).collect();
    let mod_bound_err = evaluate_swarm_advisory(
        &mgr,
        SwarmAdvisoryRequest {
            expected_base_oid: Some(base_oid.clone()),
            tasks: vec![
                SwarmTaskSnapshotInput {
                    task_id: "a".into(),
                    language: Some(LspLanguage::Rust),
                    worktree_root: wt_a.display().to_string(),
                    base_oid: base_oid.clone(),
                    expected_head_oid: Some(base_oid.clone()),
                    declared_scopes: vec!["src/alpha.rs".into()],
                    modified_paths: too_many_mods,
                },
                SwarmTaskSnapshotInput {
                    task_id: "b".into(),
                    language: Some(LspLanguage::Rust),
                    worktree_root: wt_b.display().to_string(),
                    base_oid: base_oid.clone(),
                    expected_head_oid: Some(base_oid.clone()),
                    declared_scopes: vec!["src/beta.rs".into()],
                    modified_paths: vec![],
                },
            ],
            timeout_ms: Some(5_000),
        },
    )
    .await
    .expect_err("excessive modifiedPaths must be rejected");
    assert_eq!(mod_bound_err.status, StatusCode::BAD_REQUEST);
    assert_eq!(mod_bound_err.code, "invalid_swarm_advisory_request");
    assert_eq!(mgr.status().await.total_spawns, 0);

    let slow_script = root.join("slow-lsp.js");
    fs::write(
        &slow_script,
        r#"
let buf = Buffer.alloc(0);
function send(obj) {
  const raw = Buffer.from(JSON.stringify(obj), "utf8");
  process.stdout.write(`Content-Length: ${raw.length}\r\n\r\n`);
  process.stdout.write(raw);
}
process.stdin.on("data", (chunk) => {
  buf = Buffer.concat([buf, chunk]);
  while (true) {
    const end = buf.indexOf("\r\n\r\n");
    if (end === -1) break;
    const m = /Content-Length:\s*(\d+)/i.exec(buf.slice(0, end).toString("utf8"));
    if (!m) break;
    const len = parseInt(m[1], 10);
    if (buf.length < end + 4 + len) break;
    const msg = JSON.parse(buf.slice(end + 4, end + 4 + len).toString("utf8"));
    buf = buf.slice(end + 4 + len);
    if (msg.method === "initialize") {
      send({ jsonrpc: "2.0", id: msg.id, result: { capabilities: { positionEncoding: "utf-16", documentSymbolProvider: true } } });
    } else if (msg.method === "shutdown") {
      send({ jsonrpc: "2.0", id: msg.id, result: null });
    } else if (msg.method === "exit") {
      process.exit(0);
    }
  }
});
"#,
    )
    .expect("write slow lsp");
    let slow_data = root.join("slow-data");
    fs::create_dir_all(&slow_data).expect("mkdir slow data");
    let mut slow_cfg = LspManagerConfig {
        path_override: Some(OsString::new()),
        ..Default::default()
    };
    slow_cfg.binary_overrides.insert(
        LspLanguage::Rust,
        BinarySpec {
            binary: PathBuf::from("node"),
            args: vec![slow_script.display().to_string()],
        },
    );
    let (_slow_tx, slow_rx) = watch::channel(false);
    let slow_mgr = LspManager::start_with_options(
        slow_data,
        "host-ls8-slow".into(),
        slow_cfg,
        Arc::new(SystemRssSampler),
        Arc::new(StrictOfflineRejectSource),
        slow_rx,
        None,
    );
    fs::write(
        wt_a.join("src/alpha.rs"),
        "pub fn alpha_only() -> i32 { 42 }\n",
    )
    .expect("edit a");
    fs::write(
        wt_b.join("src/beta.rs"),
        "pub fn beta_only() -> i32 { 43 }\n",
    )
    .expect("edit b");
    let t0 = std::time::Instant::now();
    let budget_adv = evaluate_swarm_advisory(
        &slow_mgr,
        SwarmAdvisoryRequest {
            expected_base_oid: Some(base_oid.clone()),
            tasks: vec![
                SwarmTaskSnapshotInput {
                    task_id: "a".into(),
                    language: Some(LspLanguage::Rust),
                    worktree_root: wt_a.display().to_string(),
                    base_oid: base_oid.clone(),
                    expected_head_oid: Some(base_oid.clone()),
                    declared_scopes: vec!["src/alpha.rs".into()],
                    modified_paths: vec![],
                },
                SwarmTaskSnapshotInput {
                    task_id: "b".into(),
                    language: Some(LspLanguage::Rust),
                    worktree_root: wt_b.display().to_string(),
                    base_oid: base_oid.clone(),
                    expected_head_oid: Some(base_oid.clone()),
                    declared_scopes: vec!["src/beta.rs".into()],
                    modified_paths: vec![],
                },
            ],
            timeout_ms: Some(350),
        },
    )
    .await
    .expect("budget exhausted degrades cleanly");
    assert!(
        t0.elapsed() < Duration::from_secs(5),
        "request wall-clock budget must bound slow LSP (elapsed={:?})",
        t0.elapsed()
    );
    assert_eq!(budget_adv.completeness, AnalysisCompleteness::Partial);
    assert_eq!(
        budget_adv.pairs[0].kind,
        SwarmPairAdvisoryKind::PartialAnalysis
    );
    assert!(!budget_adv.partial_reasons.is_empty());

    slow_mgr.shutdown().await;
    mgr.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn ls8_r2_removed_or_renamed_symbol_detected_via_base_analysis() {
    let root = std::env::temp_dir().join(format!("af-ls8-r2-rename-{}", Uuid::new_v4()));
    let repo = root.join("repo");
    let wt_rename = root.join("wt-rename");
    let wt_remove = root.join("wt-remove");
    let wt_delete_file = root.join("wt-delete-file");
    let wt_consumer = root.join("wt-consumer");
    let base_oid = init_base_repo(&repo);
    add_worktree(&repo, &wt_rename, "slice-rename", &base_oid);
    add_worktree(&repo, &wt_remove, "slice-remove", &base_oid);
    add_worktree(&repo, &wt_delete_file, "slice-del-file", &base_oid);
    add_worktree(&repo, &wt_consumer, "slice-consumer", &base_oid);

    fs::write(
        wt_rename.join("src/shared.rs"),
        "pub fn shared_api_v2() -> i32 {\n    1\n}\n",
    )
    .expect("rename shared_api");
    fs::write(wt_remove.join("src/shared.rs"), "const EMPTY: i32 = 0;\n")
        .expect("remove shared_api");
    fs::remove_file(wt_delete_file.join("src/shared.rs")).expect("delete shared.rs");
    fs::write(
        wt_consumer.join("src/consumer.rs"),
        "pub fn consume_shared() -> i32 {\n    shared_api() + 5\n}\n",
    )
    .expect("edit consumer");

    let (mgr, _tx) = build_manager_with_fake_lsp(&root, None, true);

    let rename_adv = evaluate_swarm_advisory(
        &mgr,
        SwarmAdvisoryRequest {
            expected_base_oid: Some(base_oid.clone()),
            tasks: vec![
                SwarmTaskSnapshotInput {
                    task_id: "task-rename".into(),
                    language: Some(LspLanguage::Rust),
                    worktree_root: wt_rename.display().to_string(),
                    base_oid: base_oid.clone(),
                    expected_head_oid: Some(base_oid.clone()),
                    declared_scopes: vec!["src/shared.rs".into()],
                    modified_paths: vec![],
                },
                SwarmTaskSnapshotInput {
                    task_id: "task-consumer".into(),
                    language: Some(LspLanguage::Rust),
                    worktree_root: wt_consumer.display().to_string(),
                    base_oid: base_oid.clone(),
                    expected_head_oid: Some(base_oid.clone()),
                    declared_scopes: vec!["src/consumer.rs".into()],
                    modified_paths: vec![],
                },
            ],
            timeout_ms: Some(5_000),
        },
    )
    .await
    .expect("evaluate renamed symbol");

    assert_eq!(rename_adv.pairs.len(), 1);
    assert_eq!(
        rename_adv.pairs[0].kind,
        SwarmPairAdvisoryKind::SharedSymbolRef
    );
    assert!(
        rename_adv.pairs[0]
            .shared_symbols
            .iter()
            .any(|s| s.symbol_name == "shared_api"
                && s.defined_in_task == "task-rename"
                && s.referenced_in_task == "task-consumer"
                && s.referenced_path == "src/consumer.rs")
    );

    let remove_adv = evaluate_swarm_advisory(
        &mgr,
        SwarmAdvisoryRequest {
            expected_base_oid: Some(base_oid.clone()),
            tasks: vec![
                SwarmTaskSnapshotInput {
                    task_id: "task-remove".into(),
                    language: Some(LspLanguage::Rust),
                    worktree_root: wt_remove.display().to_string(),
                    base_oid: base_oid.clone(),
                    expected_head_oid: Some(base_oid.clone()),
                    declared_scopes: vec!["src/shared.rs".into()],
                    modified_paths: vec![],
                },
                SwarmTaskSnapshotInput {
                    task_id: "task-consumer".into(),
                    language: Some(LspLanguage::Rust),
                    worktree_root: wt_consumer.display().to_string(),
                    base_oid: base_oid.clone(),
                    expected_head_oid: Some(base_oid.clone()),
                    declared_scopes: vec!["src/consumer.rs".into()],
                    modified_paths: vec![],
                },
            ],
            timeout_ms: Some(5_000),
        },
    )
    .await
    .expect("evaluate removed symbol");

    assert_eq!(remove_adv.pairs.len(), 1);
    assert_eq!(
        remove_adv.pairs[0].kind,
        SwarmPairAdvisoryKind::SharedSymbolRef
    );
    assert!(
        remove_adv.pairs[0]
            .shared_symbols
            .iter()
            .any(|s| s.symbol_name == "shared_api" && s.defined_in_task == "task-remove")
    );

    let del_adv = evaluate_swarm_advisory(
        &mgr,
        SwarmAdvisoryRequest {
            expected_base_oid: Some(base_oid.clone()),
            tasks: vec![
                SwarmTaskSnapshotInput {
                    task_id: "task-del".into(),
                    language: Some(LspLanguage::Rust),
                    worktree_root: wt_delete_file.display().to_string(),
                    base_oid: base_oid.clone(),
                    expected_head_oid: Some(base_oid.clone()),
                    declared_scopes: vec!["src/shared.rs".into()],
                    modified_paths: vec![],
                },
                SwarmTaskSnapshotInput {
                    task_id: "task-consumer".into(),
                    language: Some(LspLanguage::Rust),
                    worktree_root: wt_consumer.display().to_string(),
                    base_oid: base_oid.clone(),
                    expected_head_oid: Some(base_oid.clone()),
                    declared_scopes: vec!["src/consumer.rs".into()],
                    modified_paths: vec![],
                },
            ],
            timeout_ms: Some(5_000),
        },
    )
    .await
    .expect("evaluate deleted file");

    assert_eq!(del_adv.completeness, AnalysisCompleteness::Partial);
    assert_eq!(
        del_adv.pairs[0].kind,
        SwarmPairAdvisoryKind::PartialAnalysis
    );
    assert!(!del_adv.pairs[0].partial_reasons.is_empty());

    mgr.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
