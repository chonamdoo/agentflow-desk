use std::collections::BTreeMap;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use af_desk_db::DeskDb;
use http::{Method, StatusCode};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use tokio::sync::watch;
use uuid::Uuid;

use super::impact::PreEditImpactStatus;
use super::install::{
    ApprovalOrigin, BinaryOrigin, InstallApprovalRequest, InstallArtifactSource, InstallBinding,
    InstallLifecycleState, InstallPreviewInput, InstallSourceSpec, LspLanguage,
    StrictOfflineRejectSource, discover_installed_binary, verify_managed_binary_integrity,
    write_bytes_cancellable,
};
use super::jsonrpc::{
    DiagnosticsState, PositionEncoding, ReadQueryKind, convert_encoding_col_to_utf8,
    convert_utf8_col_to_encoding,
};
use super::path_guard::CanonicalWorktreeRoot;
use super::process::{EnforcementGrade, MemoryEnforcementPolicy, RssSampler, SystemRssSampler};
use super::routes::{LspRouteContext, try_handle_lsp};
use super::{
    BinarySpec, LspError, LspManager, LspManagerConfig, LspReadRequest, ManualClock,
    UNSHIP_TRIGGER, parse_off_flag,
};
use crate::config::HostMode;
use crate::providers::drivers::is_process_group_alive;

const FAKE_LSP_PY: &str = r#"import json, os, sys, threading, time

spawn_log = os.environ.get("FAKE_LSP_SPAWN_LOG", "")
encoding = os.environ.get("FAKE_LSP_ENCODING", "utf-16")
type_definition_enabled = os.environ.get("FAKE_LSP_TYPEDEF", "") == "1"
pull_disabled = os.environ.get("FAKE_LSP_NO_PULL", "") == "1"
send_lock = threading.Lock()
docs = {}
cancelled = set()
request_count = 0

if spawn_log:
    with open(spawn_log, "a", encoding="utf-8") as fh:
        fh.write(f"{os.getpid()}\n")

def send(obj):
    raw = json.dumps(obj).encode("utf-8")
    with send_lock:
        sys.stdout.buffer.write(f"Content-Length: {len(raw)}\r\n\r\n".encode("ascii") + raw)
        sys.stdout.buffer.flush()

def read_msg():
    content_len = None
    while True:
        line = sys.stdin.buffer.readline()
        if not line:
            return None
        s = line.decode("ascii", errors="replace").strip()
        if not s:
            break
        if ":" in s:
            k, v = s.split(":", 1)
            if k.strip().lower() == "content-length":
                content_len = int(v.strip())
    if not content_len:
        return None
    body = sys.stdin.buffer.read(content_len)
    if not body:
        return None
    return json.loads(body.decode("utf-8"))

while True:
    msg = read_msg()
    if msg is None:
        break
    method = msg.get("method")
    msg_id = msg.get("id")
    params = msg.get("params") or {}
    if method == "initialize":
        send({
            "jsonrpc": "2.0",
            "id": msg_id,
            "result": {
                "capabilities": {
                    "positionEncoding": encoding,
                    "definitionProvider": True,
                    "referencesProvider": True,
                    "documentSymbolProvider": True,
                    "workspaceSymbolProvider": True,
                    "typeDefinitionProvider": type_definition_enabled,
                }
            },
        })
    elif method == "initialized":
        pass
    elif method == "$/cancelRequest":
        cid = params.get("id")
        if cid is not None:
            cancelled.add(cid)
    elif method == "textDocument/didOpen":
        td = params.get("textDocument") or {}
        uri = td.get("uri", "")
        ver = td.get("version", 1)
        text = td.get("text", "")
        docs[uri] = (ver, text)
        if "DELAYED_PUSH" in text or "EMPTY_PUSH" in text:
            delayed_items = [] if "EMPTY_PUSH" in text else [{
                "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 5}},
                "severity": 1,
                "code": "PUSH01",
                "source": "fake-lsp-push",
                "message": f"delayed-v{ver}",
            }]
            threading.Timer(0.15, send, args=({
                "jsonrpc": "2.0",
                "method": "textDocument/publishDiagnostics",
                "params": {"uri": uri, "version": ver, "diagnostics": delayed_items},
            },)).start()
        if "CRASH_MID_WAIT" in text:
            threading.Timer(0.1, os._exit, args=(1,)).start()
        if "EMIT_DIAG" in text:
            send({
                "jsonrpc": "2.0",
                "method": "textDocument/publishDiagnostics",
                "params": {
                    "uri": uri,
                    "version": ver,
                    "diagnostics": [{
                        "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 4}},
                        "severity": 2,
                        "code": "W001",
                        "source": "fake-lsp",
                        "message": f"diag-v{ver}",
                    }],
                },
            })
    elif method == "textDocument/didChange":
        td = params.get("textDocument") or {}
        uri = td.get("uri", "")
        ver = td.get("version", 1)
        changes = params.get("contentChanges") or []
        text = changes[0].get("text", "") if changes else ""
        docs[uri] = (ver, text)
        if "STALE_TEST" in text:
            send({
                "jsonrpc": "2.0",
                "method": "textDocument/publishDiagnostics",
                "params": {
                    "uri": uri,
                    "version": 1,
                    "diagnostics": [{
                        "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 1}},
                        "severity": 1,
                        "code": "STALE",
                        "source": "fake-lsp",
                        "message": "stale-v1",
                    }],
                },
            })
            send({
                "jsonrpc": "2.0",
                "method": "textDocument/publishDiagnostics",
                "params": {
                    "uri": uri,
                    "version": ver,
                    "diagnostics": [{
                        "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 2}},
                        "severity": 1,
                        "code": "FRESH",
                        "source": "fake-lsp",
                        "message": f"fresh-v{ver}",
                    }],
                },
            })
    elif method == "textDocument/definition":
        request_count += 1
        uri = (params.get("textDocument") or {}).get("uri", "")
        pos = params.get("position") or {}
        ver, text = docs.get(uri, (1, ""))
        if "HUGE_HEADER_DOS" in text:
            sys.stdout.buffer.write(b"X-Oversized: " + (b"A" * 16384) + b"\r\n\r\n")
            sys.stdout.buffer.flush()
            time.sleep(0.5)
            continue
        if "WEDGE_STDIN" in text:
            time.sleep(30.0)
            continue
        if "SLOW_600" in text:
            time.sleep(0.60)
        if "SLOW_300" in text:
            time.sleep(0.30)
        if "SLOW_250" in text:
            time.sleep(0.25)
        if "TRY_SERVER_EDIT" in text:
            send({
                "jsonrpc": "2.0",
                "id": 9000 + request_count,
                "method": "workspace/applyEdit",
                "params": {"edit": {}},
            })
            _ = read_msg()
            send({
                "jsonrpc": "2.0",
                "id": 9500 + request_count,
                "method": "client/registerCapability",
                "params": {"registrations": []},
            })
            reg_reply = read_msg()
            assert reg_reply and (reg_reply.get("error") or {}).get("code") == -32601
        line = int(pos.get("line", 0))
        ch = int(pos.get("character", 0))
        send({
            "jsonrpc": "2.0",
            "id": msg_id,
            "result": [
                {
                    "uri": uri,
                    "range": {
                        "start": {"line": line, "character": ch},
                        "end": {"line": line, "character": ch + 1},
                    },
                },
                {
                    "uri": "file:///etc/passwd",
                    "range": {
                        "start": {"line": 0, "character": 0},
                        "end": {"line": 0, "character": 1},
                    },
                },
            ],
        })
    elif method == "textDocument/typeDefinition":
        uri = (params.get("textDocument") or {}).get("uri", "")
        base = uri.rsplit("/", 1)[0]
        send({
            "jsonrpc": "2.0",
            "id": msg_id,
            "result": [
                {
                    "targetUri": base + "/types.rs",
                    "targetRange": {
                        "start": {"line": 0, "character": 0},
                        "end": {"line": 0, "character": 20},
                    },
                    "targetSelectionRange": {
                        "start": {"line": 0, "character": 11},
                        "end": {"line": 0, "character": 17},
                    },
                },
                {
                    "targetUri": "file:///etc/passwd",
                    "targetRange": {
                        "start": {"line": 0, "character": 0},
                        "end": {"line": 0, "character": 1},
                    },
                },
            ],
        })
    elif method == "textDocument/references" and "MULTI_REF" in docs.get((params.get("textDocument") or {}).get("uri", ""), (1, ""))[1]:
        uri = (params.get("textDocument") or {}).get("uri", "")
        base = uri.rsplit("/", 1)[0]
        include_decl = bool((params.get("context") or {}).get("includeDeclaration"))
        def ref_at(target, line):
            return {
                "uri": target,
                "range": {
                    "start": {"line": line, "character": 0},
                    "end": {"line": line, "character": 3},
                },
            }
        refs = [
            ref_at(uri, 1),
            ref_at(base + "/a.rs", 0),
            ref_at(base + "/a.rs", 1),
            ref_at(base + "/a.rs", 1),
            ref_at(base + "/b.rs", 0),
            ref_at("file:///etc/passwd", 0),
        ]
        if include_decl:
            refs.append(ref_at(uri, 0))
        send({"jsonrpc": "2.0", "id": msg_id, "result": refs})
    elif method == "textDocument/references":
        uri = (params.get("textDocument") or {}).get("uri", "")
        pos = params.get("position") or {}
        line = int(pos.get("line", 0))
        ch = int(pos.get("character", 0))
        send({
            "jsonrpc": "2.0",
            "id": msg_id,
            "result": [{
                "uri": uri,
                "range": {
                    "start": {"line": line, "character": ch},
                    "end": {"line": line, "character": ch + 2},
                },
            }],
        })
    elif method == "textDocument/documentSymbol":
        uri = (params.get("textDocument") or {}).get("uri", "")
        _, text = docs.get(uri, (1, ""))
        first_word = text.split()[0] if text.split() else "empty"
        send({
            "jsonrpc": "2.0",
            "id": msg_id,
            "result": [{
                "name": first_word,
                "kind": 12,
                "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 3}},
                "selectionRange": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 3}},
                "children": [],
            }],
        })
    elif method == "workspace/symbol":
        q = params.get("query", "")
        items = []
        for uri, (_, text) in docs.items():
            if q in text:
                items.append({
                    "name": f"ws:{q}:{os.getpid()}",
                    "kind": 12,
                    "location": {
                        "uri": uri,
                        "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 1}},
                    },
                })
        send({"jsonrpc": "2.0", "id": msg_id, "result": items})
    elif method == "textDocument/diagnostic" and "CRASH_ON_PULL" in docs.get((params.get("textDocument") or {}).get("uri", ""), (1, ""))[1]:
        os._exit(1)
    elif method == "textDocument/diagnostic" and pull_disabled:
        send({"jsonrpc": "2.0", "id": msg_id, "error": {"code": -32601, "message": "Unhandled method textDocument/diagnostic"}})
    elif method == "textDocument/diagnostic":
        uri = (params.get("textDocument") or {}).get("uri", "")
        ver, text = docs.get(uri, (1, ""))
        items = []
        if "PULL_DIAG" in text:
            items.append({
                "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 3}},
                "severity": 1,
                "code": "E001",
                "source": "fake-lsp-pull",
                "message": f"pulled-v{ver}",
            })
        send({"jsonrpc": "2.0", "id": msg_id, "result": {"kind": "full", "items": items}})
    elif method == "shutdown":
        send({"jsonrpc": "2.0", "id": msg_id, "result": None})
    elif method == "exit":
        break
"#;

struct TempTestDir {
    root: PathBuf,
}

impl TempTestDir {
    pub fn new(label: &str) -> Self {
        let root = std::env::temp_dir().join(format!("af-lsp-test-{label}-{}", Uuid::new_v4()));
        fs::create_dir_all(&root).expect("create temp test dir");
        Self { root }
    }

    fn path(&self) -> &Path {
        &self.root
    }

    fn create_worktree(&self, name: &str, files: &[(&str, &str)]) -> PathBuf {
        let dir = self.root.join(name);
        fs::create_dir_all(&dir).expect("create worktree");
        for (rel, content) in files {
            let full = dir.join(rel);
            if let Some(parent) = full.parent() {
                fs::create_dir_all(parent).expect("create parent");
            }
            fs::write(&full, content).expect("write file");
        }
        dir
    }

    fn write_fake_lsp_wrapper(&self, spawn_log: &Path, encoding: &str) -> PathBuf {
        self.write_fake_lsp_wrapper_with_typedef(spawn_log, encoding, false)
    }

    fn write_fake_lsp_wrapper_with_typedef(
        &self,
        spawn_log: &Path,
        encoding: &str,
        type_definition: bool,
    ) -> PathBuf {
        self.write_fake_lsp_wrapper_with_flags(spawn_log, encoding, type_definition, false)
    }

    fn write_fake_lsp_wrapper_push_only(&self, spawn_log: &Path) -> PathBuf {
        self.write_fake_lsp_wrapper_with_flags(spawn_log, "utf-16", false, true)
    }

    fn write_fake_lsp_wrapper_with_flags(
        &self,
        spawn_log: &Path,
        encoding: &str,
        type_definition: bool,
        pull_disabled: bool,
    ) -> PathBuf {
        let script_path = self.root.join("fake_lsp.py");
        fs::write(&script_path, FAKE_LSP_PY).expect("write fake lsp script");
        let wrapper_path = self.root.join(format!("fake-lsp-{}.sh", Uuid::new_v4()));
        let wrapper = format!(
            "#!/bin/sh\nexport FAKE_LSP_SPAWN_LOG='{}'\nexport FAKE_LSP_ENCODING='{}'\nexport FAKE_LSP_TYPEDEF='{}'\nexport FAKE_LSP_NO_PULL='{}'\nexec python3 -u '{}'\n",
            spawn_log.display(),
            encoding,
            if type_definition { "1" } else { "0" },
            if pull_disabled { "1" } else { "0" },
            script_path.display()
        );
        fs::write(&wrapper_path, wrapper).expect("write wrapper");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&wrapper_path, fs::Permissions::from_mode(0o755))
                .expect("chmod wrapper");
        }
        wrapper_path
    }
}

impl Drop for TempTestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

struct MockRssSampler {
    values: Mutex<BTreeMap<u32, u64>>,
    default_bytes: AtomicU64,
}

impl MockRssSampler {
    pub fn new(default_bytes: u64) -> Self {
        Self {
            values: Mutex::new(BTreeMap::new()),
            default_bytes: AtomicU64::new(default_bytes),
        }
    }

    fn set_pid_rss(&self, pid: u32, bytes: u64) {
        self.values.lock().unwrap().insert(pid, bytes);
    }

    fn set_default_rss(&self, bytes: u64) {
        self.default_bytes.store(bytes, Ordering::Relaxed);
    }
}

impl RssSampler for MockRssSampler {
    fn sample_rss_bytes(&self, pid: u32, _pgid: Option<u32>) -> Option<u64> {
        let map = self.values.lock().unwrap();
        Some(
            map.get(&pid)
                .copied()
                .unwrap_or_else(|| self.default_bytes.load(Ordering::Relaxed)),
        )
    }
}

struct LocalFakeArtifactSource {
    payload: Vec<u8>,
    chunk_size: usize,
    chunk_delay: Duration,
    fetch_count: AtomicU64,
}

impl LocalFakeArtifactSource {
    pub fn new(payload: Vec<u8>, chunk_size: usize, chunk_delay: Duration) -> Self {
        Self {
            payload,
            chunk_size,
            chunk_delay,
            fetch_count: AtomicU64::new(0),
        }
    }

    fn fetches(&self) -> u64 {
        self.fetch_count.load(Ordering::Relaxed)
    }
}

impl InstallArtifactSource for LocalFakeArtifactSource {
    fn fetch_to_partial<'a>(
        &'a self,
        _source: &'a InstallSourceSpec,
        partial_path: &'a Path,
        cancel_rx: &'a mut watch::Receiver<bool>,
    ) -> std::pin::Pin<Box<dyn std::future::Future<Output = Result<u64, LspError>> + Send + 'a>>
    {
        self.fetch_count.fetch_add(1, Ordering::Relaxed);
        Box::pin(async move {
            write_bytes_cancellable(
                &self.payload,
                self.chunk_size,
                self.chunk_delay,
                partial_path,
                cancel_rx,
            )
            .await
        })
    }
}

fn sha256_hex_bytes(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

fn config_with_fake_rust(wrapper: PathBuf) -> LspManagerConfig {
    let mut overrides = BTreeMap::new();
    overrides.insert(
        LspLanguage::Rust,
        BinarySpec {
            binary: wrapper,
            args: Vec::new(),
        },
    );
    LspManagerConfig {
        disabled_override: Some(false),
        binary_overrides: overrides,
        ..LspManagerConfig::default()
    }
}

fn owner_binding(manager: &LspManager) -> InstallBinding {
    manager.install_binding_for("desktop_owner:local-human")
}

#[test]
fn class_b_constants_and_position_encoding_conversions() {
    assert!(!UNSHIP_TRIGGER.trim().is_empty());
    assert!(parse_off_flag(Some("1")));
    assert!(!parse_off_flag(Some("0")));
    assert!(!parse_off_flag(None));
    assert!(!EnforcementGrade::detect().supports_hard_memory_cap());

    let line = "let 가🦀x = 1;";
    let x_utf8_col = line.find('x').unwrap() as u32;
    let x_utf16_col = convert_utf8_col_to_encoding(line, x_utf8_col, PositionEncoding::Utf16);
    assert_eq!(x_utf16_col, 7);
    let roundtrip = convert_encoding_col_to_utf8(line, x_utf16_col, PositionEncoding::Utf16);
    assert_eq!(roundtrip, x_utf8_col);
    let x_utf32_col = convert_utf8_col_to_encoding(line, x_utf8_col, PositionEncoding::Utf32);
    assert_eq!(x_utf32_col, 6);
    assert_eq!(
        convert_encoding_col_to_utf8(line, x_utf32_col, PositionEncoding::Utf32),
        x_utf8_col
    );
}

#[tokio::test]
async fn singleflight_concurrent_same_key_spawns_once() {
    let tmp = TempTestDir::new("singleflight");
    let data_dir = tmp.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let wt = tmp.create_worktree("wt-a", &[("src/lib.rs", "pub fn alpha() {}\n")]);
    let spawn_log = tmp.path().join("spawns.log");
    let wrapper = tmp.write_fake_lsp_wrapper(&spawn_log, "utf-16");

    let (_tx, rx) = watch::channel(false);
    let manager = LspManager::start_with_options(
        data_dir,
        "test-host".to_string(),
        config_with_fake_rust(wrapper),
        Arc::new(SystemRssSampler),
        Arc::new(StrictOfflineRejectSource),
        rx,
        None,
    );

    let mut handles = Vec::new();
    for _ in 0..8 {
        let mgr = Arc::clone(&manager);
        let root_str = wt.display().to_string();
        handles.push(tokio::spawn(async move {
            mgr.query(LspReadRequest {
                language: LspLanguage::Rust,
                worktree_root: root_str,
                operation: ReadQueryKind::Definition,
                raw_method: None,
                path: Some("src/lib.rs".to_string()),
                line: Some(0),
                character: Some(4),
                include_declaration: None,
                query: None,
                buffer_text: None,
                timeout_ms: Some(5_000),
            })
            .await
        }));
    }

    let mut pids = Vec::new();
    for h in handles {
        let resp = h.await.unwrap().expect("singleflight query succeeds");
        pids.push(resp.pid);
        assert_eq!(resp.locations.len(), 1);
        assert_eq!(resp.locations[0].path, "src/lib.rs");
    }
    assert!(pids.iter().all(|&p| p == pids[0]));

    let status = manager.status().await;
    assert_eq!(status.total_spawns, 1);
    assert_eq!(status.active_instances, 1);
    assert!(!status.af_worker_connected);

    let log_lines: Vec<_> = fs::read_to_string(&spawn_log)
        .unwrap()
        .lines()
        .map(ToOwned::to_owned)
        .collect();
    assert_eq!(log_lines.len(), 1);

    manager.shutdown().await;
}

#[tokio::test]
async fn worktree_and_buffer_isolation_never_shared() {
    let tmp = TempTestDir::new("isolation");
    let data_dir = tmp.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let wt_a = tmp.create_worktree("wt-a", &[("src/lib.rs", "alpha_token\n")]);
    let wt_b = tmp.create_worktree("wt-b", &[("src/lib.rs", "beta_token\n")]);
    let spawn_log = tmp.path().join("spawns.log");
    let wrapper = tmp.write_fake_lsp_wrapper(&spawn_log, "utf-8");

    let (_tx, rx) = watch::channel(false);
    let manager = LspManager::start_with_options(
        data_dir,
        "test-host".to_string(),
        config_with_fake_rust(wrapper),
        Arc::new(SystemRssSampler),
        Arc::new(StrictOfflineRejectSource),
        rx,
        None,
    );

    let sym_a = manager
        .query(LspReadRequest {
            language: LspLanguage::Rust,
            worktree_root: wt_a.display().to_string(),
            operation: ReadQueryKind::DocumentSymbols,
            raw_method: None,
            path: Some("src/lib.rs".to_string()),
            line: None,
            character: None,
            include_declaration: None,
            query: None,
            buffer_text: Some("buf_only_in_wt_a".to_string()),
            timeout_ms: Some(5_000),
        })
        .await
        .expect("wt_a symbols");

    let sym_b = manager
        .query(LspReadRequest {
            language: LspLanguage::Rust,
            worktree_root: wt_b.display().to_string(),
            operation: ReadQueryKind::DocumentSymbols,
            raw_method: None,
            path: Some("src/lib.rs".to_string()),
            line: None,
            character: None,
            include_declaration: None,
            query: None,
            buffer_text: Some("buf_only_in_wt_b".to_string()),
            timeout_ms: Some(5_000),
        })
        .await
        .expect("wt_b symbols");

    assert_ne!(sym_a.pid, sym_b.pid);
    assert_eq!(sym_a.symbols[0].name, "buf_only_in_wt_a");
    assert_eq!(sym_b.symbols[0].name, "buf_only_in_wt_b");

    let ws_a = manager
        .query(LspReadRequest {
            language: LspLanguage::Rust,
            worktree_root: wt_a.display().to_string(),
            operation: ReadQueryKind::WorkspaceSymbols,
            raw_method: None,
            path: None,
            line: None,
            character: None,
            include_declaration: None,
            query: Some("buf_only_in_wt_b".to_string()),
            buffer_text: None,
            timeout_ms: Some(5_000),
        })
        .await
        .expect("ws_a query");
    assert!(ws_a.symbols.is_empty());

    let status = manager.status().await;
    assert_eq!(status.active_instances, 2);
    assert_ne!(status.instances[0].cache_dir, status.instances[1].cache_dir);
    assert!(!Path::new(&status.instances[0].cache_dir).starts_with(&wt_a));
    assert!(!Path::new(&status.instances[1].cache_dir).starts_with(&wt_b));

    manager.shutdown().await;
}

#[tokio::test]
async fn readonly_bridge_utf16_buffer_normalization_server_reject_and_path_guards() {
    let tmp = TempTestDir::new("bridge-guards");
    let data_dir = tmp.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let outside = tmp.path().join("outside.rs");
    fs::write(&outside, "secret").unwrap();
    let wt = tmp.create_worktree(
        "wt-a",
        &[
            ("src/lib.rs", "short\n"),
            (".git/config", "[core]\n"),
            (".agent-flow/state.json", "{}\n"),
            (".env", "SECRET=1\n"),
        ],
    );
    #[cfg(unix)]
    std::os::unix::fs::symlink(&outside, wt.join("src/link.rs")).unwrap();

    let spawn_log = tmp.path().join("spawns.log");
    let wrapper = tmp.write_fake_lsp_wrapper(&spawn_log, "utf-16");
    let (_tx, rx) = watch::channel(false);
    let manager = LspManager::start_with_options(
        data_dir,
        "test-host".to_string(),
        config_with_fake_rust(wrapper),
        Arc::new(SystemRssSampler),
        Arc::new(StrictOfflineRejectSource),
        rx,
        None,
    );

    let unsaved_buf = "fn disk_differs() {}\nlet 가🦀target = 1; TRY_SERVER_EDIT PULL_DIAG\n";
    let line1 = "let 가🦀target = 1; TRY_SERVER_EDIT PULL_DIAG";
    let target_utf8_col = line1.find("target").unwrap() as u32;
    let def = manager
        .query(LspReadRequest {
            language: LspLanguage::Rust,
            worktree_root: wt.display().to_string(),
            operation: ReadQueryKind::Definition,
            raw_method: None,
            path: Some("src/lib.rs".to_string()),
            line: Some(1),
            character: Some(target_utf8_col),
            include_declaration: None,
            query: None,
            buffer_text: Some(unsaved_buf.to_string()),
            timeout_ms: Some(5_000),
        })
        .await
        .expect("definition against unsaved unicode buffer succeeds");
    assert_eq!(def.position_encoding, PositionEncoding::Utf16);
    assert_eq!(def.locations.len(), 1);
    assert_eq!(def.locations[0].range.start_line, 1);
    assert_eq!(def.locations[0].range.start_character, target_utf8_col);
    assert_eq!(def.locations[0].range.encoding, "utf-8");

    let refs = manager
        .query(LspReadRequest {
            language: LspLanguage::Rust,
            worktree_root: wt.display().to_string(),
            operation: ReadQueryKind::References,
            raw_method: None,
            path: Some("src/lib.rs".to_string()),
            line: Some(1),
            character: Some(target_utf8_col),
            include_declaration: Some(true),
            query: None,
            buffer_text: Some(unsaved_buf.to_string()),
            timeout_ms: Some(5_000),
        })
        .await
        .expect("references succeed");
    assert_eq!(refs.locations.len(), 1);
    assert_eq!(refs.locations[0].range.start_character, target_utf8_col);

    let diag = manager
        .query(LspReadRequest {
            language: LspLanguage::Rust,
            worktree_root: wt.display().to_string(),
            operation: ReadQueryKind::Diagnostics,
            raw_method: None,
            path: Some("src/lib.rs".to_string()),
            line: None,
            character: None,
            include_declaration: None,
            query: None,
            buffer_text: Some(unsaved_buf.to_string()),
            timeout_ms: Some(5_000),
        })
        .await
        .expect("diagnostics succeed");
    assert_eq!(diag.diagnostics.len(), 1);
    assert_eq!(diag.diagnostics[0].code.as_deref(), Some("E001"));
    assert!(diag.diagnostics_generation.unwrap_or(0) >= 1);

    let status = manager.status().await;
    assert!(status.blocked_server_edits >= 2);

    for bad_method in [
        "workspace/applyEdit",
        "textDocument/rename",
        "workspace/executeCommand",
        "custom/unknownMethod",
    ] {
        let err = manager
            .query(LspReadRequest {
                language: LspLanguage::Rust,
                worktree_root: wt.display().to_string(),
                operation: ReadQueryKind::Definition,
                raw_method: Some(bad_method.to_string()),
                path: Some("src/lib.rs".to_string()),
                line: Some(0),
                character: Some(0),
                include_declaration: None,
                query: None,
                buffer_text: None,
                timeout_ms: Some(5_000),
            })
            .await
            .expect_err("non-allowlisted method must be rejected");
        assert_eq!(err.status, StatusCode::FORBIDDEN);
        assert_eq!(err.code, "lsp_write_forbidden");
    }

    let mut bad_paths = vec![
        "../outside.rs".to_string(),
        outside.display().to_string(),
        ".git/config".to_string(),
        ".agent-flow/state.json".to_string(),
        ".env".to_string(),
    ];
    #[cfg(unix)]
    bad_paths.push("src/link.rs".to_string());

    for bad_path in bad_paths {
        let err = manager
            .query(LspReadRequest {
                language: LspLanguage::Rust,
                worktree_root: wt.display().to_string(),
                operation: ReadQueryKind::Definition,
                raw_method: None,
                path: Some(bad_path.clone()),
                line: Some(0),
                character: Some(0),
                include_declaration: None,
                query: None,
                buffer_text: None,
                timeout_ms: Some(5_000),
            })
            .await
            .expect_err("path escape or protected file must be rejected");
        assert_eq!(err.status, StatusCode::FORBIDDEN, "path={bad_path}");
    }

    manager.shutdown().await;
}

#[tokio::test]
async fn timeout_cancels_request_and_discards_late_response() {
    let tmp = TempTestDir::new("late-response");
    let data_dir = tmp.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let wt = tmp.create_worktree("wt-a", &[("src/lib.rs", "SLOW_250\n")]);
    let spawn_log = tmp.path().join("spawns.log");
    let wrapper = tmp.write_fake_lsp_wrapper(&spawn_log, "utf-16");

    let (_tx, rx) = watch::channel(false);
    let manager = LspManager::start_with_options(
        data_dir,
        "test-host".to_string(),
        config_with_fake_rust(wrapper),
        Arc::new(SystemRssSampler),
        Arc::new(StrictOfflineRejectSource),
        rx,
        None,
    );

    let err = manager
        .query(LspReadRequest {
            language: LspLanguage::Rust,
            worktree_root: wt.display().to_string(),
            operation: ReadQueryKind::Definition,
            raw_method: None,
            path: Some("src/lib.rs".to_string()),
            line: Some(0),
            character: Some(0),
            include_declaration: None,
            query: None,
            buffer_text: None,
            timeout_ms: Some(60),
        })
        .await
        .expect_err("slow request must time out");
    assert_eq!(err.status, StatusCode::GATEWAY_TIMEOUT);
    assert_eq!(err.code, "lsp_request_timeout");

    tokio::time::sleep(Duration::from_millis(320)).await;
    let status = manager.status().await;
    assert!(status.discarded_late_responses >= 1);

    let fast = manager
        .query(LspReadRequest {
            language: LspLanguage::Rust,
            worktree_root: wt.display().to_string(),
            operation: ReadQueryKind::Definition,
            raw_method: None,
            path: Some("src/lib.rs".to_string()),
            line: Some(0),
            character: Some(0),
            include_declaration: None,
            query: None,
            buffer_text: Some("fast_now".to_string()),
            timeout_ms: Some(5_000),
        })
        .await
        .expect("subsequent fast query succeeds");
    assert_eq!(fast.locations.len(), 1);

    manager.shutdown().await;
}

#[tokio::test]
async fn oversized_header_dos_and_wedged_server_shutdown_do_not_stall() {
    let tmp = TempTestDir::new("dos-wedge");
    let data_dir = tmp.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let wt_dos = tmp.create_worktree("wt-dos", &[("src/lib.rs", "HUGE_HEADER_DOS\n")]);
    let wt_wedge = tmp.create_worktree("wt-wedge", &[("src/lib.rs", "WEDGE_STDIN\n")]);
    let spawn_log = tmp.path().join("spawns.log");
    let wrapper = tmp.write_fake_lsp_wrapper(&spawn_log, "utf-16");

    let (_tx, rx) = watch::channel(false);
    let manager = LspManager::start_with_options(
        data_dir,
        "test-host".to_string(),
        config_with_fake_rust(wrapper),
        Arc::new(SystemRssSampler),
        Arc::new(StrictOfflineRejectSource),
        rx,
        None,
    );

    let dos_err = manager
        .query(LspReadRequest {
            language: LspLanguage::Rust,
            worktree_root: wt_dos.display().to_string(),
            operation: ReadQueryKind::Definition,
            raw_method: None,
            path: Some("src/lib.rs".to_string()),
            line: Some(0),
            character: Some(0),
            include_declaration: None,
            query: None,
            buffer_text: None,
            timeout_ms: Some(3_000),
        })
        .await
        .expect_err("oversized header must close connection fail-closed");
    assert_eq!(dos_err.code, "lsp_connection_closed");
    assert_eq!(manager.status().await.active_instances, 0);

    let wedge_err = manager
        .query(LspReadRequest {
            language: LspLanguage::Rust,
            worktree_root: wt_wedge.display().to_string(),
            operation: ReadQueryKind::Definition,
            raw_method: None,
            path: Some("src/lib.rs".to_string()),
            line: Some(0),
            character: Some(0),
            include_declaration: None,
            query: None,
            buffer_text: None,
            timeout_ms: Some(80),
        })
        .await
        .expect_err("wedged server must time out cleanly");
    assert_eq!(wedge_err.code, "lsp_request_timeout");

    let stop_start = Instant::now();
    manager.shutdown().await;
    assert!(
        stop_start.elapsed() < Duration::from_secs(4),
        "shutdown stalled on wedged LSP server"
    );
}

#[tokio::test]
async fn diagnostics_generation_discards_stale_version() {
    let tmp = TempTestDir::new("stale-diag");
    let data_dir = tmp.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let wt = tmp.create_worktree("wt-a", &[("src/lib.rs", "EMIT_DIAG v1\n")]);
    let spawn_log = tmp.path().join("spawns.log");
    let wrapper = tmp.write_fake_lsp_wrapper(&spawn_log, "utf-16");

    let (_tx, rx) = watch::channel(false);
    let manager = LspManager::start_with_options(
        data_dir,
        "test-host".to_string(),
        config_with_fake_rust(wrapper),
        Arc::new(SystemRssSampler),
        Arc::new(StrictOfflineRejectSource),
        rx,
        None,
    );

    let _ = manager
        .query(LspReadRequest {
            language: LspLanguage::Rust,
            worktree_root: wt.display().to_string(),
            operation: ReadQueryKind::DocumentSymbols,
            raw_method: None,
            path: Some("src/lib.rs".to_string()),
            line: None,
            character: None,
            include_declaration: None,
            query: None,
            buffer_text: Some("EMIT_DIAG v1".to_string()),
            timeout_ms: Some(5_000),
        })
        .await
        .unwrap();

    let _ = manager
        .query(LspReadRequest {
            language: LspLanguage::Rust,
            worktree_root: wt.display().to_string(),
            operation: ReadQueryKind::DocumentSymbols,
            raw_method: None,
            path: Some("src/lib.rs".to_string()),
            line: None,
            character: None,
            include_declaration: None,
            query: None,
            buffer_text: Some("STALE_TEST v2".to_string()),
            timeout_ms: Some(5_000),
        })
        .await
        .unwrap();

    tokio::time::sleep(Duration::from_millis(80)).await;

    let diag = manager
        .query(LspReadRequest {
            language: LspLanguage::Rust,
            worktree_root: wt.display().to_string(),
            operation: ReadQueryKind::Diagnostics,
            raw_method: None,
            path: Some("src/lib.rs".to_string()),
            line: None,
            character: None,
            include_declaration: None,
            query: None,
            buffer_text: Some("STALE_TEST v2".to_string()),
            timeout_ms: Some(5_000),
        })
        .await
        .expect("fresh diagnostics returned");

    assert_eq!(diag.document_version, Some(2));
    assert_eq!(diag.diagnostics.len(), 1);
    assert_eq!(diag.diagnostics[0].code.as_deref(), Some("FRESH"));
    assert_eq!(diag.diagnostics[0].message, "fresh-v2");

    let status = manager.status().await;
    assert!(status.discarded_stale_diagnostics >= 1);

    manager.shutdown().await;
}

#[tokio::test]
async fn inflight_kept_alive_and_idle_reaped_with_real_rss_measurement() {
    let tmp = TempTestDir::new("idle-and-rss");
    let data_dir = tmp.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let wt = tmp.create_worktree("wt-a", &[("src/lib.rs", "fn fast() {}\n")]);
    let spawn_log = tmp.path().join("spawns.log");
    let wrapper = tmp.write_fake_lsp_wrapper(&spawn_log, "utf-16");

    let mut cfg = config_with_fake_rust(wrapper);
    cfg.idle_timeout = Duration::from_millis(140);
    cfg.reaper_interval = Duration::from_millis(30);

    let (_tx, rx) = watch::channel(false);
    let manager = LspManager::start_with_options(
        data_dir,
        "test-host".to_string(),
        cfg,
        Arc::new(SystemRssSampler),
        Arc::new(StrictOfflineRejectSource),
        rx,
        None,
    );

    let _warmup = manager
        .query(LspReadRequest {
            language: LspLanguage::Rust,
            worktree_root: wt.display().to_string(),
            operation: ReadQueryKind::Definition,
            raw_method: None,
            path: Some("src/lib.rs".to_string()),
            line: Some(0),
            character: Some(0),
            include_declaration: None,
            query: None,
            buffer_text: None,
            timeout_ms: Some(5_000),
        })
        .await
        .expect("warmup spawns instance");

    let mgr_clone = Arc::clone(&manager);
    let root_str = wt.display().to_string();
    let inflight = tokio::spawn(async move {
        mgr_clone
            .query(LspReadRequest {
                language: LspLanguage::Rust,
                worktree_root: root_str,
                operation: ReadQueryKind::Definition,
                raw_method: None,
                path: Some("src/lib.rs".to_string()),
                line: Some(0),
                character: Some(0),
                include_declaration: None,
                query: None,
                buffer_text: Some("SLOW_600\n".to_string()),
                timeout_ms: Some(5_000),
            })
            .await
    });

    let active_deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let st = manager.status().await;
        if st.active_instances == 1 && st.instances[0].active_requests == 1 {
            break;
        }
        assert!(
            Instant::now() < active_deadline,
            "in-flight request did not start"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    tokio::time::sleep(Duration::from_millis(200)).await;
    let mid_status = manager.status().await;
    assert_eq!(mid_status.active_instances, 1);
    assert_eq!(mid_status.instances[0].active_requests, 1);
    assert_eq!(mid_status.idle_reaps, 0);
    let observed_rss = mid_status.instances[0].rss_bytes.unwrap_or(0);
    assert!(observed_rss > 0, "expected real OS RSS > 0");
    let observed_pgid = mid_status.instances[0].pgid;

    let res = inflight.await.unwrap().expect("in-flight query finishes");
    assert_eq!(res.locations.len(), 1);
    let idle_start = Instant::now();

    let deadline = Instant::now() + Duration::from_secs(3);
    loop {
        let st = manager.status().await;
        if st.active_instances == 0 && st.idle_reaps >= 1 {
            eprintln!(
                "LS1_MEASUREMENTS pid={} rss_bytes={} idle_reap_ms={} grade={:?}",
                res.pid,
                observed_rss,
                idle_start.elapsed().as_millis(),
                st.enforcement_grade
            );
            break;
        }
        assert!(
            Instant::now() < deadline,
            "idle reaper did not reap instance"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }

    #[cfg(unix)]
    if let Some(pgid) = observed_pgid {
        assert!(!is_process_group_alive(pgid));
    }

    manager.shutdown().await;
}

#[tokio::test]
async fn memory_rss_soft_lru_hard_global_busy_eviction_and_circuit_breaker() {
    let tmp = TempTestDir::new("rss-limits");
    let data_dir = tmp.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let wt_a = tmp.create_worktree("wt-a", &[("src/lib.rs", "fn a() {}\n")]);
    let wt_b = tmp.create_worktree("wt-b", &[("src/lib.rs", "fn b() {}\n")]);
    let spawn_log = tmp.path().join("spawns.log");
    let wrapper = tmp.write_fake_lsp_wrapper(&spawn_log, "utf-16");

    let sampler = Arc::new(MockRssSampler::new(50 * 1024 * 1024));
    let mut cfg = config_with_fake_rust(wrapper);
    cfg.per_instance_rss_limit_bytes = 100 * 1024 * 1024;
    cfg.global_rss_limit_bytes = 120 * 1024 * 1024;
    cfg.soft_eviction_ratio_pct = 80;
    cfg.circuit_breaker_threshold = 2;

    let (_tx, rx) = watch::channel(false);
    let manager = LspManager::start_with_options(
        data_dir,
        "test-host".to_string(),
        cfg,
        sampler.clone(),
        Arc::new(StrictOfflineRejectSource),
        rx,
        None,
    );

    let _ = manager
        .query(LspReadRequest {
            language: LspLanguage::Rust,
            worktree_root: wt_a.display().to_string(),
            operation: ReadQueryKind::Definition,
            raw_method: None,
            path: Some("src/lib.rs".to_string()),
            line: Some(0),
            character: Some(0),
            include_declaration: None,
            query: None,
            buffer_text: None,
            timeout_ms: Some(5_000),
        })
        .await
        .expect("wt_a spawns");
    let _ = manager
        .query(LspReadRequest {
            language: LspLanguage::Rust,
            worktree_root: wt_b.display().to_string(),
            operation: ReadQueryKind::Definition,
            raw_method: None,
            path: Some("src/lib.rs".to_string()),
            line: Some(0),
            character: Some(0),
            include_declaration: None,
            query: None,
            buffer_text: None,
            timeout_ms: Some(5_000),
        })
        .await
        .expect("wt_b spawns");

    let mgr_a = Arc::clone(&manager);
    let root_a = wt_a.display().to_string();
    let busy_a = tokio::spawn(async move {
        mgr_a
            .query(LspReadRequest {
                language: LspLanguage::Rust,
                worktree_root: root_a,
                operation: ReadQueryKind::Definition,
                raw_method: None,
                path: Some("src/lib.rs".to_string()),
                line: Some(0),
                character: Some(0),
                include_declaration: None,
                query: None,
                buffer_text: Some("SLOW_600\n".to_string()),
                timeout_ms: Some(5_000),
            })
            .await
    });
    let mgr_b = Arc::clone(&manager);
    let root_b = wt_b.display().to_string();
    let busy_b = tokio::spawn(async move {
        mgr_b
            .query(LspReadRequest {
                language: LspLanguage::Rust,
                worktree_root: root_b,
                operation: ReadQueryKind::Definition,
                raw_method: None,
                path: Some("src/lib.rs".to_string()),
                line: Some(0),
                character: Some(0),
                include_declaration: None,
                query: None,
                buffer_text: Some("SLOW_600\n".to_string()),
                timeout_ms: Some(5_000),
            })
            .await
    });

    let wait_both = Instant::now() + Duration::from_secs(3);
    let both_st = loop {
        let st = manager.status().await;
        if st.active_instances == 2 && st.instances.iter().all(|i| i.active_requests == 1) {
            break st;
        }
        assert!(
            Instant::now() < wait_both,
            "both busy instances did not start"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    };

    let canon_a = fs::canonicalize(&wt_a).unwrap().display().to_string();
    let canon_b = fs::canonicalize(&wt_b).unwrap().display().to_string();
    let pid_a = both_st
        .instances
        .iter()
        .find(|i| i.worktree_root == canon_a)
        .expect("wt_a active instance")
        .pid;
    let pid_b = both_st
        .instances
        .iter()
        .find(|i| i.worktree_root == canon_b)
        .expect("wt_b active instance")
        .pid;
    sampler.set_pid_rss(pid_a, 80 * 1024 * 1024);
    sampler.set_pid_rss(pid_b, 70 * 1024 * 1024);
    manager.enforce_rss_limits().await;
    let after_global_hard = manager.status().await;
    assert_eq!(after_global_hard.active_instances, 1);
    assert!(after_global_hard.memory_evictions >= 1);
    assert!(after_global_hard.degraded_keys.is_empty());

    let _ = busy_a.await;
    let _ = busy_b.await;

    let r_a2 = manager
        .query(LspReadRequest {
            language: LspLanguage::Rust,
            worktree_root: wt_a.display().to_string(),
            operation: ReadQueryKind::Definition,
            raw_method: None,
            path: Some("src/lib.rs".to_string()),
            line: Some(0),
            character: Some(0),
            include_declaration: None,
            query: None,
            buffer_text: Some("fn a2() {}\n".to_string()),
            timeout_ms: Some(5_000),
        })
        .await
        .unwrap();
    sampler.set_pid_rss(r_a2.pid, 150 * 1024 * 1024);
    manager.enforce_rss_limits().await;
    assert!(manager.status().await.degraded_keys.is_empty());

    let r_a3 = manager
        .query(LspReadRequest {
            language: LspLanguage::Rust,
            worktree_root: wt_a.display().to_string(),
            operation: ReadQueryKind::Definition,
            raw_method: None,
            path: Some("src/lib.rs".to_string()),
            line: Some(0),
            character: Some(0),
            include_declaration: None,
            query: None,
            buffer_text: Some("fn a3() {}\n".to_string()),
            timeout_ms: Some(5_000),
        })
        .await
        .expect("single per-instance OOM after global eviction must not open breaker");
    sampler.set_pid_rss(r_a3.pid, 150 * 1024 * 1024);
    manager.enforce_rss_limits().await;

    let degraded = manager
        .query(LspReadRequest {
            language: LspLanguage::Rust,
            worktree_root: wt_a.display().to_string(),
            operation: ReadQueryKind::Definition,
            raw_method: None,
            path: Some("src/lib.rs".to_string()),
            line: Some(0),
            character: Some(0),
            include_declaration: None,
            query: None,
            buffer_text: None,
            timeout_ms: Some(5_000),
        })
        .await
        .expect_err("circuit breaker must open after 2 per-instance OOM evictions");
    assert_eq!(degraded.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(degraded.code, "lsp_degraded_oom");
    assert_eq!(degraded.fallback, Some("Read/Grep/Glob"));

    let st2 = manager.status().await;
    assert_eq!(st2.degraded_keys.len(), 1);

    manager.shutdown().await;
}

#[tokio::test]
async fn concurrency_limit_evicts_idle_and_rejects_when_all_busy() {
    let tmp = TempTestDir::new("concurrency");
    let data_dir = tmp.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let wt_a = tmp.create_worktree("wt-a", &[("src/lib.rs", "SLOW_600\n")]);
    let wt_b = tmp.create_worktree("wt-b", &[("src/lib.rs", "fn b() {}\n")]);
    let spawn_log = tmp.path().join("spawns.log");
    let wrapper = tmp.write_fake_lsp_wrapper(&spawn_log, "utf-16");

    let mut cfg = config_with_fake_rust(wrapper);
    cfg.max_concurrent_instances = 1;

    let (_tx, rx) = watch::channel(false);
    let manager = LspManager::start_with_options(
        data_dir,
        "test-host".to_string(),
        cfg,
        Arc::new(MockRssSampler::new(10 * 1024 * 1024)),
        Arc::new(StrictOfflineRejectSource),
        rx,
        None,
    );

    let mgr_clone = Arc::clone(&manager);
    let root_a = wt_a.display().to_string();
    let busy_task = tokio::spawn(async move {
        mgr_clone
            .query(LspReadRequest {
                language: LspLanguage::Rust,
                worktree_root: root_a,
                operation: ReadQueryKind::Definition,
                raw_method: None,
                path: Some("src/lib.rs".to_string()),
                line: Some(0),
                character: Some(0),
                include_declaration: None,
                query: None,
                buffer_text: None,
                timeout_ms: Some(5_000),
            })
            .await
    });

    let wait_busy = Instant::now() + Duration::from_secs(3);
    loop {
        let st = manager.status().await;
        if st.active_instances == 1 && st.instances[0].active_requests == 1 {
            break;
        }
        assert!(
            Instant::now() < wait_busy,
            "busy task did not enter active state"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    let rejected = manager
        .query(LspReadRequest {
            language: LspLanguage::Rust,
            worktree_root: wt_b.display().to_string(),
            operation: ReadQueryKind::Definition,
            raw_method: None,
            path: Some("src/lib.rs".to_string()),
            line: Some(0),
            character: Some(0),
            include_declaration: None,
            query: None,
            buffer_text: None,
            timeout_ms: Some(5_000),
        })
        .await
        .expect_err("concurrency cap must reject while existing instance is busy");
    assert_eq!(rejected.status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(rejected.code, "lsp_concurrency_limit_reached");

    busy_task.await.unwrap().expect("busy task finishes");

    let allowed = manager
        .query(LspReadRequest {
            language: LspLanguage::Rust,
            worktree_root: wt_b.display().to_string(),
            operation: ReadQueryKind::Definition,
            raw_method: None,
            path: Some("src/lib.rs".to_string()),
            line: Some(0),
            character: Some(0),
            include_declaration: None,
            query: None,
            buffer_text: None,
            timeout_ms: Some(5_000),
        })
        .await
        .expect("idle instance evicted to allow wt_b");
    assert_eq!(allowed.locations.len(), 1);
    let st = manager.status().await;
    assert_eq!(st.active_instances, 1);
    assert!(st.concurrency_rejections >= 1);

    manager.shutdown().await;
}

#[tokio::test]
async fn policy_disable_when_hard_cap_unavailable_and_class_b_off() {
    let tmp = TempTestDir::new("policy-disable");
    let data_dir = tmp.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let wt = tmp.create_worktree("wt-a", &[("src/lib.rs", "fn a() {}\n")]);
    let spawn_log = tmp.path().join("spawns.log");
    let wrapper = tmp.write_fake_lsp_wrapper(&spawn_log, "utf-16");

    for grade in [
        EnforcementGrade::MacOsBestEffortPgid,
        EnforcementGrade::LinuxProcBestEffort,
    ] {
        let mut cfg = config_with_fake_rust(wrapper.clone());
        cfg.memory_policy = MemoryEnforcementPolicy::RequireHardCap;
        cfg.enforcement_grade_override = Some(grade);

        let (_tx1, rx1) = watch::channel(false);
        let strict_mgr = LspManager::start_with_options(
            data_dir.clone(),
            "test-host".to_string(),
            cfg,
            Arc::new(SystemRssSampler),
            Arc::new(StrictOfflineRejectSource),
            rx1,
            None,
        );

        let st = strict_mgr.status().await;
        assert!(st.policy_disabled);
        assert!(!st.enabled);

        let err = strict_mgr
            .query(LspReadRequest {
                language: LspLanguage::Rust,
                worktree_root: wt.display().to_string(),
                operation: ReadQueryKind::Definition,
                raw_method: None,
                path: Some("src/lib.rs".to_string()),
                line: Some(0),
                character: Some(0),
                include_declaration: None,
                query: None,
                buffer_text: None,
                timeout_ms: Some(5_000),
            })
            .await
            .expect_err("RequireHardCap without cgroup hard cap must disable policy");
        assert_eq!(err.status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(err.code, "lsp_policy_disabled");
        assert_eq!(err.fallback, Some("Read/Grep/Glob"));
        assert_eq!(strict_mgr.status().await.total_spawns, 0);
    }

    let mut off_cfg = config_with_fake_rust(wrapper);
    off_cfg.disabled_override = Some(true);
    let (_tx2, rx2) = watch::channel(false);
    let off_mgr = LspManager::start_with_options(
        data_dir,
        "test-host".to_string(),
        off_cfg,
        Arc::new(SystemRssSampler),
        Arc::new(StrictOfflineRejectSource),
        rx2,
        None,
    );
    let off_err = off_mgr
        .query(LspReadRequest {
            language: LspLanguage::Rust,
            worktree_root: wt.display().to_string(),
            operation: ReadQueryKind::Definition,
            raw_method: None,
            path: Some("src/lib.rs".to_string()),
            line: Some(0),
            character: Some(0),
            include_declaration: None,
            query: None,
            buffer_text: None,
            timeout_ms: Some(5_000),
        })
        .await
        .expect_err("Class B off must disable LSP");
    assert_eq!(off_err.code, "lsp_disabled");
    assert_eq!(off_mgr.status().await.total_spawns, 0);
}

#[tokio::test]
async fn preinstalled_path_priority_numeric_version_and_zero_unattended_auto_install() {
    let tmp = TempTestDir::new("path-discovery");
    let data_dir = tmp.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let wt = tmp.create_worktree("wt-a", &[("src/lib.rs", "fn a() {}\n")]);
    let fake_bin_dir = tmp.path().join("fake-path");
    fs::create_dir_all(&fake_bin_dir).unwrap();

    #[cfg(unix)]
    std::os::unix::fs::symlink(
        tmp.path().join("nonexistent-target"),
        fake_bin_dir.join("rust-analyzer"),
    )
    .unwrap();

    let path_override = OsString::from(fake_bin_dir.as_os_str());
    assert!(
        discover_installed_binary(&data_dir, LspLanguage::Rust, Some(&path_override)).is_none()
    );

    let cfg = LspManagerConfig {
        disabled_override: Some(false),
        path_override: Some(path_override.clone()),
        ..LspManagerConfig::default()
    };
    let artifact_source = Arc::new(LocalFakeArtifactSource::new(
        b"#!/bin/sh\nexit 0\n".to_vec(),
        16,
        Duration::ZERO,
    ));
    let (_tx, rx) = watch::channel(false);
    let manager = LspManager::start_with_options(
        data_dir.clone(),
        "test-host".to_string(),
        cfg,
        Arc::new(SystemRssSampler),
        artifact_source.clone(),
        rx,
        None,
    );

    let err = manager
        .query(LspReadRequest {
            language: LspLanguage::Rust,
            worktree_root: wt.display().to_string(),
            operation: ReadQueryKind::Definition,
            raw_method: None,
            path: Some("src/lib.rs".to_string()),
            line: Some(0),
            character: Some(0),
            include_declaration: None,
            query: None,
            buffer_text: None,
            timeout_ms: Some(5_000),
        })
        .await
        .expect_err("missing binary must fail without unattended auto-install");
    assert_eq!(err.code, "lsp_not_installed");
    assert_eq!(artifact_source.fetches(), 0);
    assert!(!data_dir.join("tools").exists());

    let managed_payload = b"#!/bin/sh\nexit 0\n";
    let managed_sha = {
        let mut h = Sha256::new();
        h.update(managed_payload);
        format!("{:x}", h.finalize())
    };
    for ver in ["v2.0.0", "v10.0.0", "1.9.0", "1.10.0"] {
        let dir = data_dir
            .join("tools")
            .join("lsp")
            .join("rust-analyzer")
            .join(ver);
        fs::create_dir_all(&dir).unwrap();
        let bin = dir.join("rust-analyzer");
        fs::write(&bin, managed_payload).unwrap();
        fs::write(format!("{}.sha256", bin.display()), &managed_sha).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).unwrap();
        }
    }
    let unpinned_dir = data_dir
        .join("tools")
        .join("lsp")
        .join("rust-analyzer")
        .join("v99.0.0");
    fs::create_dir_all(&unpinned_dir).unwrap();
    let unpinned_bin = unpinned_dir.join("rust-analyzer");
    fs::write(&unpinned_bin, managed_payload).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&unpinned_bin, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let managed =
        discover_installed_binary(&data_dir, LspLanguage::Rust, Some(&OsString::new())).unwrap();
    assert_eq!(managed.origin, BinaryOrigin::ManagedToolDir);
    assert!(managed.path.display().to_string().contains("v10.0.0"));

    let _ = fs::remove_file(fake_bin_dir.join("rust-analyzer"));
    let real_bin = fake_bin_dir.join("rust-analyzer");
    fs::write(&real_bin, b"#!/bin/sh\nexit 0\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&real_bin, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let found =
        discover_installed_binary(&data_dir, LspLanguage::Rust, Some(&path_override)).unwrap();
    assert_eq!(found.origin, BinaryOrigin::HostPath);
    assert_eq!(found.path, real_bin);

    manager.shutdown().await;
}

#[tokio::test]
async fn install_db_cas_url_prefix_hash_mismatch_model_reject_cancel_and_recovery() {
    let tmp = TempTestDir::new("install-flow");
    let data_dir = tmp.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let db = Arc::new(DeskDb::open(&data_dir.join("desk.sqlite"), None).expect("open db"));
    let fake_binary_bytes = b"#!/bin/sh\necho fake-rust-analyzer\n".to_vec();
    let valid_sha = sha256_hex_bytes(&fake_binary_bytes);
    let wrong_sha = "0".repeat(64);

    let valid_source = InstallSourceSpec {
        official_provider: "rust-lang/rust-analyzer".to_string(),
        https_url:
            "https://github.com/rust-lang/rust-analyzer/releases/download/2026-03-01/rust-analyzer"
                .to_string(),
        sha256: valid_sha.clone(),
        size_bytes: fake_binary_bytes.len() as u64,
    };

    let source_transport = Arc::new(LocalFakeArtifactSource::new(
        fake_binary_bytes.clone(),
        4,
        Duration::from_millis(15),
    ));
    let (_tx, rx) = watch::channel(false);
    let manager = LspManager::start_with_options(
        data_dir.clone(),
        "test-host".to_string(),
        LspManagerConfig {
            disabled_override: Some(false),
            ..LspManagerConfig::default()
        },
        Arc::new(SystemRssSampler),
        source_transport.clone(),
        rx,
        Some(Arc::clone(&db)),
    );
    let binding = owner_binding(&manager);

    let bad_ver = manager.installs().preview_install(
        &binding,
        InstallPreviewInput {
            language: LspLanguage::Rust,
            version: "latest".to_string(),
            source: valid_source.clone(),
        },
    );
    assert_eq!(bad_ver.unwrap_err().code, "unpinned_version_forbidden");

    let mut non_https = valid_source.clone();
    non_https.https_url = "http://github.com/rust-lang/rust-analyzer/bin".to_string();
    assert_eq!(
        manager
            .installs()
            .preview_install(
                &binding,
                InstallPreviewInput {
                    language: LspLanguage::Rust,
                    version: "2026-03-01".to_string(),
                    source: non_https,
                },
            )
            .unwrap_err()
            .code,
        "non_https_source_forbidden"
    );

    let mut encoded_traversal = valid_source.clone();
    encoded_traversal.https_url =
        "https://github.com/rust-lang/rust-analyzer/releases/download/%2e%2e/%2e%2e/attacker/evil/bin"
            .to_string();
    assert_eq!(
        manager
            .installs()
            .preview_install(
                &binding,
                InstallPreviewInput {
                    language: LspLanguage::Rust,
                    version: "2026-03-01".to_string(),
                    source: encoded_traversal,
                },
            )
            .unwrap_err()
            .code,
        "untrusted_source_host"
    );

    let mut ssrf_url = valid_source.clone();
    ssrf_url.https_url = "https://127.0.0.1/rust-analyzer".to_string();
    assert_eq!(
        manager
            .installs()
            .preview_install(
                &binding,
                InstallPreviewInput {
                    language: LspLanguage::Rust,
                    version: "2026-03-01".to_string(),
                    source: ssrf_url,
                },
            )
            .unwrap_err()
            .code,
        "ssrf_source_blocked"
    );

    for untrusted in [
        "https://evil.example.com/rust-analyzer",
        "https://github.com/attacker/evil/releases/download/v1/rust-analyzer",
    ] {
        let mut bad_src = valid_source.clone();
        bad_src.https_url = untrusted.to_string();
        assert_eq!(
            manager
                .installs()
                .preview_install(
                    &binding,
                    InstallPreviewInput {
                        language: LspLanguage::Rust,
                        version: "2026-03-01".to_string(),
                        source: bad_src,
                    },
                )
                .unwrap_err()
                .code,
            "untrusted_source_host"
        );
    }

    let proposal = manager
        .installs()
        .preview_install(
            &binding,
            InstallPreviewInput {
                language: LspLanguage::Rust,
                version: "2026-03-01".to_string(),
                source: valid_source.clone(),
            },
        )
        .expect("valid preview succeeds");
    assert_eq!(source_transport.fetches(), 0);
    assert!(!proposal.target_path.exists());
    assert_eq!(proposal.required_permissions.outbound_domain, "github.com");

    for bad_origin in [
        ApprovalOrigin::Model,
        ApprovalOrigin::Agent,
        ApprovalOrigin::A2uiCard,
        ApprovalOrigin::Unattended,
    ] {
        let err = manager
            .installs()
            .approve_and_install(
                &binding,
                InstallApprovalRequest {
                    approval_id: proposal.approval_id.clone(),
                    intent_hash: proposal.intent_hash.clone(),
                    origin: bad_origin,
                },
            )
            .await
            .expect_err("non-owner origin must be rejected");
        assert_eq!(err.status, StatusCode::FORBIDDEN);
        assert_eq!(err.code, "owner_approval_required");
    }

    for bad_actor in [
        "mobile:readonly",
        "mobile:standard",
        "qa:node",
        "model:opus",
        "ssh_attach:sess-1",
    ] {
        let bad_binding = InstallBinding {
            owner: bad_actor.to_string(),
            ..binding.clone()
        };
        let err = manager
            .installs()
            .approve_and_install(
                &bad_binding,
                InstallApprovalRequest {
                    approval_id: proposal.approval_id.clone(),
                    intent_hash: proposal.intent_hash.clone(),
                    origin: ApprovalOrigin::Owner,
                },
            )
            .await
            .expect_err("non-owner actor must be rejected");
        assert_eq!(err.status, StatusCode::FORBIDDEN);
        assert_eq!(err.code, "owner_approval_required");
    }

    let stale_gen_binding = InstallBinding {
        policy_generation: binding.policy_generation + 1,
        ..binding.clone()
    };
    let binding_err = manager
        .installs()
        .approve_and_install(
            &stale_gen_binding,
            InstallApprovalRequest {
                approval_id: proposal.approval_id.clone(),
                intent_hash: proposal.intent_hash.clone(),
                origin: ApprovalOrigin::Owner,
            },
        )
        .await
        .expect_err("policy generation drift must reject via DB CAS");
    assert_eq!(binding_err.status, StatusCode::CONFLICT);
    assert_eq!(binding_err.code, "install_binding_mismatch");
    assert_eq!(source_transport.fetches(), 0);

    let mut mismatch_source = valid_source.clone();
    mismatch_source.sha256 = wrong_sha;
    let bad_hash_prop = manager
        .installs()
        .preview_install(
            &binding,
            InstallPreviewInput {
                language: LspLanguage::Rust,
                version: "2026-03-01".to_string(),
                source: mismatch_source,
            },
        )
        .unwrap();
    let hash_err = manager
        .installs()
        .approve_and_install(
            &binding,
            InstallApprovalRequest {
                approval_id: bad_hash_prop.approval_id.clone(),
                intent_hash: bad_hash_prop.intent_hash.clone(),
                origin: ApprovalOrigin::Owner,
            },
        )
        .await
        .expect_err("checksum mismatch must fail closed");
    assert_eq!(hash_err.status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(hash_err.code, "checksum_mismatch");
    assert!(!bad_hash_prop.target_path.exists());
    assert!(!PathBuf::from(format!("{}.partial", bad_hash_prop.target_path.display())).exists());
    assert!(!PathBuf::from(format!("{}.sha256", bad_hash_prop.target_path.display())).exists());
    assert_eq!(manager.installs().active_install_count(), 0);

    let cancel_prop = manager
        .installs()
        .preview_install(
            &binding,
            InstallPreviewInput {
                language: LspLanguage::Rust,
                version: "2026-03-01".to_string(),
                source: valid_source.clone(),
            },
        )
        .unwrap();
    let installs_for_task = Arc::clone(manager.installs());
    let binding_for_task = binding.clone();
    let cancel_req = InstallApprovalRequest {
        approval_id: cancel_prop.approval_id.clone(),
        intent_hash: cancel_prop.intent_hash.clone(),
        origin: ApprovalOrigin::Owner,
    };
    let install_handle = tokio::spawn(async move {
        installs_for_task
            .approve_and_install(&binding_for_task, cancel_req)
            .await
    });
    tokio::time::sleep(Duration::from_millis(25)).await;
    let cancel_state = manager
        .installs()
        .cancel_install(&cancel_prop.approval_id)
        .expect("cancel active install");
    assert_eq!(cancel_state, InstallLifecycleState::Cancelled);
    let cancel_err = install_handle
        .await
        .unwrap()
        .expect_err("cancelled install must fail cleanly");
    assert_eq!(cancel_err.code, "install_cancelled");
    assert!(!cancel_prop.target_path.exists());
    assert!(!PathBuf::from(format!("{}.partial", cancel_prop.target_path.display())).exists());
    assert_eq!(manager.installs().active_install_count(), 0);
    assert_eq!(
        manager.installs().state_for(LspLanguage::Rust),
        InstallLifecycleState::Cancelled
    );

    let recovery_prop = manager
        .installs()
        .preview_install(
            &binding,
            InstallPreviewInput {
                language: LspLanguage::Rust,
                version: "2026-03-01".to_string(),
                source: valid_source,
            },
        )
        .unwrap();
    let installed = manager
        .installs()
        .approve_and_install(
            &binding,
            InstallApprovalRequest {
                approval_id: recovery_prop.approval_id.clone(),
                intent_hash: recovery_prop.intent_hash.clone(),
                origin: ApprovalOrigin::Owner,
            },
        )
        .await
        .expect("recovery install succeeds after failure and cancel");
    assert_eq!(installed.state, InstallLifecycleState::Installed);
    assert_eq!(installed.verified_sha256, valid_sha);
    assert!(installed.installed_path.is_file());
    assert!(!PathBuf::from(format!("{}.partial", installed.installed_path.display())).exists());

    let reuse_err = manager
        .installs()
        .approve_and_install(
            &binding,
            InstallApprovalRequest {
                approval_id: recovery_prop.approval_id,
                intent_hash: recovery_prop.intent_hash,
                origin: ApprovalOrigin::Owner,
            },
        )
        .await
        .expect_err("single-use DB CAS intent cannot be replayed");
    assert_eq!(reuse_err.status, StatusCode::CONFLICT);
    assert_eq!(reuse_err.code, "install_intent_expired_or_used");

    let discovered =
        discover_installed_binary(&data_dir, LspLanguage::Rust, Some(&OsString::new())).unwrap();
    assert_eq!(discovered.origin, BinaryOrigin::ManagedToolDir);
    assert_eq!(discovered.path, installed.installed_path);

    manager.shutdown().await;
}

#[tokio::test]
async fn routes_block_mobile_readonly_boot_hold_estop_and_non_lsp_prefix() {
    let tmp = TempTestDir::new("routes-auth");
    let data_dir = tmp.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let db = Arc::new(DeskDb::open(&data_dir.join("desk.sqlite"), None).expect("open test db"));
    let wt = tmp.create_worktree("wt-a", &[("src/lib.rs", "fn a() {}\n")]);
    let spawn_log = tmp.path().join("spawns.log");
    let wrapper = tmp.write_fake_lsp_wrapper(&spawn_log, "utf-16");

    let (_tx, rx) = watch::channel(false);
    let manager = LspManager::start_with_options(
        data_dir,
        "test-host".to_string(),
        config_with_fake_rust(wrapper),
        Arc::new(SystemRssSampler),
        Arc::new(StrictOfflineRejectSource),
        rx,
        Some(Arc::clone(&db)),
    );

    assert!(
        try_handle_lsp(
            &Method::GET,
            "/api/lsp-other",
            &LspRouteContext {
                manager: &manager,
                host_mode: HostMode::Normal,
                ingress_mode: &crate::auth::IngressMode::Local,
                actor: "mobile:readonly",
                body: &[],
                csp_host: None,
                skip_csp: true,
            },
        )
        .await
        .is_none()
    );

    let mobile_resp = try_handle_lsp(
        &Method::GET,
        "/api/lsp/status",
        &LspRouteContext {
            manager: &manager,
            host_mode: HostMode::Normal,
            ingress_mode: &crate::auth::IngressMode::Local,
            actor: "mobile:readonly",
            body: &[],
            csp_host: None,
            skip_csp: true,
        },
    )
    .await
    .expect("route matches");
    assert_eq!(mobile_resp.status(), StatusCode::FORBIDDEN);

    let query_body = serde_json::to_vec(&json!({
        "language": "rust",
        "worktreeRoot": wt.display().to_string(),
        "operation": "definition",
        "path": "src/lib.rs",
        "line": 0,
        "character": 0
    }))
    .unwrap();

    let hold_resp = try_handle_lsp(
        &Method::POST,
        "/api/lsp/query",
        &LspRouteContext {
            manager: &manager,
            host_mode: HostMode::BootHold,
            ingress_mode: &crate::auth::IngressMode::Local,
            actor: "desktop_owner:local-human",
            body: &query_body,
            csp_host: None,
            skip_csp: true,
        },
    )
    .await
    .expect("route matches");
    assert_eq!(hold_resp.status(), StatusCode::CONFLICT);

    let ok_resp = try_handle_lsp(
        &Method::POST,
        "/api/lsp/query",
        &LspRouteContext {
            manager: &manager,
            host_mode: HostMode::Normal,
            ingress_mode: &crate::auth::IngressMode::Local,
            actor: "desktop_owner:local-human",
            body: &query_body,
            csp_host: None,
            skip_csp: true,
        },
    )
    .await
    .expect("route matches");
    assert_eq!(ok_resp.status(), StatusCode::OK);
    assert_eq!(manager.status().await.active_instances, 1);

    db.set_estop(true).expect("enable estop");
    let estop_resp = try_handle_lsp(
        &Method::POST,
        "/api/lsp/query",
        &LspRouteContext {
            manager: &manager,
            host_mode: HostMode::Normal,
            ingress_mode: &crate::auth::IngressMode::Local,
            actor: "desktop_owner:local-human",
            body: &query_body,
            csp_host: None,
            skip_csp: true,
        },
    )
    .await
    .expect("route matches");
    assert_eq!(estop_resp.status(), StatusCode::FORBIDDEN);
    let estop_body: Value = serde_json::from_slice(
        &http_body_util::BodyExt::collect(estop_resp.into_body())
            .await
            .unwrap()
            .to_bytes(),
    )
    .unwrap();
    assert_eq!(estop_body["error"]["code"], "estop_active");
    assert_eq!(manager.status().await.active_instances, 0);

    let auth_cfg = crate::auth::AuthConfig::new("tok".to_string(), 0, &[]);
    let cds_req = http::Request::builder()
        .method(Method::GET)
        .uri("/api/lsp/status")
        .header(http::header::HOST, "desk.example.ts.net")
        .header(http::header::AUTHORIZATION, "Bearer cds_testtoken")
        .body(())
        .unwrap();
    let (parts, _) = cds_req.into_parts();
    let ingress = crate::auth::IngressMode::TailscaleServe {
        host: "desk.example.ts.net".to_string(),
    };
    let decision = crate::auth::authorize_request_with_verifiers_and_mode(
        &parts,
        Some(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST)),
        &auth_cfg,
        false,
        crate::auth::AuthVerifiers {
            cds_bearer: Some(&|_token, _host| Some("mobile:readonly".to_string())),
            ..crate::auth::AuthVerifiers::default()
        },
        &ingress,
    );
    match decision {
        crate::auth::AuthDecision::Respond(resp) => {
            assert_eq!(resp.status(), StatusCode::FORBIDDEN);
        }
        crate::auth::AuthDecision::Allow { .. } | crate::auth::AuthDecision::ProxyOnly { .. } => {
            panic!("expected mobile:readonly /api/lsp reject")
        }
    }

    let ok_status = try_handle_lsp(
        &Method::GET,
        "/api/lsp/status",
        &LspRouteContext {
            manager: &manager,
            host_mode: HostMode::Normal,
            ingress_mode: &crate::auth::IngressMode::Local,
            actor: "desktop_owner:local-human",
            body: &[],
            csp_host: None,
            skip_csp: true,
        },
    )
    .await
    .unwrap();
    assert_eq!(ok_status.status(), StatusCode::OK);
    let body_bytes = http_body_util::BodyExt::collect(ok_status.into_body())
        .await
        .unwrap()
        .to_bytes();
    let parsed: Value = serde_json::from_slice(&body_bytes).unwrap();
    assert_eq!(parsed["afWorkerConnected"], Value::Bool(false));

    manager.shutdown().await;
}

#[tokio::test]
async fn negative_rejection_codes_ssh_attach_and_binary_tamper_guards() {
    let tmp = TempTestDir::new("neg-codes");
    let data_dir = tmp.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let outside = tmp.path().join("outside.rs");
    fs::write(&outside, "secret").unwrap();
    let wt = tmp.create_worktree(
        "wt-a",
        &[("src/lib.rs", "fn a() {}\n"), (".git/config", "[core]\n")],
    );
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&outside, wt.join("src/esc.rs")).unwrap();
        let alias_dir = tmp.path().join("wt-alias");
        std::os::unix::fs::symlink(&wt, &alias_dir).unwrap();
        let root_check = CanonicalWorktreeRoot::parse(&wt.display().to_string()).unwrap();
        let non_canon_symlink = alias_dir.join("src/esc.rs");
        assert_eq!(
            root_check
                .resolve_document(&non_canon_symlink.display().to_string())
                .unwrap_err()
                .code,
            "symlink_escape_blocked"
        );
    }

    assert!(crate::auth::is_ssh_attach_denied_path(
        &Method::GET,
        "/api/lsp/status"
    ));
    assert!(crate::auth::is_ssh_attach_denied_path(
        &Method::POST,
        "/api/lsp/query"
    ));

    assert_eq!(
        LspLanguage::parse("cobol").unwrap_err().code,
        "unsupported_language"
    );
    assert_eq!(
        CanonicalWorktreeRoot::parse("relative/path")
            .unwrap_err()
            .code,
        "invalid_worktree_root"
    );
    let root = CanonicalWorktreeRoot::parse(&wt.display().to_string()).unwrap();
    assert_eq!(
        root.resolve_document("").unwrap_err().code,
        "invalid_document_path"
    );
    assert_eq!(
        root.resolve_document("../outside.rs").unwrap_err().code,
        "path_traversal_blocked"
    );
    assert_eq!(
        root.resolve_document(&outside.display().to_string())
            .unwrap_err()
            .code,
        "path_escape_blocked"
    );
    assert_eq!(
        root.resolve_document(".git/config").unwrap_err().code,
        "protected_path_blocked"
    );
    assert_eq!(
        root.resolve_document("src/missing.rs").unwrap_err().code,
        "document_not_found"
    );
    #[cfg(unix)]
    assert_eq!(
        root.resolve_document("src/esc.rs").unwrap_err().code,
        "symlink_escape_blocked"
    );

    let fake_bytes = b"#!/bin/sh\nexit 0\n".to_vec();
    let valid_sha = sha256_hex_bytes(&fake_bytes);
    let slow_src = Arc::new(LocalFakeArtifactSource::new(
        fake_bytes.clone(),
        2,
        Duration::from_millis(20),
    ));
    let spawn_log = tmp.path().join("spawns.log");
    let wrapper = tmp.write_fake_lsp_wrapper(&spawn_log, "utf-16");
    let (_tx, rx) = watch::channel(false);
    let manager = LspManager::start_with_options(
        data_dir.clone(),
        "test-host".to_string(),
        config_with_fake_rust(wrapper),
        Arc::new(SystemRssSampler),
        slow_src,
        rx,
        None,
    );
    let binding = owner_binding(&manager);

    let ssh_resp = try_handle_lsp(
        &Method::GET,
        "/api/lsp/status",
        &LspRouteContext {
            manager: &manager,
            host_mode: HostMode::Normal,
            ingress_mode: &crate::auth::IngressMode::SshAttach { attach_port: 49152 },
            actor: "ssh_attach:sess-1",
            body: &[],
            csp_host: None,
            skip_csp: true,
        },
    )
    .await
    .unwrap();
    assert_eq!(ssh_resp.status(), StatusCode::FORBIDDEN);
    let ssh_body: Value = serde_json::from_slice(
        &http_body_util::BodyExt::collect(ssh_resp.into_body())
            .await
            .unwrap()
            .to_bytes(),
    )
    .unwrap();
    assert_eq!(ssh_body["error"]["code"], "lsp_owner_required");

    let tailscale_resp = try_handle_lsp(
        &Method::GET,
        "/api/lsp/status",
        &LspRouteContext {
            manager: &manager,
            host_mode: HostMode::Normal,
            ingress_mode: &crate::auth::IngressMode::TailscaleServe {
                host: "desk.ts.net".to_string(),
            },
            actor: "desktop_owner:local-human",
            body: &[],
            csp_host: None,
            skip_csp: true,
        },
    )
    .await
    .unwrap();
    assert_eq!(tailscale_resp.status(), StatusCode::FORBIDDEN);

    let defer_preview = manager
        .installs()
        .preview_install(
            &binding,
            InstallPreviewInput {
                language: LspLanguage::Rust,
                version: "2026-01-01".to_string(),
                source: InstallSourceSpec {
                    official_provider: "github.com/rust-lang/rust-analyzer".to_string(),
                    https_url:
                        "https://github.com/rust-lang/rust-analyzer/releases/download/2026-01-01/rust-analyzer"
                            .to_string(),
                    sha256: valid_sha.clone(),
                    size_bytes: fake_bytes.len() as u64,
                },
            },
        )
        .expect("preview for defer binding check");
    let mut wrong_host_binding = binding.clone();
    wrong_host_binding.host = "other-host".to_string();
    assert_eq!(
        manager
            .installs()
            .defer_install(&wrong_host_binding, &defer_preview.approval_id)
            .expect_err("defer with mismatched host binding must fail")
            .code,
        "install_binding_mismatch"
    );
    assert_eq!(
        manager
            .installs()
            .continue_without_lsp(
                &wrong_host_binding,
                Some(&defer_preview.approval_id),
                Some(LspLanguage::Rust),
            )
            .expect_err("continue_without_lsp with mismatched host binding must fail")
            .code,
        "install_binding_mismatch"
    );
    assert!(
        manager
            .installs()
            .peek_pending_intent(&defer_preview.approval_id)
            .is_some(),
        "rejected continue_without_lsp must not cancel pending intent"
    );
    let _ = manager
        .installs()
        .cancel_install(&defer_preview.approval_id);

    let install_preview = manager
        .installs()
        .preview_install(
            &binding,
            InstallPreviewInput {
                language: LspLanguage::Rust,
                version: "2026-01-02".to_string(),
                source: InstallSourceSpec {
                    official_provider: "github.com/rust-lang/rust-analyzer".to_string(),
                    https_url:
                        "https://github.com/rust-lang/rust-analyzer/releases/download/2026-01-02/rust-analyzer"
                            .to_string(),
                    sha256: valid_sha.clone(),
                    size_bytes: fake_bytes.len() as u64,
                },
            },
        )
        .expect("preview for installed state preservation check");
    manager
        .installs()
        .approve_and_install(
            &binding,
            InstallApprovalRequest {
                approval_id: install_preview.approval_id.clone(),
                intent_hash: install_preview.intent_hash.clone(),
                origin: ApprovalOrigin::Owner,
            },
        )
        .await
        .expect("verified install succeeds");
    assert_eq!(
        manager.installs().state_for(LspLanguage::Rust),
        InstallLifecycleState::Installed
    );
    let preserved_state = manager
        .installs()
        .continue_without_lsp(
            &binding,
            Some("lsp-apr-stale-after-install"),
            Some(LspLanguage::Rust),
        )
        .expect("continue_without_lsp after installed must preserve state");
    assert_eq!(preserved_state, InstallLifecycleState::Installed);
    let upgrade_preview = manager
        .installs()
        .preview_install(
            &binding,
            InstallPreviewInput {
                language: LspLanguage::Rust,
                version: "2026-01-03".to_string(),
                source: InstallSourceSpec {
                    official_provider: "github.com/rust-lang/rust-analyzer".to_string(),
                    https_url:
                        "https://github.com/rust-lang/rust-analyzer/releases/download/2026-01-03/rust-analyzer"
                            .to_string(),
                    sha256: valid_sha.clone(),
                    size_bytes: fake_bytes.len() as u64,
                },
            },
        )
        .expect("preview upgrade while already installed");
    let preserved_after_upgrade_dismiss = manager
        .installs()
        .continue_without_lsp(
            &binding,
            Some(&upgrade_preview.approval_id),
            Some(LspLanguage::Rust),
        )
        .expect("dismissing upgrade preview must preserve Installed state");
    assert_eq!(
        preserved_after_upgrade_dismiss,
        InstallLifecycleState::Installed
    );
    assert_eq!(
        manager.installs().state_for(LspLanguage::Rust),
        InstallLifecycleState::Installed
    );

    let bad_json_resp = try_handle_lsp(
        &Method::POST,
        "/api/lsp/query",
        &LspRouteContext {
            manager: &manager,
            host_mode: HostMode::Normal,
            ingress_mode: &crate::auth::IngressMode::Local,
            actor: "desktop_owner:local-human",
            body: b"{not-json",
            csp_host: None,
            skip_csp: true,
        },
    )
    .await
    .unwrap();
    assert_eq!(bad_json_resp.status(), StatusCode::BAD_REQUEST);
    let bad_json_body: Value = serde_json::from_slice(
        &http_body_util::BodyExt::collect(bad_json_resp.into_body())
            .await
            .unwrap()
            .to_bytes(),
    )
    .unwrap();
    assert_eq!(bad_json_body["error"]["code"], "invalid_lsp_request");

    let missing_path_err = manager
        .query(LspReadRequest {
            language: LspLanguage::Rust,
            worktree_root: wt.display().to_string(),
            operation: ReadQueryKind::Definition,
            raw_method: None,
            path: None,
            line: Some(0),
            character: Some(0),
            include_declaration: None,
            query: None,
            buffer_text: None,
            timeout_ms: Some(5_000),
        })
        .await
        .unwrap_err();
    assert_eq!(missing_path_err.code, "missing_document_path");

    assert_eq!(
        manager
            .installs()
            .cancel_install("lsp-apr-missing")
            .unwrap_err()
            .code,
        "install_intent_not_found"
    );

    let bad_prop = manager.installs().preview_install(
        &binding,
        InstallPreviewInput {
            language: LspLanguage::Rust,
            version: "".to_string(),
            source: InstallSourceSpec {
                official_provider: "rust-lang".to_string(),
                https_url:
                    "https://github.com/rust-lang/rust-analyzer/releases/download/v1/rust-analyzer"
                        .to_string(),
                sha256: valid_sha.clone(),
                size_bytes: fake_bytes.len() as u64,
            },
        },
    );
    assert_eq!(bad_prop.unwrap_err().code, "invalid_install_proposal");

    let valid_source = InstallSourceSpec {
        official_provider: "rust-lang/rust-analyzer".to_string(),
        https_url:
            "https://github.com/rust-lang/rust-analyzer/releases/download/2026-03-01/rust-analyzer"
                .to_string(),
        sha256: valid_sha.clone(),
        size_bytes: fake_bytes.len() as u64,
    };
    let p_mismatch = manager
        .installs()
        .preview_install(
            &binding,
            InstallPreviewInput {
                language: LspLanguage::Rust,
                version: "2026-03-01".to_string(),
                source: valid_source.clone(),
            },
        )
        .unwrap();
    assert_eq!(
        manager
            .installs()
            .approve_and_install(
                &binding,
                InstallApprovalRequest {
                    approval_id: p_mismatch.approval_id.clone(),
                    intent_hash: "wrong-hash".to_string(),
                    origin: ApprovalOrigin::Owner,
                },
            )
            .await
            .unwrap_err()
            .code,
        "install_intent_hash_mismatch"
    );

    let mut wrong_size_source = valid_source.clone();
    wrong_size_source.size_bytes = fake_bytes.len() as u64 + 10;
    let p_size = manager
        .installs()
        .preview_install(
            &binding,
            InstallPreviewInput {
                language: LspLanguage::Rust,
                version: "2026-03-01".to_string(),
                source: wrong_size_source,
            },
        )
        .unwrap();
    assert_eq!(
        manager
            .installs()
            .approve_and_install(
                &binding,
                InstallApprovalRequest {
                    approval_id: p_size.approval_id,
                    intent_hash: p_size.intent_hash,
                    origin: ApprovalOrigin::Owner,
                },
            )
            .await
            .unwrap_err()
            .code,
        "artifact_size_mismatch"
    );

    let p_a = manager
        .installs()
        .preview_install(
            &binding,
            InstallPreviewInput {
                language: LspLanguage::Rust,
                version: "2026-03-01".to_string(),
                source: valid_source.clone(),
            },
        )
        .unwrap();
    let p_b = manager
        .installs()
        .preview_install(
            &binding,
            InstallPreviewInput {
                language: LspLanguage::Rust,
                version: "2026-03-01".to_string(),
                source: valid_source.clone(),
            },
        )
        .unwrap();
    let inst_clone = Arc::clone(manager.installs());
    let binding_clone = binding.clone();
    let first_task = tokio::spawn(async move {
        inst_clone
            .approve_and_install(
                &binding_clone,
                InstallApprovalRequest {
                    approval_id: p_a.approval_id,
                    intent_hash: p_a.intent_hash,
                    origin: ApprovalOrigin::Owner,
                },
            )
            .await
    });
    tokio::time::sleep(Duration::from_millis(20)).await;
    let dup_err = manager
        .installs()
        .approve_and_install(
            &binding,
            InstallApprovalRequest {
                approval_id: p_b.approval_id,
                intent_hash: p_b.intent_hash,
                origin: ApprovalOrigin::Owner,
            },
        )
        .await
        .unwrap_err();
    assert_eq!(dup_err.code, "install_already_in_progress");

    let installed = first_task.await.unwrap().expect("first install succeeds");
    assert!(verify_managed_binary_integrity(&installed.installed_path).is_ok());

    fs::write(&installed.installed_path, b"#!/bin/sh\necho tampered\n").unwrap();
    assert_eq!(
        verify_managed_binary_integrity(&installed.installed_path)
            .unwrap_err()
            .code,
        "lsp_binary_integrity_failed"
    );

    #[cfg(unix)]
    {
        let _ = fs::remove_file(&installed.installed_path);
        std::os::unix::fs::symlink(&outside, &installed.installed_path).unwrap();
        let p_sym = manager
            .installs()
            .preview_install(
                &binding,
                InstallPreviewInput {
                    language: LspLanguage::Rust,
                    version: "2026-03-01".to_string(),
                    source: valid_source,
                },
            )
            .unwrap();
        let sym_err = manager
            .installs()
            .approve_and_install(
                &binding,
                InstallApprovalRequest {
                    approval_id: p_sym.approval_id,
                    intent_hash: p_sym.intent_hash,
                    origin: ApprovalOrigin::Owner,
                },
            )
            .await
            .unwrap_err();
        assert_eq!(sym_err.code, "symlink_target_forbidden");
    }

    manager.shutdown().await;
}

fn ls3_fake_rust_payload() -> Vec<u8> {
    b"#!/bin/sh\necho fake-rust-analyzer-ls3-guard\n".to_vec()
}

fn ls3_valid_rust_source(payload: &[u8]) -> InstallSourceSpec {
    InstallSourceSpec {
        official_provider: "rust-lang/rust-analyzer".to_string(),
        https_url:
            "https://github.com/rust-lang/rust-analyzer/releases/download/2026-03-01/rust-analyzer"
                .to_string(),
        sha256: sha256_hex_bytes(payload),
        size_bytes: payload.len() as u64,
    }
}

fn ls3_rust_preview_input(payload: &[u8]) -> InstallPreviewInput {
    InstallPreviewInput {
        language: LspLanguage::Rust,
        version: "2026-03-01".to_string(),
        source: ls3_valid_rust_source(payload),
    }
}

fn ls3_epoch_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn ls3_managed_file_count(data_dir: &Path) -> usize {
    fn walk(dir: &Path) -> usize {
        let Ok(entries) = fs::read_dir(dir) else {
            return 0;
        };
        entries
            .flatten()
            .map(|entry| {
                let path = entry.path();
                if path.is_dir() { walk(&path) } else { 1 }
            })
            .sum()
    }
    walk(&data_dir.join("tools").join("lsp"))
}

fn ls3_manager(
    data_dir: PathBuf,
    source: Arc<LocalFakeArtifactSource>,
    db: Option<Arc<DeskDb>>,
) -> Arc<LspManager> {
    let empty_path = data_dir.join("ls3-empty-path");
    fs::create_dir_all(&empty_path).expect("create isolated PATH dir");
    let (_tx, rx) = watch::channel(false);
    LspManager::start_with_options(
        data_dir,
        "test-host".to_string(),
        LspManagerConfig {
            disabled_override: Some(false),
            path_override: Some(empty_path.into_os_string()),
            ..LspManagerConfig::default()
        },
        Arc::new(SystemRssSampler),
        source,
        rx,
        db,
    )
}

async fn ls3_route(
    manager: &Arc<LspManager>,
    method: Method,
    path: &str,
    actor: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let raw = body
        .map(|value| serde_json::to_vec(&value).expect("serialize body"))
        .unwrap_or_default();
    let resp = try_handle_lsp(
        &method,
        path,
        &LspRouteContext {
            manager,
            host_mode: HostMode::Normal,
            ingress_mode: &crate::auth::IngressMode::Local,
            actor,
            body: &raw,
            csp_host: None,
            skip_csp: true,
        },
    )
    .await
    .expect("lsp route matches");
    let status = resp.status();
    let bytes = http_body_util::BodyExt::collect(resp.into_body())
        .await
        .expect("read body")
        .to_bytes();
    (
        status,
        serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({})),
    )
}

fn ls3_rust_install_state(status_body: &Value) -> Value {
    status_body["servers"]
        .as_array()
        .expect("servers array")
        .iter()
        .find(|server| server["language"] == "rust")
        .map(|server| server["installState"].clone())
        .expect("rust server entry")
}

const LS3_OWNER: &str = "desktop_owner:local-human";

#[tokio::test]
async fn ls3_approval_expired_by_ttl_installs_zero_on_db_cas_and_issued_surface() {
    let tmp = TempTestDir::new("ls3-ttl");
    let data_dir = tmp.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let db = Arc::new(DeskDb::open(&data_dir.join("desk.sqlite"), None).expect("open db"));
    let payload = ls3_fake_rust_payload();
    let source = Arc::new(LocalFakeArtifactSource::new(
        payload.clone(),
        8,
        Duration::from_millis(1),
    ));
    let manager = ls3_manager(data_dir.clone(), Arc::clone(&source), Some(Arc::clone(&db)));
    let binding = owner_binding(&manager);

    let proposal = manager
        .installs()
        .preview_install(&binding, ls3_rust_preview_input(&payload))
        .expect("preview succeeds");
    let mut stored = db
        .get_lsp_install_intent(&proposal.approval_id)
        .expect("read stored intent")
        .expect("intent persisted");
    let elapsed_expiry = ls3_epoch_ms().saturating_sub(1);
    let mut payload_json: Value = serde_json::from_str(&stored.payload_json).unwrap();
    payload_json["expiresAtMs"] = json!(elapsed_expiry);
    stored.payload_json = serde_json::to_string(&payload_json).unwrap();
    stored.expires_at_ms = elapsed_expiry;
    db.store_lsp_install_intent(&stored, 0)
        .expect("rewrite intent with elapsed TTL");

    let err = manager
        .installs()
        .approve_and_install(
            &binding,
            InstallApprovalRequest {
                approval_id: proposal.approval_id.clone(),
                intent_hash: proposal.intent_hash.clone(),
                origin: ApprovalOrigin::Owner,
            },
        )
        .await
        .expect_err("TTL-elapsed approval must fail closed");
    assert_eq!(err.status, StatusCode::CONFLICT);
    assert_eq!(err.code, "install_intent_expired_or_used");
    assert!(
        db.get_lsp_install_intent(&proposal.approval_id)
            .unwrap()
            .is_none(),
        "expired intent must be purged by the CAS"
    );
    assert_eq!(source.fetches(), 0);
    assert_eq!(ls3_managed_file_count(&data_dir), 0);

    let (st_prev, prev) = ls3_route(
        &manager,
        Method::POST,
        "/api/lsp/install/preview",
        LS3_OWNER,
        Some(serde_json::to_value(ls3_rust_preview_input(&payload)).unwrap()),
    )
    .await;
    assert_eq!(st_prev, StatusCode::OK, "{prev}");
    let approval_id = prev["proposal"]["approvalId"].as_str().unwrap().to_string();
    let intent_hash = prev["proposal"]["intentHash"].as_str().unwrap().to_string();
    let live_surface = manager
        .installs()
        .lookup_issued_surface(prev["proposalCard"]["surfaceId"].as_str().unwrap())
        .expect("server issued surface");
    let elapsed_surface_id = format!("ls3-elapsed-{}", Uuid::new_v4());
    manager
        .installs()
        .register_issued_surface(super::install::IssuedProposalSurface {
            surface_id: elapsed_surface_id.clone(),
            expires_at_ms: ls3_epoch_ms().saturating_sub(1),
            ..live_surface
        });

    let (st_expired, expired_body) = ls3_route(
        &manager,
        Method::POST,
        "/api/lsp/install/action",
        LS3_OWNER,
        Some(json!({
            "action": "lsp.install.approve",
            "surfaceId": elapsed_surface_id,
            "approvalId": approval_id,
            "intentHash": intent_hash,
            "origin": "owner",
        })),
    )
    .await;
    assert_eq!(st_expired, StatusCode::CONFLICT, "{expired_body}");
    assert_eq!(
        expired_body["error"]["code"],
        "lsp_approval_expired_or_consumed"
    );
    assert_eq!(source.fetches(), 0);
    assert_eq!(ls3_managed_file_count(&data_dir), 0);

    manager.shutdown().await;
}

#[tokio::test]
async fn ls3_generic_a2ui_form_card_surface_cannot_trigger_install() {
    let tmp = TempTestDir::new("ls3-generic-form");
    let data_dir = tmp.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let payload = ls3_fake_rust_payload();
    let source = Arc::new(LocalFakeArtifactSource::new(
        payload.clone(),
        8,
        Duration::from_millis(1),
    ));
    let manager = ls3_manager(data_dir.clone(), Arc::clone(&source), None);
    let binding = owner_binding(&manager);

    let proposal = manager
        .installs()
        .preview_install(&binding, ls3_rust_preview_input(&payload))
        .expect("preview succeeds");

    for generic_template in ["af.session.form", "af.bot.genui_form", "form"] {
        let surface_id = format!("generic-form-{}", Uuid::new_v4());
        manager
            .installs()
            .register_issued_surface(super::install::IssuedProposalSurface {
                surface_id: surface_id.clone(),
                template_id: generic_template.to_string(),
                approval_id: proposal.approval_id.clone(),
                owner: binding.owner.clone(),
                host: binding.host.clone(),
                root: binding.root.clone(),
                policy_generation: binding.policy_generation,
                expires_at_ms: proposal.expires_at_ms,
                replay_only: false,
            });
        let (st, body) = ls3_route(
            &manager,
            Method::POST,
            "/api/lsp/install/action",
            LS3_OWNER,
            Some(json!({
                "action": "lsp.install.approve",
                "surfaceId": surface_id,
                "approvalId": proposal.approval_id,
                "intentHash": proposal.intent_hash,
                "origin": "owner",
            })),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{generic_template}: {body}");
        assert_eq!(body["error"]["code"], "lsp_untrusted_surface_issuer");
        assert_eq!(source.fetches(), 0);
        assert_eq!(ls3_managed_file_count(&data_dir), 0);
    }
    assert!(
        manager
            .installs()
            .peek_pending_intent(&proposal.approval_id)
            .is_some(),
        "rejected generic card must not consume the owner's pending intent"
    );

    manager.shutdown().await;
}

#[tokio::test]
async fn ls3_previously_issued_approval_installs_zero_after_owner_or_policy_revocation() {
    let tmp = TempTestDir::new("ls3-revoke");
    let data_dir = tmp.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let payload = ls3_fake_rust_payload();
    let source = Arc::new(LocalFakeArtifactSource::new(
        payload.clone(),
        8,
        Duration::from_millis(1),
    ));
    let manager = ls3_manager(data_dir.clone(), Arc::clone(&source), None);

    let (st_prev, prev) = ls3_route(
        &manager,
        Method::POST,
        "/api/lsp/install/preview",
        LS3_OWNER,
        Some(serde_json::to_value(ls3_rust_preview_input(&payload)).unwrap()),
    )
    .await;
    assert_eq!(st_prev, StatusCode::OK, "{prev}");
    let approval_id = prev["proposal"]["approvalId"].as_str().unwrap().to_string();
    let intent_hash = prev["proposal"]["intentHash"].as_str().unwrap().to_string();
    let surface_id = prev["proposalCard"]["surfaceId"]
        .as_str()
        .unwrap()
        .to_string();
    let approve_body = json!({
        "action": "lsp.install.approve",
        "surfaceId": surface_id,
        "approvalId": approval_id,
        "intentHash": intent_hash,
        "origin": "owner",
    });

    for (revoked_actor, expected_status, action_code, direct_code) in [
        (
            "mobile:standard",
            StatusCode::FORBIDDEN,
            "lsp_owner_required",
            "lsp_owner_required",
        ),
        (
            "mobile:readonly",
            StatusCode::FORBIDDEN,
            "lsp_owner_required",
            "lsp_owner_required",
        ),
        (
            "qa:node",
            StatusCode::FORBIDDEN,
            "lsp_owner_required",
            "lsp_owner_required",
        ),
        (
            "desktop_owner:replacement-owner",
            StatusCode::CONFLICT,
            "lsp_approval_binding_mismatch",
            "install_binding_mismatch",
        ),
    ] {
        let (st, body) = ls3_route(
            &manager,
            Method::POST,
            "/api/lsp/install/action",
            revoked_actor,
            Some(approve_body.clone()),
        )
        .await;
        assert_eq!(st, expected_status, "{revoked_actor}: {body}");
        assert_eq!(
            body["error"]["code"], action_code,
            "{revoked_actor}: {body}"
        );
        assert_eq!(source.fetches(), 0);
        assert_eq!(ls3_managed_file_count(&data_dir), 0);

        let (st_direct, direct_body) = ls3_route(
            &manager,
            Method::POST,
            "/api/lsp/install/approve",
            revoked_actor,
            Some(json!({
                "approvalId": approval_id,
                "intentHash": intent_hash,
                "origin": "owner",
            })),
        )
        .await;
        assert_eq!(
            st_direct, expected_status,
            "{revoked_actor} direct approve: {direct_body}"
        );
        assert_eq!(
            direct_body["error"]["code"], direct_code,
            "{revoked_actor} direct approve: {direct_body}"
        );
        assert_eq!(source.fetches(), 0);
        assert_eq!(ls3_managed_file_count(&data_dir), 0);
    }

    let binding = owner_binding(&manager);
    let revoked_policy = InstallBinding {
        policy_generation: binding.policy_generation + 1,
        ..binding.clone()
    };
    let err = manager
        .installs()
        .approve_and_install(
            &revoked_policy,
            InstallApprovalRequest {
                approval_id: approval_id.clone(),
                intent_hash: intent_hash.clone(),
                origin: ApprovalOrigin::Owner,
            },
        )
        .await
        .expect_err("policy generation revocation must fail closed on the in-memory CAS");
    assert_eq!(err.status, StatusCode::CONFLICT);
    assert_eq!(err.code, "install_binding_mismatch");
    assert_eq!(source.fetches(), 0);
    assert_eq!(ls3_managed_file_count(&data_dir), 0);

    manager.shutdown().await;
}

#[tokio::test]
async fn ls3_status_route_exposes_installing_then_cancelled_progress_with_zero_installs() {
    let tmp = TempTestDir::new("ls3-progress");
    let data_dir = tmp.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let payload = ls3_fake_rust_payload();
    let source = Arc::new(LocalFakeArtifactSource::new(
        payload.clone(),
        1,
        Duration::from_millis(40),
    ));
    let manager = ls3_manager(data_dir.clone(), Arc::clone(&source), None);
    let binding = owner_binding(&manager);

    let (_, before) = ls3_route(&manager, Method::GET, "/api/lsp/status", LS3_OWNER, None).await;
    assert_eq!(ls3_rust_install_state(&before), "not_installed");

    let proposal = manager
        .installs()
        .preview_install(&binding, ls3_rust_preview_input(&payload))
        .expect("preview succeeds");
    let (_, pending) = ls3_route(&manager, Method::GET, "/api/lsp/status", LS3_OWNER, None).await;
    assert_eq!(ls3_rust_install_state(&pending), "pending_approval");

    let installs = Arc::clone(manager.installs());
    let install_binding = binding.clone();
    let approval_id = proposal.approval_id.clone();
    let install_task = tokio::spawn(async move {
        installs
            .approve_and_install(
                &install_binding,
                InstallApprovalRequest {
                    approval_id,
                    intent_hash: proposal.intent_hash,
                    origin: ApprovalOrigin::Owner,
                },
            )
            .await
    });

    let deadline = Instant::now() + Duration::from_secs(5);
    loop {
        let (st, status) =
            ls3_route(&manager, Method::GET, "/api/lsp/status", LS3_OWNER, None).await;
        assert_eq!(st, StatusCode::OK);
        if ls3_rust_install_state(&status) == "installing" {
            break;
        }
        assert!(
            Instant::now() < deadline,
            "status route never exposed installing: {status}"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    assert_eq!(manager.installs().active_install_count(), 1);

    let (st_cancel, cancel_body) = ls3_route(
        &manager,
        Method::POST,
        "/api/lsp/install/cancel",
        LS3_OWNER,
        Some(json!({ "approvalId": proposal.approval_id })),
    )
    .await;
    assert_eq!(st_cancel, StatusCode::OK, "{cancel_body}");
    assert_eq!(cancel_body["state"], "cancelled");

    let err = install_task
        .await
        .unwrap()
        .expect_err("cancelled install must not complete");
    assert_eq!(err.code, "install_cancelled");

    let (_, after) = ls3_route(&manager, Method::GET, "/api/lsp/status", LS3_OWNER, None).await;
    assert_eq!(ls3_rust_install_state(&after), "cancelled");
    assert_eq!(manager.installs().active_install_count(), 0);
    assert_eq!(source.fetches(), 1);
    assert_eq!(ls3_managed_file_count(&data_dir), 0);

    manager.shutdown().await;
}

fn ls3_server_entry<'a>(status_body: &'a Value, language: &str) -> &'a Value {
    status_body["servers"]
        .as_array()
        .expect("servers array")
        .iter()
        .find(|server| server["language"] == language)
        .expect("server entry")
}

#[tokio::test]
async fn ls3_status_route_exposes_pending_proposal_and_omits_after_resolution_or_expiry() {
    let tmp = TempTestDir::new("ls3-status-pending-proposal");
    let data_dir = tmp.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let db = Arc::new(DeskDb::open(&data_dir.join("desk.sqlite"), None).expect("open db"));
    let payload = ls3_fake_rust_payload();
    let source = Arc::new(LocalFakeArtifactSource::new(
        payload.clone(),
        8,
        Duration::from_millis(1),
    ));
    let manager = ls3_manager(data_dir.clone(), Arc::clone(&source), Some(Arc::clone(&db)));
    let binding = owner_binding(&manager);
    let preview_body = serde_json::to_value(ls3_rust_preview_input(&payload)).unwrap();

    let (st_before, before) =
        ls3_route(&manager, Method::GET, "/api/lsp/status", LS3_OWNER, None).await;
    assert_eq!(st_before, StatusCode::OK, "{before}");
    assert!(
        !ls3_server_entry(&before, "rust")
            .as_object()
            .unwrap()
            .contains_key("pendingProposal")
    );

    let (st_prev, prev) = ls3_route(
        &manager,
        Method::POST,
        "/api/lsp/install/preview",
        LS3_OWNER,
        Some(preview_body.clone()),
    )
    .await;
    assert_eq!(st_prev, StatusCode::OK, "{prev}");
    let approval_id = prev["proposal"]["approvalId"].as_str().unwrap().to_string();
    let surface_id = prev["proposalCard"]["surfaceId"]
        .as_str()
        .unwrap()
        .to_string();

    let (st_pending, pending) =
        ls3_route(&manager, Method::GET, "/api/lsp/status", LS3_OWNER, None).await;
    assert_eq!(st_pending, StatusCode::OK, "{pending}");
    let rust_pending = ls3_server_entry(&pending, "rust");
    assert_eq!(rust_pending["installState"], "pending_approval");
    assert_eq!(rust_pending["pendingProposal"], prev);
    let other_entries: Vec<&Value> = pending["servers"]
        .as_array()
        .expect("servers array")
        .iter()
        .filter(|server| server["language"] != "rust")
        .collect();
    assert_eq!(other_entries.len(), 3);
    for other_server in other_entries {
        assert!(
            !other_server
                .as_object()
                .unwrap()
                .contains_key("pendingProposal"),
            "{other_server} must not inherit rust pendingProposal"
        );
    }

    let mut wrong_owner = binding.clone();
    wrong_owner.owner = "desktop_owner:other-human".to_string();
    let mut wrong_host = binding.clone();
    wrong_host.host = "other-host".to_string();
    let mut wrong_root = binding.clone();
    wrong_root.root = "/tmp/other-root".to_string();
    let mut wrong_generation = binding.clone();
    wrong_generation.policy_generation = binding.policy_generation + 1;
    let mut non_owner = binding.clone();
    non_owner.owner = "ssh_attach:session-1".to_string();
    for mismatched in [
        wrong_owner,
        wrong_host,
        wrong_root,
        wrong_generation,
        non_owner,
    ] {
        assert!(
            manager
                .installs()
                .pending_proposal_for(LspLanguage::Rust, &mismatched)
                .is_none(),
            "mismatched binding must not expose pendingProposal: {mismatched:?}"
        );
    }
    let (st_forbidden, forbidden) = ls3_route(
        &manager,
        Method::GET,
        "/api/lsp/status",
        "ssh_attach:session-1",
        None,
    )
    .await;
    assert_eq!(st_forbidden, StatusCode::FORBIDDEN, "{forbidden}");
    assert_eq!(forbidden["error"]["code"], "lsp_owner_required");

    let remote_resp = try_handle_lsp(
        &Method::GET,
        "/api/lsp/status",
        &LspRouteContext {
            manager: &manager,
            host_mode: HostMode::Normal,
            ingress_mode: &crate::auth::IngressMode::TailscaleServe {
                host: "desk.ts.net".to_string(),
            },
            actor: LS3_OWNER,
            body: &[],
            csp_host: None,
            skip_csp: true,
        },
    )
    .await
    .expect("lsp route matches");
    assert_eq!(remote_resp.status(), StatusCode::FORBIDDEN);

    let (st_defer, defer_body) = ls3_route(
        &manager,
        Method::POST,
        "/api/lsp/install/action",
        LS3_OWNER,
        Some(json!({
            "action": "lsp.install.defer",
            "surfaceId": surface_id,
            "approvalId": approval_id,
        })),
    )
    .await;
    assert_eq!(st_defer, StatusCode::OK, "{defer_body}");
    let (_, after_defer) =
        ls3_route(&manager, Method::GET, "/api/lsp/status", LS3_OWNER, None).await;
    assert_eq!(
        ls3_server_entry(&after_defer, "rust")["pendingProposal"],
        prev
    );

    let (st_cancel, cancel_body) = ls3_route(
        &manager,
        Method::POST,
        "/api/lsp/install/action",
        LS3_OWNER,
        Some(json!({
            "action": "lsp.install.cancel",
            "surfaceId": surface_id,
            "approvalId": approval_id,
        })),
    )
    .await;
    assert_eq!(st_cancel, StatusCode::OK, "{cancel_body}");
    let (_, after_cancel) =
        ls3_route(&manager, Method::GET, "/api/lsp/status", LS3_OWNER, None).await;
    assert!(
        !ls3_server_entry(&after_cancel, "rust")
            .as_object()
            .unwrap()
            .contains_key("pendingProposal")
    );

    let (st_prev2, prev2) = ls3_route(
        &manager,
        Method::POST,
        "/api/lsp/install/preview",
        LS3_OWNER,
        Some(preview_body.clone()),
    )
    .await;
    assert_eq!(st_prev2, StatusCode::OK, "{prev2}");
    let approval_id_2 = prev2["proposal"]["approvalId"]
        .as_str()
        .unwrap()
        .to_string();
    let surface_id_2 = prev2["proposalCard"]["surfaceId"]
        .as_str()
        .unwrap()
        .to_string();
    let (st_cont, cont_body) = ls3_route(
        &manager,
        Method::POST,
        "/api/lsp/install/action",
        LS3_OWNER,
        Some(json!({
            "action": "lsp.install.continue_without",
            "surfaceId": surface_id_2,
            "approvalId": approval_id_2,
            "language": "rust",
        })),
    )
    .await;
    assert_eq!(st_cont, StatusCode::OK, "{cont_body}");
    let (_, after_cont) =
        ls3_route(&manager, Method::GET, "/api/lsp/status", LS3_OWNER, None).await;
    assert!(
        !ls3_server_entry(&after_cont, "rust")
            .as_object()
            .unwrap()
            .contains_key("pendingProposal")
    );

    let (st_prev3, prev3) = ls3_route(
        &manager,
        Method::POST,
        "/api/lsp/install/preview",
        LS3_OWNER,
        Some(preview_body.clone()),
    )
    .await;
    assert_eq!(st_prev3, StatusCode::OK, "{prev3}");
    let surface_id_3 = prev3["proposalCard"]["surfaceId"]
        .as_str()
        .unwrap()
        .to_string();
    let (st_cont_no_id, cont_no_id_body) = ls3_route(
        &manager,
        Method::POST,
        "/api/lsp/install/action",
        LS3_OWNER,
        Some(json!({
            "action": "lsp.install.continue_without",
            "surfaceId": surface_id_3,
            "language": "rust",
        })),
    )
    .await;
    assert_eq!(st_cont_no_id, StatusCode::OK, "{cont_no_id_body}");
    let (_, after_cont_no_id) =
        ls3_route(&manager, Method::GET, "/api/lsp/status", LS3_OWNER, None).await;
    assert!(
        !ls3_server_entry(&after_cont_no_id, "rust")
            .as_object()
            .unwrap()
            .contains_key("pendingProposal")
    );

    let (st_prev4, prev4) = ls3_route(
        &manager,
        Method::POST,
        "/api/lsp/install/preview",
        LS3_OWNER,
        Some(preview_body.clone()),
    )
    .await;
    assert_eq!(st_prev4, StatusCode::OK, "{prev4}");
    let approval_id_4 = prev4["proposal"]["approvalId"]
        .as_str()
        .unwrap()
        .to_string();
    let mut stored = db
        .get_lsp_install_intent(&approval_id_4)
        .expect("read stored intent")
        .expect("intent persisted");
    let elapsed_expiry = ls3_epoch_ms().saturating_sub(1);
    let mut payload_json: Value = serde_json::from_str(&stored.payload_json).unwrap();
    payload_json["expiresAtMs"] = json!(elapsed_expiry);
    stored.payload_json = serde_json::to_string(&payload_json).unwrap();
    stored.expires_at_ms = elapsed_expiry;
    db.store_lsp_install_intent(&stored, 0)
        .expect("rewrite intent with elapsed TTL");
    let (_, after_expiry) =
        ls3_route(&manager, Method::GET, "/api/lsp/status", LS3_OWNER, None).await;
    assert!(
        !ls3_server_entry(&after_expiry, "rust")
            .as_object()
            .unwrap()
            .contains_key("pendingProposal")
    );

    let (st_prev5, prev5) = ls3_route(
        &manager,
        Method::POST,
        "/api/lsp/install/preview",
        LS3_OWNER,
        Some(preview_body.clone()),
    )
    .await;
    assert_eq!(st_prev5, StatusCode::OK, "{prev5}");
    let (st_prev6, prev6) = ls3_route(
        &manager,
        Method::POST,
        "/api/lsp/install/preview",
        LS3_OWNER,
        Some(preview_body),
    )
    .await;
    assert_eq!(st_prev6, StatusCode::OK, "{prev6}");
    let (_, after_two_previews) =
        ls3_route(&manager, Method::GET, "/api/lsp/status", LS3_OWNER, None).await;
    assert_eq!(
        ls3_server_entry(&after_two_previews, "rust")["pendingProposal"],
        prev6
    );
    let surface_id_6 = prev6["proposalCard"]["surfaceId"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(manager.installs().mark_surface_replay_only(&surface_id_6));
    let (_, after_replay_only) =
        ls3_route(&manager, Method::GET, "/api/lsp/status", LS3_OWNER, None).await;
    assert_eq!(
        ls3_server_entry(&after_replay_only, "rust")["pendingProposal"],
        prev5
    );
    let approval_id_5 = prev5["proposal"]["approvalId"]
        .as_str()
        .unwrap()
        .to_string();
    let intent_hash_5 = prev5["proposal"]["intentHash"]
        .as_str()
        .unwrap()
        .to_string();
    let surface_id_5 = prev5["proposalCard"]["surfaceId"]
        .as_str()
        .unwrap()
        .to_string();
    let (st_approve, approve_body) = ls3_route(
        &manager,
        Method::POST,
        "/api/lsp/install/action",
        LS3_OWNER,
        Some(json!({
            "action": "lsp.install.approve",
            "surfaceId": surface_id_5,
            "approvalId": approval_id_5,
            "intentHash": intent_hash_5,
            "origin": "owner",
        })),
    )
    .await;
    assert_eq!(st_approve, StatusCode::OK, "{approve_body}");
    let (_, after_approve) =
        ls3_route(&manager, Method::GET, "/api/lsp/status", LS3_OWNER, None).await;
    assert!(
        !ls3_server_entry(&after_approve, "rust")
            .as_object()
            .unwrap()
            .contains_key("pendingProposal")
    );

    manager.shutdown().await;
}

#[tokio::test]
async fn ls3_pending_proposal_no_resurrection_rediscover_and_boot_hold() {
    let tmp = TempTestDir::new("ls3-r2-pending-proposal");
    let data_dir = tmp.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let db = Arc::new(DeskDb::open(&data_dir.join("desk.sqlite"), None).expect("open db"));
    let payload = ls3_fake_rust_payload();
    let source = Arc::new(LocalFakeArtifactSource::new(
        payload.clone(),
        8,
        Duration::from_millis(1),
    ));
    let manager = ls3_manager(data_dir.clone(), Arc::clone(&source), Some(Arc::clone(&db)));
    let binding = owner_binding(&manager);
    let preview_body = serde_json::to_value(ls3_rust_preview_input(&payload)).unwrap();

    let (st_a, prev_a) = ls3_route(
        &manager,
        Method::POST,
        "/api/lsp/install/preview",
        LS3_OWNER,
        Some(preview_body.clone()),
    )
    .await;
    assert_eq!(st_a, StatusCode::OK, "{prev_a}");
    let (st_b, prev_b) = ls3_route(
        &manager,
        Method::POST,
        "/api/lsp/install/preview",
        LS3_OWNER,
        Some(preview_body.clone()),
    )
    .await;
    assert_eq!(st_b, StatusCode::OK, "{prev_b}");

    let (st_rd, rd_body) = ls3_route(
        &manager,
        Method::POST,
        "/api/lsp/rediscover",
        LS3_OWNER,
        None,
    )
    .await;
    assert_eq!(st_rd, StatusCode::OK, "{rd_body}");
    assert_eq!(
        ls3_server_entry(&rd_body, "rust")["pendingProposal"],
        prev_b
    );

    let surface_id_b = prev_b["proposalCard"]["surfaceId"]
        .as_str()
        .unwrap()
        .to_string();
    let approval_id_b = prev_b["proposal"]["approvalId"]
        .as_str()
        .unwrap()
        .to_string();
    let (st_rd_action, rd_action_body) = ls3_route(
        &manager,
        Method::POST,
        "/api/lsp/install/action",
        LS3_OWNER,
        Some(json!({
            "action": "lsp.rediscover",
            "surfaceId": surface_id_b,
            "approvalId": approval_id_b,
        })),
    )
    .await;
    assert_eq!(st_rd_action, StatusCode::OK, "{rd_action_body}");
    assert_eq!(
        ls3_server_entry(&rd_action_body["status"], "rust")["pendingProposal"],
        prev_b
    );

    let (st_rd_non_owner, rd_non_owner_body) = ls3_route(
        &manager,
        Method::POST,
        "/api/lsp/rediscover",
        "ssh_attach:session-1",
        None,
    )
    .await;
    assert_eq!(
        st_rd_non_owner,
        StatusCode::FORBIDDEN,
        "{rd_non_owner_body}"
    );
    assert_eq!(rd_non_owner_body["error"]["code"], "lsp_owner_required");

    let mut non_owner_binding = binding.clone();
    non_owner_binding.owner = "ssh_attach:session-1".to_string();
    let rd_non_owner_status = manager
        .rediscover_for_worktree_with_binding(None, Some(&non_owner_binding))
        .await
        .expect("rediscover status");
    assert!(
        rd_non_owner_status
            .servers
            .iter()
            .find(|s| s.language == LspLanguage::Rust)
            .expect("rust server")
            .pending_proposal
            .is_none()
    );
    let rd_no_binding_status = manager
        .rediscover_for_worktree_with_binding(None, None)
        .await
        .expect("rediscover status without binding");
    assert!(
        rd_no_binding_status
            .servers
            .iter()
            .find(|s| s.language == LspLanguage::Rust)
            .expect("rust server")
            .pending_proposal
            .is_none()
    );

    let boot_hold_resp = try_handle_lsp(
        &Method::GET,
        "/api/lsp/status",
        &LspRouteContext {
            manager: &manager,
            host_mode: HostMode::BootHold,
            ingress_mode: &crate::auth::IngressMode::Local,
            actor: LS3_OWNER,
            body: &[],
            csp_host: None,
            skip_csp: true,
        },
    )
    .await
    .expect("lsp route matches");
    assert_eq!(boot_hold_resp.status(), StatusCode::OK);
    let boot_hold_bytes = http_body_util::BodyExt::collect(boot_hold_resp.into_body())
        .await
        .expect("read body")
        .to_bytes();
    let boot_hold_json: Value = serde_json::from_slice(&boot_hold_bytes).expect("parse json");
    assert!(
        !ls3_server_entry(&boot_hold_json, "rust")
            .as_object()
            .unwrap()
            .contains_key("pendingProposal")
    );

    let (st_cancel_b, cancel_b_body) = ls3_route(
        &manager,
        Method::POST,
        "/api/lsp/install/action",
        LS3_OWNER,
        Some(json!({
            "action": "lsp.install.cancel",
            "surfaceId": surface_id_b,
            "approvalId": approval_id_b,
        })),
    )
    .await;
    assert_eq!(st_cancel_b, StatusCode::OK, "{cancel_b_body}");
    let (_, after_cancel_b) =
        ls3_route(&manager, Method::GET, "/api/lsp/status", LS3_OWNER, None).await;
    assert!(
        !ls3_server_entry(&after_cancel_b, "rust")
            .as_object()
            .unwrap()
            .contains_key("pendingProposal"),
        "cancelling proposal B must not resurrect earlier proposal A: {after_cancel_b}"
    );

    let (st_c, prev_c) = ls3_route(
        &manager,
        Method::POST,
        "/api/lsp/install/preview",
        LS3_OWNER,
        Some(preview_body.clone()),
    )
    .await;
    assert_eq!(st_c, StatusCode::OK, "{prev_c}");
    let (st_d, prev_d) = ls3_route(
        &manager,
        Method::POST,
        "/api/lsp/install/preview",
        LS3_OWNER,
        Some(preview_body),
    )
    .await;
    assert_eq!(st_d, StatusCode::OK, "{prev_d}");
    let surface_id_d = prev_d["proposalCard"]["surfaceId"]
        .as_str()
        .unwrap()
        .to_string();
    let approval_id_d = prev_d["proposal"]["approvalId"]
        .as_str()
        .unwrap()
        .to_string();
    let (st_cont_d, cont_d_body) = ls3_route(
        &manager,
        Method::POST,
        "/api/lsp/install/action",
        LS3_OWNER,
        Some(json!({
            "action": "lsp.install.continue_without",
            "surfaceId": surface_id_d,
            "approvalId": approval_id_d,
            "language": "rust",
        })),
    )
    .await;
    assert_eq!(st_cont_d, StatusCode::OK, "{cont_d_body}");
    let (_, after_cont_d) =
        ls3_route(&manager, Method::GET, "/api/lsp/status", LS3_OWNER, None).await;
    assert!(
        !ls3_server_entry(&after_cont_d, "rust")
            .as_object()
            .unwrap()
            .contains_key("pendingProposal"),
        "continue_without on proposal D must not resurrect earlier proposal C: {after_cont_d}"
    );

    let (st_f, prev_f) = ls3_route(
        &manager,
        Method::POST,
        "/api/lsp/install/preview",
        LS3_OWNER,
        Some(serde_json::to_value(ls3_rust_preview_input(&payload)).unwrap()),
    )
    .await;
    assert_eq!(st_f, StatusCode::OK, "{prev_f}");
    let (st_g, prev_g) = ls3_route(
        &manager,
        Method::POST,
        "/api/lsp/install/preview",
        LS3_OWNER,
        Some(serde_json::to_value(ls3_rust_preview_input(&payload)).unwrap()),
    )
    .await;
    assert_eq!(st_g, StatusCode::OK, "{prev_g}");
    let surface_id_g = prev_g["proposalCard"]["surfaceId"]
        .as_str()
        .unwrap()
        .to_string();
    let (st_cont_g, cont_g_body) = ls3_route(
        &manager,
        Method::POST,
        "/api/lsp/install/action",
        LS3_OWNER,
        Some(json!({
            "action": "lsp.install.continue_without",
            "surfaceId": surface_id_g,
            "language": "rust",
        })),
    )
    .await;
    assert_eq!(st_cont_g, StatusCode::OK, "{cont_g_body}");
    let (_, after_cont_g) =
        ls3_route(&manager, Method::GET, "/api/lsp/status", LS3_OWNER, None).await;
    assert!(
        !ls3_server_entry(&after_cont_g, "rust")
            .as_object()
            .unwrap()
            .contains_key("pendingProposal"),
        "continue_without without approvalId on proposal G must not resurrect earlier proposal F: {after_cont_g}"
    );

    let (st_e, prev_e) = ls3_route(
        &manager,
        Method::POST,
        "/api/lsp/install/preview",
        LS3_OWNER,
        Some(serde_json::to_value(ls3_rust_preview_input(&payload)).unwrap()),
    )
    .await;
    assert_eq!(st_e, StatusCode::OK, "{prev_e}");
    let preview_binding = owner_binding(&manager);
    let before_bump = manager
        .status_for_worktree_with_binding(None, Some(&preview_binding))
        .await;
    assert!(
        before_bump
            .servers
            .iter()
            .find(|s| s.language == LspLanguage::Rust)
            .expect("rust server")
            .pending_proposal
            .is_some()
    );
    manager.policy_generation.fetch_add(1, Ordering::AcqRel);
    let stale_status = manager
        .status_for_worktree_with_binding(None, Some(&preview_binding))
        .await;
    assert!(
        stale_status
            .servers
            .iter()
            .find(|s| s.language == LspLanguage::Rust)
            .expect("rust server")
            .pending_proposal
            .is_none()
    );

    manager.shutdown().await;
}

fn ls4_request(
    worktree: &Path,
    operation: ReadQueryKind,
    path: Option<&str>,
    raw_method: Option<&str>,
) -> LspReadRequest {
    LspReadRequest {
        language: LspLanguage::Rust,
        worktree_root: worktree.display().to_string(),
        operation,
        raw_method: raw_method.map(str::to_string),
        path: path.map(str::to_string),
        line: Some(0),
        character: Some(7),
        include_declaration: None,
        query: None,
        buffer_text: None,
        timeout_ms: Some(5_000),
    }
}

fn ls4_worktree(tmp: &TempTestDir, name: &str) -> PathBuf {
    tmp.create_worktree(
        name,
        &[
            ("src/lib.rs", "pub fn target() {}\nMULTI_REF target();\n"),
            ("src/a.rs", "use crate::target;\ntarget();\n"),
            ("src/b.rs", "target();\n"),
            ("src/types.rs", "pub struct Target;\n"),
            (".git/config", "[core]\n"),
        ],
    )
}

fn ls4_manager(
    tmp: &TempTestDir,
    label: &str,
    type_definition: bool,
) -> (Arc<LspManager>, watch::Sender<bool>) {
    let data_dir = tmp.path().join(format!("data-{label}"));
    fs::create_dir_all(&data_dir).unwrap();
    let wrapper = tmp.write_fake_lsp_wrapper_with_typedef(
        &tmp.path().join(format!("spawns-{label}.log")),
        "utf-16",
        type_definition,
    );
    let (tx, rx) = watch::channel(false);
    let manager = LspManager::start_with_options(
        data_dir,
        "test-host".to_string(),
        config_with_fake_rust(wrapper),
        Arc::new(SystemRssSampler),
        Arc::new(StrictOfflineRejectSource),
        rx,
        None,
    );
    (manager, tx)
}

#[tokio::test]
async fn ls4_type_definition_unsupported_vs_supported_and_pre_edit_impact_partial_vs_complete() {
    let tmp = TempTestDir::new("ls4-impact");
    let outside = tmp.path().join("outside.rs");
    fs::write(&outside, "pub fn outside() {}\n").unwrap();
    let wt = ls4_worktree(&tmp, "wt-ls4");

    let (partial, _partial_shutdown) = ls4_manager(&tmp, "partial", false);
    let typedef_unsupported = partial
        .query(ls4_request(
            &wt,
            ReadQueryKind::TypeDefinition,
            Some("src/lib.rs"),
            None,
        ))
        .await
        .expect("type_definition against server without provider returns unsupported");
    assert!(!typedef_unsupported.supported);
    assert!(!typedef_unsupported.advertised_capabilities.type_definition);
    assert!(typedef_unsupported.locations.is_empty());
    assert!(typedef_unsupported.impact.is_none());

    let partial_impact = partial
        .query(ls4_request(
            &wt,
            ReadQueryKind::Impact,
            Some("src/lib.rs"),
            None,
        ))
        .await
        .expect("impact without typeDefinition degrades to partial");
    assert!(partial_impact.supported);
    assert_eq!(partial_impact.operation, ReadQueryKind::Impact);
    let summary = partial_impact.impact.as_ref().expect("impact summary");
    assert_eq!(summary.status, PreEditImpactStatus::Partial);
    assert_eq!(
        summary.missing_operations,
        vec![ReadQueryKind::TypeDefinition]
    );
    assert_eq!(summary.origin_path, "src/lib.rs");
    assert_eq!(summary.definitions.len(), 1);
    assert_eq!(summary.definitions[0].path, "src/lib.rs");
    assert!(summary.type_definitions.is_empty());
    assert_eq!(summary.reference_count, 4);
    assert_eq!(summary.affected_file_count, 3);
    assert_eq!(
        summary
            .affected_files
            .iter()
            .map(|f| (f.path.as_str(), f.reference_count))
            .collect::<Vec<_>>(),
        vec![("src/a.rs", 2), ("src/b.rs", 1), ("src/lib.rs", 1)]
    );
    assert!(summary.cross_file);
    assert!(
        partial_impact
            .locations
            .iter()
            .all(|loc| !loc.path.contains("passwd")),
        "out-of-worktree references must be dropped"
    );
    let wire = serde_json::to_value(&partial_impact).expect("serialize impact reply");
    assert_eq!(wire["operation"], json!("impact"));
    assert_eq!(wire["impact"]["status"], json!("partial"));
    assert_eq!(
        wire["impact"]["missingOperations"],
        json!(["type_definition"])
    );
    assert_eq!(
        wire["advertisedCapabilities"]["typeDefinition"],
        json!(false)
    );

    let mut with_decl = ls4_request(&wt, ReadQueryKind::Impact, Some("src/lib.rs"), None);
    with_decl.include_declaration = Some(true);
    let with_decl = partial
        .query(with_decl)
        .await
        .expect("impact with declaration");
    assert_eq!(with_decl.impact.expect("impact").reference_count, 5);

    let raw_typedef = partial
        .query(ls4_request(
            &wt,
            ReadQueryKind::Impact,
            Some("src/lib.rs"),
            Some("textDocument/typeDefinition"),
        ))
        .await
        .expect("typeDefinition is allowlisted as a read-only raw method");
    assert!(raw_typedef.impact.is_some());

    for forbidden in [
        "workspace/applyEdit",
        "textDocument/rename",
        "workspace/executeCommand",
        "textDocument/formatting",
    ] {
        let err = partial
            .query(ls4_request(
                &wt,
                ReadQueryKind::Impact,
                Some("src/lib.rs"),
                Some(forbidden),
            ))
            .await
            .expect_err("write method must be rejected");
        assert_eq!(err.status, StatusCode::FORBIDDEN, "{forbidden}");
        assert_eq!(err.code, "lsp_write_forbidden", "{forbidden}");
    }

    for escaped in ["../outside.rs", ".git/config"] {
        for op in [ReadQueryKind::Impact, ReadQueryKind::TypeDefinition] {
            let err = partial
                .query(ls4_request(&wt, op, Some(escaped), None))
                .await
                .expect_err("escaped path must be blocked");
            assert_eq!(err.status, StatusCode::FORBIDDEN, "{escaped} {op:?}");
        }
    }

    let err = partial
        .query(ls4_request(&wt, ReadQueryKind::Impact, None, None))
        .await
        .expect_err("missing path must be rejected");
    assert_eq!(err.status, StatusCode::BAD_REQUEST);
    assert_eq!(err.code, "missing_document_path");
    assert_eq!(
        fs::read_to_string(wt.join("src/lib.rs")).unwrap(),
        "pub fn target() {}\nMULTI_REF target();\n",
        "read-only queries must leave the worktree untouched"
    );
    partial.shutdown().await;

    let (full, _full_shutdown) = ls4_manager(&tmp, "full", true);
    let typedef = full
        .query(ls4_request(
            &wt,
            ReadQueryKind::TypeDefinition,
            Some("src/lib.rs"),
            None,
        ))
        .await
        .expect("type_definition supported");
    assert!(typedef.supported);
    assert!(typedef.advertised_capabilities.type_definition);
    assert_eq!(typedef.locations.len(), 1);
    assert_eq!(typedef.locations[0].path, "src/types.rs");
    assert_eq!(typedef.locations[0].range.start_character, 11);

    let err = full
        .query(ls4_request(&wt, ReadQueryKind::TypeDefinition, None, None))
        .await
        .expect_err("missing path must be rejected");
    assert_eq!(err.status, StatusCode::BAD_REQUEST);
    assert_eq!(err.code, "missing_document_path");

    let complete = full
        .query(ls4_request(
            &wt,
            ReadQueryKind::Impact,
            Some("src/lib.rs"),
            None,
        ))
        .await
        .expect("impact complete");
    let summary = complete.impact.expect("impact summary");
    assert_eq!(summary.status, PreEditImpactStatus::Complete);
    assert!(summary.missing_operations.is_empty());
    assert_eq!(summary.type_definitions.len(), 1);
    assert_eq!(summary.type_definitions[0].path, "src/types.rs");
    assert_eq!(summary.reference_count, 4);
    full.shutdown().await;
}

fn read_request(
    worktree: &Path,
    operation: ReadQueryKind,
    path: &str,
    buffer_text: &str,
) -> LspReadRequest {
    LspReadRequest {
        language: LspLanguage::Rust,
        worktree_root: worktree.display().to_string(),
        operation,
        raw_method: None,
        path: Some(path.to_string()),
        line: Some(0),
        character: Some(0),
        include_declaration: None,
        query: None,
        buffer_text: Some(buffer_text.to_string()),
        timeout_ms: Some(5_000),
    }
}

fn start_push_only_manager(
    tmp: &TempTestDir,
    push_diagnostics_wait: Option<Duration>,
) -> (Arc<LspManager>, watch::Sender<bool>) {
    let data_dir = tmp.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let wrapper = tmp.write_fake_lsp_wrapper_push_only(&tmp.path().join("spawns.log"));
    let mut cfg = config_with_fake_rust(wrapper);
    if let Some(wait) = push_diagnostics_wait {
        cfg.push_diagnostics_wait = wait;
    }
    let (tx, rx) = watch::channel(false);
    let manager = LspManager::start_with_options(
        data_dir,
        "test-host".to_string(),
        cfg,
        Arc::new(SystemRssSampler),
        Arc::new(StrictOfflineRejectSource),
        rx,
        None,
    );
    (manager, tx)
}

#[tokio::test]
async fn default_rss_limits_fit_multi_process_language_server_without_eviction() {
    let cfg = LspManagerConfig::default();
    assert_eq!(cfg.per_instance_rss_limit_bytes, 1024 * 1024 * 1024);
    assert_eq!(
        cfg.per_instance_rss_limit_for(LspLanguage::Kotlin),
        4 * 1024 * 1024 * 1024
    );
    assert_eq!(
        cfg.per_instance_rss_limit_for(LspLanguage::Rust),
        1024 * 1024 * 1024
    );
    assert_eq!(cfg.global_rss_limit_bytes, 2048 * 1024 * 1024);
    assert_eq!(cfg.global_rss_limit_for(false), 2048 * 1024 * 1024);
    assert_eq!(cfg.global_rss_limit_for(true), 5 * 1024 * 1024 * 1024);
    assert_eq!(cfg.max_concurrent_instances, 4);
    assert_eq!(cfg.soft_eviction_ratio_pct, 80);
    assert_eq!(cfg.circuit_breaker_threshold, 2);
    assert_eq!(cfg.circuit_breaker_cooldown, Duration::from_secs(60));
    assert_eq!(cfg.push_diagnostics_wait, Duration::from_millis(2000));
    let soft_limit = cfg.global_rss_limit_bytes * u64::from(cfg.soft_eviction_ratio_pct) / 100;
    assert_eq!(soft_limit, 1_717_986_918);

    let tmp = TempTestDir::new("default-rss");
    let data_dir = tmp.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let wt = tmp.create_worktree("wt-a", &[("src/lib.rs", "fn a() {}\n")]);
    let wrapper = tmp.write_fake_lsp_wrapper(&tmp.path().join("spawns.log"), "utf-16");
    let sampler = Arc::new(MockRssSampler::new(650 * 1024 * 1024));
    let (_tx, rx) = watch::channel(false);
    let manager = LspManager::start_with_options(
        data_dir,
        "test-host".to_string(),
        config_with_fake_rust(wrapper),
        sampler.clone(),
        Arc::new(StrictOfflineRejectSource),
        rx,
        None,
    );

    let first = manager
        .query(read_request(
            &wt,
            ReadQueryKind::Definition,
            "src/lib.rs",
            "fn a() {}\n",
        ))
        .await
        .expect("650 MiB instance spawns under default limits");
    manager.enforce_rss_limits().await;
    let st = manager.status().await;
    assert_eq!(st.active_instances, 1);
    assert_eq!(st.memory_evictions, 0);
    assert!(st.degraded_keys.is_empty());

    let second = manager
        .query(read_request(
            &wt,
            ReadQueryKind::Definition,
            "src/lib.rs",
            "fn a() {}\n",
        ))
        .await
        .expect("650 MiB instance keeps serving under default limits");
    assert_eq!(second.pid, first.pid);

    sampler.set_pid_rss(first.pid, 1100 * 1024 * 1024);
    manager.enforce_rss_limits().await;
    let over = manager.status().await;
    assert_eq!(over.active_instances, 0);
    assert_eq!(over.memory_evictions, 1);

    manager.shutdown().await;
}

#[tokio::test]
async fn push_only_server_delayed_diagnostics_returned_on_first_query() {
    let tmp = TempTestDir::new("push-delayed");
    let wt = tmp.create_worktree(
        "wt-a",
        &[("src/lib.rs", "DELAYED_PUSH\n"), ("src/warm.rs", "warm\n")],
    );
    let (manager, _tx) = start_push_only_manager(&tmp, None);
    let _ = manager
        .query(read_request(
            &wt,
            ReadQueryKind::DocumentSymbols,
            "src/warm.rs",
            "warm\n",
        ))
        .await
        .expect("warm spawn");

    let started = Instant::now();
    let diag = manager
        .query(read_request(
            &wt,
            ReadQueryKind::Diagnostics,
            "src/lib.rs",
            "DELAYED_PUSH\n",
        ))
        .await
        .expect("first diagnostics query succeeds");
    let elapsed = started.elapsed();

    assert_eq!(diag.diagnostics.len(), 1, "first query must not be empty");
    assert_eq!(diag.diagnostics[0].code.as_deref(), Some("PUSH01"));
    assert_eq!(diag.diagnostics[0].message, "delayed-v1");
    assert_eq!(diag.document_version, Some(1));
    assert!(diag.diagnostics_generation.unwrap_or(0) >= 1);
    assert!(
        elapsed < Duration::from_millis(1_500),
        "push wake took {elapsed:?}"
    );

    manager.shutdown().await;
}

#[tokio::test]
async fn push_only_server_empty_diagnostics_wake_before_wait_cap() {
    let tmp = TempTestDir::new("push-empty");
    let wt = tmp.create_worktree(
        "wt-a",
        &[("src/lib.rs", "EMPTY_PUSH\n"), ("src/warm.rs", "warm\n")],
    );
    let (manager, _tx) = start_push_only_manager(&tmp, None);
    let _ = manager
        .query(read_request(
            &wt,
            ReadQueryKind::DocumentSymbols,
            "src/warm.rs",
            "warm\n",
        ))
        .await
        .expect("warm spawn");

    let started = Instant::now();
    let diag = manager
        .query(read_request(
            &wt,
            ReadQueryKind::Diagnostics,
            "src/lib.rs",
            "EMPTY_PUSH\n",
        ))
        .await
        .expect("clean file diagnostics query succeeds");
    let elapsed = started.elapsed();

    assert!(diag.diagnostics.is_empty());
    assert_eq!(diag.document_version, Some(1));
    assert!(diag.diagnostics_generation.unwrap_or(0) >= 1);
    assert!(
        elapsed < Duration::from_millis(1_000),
        "empty push must wake before the 2s cap, took {elapsed:?}"
    );

    manager.shutdown().await;
}

#[tokio::test]
async fn silent_push_only_server_returns_empty_after_bounded_wait() {
    let tmp = TempTestDir::new("push-silent");
    let wt = tmp.create_worktree(
        "wt-a",
        &[("src/lib.rs", "silent\n"), ("src/warm.rs", "warm\n")],
    );
    let cap = Duration::from_millis(400);
    let (manager, _tx) = start_push_only_manager(&tmp, Some(cap));
    let _ = manager
        .query(read_request(
            &wt,
            ReadQueryKind::DocumentSymbols,
            "src/warm.rs",
            "warm\n",
        ))
        .await
        .expect("warm spawn");

    let started = Instant::now();
    let diag = manager
        .query(read_request(
            &wt,
            ReadQueryKind::Diagnostics,
            "src/lib.rs",
            "silent\n",
        ))
        .await
        .expect("silent server diagnostics must not fail");
    let elapsed = started.elapsed();

    assert!(diag.diagnostics.is_empty());
    assert_eq!(diag.document_version, Some(1));
    assert_eq!(diag.diagnostics_generation, Some(0));
    assert!(elapsed >= cap, "returned before cap: {elapsed:?}");
    assert!(
        elapsed < Duration::from_millis(2_000),
        "wait exceeded configured cap: {elapsed:?}"
    );

    manager.shutdown().await;
}

async fn assert_diagnostics_fail_fast_on_server_exit(label: &str, marker_text: &str) {
    let tmp = TempTestDir::new(label);
    let wt = tmp.create_worktree(
        "wt-a",
        &[("src/lib.rs", marker_text), ("src/warm.rs", "warm\n")],
    );
    let (manager, _tx) = start_push_only_manager(&tmp, None);
    let _ = manager
        .query(read_request(
            &wt,
            ReadQueryKind::DocumentSymbols,
            "src/warm.rs",
            "warm\n",
        ))
        .await
        .expect("warm spawn");

    let started = Instant::now();
    let result = manager
        .query(read_request(
            &wt,
            ReadQueryKind::Diagnostics,
            "src/lib.rs",
            marker_text,
        ))
        .await;
    let elapsed = started.elapsed();

    let err = result.expect_err("server exit must surface as an error, not empty diagnostics");
    assert_eq!(err.code, "lsp_connection_closed");
    assert_eq!(err.status, StatusCode::BAD_GATEWAY);
    assert!(
        elapsed < Duration::from_millis(1_500),
        "server exit must wake the diagnostics wait before the 2s cap, took {elapsed:?}"
    );

    manager.shutdown().await;
}

#[tokio::test]
async fn push_only_server_exit_mid_wait_wakes_diagnostics_with_connection_closed() {
    assert_diagnostics_fail_fast_on_server_exit("push-crash-mid-wait", "CRASH_MID_WAIT\n").await;
}

#[tokio::test]
async fn server_exit_during_diagnostic_pull_returns_connection_closed_immediately() {
    assert_diagnostics_fail_fast_on_server_exit("pull-crash", "CRASH_ON_PULL\n").await;
}

const INDEXING_PUSH_LSP_PY: &str = r#"import json, os, sys, threading

send_lock = threading.Lock()
docs = {}
ready_file = os.environ["FAKE_INDEX_READY_FILE"]
finished_sent = False

def send(obj):
    raw = json.dumps(obj).encode("utf-8")
    with send_lock:
        sys.stdout.buffer.write(f"Content-Length: {len(raw)}\r\n\r\n".encode("ascii") + raw)
        sys.stdout.buffer.flush()

def read_msg():
    content_len = None
    while True:
        line = sys.stdin.buffer.readline()
        if not line:
            return None
        s = line.decode("ascii", errors="replace").strip()
        if not s:
            break
        if ":" in s:
            k, v = s.split(":", 1)
            if k.strip().lower() == "content-length":
                content_len = int(v.strip())
    if not content_len:
        return None
    body = sys.stdin.buffer.read(content_len)
    if not body:
        return None
    return json.loads(body.decode("utf-8"))

def finish_when_ready():
    global finished_sent
    if finished_sent or not os.path.exists(ready_file):
        return
    finished_sent = True
    send({"jsonrpc": "2.0", "method": "$/progress", "params": {"token": 7, "value": {"kind": "end"}}})
    for uri, (ver, text) in list(docs.items()):
        items = []
        if "PUSH_BROKEN" in text:
            items.append({
                "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 4}},
                "severity": 1,
                "code": "IDX01",
                "source": "fake-push-indexer",
                "message": f"after-index-v{ver}",
            })
        send({
            "jsonrpc": "2.0",
            "method": "textDocument/publishDiagnostics",
            "params": {"uri": uri, "version": ver, "diagnostics": items},
        })

while True:
    msg = read_msg()
    if msg is None:
        break
    method = msg.get("method")
    msg_id = msg.get("id")
    params = msg.get("params") or {}
    if method is None:
        continue
    if method == "initialize":
        send({
            "jsonrpc": "2.0",
            "id": msg_id,
            "result": {
                "capabilities": {
                    "positionEncoding": "utf-8",
                    "textDocumentSync": {"openClose": True, "change": 1},
                }
            },
        })
    elif method == "initialized":
        send({"jsonrpc": "2.0", "id": 500, "method": "window/workDoneProgress/create", "params": {"token": 7}})
        send({
            "jsonrpc": "2.0",
            "method": "$/progress",
            "params": {"token": 7, "value": {"kind": "begin", "title": "Indexing"}},
        })
    elif method == "textDocument/didOpen":
        td = params.get("textDocument") or {}
        uri = td.get("uri", "")
        ver = td.get("version", 1)
        text = td.get("text", "")
        docs[uri] = (ver, text)
        if not os.path.exists(ready_file):
            send({
                "jsonrpc": "2.0",
                "method": "textDocument/publishDiagnostics",
                "params": {"uri": uri, "version": ver, "diagnostics": []},
            })
    elif method == "textDocument/diagnostic":
        finish_when_ready()
        send({"jsonrpc": "2.0", "id": msg_id, "error": {"code": -32601, "message": "pull unsupported"}})
    elif method == "shutdown":
        send({"jsonrpc": "2.0", "id": msg_id, "result": None})
    elif method == "exit":
        break
"#;

#[tokio::test]
async fn push_server_empty_diagnostics_during_progress_indexing_not_cached_as_clean() {
    let tmp = TempTestDir::new("push-indexing");
    let data_dir = tmp.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let ready_file = tmp.path().join("index-ready");
    let script = tmp.path().join("fake_push_idx.py");
    fs::write(&script, INDEXING_PUSH_LSP_PY).expect("write script");
    let wrapper = tmp.path().join("fake_push_idx_wrapper.sh");
    fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo \"rust-analyzer 1.0.0\"; exit 0; fi\nexport FAKE_INDEX_READY_FILE=\"{}\"\nexec python3 \"{}\" \"$@\"\n",
            ready_file.display(),
            script.display()
        ),
    )
    .expect("write wrapper");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
    }

    let wt = tmp.create_worktree("wt-a", &[("src/lib.rs", "PUSH_BROKEN\n")]);
    let mut cfg = config_with_fake_rust(wrapper);
    cfg.push_diagnostics_wait = Duration::from_millis(250);
    let (_tx, rx) = watch::channel(false);
    let manager = LspManager::start_with_options(
        data_dir,
        "test-host".to_string(),
        cfg,
        Arc::new(SystemRssSampler),
        Arc::new(StrictOfflineRejectSource),
        rx,
        None,
    );

    let during = manager
        .query(read_request(
            &wt,
            ReadQueryKind::Diagnostics,
            "src/lib.rs",
            "PUSH_BROKEN\n",
        ))
        .await
        .expect("indexing query succeeds");
    assert!(during.diagnostics.is_empty());
    assert_eq!(during.document_version, Some(1));
    assert_eq!(during.diagnostics_generation, None);
    assert_eq!(during.diagnostics_state, Some(DiagnosticsState::Indexing));

    fs::write(&ready_file, "ready\n").expect("signal ready");

    let after = manager
        .query(read_request(
            &wt,
            ReadQueryKind::Diagnostics,
            "src/lib.rs",
            "PUSH_BROKEN\n",
        ))
        .await
        .expect("post-indexing query succeeds");
    assert_eq!(after.document_version, Some(1));
    assert_eq!(after.diagnostics_state, Some(DiagnosticsState::Complete));
    assert!(after.diagnostics_generation.unwrap_or(0) >= 1);
    assert_eq!(after.diagnostics.len(), 1);
    assert_eq!(after.diagnostics[0].code.as_deref(), Some("IDX01"));
    assert_eq!(after.diagnostics[0].message, "after-index-v1");

    let status = manager.status().await;
    assert_eq!(status.blocked_server_edits, 0);

    manager.shutdown().await;
}

#[tokio::test]
async fn silent_push_server_state_is_pending_not_complete_and_empty_push_is_complete() {
    let tmp = TempTestDir::new("push-state");
    let wt = tmp.create_worktree(
        "wt-a",
        &[
            ("src/silent.rs", "silent\n"),
            ("src/clean.rs", "EMPTY_PUSH\n"),
        ],
    );
    let (manager, _tx) = start_push_only_manager(&tmp, Some(Duration::from_millis(250)));

    let silent = manager
        .query(read_request(
            &wt,
            ReadQueryKind::Diagnostics,
            "src/silent.rs",
            "silent\n",
        ))
        .await
        .expect("silent query");
    assert!(silent.diagnostics.is_empty());
    assert_eq!(silent.diagnostics_generation, Some(0));
    assert_eq!(silent.diagnostics_state, Some(DiagnosticsState::Pending));

    let clean = manager
        .query(read_request(
            &wt,
            ReadQueryKind::Diagnostics,
            "src/clean.rs",
            "EMPTY_PUSH\n",
        ))
        .await
        .expect("clean query");
    assert!(clean.diagnostics.is_empty());
    assert!(clean.diagnostics_generation.unwrap_or(0) >= 1);
    assert_eq!(clean.diagnostics_state, Some(DiagnosticsState::Complete));

    let silent_after = manager
        .query(read_request(
            &wt,
            ReadQueryKind::Diagnostics,
            "src/silent.rs",
            "silent\n",
        ))
        .await
        .expect("silent query after another file settled");
    assert!(silent_after.diagnostics.is_empty());
    assert_eq!(silent_after.diagnostics_generation, Some(0));
    assert_eq!(
        silent_after.diagnostics_state,
        Some(DiagnosticsState::Pending)
    );

    manager.shutdown().await;
}

const PUSH_EVICT_AND_SETTLE_LSP_PY: &str = r#"import json, os, sys, threading

send_lock = threading.Lock()
docs = {}
phase_file = os.environ["FAKE_PHASE_FILE"]
phase_applied = set()

def send(obj):
    raw = json.dumps(obj).encode("utf-8")
    with send_lock:
        sys.stdout.buffer.write(f"Content-Length: {len(raw)}\r\n\r\n".encode("ascii") + raw)
        sys.stdout.buffer.flush()

def read_msg():
    content_len = None
    while True:
        line = sys.stdin.buffer.readline()
        if not line:
            return None
        s = line.decode("ascii", errors="replace").strip()
        if not s:
            break
        if ":" in s:
            k, v = s.split(":", 1)
            if k.strip().lower() == "content-length":
                content_len = int(v.strip())
    if not content_len:
        return None
    body = sys.stdin.buffer.read(content_len)
    if not body:
        return None
    return json.loads(body.decode("utf-8"))

def poll_phase():
    if not os.path.exists(phase_file):
        return
    with open(phase_file, "r", encoding="utf-8") as fh:
        phase = fh.read().strip()
    if phase == "begin_clear" and "begin_clear" not in phase_applied:
        phase_applied.add("begin_clear")
        send({"jsonrpc": "2.0", "method": "$/progress", "params": {"token": "recheck", "value": {"kind": "begin", "title": "Rechecking"}}})
        for uri, ver in list(docs.items()):
            send({"jsonrpc": "2.0", "method": "textDocument/publishDiagnostics", "params": {"uri": uri, "version": ver, "diagnostics": []}})
    elif phase == "end_only" and "end_only" not in phase_applied:
        phase_applied.add("end_only")
        send({"jsonrpc": "2.0", "method": "$/progress", "params": {"token": "recheck", "value": {"kind": "end"}}})

def loop_poll():
    while True:
        poll_phase()
        threading.Event().wait(0.02)

threading.Thread(target=loop_poll, daemon=True).start()

while True:
    msg = read_msg()
    if msg is None:
        break
    method = msg.get("method")
    msg_id = msg.get("id")
    params = msg.get("params") or {}
    if method is None:
        continue
    if method == "initialize":
        send({
            "jsonrpc": "2.0",
            "id": msg_id,
            "result": {
                "capabilities": {
                    "positionEncoding": "utf-8",
                    "textDocumentSync": {"openClose": True, "change": 1},
                }
            },
        })
    elif method == "textDocument/didOpen":
        td = params.get("textDocument") or {}
        uri = td.get("uri", "")
        ver = td.get("version", 1)
        docs[uri] = ver
        send({
            "jsonrpc": "2.0",
            "method": "textDocument/publishDiagnostics",
            "params": {
                "uri": uri,
                "version": ver,
                "diagnostics": [{
                    "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 4}},
                    "severity": 1,
                    "code": "STALE01",
                    "source": "fake-push",
                    "message": "stale-before-clear",
                }],
            },
        })
    elif method == "textDocument/diagnostic":
        poll_phase()
        send({"jsonrpc": "2.0", "id": msg_id, "error": {"code": -32601, "message": "pull unsupported"}})
    elif method == "shutdown":
        send({"jsonrpc": "2.0", "id": msg_id, "result": None})
    elif method == "exit":
        break
"#;

#[tokio::test]
async fn push_empty_during_progress_evicts_stale_error_and_settles_clean_after_progress_end() {
    let tmp = TempTestDir::new("push-evict-settle");
    let data_dir = tmp.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let phase_file = tmp.path().join("phase.txt");
    let script = tmp.path().join("fake_evict.py");
    fs::write(&script, PUSH_EVICT_AND_SETTLE_LSP_PY).expect("write script");
    let wrapper = tmp.path().join("fake_evict_wrapper.sh");
    fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo \"rust-analyzer 1.0.0\"; exit 0; fi\nexport FAKE_PHASE_FILE=\"{}\"\nexec python3 \"{}\" \"$@\"\n",
            phase_file.display(),
            script.display()
        ),
    )
    .expect("write wrapper");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
    }

    let wt = tmp.create_worktree("wt-a", &[("src/lib.rs", "fn a() {}\n")]);
    let mut cfg = config_with_fake_rust(wrapper);
    cfg.push_diagnostics_wait = Duration::from_millis(200);
    let (_tx, rx) = watch::channel(false);
    let manager = LspManager::start_with_options(
        data_dir,
        "test-host".to_string(),
        cfg,
        Arc::new(SystemRssSampler),
        Arc::new(StrictOfflineRejectSource),
        rx,
        None,
    );

    let initial = manager
        .query(read_request(
            &wt,
            ReadQueryKind::Diagnostics,
            "src/lib.rs",
            "fn a() {}\n",
        ))
        .await
        .expect("initial error");
    assert_eq!(initial.diagnostics.len(), 1);
    assert_eq!(initial.diagnostics[0].code.as_deref(), Some("STALE01"));
    assert_eq!(initial.diagnostics_state, Some(DiagnosticsState::Complete));

    fs::write(&phase_file, "begin_clear").expect("write begin_clear");
    tokio::time::sleep(Duration::from_millis(100)).await;

    let during = manager
        .query(read_request(
            &wt,
            ReadQueryKind::Diagnostics,
            "src/lib.rs",
            "fn a() {}\n",
        ))
        .await
        .expect("during progress clear");
    assert!(
        during.diagnostics.is_empty(),
        "stale error must be evicted on empty push during indexing: {during:?}"
    );
    assert_eq!(during.diagnostics_generation, None);
    assert_eq!(during.diagnostics_state, Some(DiagnosticsState::Indexing));

    fs::write(&phase_file, "end_only").expect("write end_only");
    tokio::time::sleep(Duration::from_millis(100)).await;

    let settled = manager
        .query(read_request(
            &wt,
            ReadQueryKind::Diagnostics,
            "src/lib.rs",
            "fn a() {}\n",
        ))
        .await
        .expect("settled clean after progress end");
    assert!(settled.diagnostics.is_empty());
    assert_eq!(settled.diagnostics_state, Some(DiagnosticsState::Complete));
    assert!(settled.diagnostics_generation.unwrap_or(0) >= 1);

    let started = Instant::now();
    let cached = manager
        .query(read_request(
            &wt,
            ReadQueryKind::Diagnostics,
            "src/lib.rs",
            "fn a() {}\n",
        ))
        .await
        .expect("cached clean hit");
    assert!(cached.diagnostics.is_empty());
    assert_eq!(cached.diagnostics_state, Some(DiagnosticsState::Complete));
    assert_eq!(
        cached.diagnostics_generation,
        settled.diagnostics_generation
    );
    assert!(
        started.elapsed() < Duration::from_millis(150),
        "settled clean push must return immediately from cache"
    );

    manager.shutdown().await;
}

const PULL_MID_TRANSITION_LSP_PY: &str = r#"import json, sys, threading

send_lock = threading.Lock()
pull_count = 0

def send(obj):
    raw = json.dumps(obj).encode("utf-8")
    with send_lock:
        sys.stdout.buffer.write(f"Content-Length: {len(raw)}\r\n\r\n".encode("ascii") + raw)
        sys.stdout.buffer.flush()

def read_msg():
    content_len = None
    while True:
        line = sys.stdin.buffer.readline()
        if not line:
            return None
        s = line.decode("ascii", errors="replace").strip()
        if not s:
            break
        if ":" in s:
            k, v = s.split(":", 1)
            if k.strip().lower() == "content-length":
                content_len = int(v.strip())
    if not content_len:
        return None
    body = sys.stdin.buffer.read(content_len)
    if not body:
        return None
    return json.loads(body.decode("utf-8"))

while True:
    msg = read_msg()
    if msg is None:
        break
    method = msg.get("method")
    msg_id = msg.get("id")
    if method is None:
        continue
    if method == "initialize":
        send({
            "jsonrpc": "2.0",
            "id": msg_id,
            "result": {
                "serverInfo": {"name": "rust-analyzer", "version": "1.94.1"},
                "capabilities": {
                    "positionEncoding": "utf-8",
                    "textDocumentSync": {"openClose": True, "change": 1},
                    "diagnosticProvider": {"interFileDependencies": True},
                },
            },
        })
    elif method == "initialized":
        send({"jsonrpc": "2.0", "method": "experimental/serverStatus", "params": {"health": "ok", "quiescent": False, "message": None}})
        send({"jsonrpc": "2.0", "method": "$/progress", "params": {"token": "never-closed", "value": {"kind": "begin", "title": "Leaked"}}})
    elif method == "textDocument/diagnostic":
        pull_count += 1
        if pull_count == 1:
            send({"jsonrpc": "2.0", "method": "experimental/serverStatus", "params": {"health": "ok", "quiescent": True, "message": None}})
            send({"jsonrpc": "2.0", "id": msg_id, "result": {"kind": "full", "items": []}})
        else:
            send({
                "jsonrpc": "2.0",
                "id": msg_id,
                "result": {
                    "kind": "full",
                    "items": [{
                        "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 4}},
                        "severity": 1,
                        "code": "E0308",
                        "source": "rust-analyzer",
                        "message": "mismatched types after transition",
                    }],
                },
            })
    elif method == "shutdown":
        send({"jsonrpc": "2.0", "id": msg_id, "result": None})
    elif method == "exit":
        break
"#;

#[tokio::test]
async fn pull_diagnostics_repulls_once_when_quiescent_completes_mid_request_despite_unclosed_progress()
 {
    let tmp = TempTestDir::new("pull-mid-transition");
    let data_dir = tmp.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let script = tmp.path().join("fake_transition.py");
    fs::write(&script, PULL_MID_TRANSITION_LSP_PY).expect("write script");
    let wrapper = tmp.path().join("fake_transition_wrapper.sh");
    fs::write(
        &wrapper,
        format!(
            "#!/bin/sh\nif [ \"$1\" = \"--version\" ]; then echo \"rust-analyzer 1.94.1\"; exit 0; fi\nexec python3 \"{}\" \"$@\"\n",
            script.display()
        ),
    )
    .expect("write wrapper");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).unwrap();
    }

    let wt = tmp.create_worktree(
        "wt-a",
        &[("src/lib.rs", "pub fn broken() -> i32 { \"x\" }\n")],
    );
    let (_tx, rx) = watch::channel(false);
    let manager = LspManager::start_with_options(
        data_dir,
        "test-host".to_string(),
        config_with_fake_rust(wrapper),
        Arc::new(SystemRssSampler),
        Arc::new(StrictOfflineRejectSource),
        rx,
        None,
    );

    let diag = manager
        .query(read_request(
            &wt,
            ReadQueryKind::Diagnostics,
            "src/lib.rs",
            "pub fn broken() -> i32 { \"x\" }\n",
        ))
        .await
        .expect("mid-request transition repulls");
    assert_eq!(diag.document_version, Some(1));
    assert_eq!(diag.diagnostics_state, Some(DiagnosticsState::Complete));
    assert!(diag.diagnostics_generation.unwrap_or(0) >= 1);
    assert_eq!(diag.diagnostics.len(), 1);
    assert_eq!(diag.diagnostics[0].code.as_deref(), Some("E0308"));

    manager.shutdown().await;
}

fn config_with_all_fake_languages(wrapper: &Path) -> LspManagerConfig {
    let mut overrides = BTreeMap::new();
    for &lang in LspLanguage::all() {
        overrides.insert(
            lang,
            BinarySpec {
                binary: wrapper.to_path_buf(),
                args: Vec::new(),
            },
        );
    }
    LspManagerConfig {
        disabled_override: Some(false),
        binary_overrides: overrides,
        ..LspManagerConfig::default()
    }
}

fn lang_read_request(
    language: LspLanguage,
    worktree: &Path,
    path: &str,
    buffer_text: Option<&str>,
) -> LspReadRequest {
    LspReadRequest {
        language,
        worktree_root: worktree.display().to_string(),
        operation: ReadQueryKind::Definition,
        raw_method: None,
        path: Some(path.to_string()),
        line: Some(0),
        character: Some(0),
        include_declaration: None,
        query: None,
        buffer_text: buffer_text.map(ToString::to_string),
        timeout_ms: Some(5_000),
    }
}

#[tokio::test]
async fn kotlin_per_language_rss_cap_allows_over_1gib_while_other_languages_trip() {
    let tmp = TempTestDir::new("kotlin-per-lang-rss");
    let data_dir = tmp.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let wt_kt = tmp.create_worktree(
        "wt-kt",
        &[
            ("workspace.json", "{}\n"),
            ("src/Main.kt", "fun main() {}\n"),
        ],
    );
    let wt_rs = tmp.create_worktree("wt-rs", &[("src/lib.rs", "fn a() {}\n")]);
    let wrapper = tmp.write_fake_lsp_wrapper(&tmp.path().join("spawns.log"), "utf-16");

    let sampler = Arc::new(MockRssSampler::new(50 * 1024 * 1024));
    let (_tx, rx) = watch::channel(false);
    let manager = LspManager::start_with_options(
        data_dir,
        "test-host".to_string(),
        config_with_all_fake_languages(&wrapper),
        sampler.clone(),
        Arc::new(StrictOfflineRejectSource),
        rx,
        None,
    );

    let kt_first = manager
        .query(lang_read_request(
            LspLanguage::Kotlin,
            &wt_kt,
            "src/Main.kt",
            None,
        ))
        .await
        .expect("kotlin spawns");
    sampler.set_pid_rss(kt_first.pid, 3_535 * 1024 * 1024);
    manager.enforce_rss_limits().await;

    let st_kt = manager.status().await;
    assert_eq!(st_kt.active_instances, 1);
    assert_eq!(st_kt.memory_evictions, 0);
    assert!(st_kt.degraded_keys.is_empty());
    assert_eq!(st_kt.global_rss_limit_bytes, 5 * 1024 * 1024 * 1024);

    let kt_second = manager
        .query(lang_read_request(
            LspLanguage::Kotlin,
            &wt_kt,
            "src/Main.kt",
            None,
        ))
        .await
        .expect("kotlin stays alive at 3535 MiB");
    assert_eq!(kt_second.pid, kt_first.pid);

    let rs_first = manager
        .query(lang_read_request(
            LspLanguage::Rust,
            &wt_rs,
            "src/lib.rs",
            None,
        ))
        .await
        .expect("rust spawns under 5 GiB global budget");
    sampler.set_pid_rss(rs_first.pid, 1_100 * 1024 * 1024);
    manager.enforce_rss_limits().await;

    let st_after_rs = manager.status().await;
    assert_eq!(st_after_rs.active_instances, 1);
    assert_eq!(st_after_rs.instances[0].language, LspLanguage::Kotlin);
    assert_eq!(st_after_rs.memory_evictions, 1);

    let rs_second = manager
        .query(lang_read_request(
            LspLanguage::Rust,
            &wt_rs,
            "src/lib.rs",
            None,
        ))
        .await
        .expect("rust spawns for second trip");
    sampler.set_pid_rss(rs_second.pid, 1_100 * 1024 * 1024);
    manager.enforce_rss_limits().await;

    let rs_blocked = manager
        .query(lang_read_request(
            LspLanguage::Rust,
            &wt_rs,
            "src/lib.rs",
            None,
        ))
        .await
        .expect_err("rust must trip circuit breaker after two >1 GiB evictions");
    assert_eq!(rs_blocked.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(rs_blocked.code, "lsp_degraded_oom");

    sampler.set_pid_rss(kt_first.pid, 4_200 * 1024 * 1024);
    manager.enforce_rss_limits().await;
    let kt_after_first_oom = manager
        .query(lang_read_request(
            LspLanguage::Kotlin,
            &wt_kt,
            "src/Main.kt",
            None,
        ))
        .await
        .expect("kotlin allowed after 1 OOM trip");
    assert_ne!(kt_after_first_oom.pid, kt_first.pid);

    sampler.set_pid_rss(kt_after_first_oom.pid, 4_200 * 1024 * 1024);
    manager.enforce_rss_limits().await;
    let kt_blocked = manager
        .query(lang_read_request(
            LspLanguage::Kotlin,
            &wt_kt,
            "src/Main.kt",
            None,
        ))
        .await
        .expect_err("kotlin must trip circuit breaker after two >4 GiB evictions");
    assert_eq!(kt_blocked.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(kt_blocked.code, "lsp_degraded_oom");

    manager.shutdown().await;
}

#[tokio::test]
async fn dynamic_global_rss_budget_expands_for_kotlin_and_global_eviction_does_not_trip_oom() {
    let tmp = TempTestDir::new("dynamic-global-rss");
    let data_dir = tmp.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let wt_kt = tmp.create_worktree("wt-kt", &[("src/Main.kt", "fun main() {}\n")]);
    let wt_rs = tmp.create_worktree("wt-rs", &[("src/lib.rs", "fn a() {}\n")]);
    let wt_ts = tmp.create_worktree("wt-ts", &[("src/index.ts", "export const a = 1;\n")]);
    let wt_sw = tmp.create_worktree("wt-sw", &[("Sources/main.swift", "let x = 1\n")]);
    let wrapper = tmp.write_fake_lsp_wrapper(&tmp.path().join("spawns.log"), "utf-16");

    let sampler = Arc::new(MockRssSampler::new(100 * 1024 * 1024));
    let (_tx, rx) = watch::channel(false);
    let manager = LspManager::start_with_options(
        data_dir,
        "test-host".to_string(),
        config_with_all_fake_languages(&wrapper),
        sampler.clone(),
        Arc::new(StrictOfflineRejectSource),
        rx,
        None,
    );

    assert_eq!(
        manager.status().await.global_rss_limit_bytes,
        2 * 1024 * 1024 * 1024
    );

    let kt = manager
        .query(lang_read_request(
            LspLanguage::Kotlin,
            &wt_kt,
            "src/Main.kt",
            None,
        ))
        .await
        .expect("kotlin spawns");
    sampler.set_pid_rss(kt.pid, 2_800 * 1024 * 1024);

    let rs = manager
        .query(lang_read_request(
            LspLanguage::Rust,
            &wt_rs,
            "src/lib.rs",
            None,
        ))
        .await
        .expect("rust spawns alongside kotlin");
    sampler.set_pid_rss(rs.pid, 350 * 1024 * 1024);

    let ts = manager
        .query(lang_read_request(
            LspLanguage::TypeScript,
            &wt_ts,
            "src/index.ts",
            None,
        ))
        .await
        .expect("typescript spawns alongside kotlin");
    sampler.set_pid_rss(ts.pid, 350 * 1024 * 1024);

    let sw = manager
        .query(lang_read_request(
            LspLanguage::Swift,
            &wt_sw,
            "Sources/main.swift",
            None,
        ))
        .await
        .expect("swift spawns as 4th concurrent instance alongside kotlin");
    sampler.set_pid_rss(sw.pid, 350 * 1024 * 1024);

    manager.enforce_rss_limits().await;
    let st_four = manager.status().await;
    assert_eq!(st_four.active_instances, 4);
    assert_eq!(st_four.global_rss_limit_bytes, 5 * 1024 * 1024 * 1024);
    assert_eq!(st_four.memory_evictions, 0);
    assert!(st_four.degraded_keys.is_empty());

    assert!(
        manager
            .shutdown_instance(LspLanguage::Kotlin, &wt_kt.display().to_string())
            .await
            .expect("shutdown kotlin")
    );
    assert_eq!(
        manager.status().await.global_rss_limit_bytes,
        2 * 1024 * 1024 * 1024
    );

    let mgr_rs = Arc::clone(&manager);
    let rs_root = wt_rs.clone();
    let busy_rs = tokio::spawn(async move {
        mgr_rs
            .query(lang_read_request(
                LspLanguage::Rust,
                &rs_root,
                "src/lib.rs",
                Some("SLOW_600\n"),
            ))
            .await
    });
    let mgr_ts = Arc::clone(&manager);
    let ts_root = wt_ts.clone();
    let busy_ts = tokio::spawn(async move {
        mgr_ts
            .query(lang_read_request(
                LspLanguage::TypeScript,
                &ts_root,
                "src/index.ts",
                Some("SLOW_600\n"),
            ))
            .await
    });
    let mgr_sw = Arc::clone(&manager);
    let sw_root = wt_sw.clone();
    let busy_sw = tokio::spawn(async move {
        mgr_sw
            .query(lang_read_request(
                LspLanguage::Swift,
                &sw_root,
                "Sources/main.swift",
                Some("SLOW_600\n"),
            ))
            .await
    });

    let wait_three = Instant::now() + Duration::from_secs(3);
    loop {
        let st = manager.status().await;
        if st.active_instances == 3 && st.instances.iter().all(|i| i.active_requests == 1) {
            break;
        }
        assert!(
            Instant::now() < wait_three,
            "three non-kotlin instances did not enter busy state"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    sampler.set_pid_rss(rs.pid, 950 * 1024 * 1024);
    sampler.set_pid_rss(ts.pid, 850 * 1024 * 1024);
    sampler.set_pid_rss(sw.pid, 500 * 1024 * 1024);
    manager.enforce_rss_limits().await;

    let st_reverted = manager.status().await;
    assert_eq!(st_reverted.active_instances, 2);
    assert_eq!(st_reverted.memory_evictions, 1);
    assert!(st_reverted.degraded_keys.is_empty());

    let _ = busy_rs.await;
    let _ = busy_ts.await;
    let _ = busy_sw.await;

    let rs_busy_2 = {
        let mgr_ts2 = Arc::clone(&manager);
        let ts_root2 = wt_ts.clone();
        let mgr_sw2 = Arc::clone(&manager);
        let sw_root2 = wt_sw.clone();
        let h_ts = tokio::spawn(async move {
            mgr_ts2
                .query(lang_read_request(
                    LspLanguage::TypeScript,
                    &ts_root2,
                    "src/index.ts",
                    Some("SLOW_600\n"),
                ))
                .await
        });
        let h_sw = tokio::spawn(async move {
            mgr_sw2
                .query(lang_read_request(
                    LspLanguage::Swift,
                    &sw_root2,
                    "Sources/main.swift",
                    Some("SLOW_600\n"),
                ))
                .await
        });
        let wait_two = Instant::now() + Duration::from_secs(3);
        loop {
            let st = manager.status().await;
            if st.active_instances == 2 && st.instances.iter().all(|i| i.active_requests == 1) {
                break;
            }
            assert!(
                Instant::now() < wait_two,
                "two instances did not enter busy state"
            );
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        sampler.set_pid_rss(ts.pid, 1024 * 1024 * 1024);
        sampler.set_pid_rss(sw.pid, 1024 * 1024 * 1024);

        let non_kt_blocked = manager
            .query(lang_read_request(
                LspLanguage::Rust,
                &wt_rs,
                "src/lib.rs",
                None,
            ))
            .await
            .expect_err("non-kotlin spawn must be rejected at 2 GiB global budget");
        assert_eq!(non_kt_blocked.status, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(non_kt_blocked.code, "lsp_memory_limit_exceeded");

        let kt_starting_allowed = manager
            .query(lang_read_request(
                LspLanguage::Kotlin,
                &wt_kt,
                "src/Main.kt",
                None,
            ))
            .await
            .expect("kotlin starting must expand global budget to 5 GiB");
        assert!(kt_starting_allowed.pid > 0);
        let _ = h_ts.await;
        let _ = h_sw.await;
        kt_starting_allowed.pid
    };
    assert!(rs_busy_2 > 0);

    manager.shutdown().await;
}

#[tokio::test]
async fn circuit_breaker_cooldown_single_probe_recovers_and_retrips_without_sleep() {
    let tmp = TempTestDir::new("cb-recovery");
    let data_dir = tmp.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let wt = tmp.create_worktree("wt-kt", &[("src/Main.kt", "fun main() {}\n")]);
    let wrapper = tmp.write_fake_lsp_wrapper(&tmp.path().join("spawns.log"), "utf-16");

    let clock = ManualClock::new();
    let sampler = Arc::new(MockRssSampler::new(150 * 1024 * 1024));
    let mut cfg = config_with_all_fake_languages(&wrapper);
    cfg.per_language_rss_limits
        .insert(LspLanguage::Kotlin, 100 * 1024 * 1024);
    cfg.circuit_breaker_threshold = 2;
    cfg.circuit_breaker_cooldown = Duration::from_secs(60);
    cfg.clock = Some(clock.clone());

    let (_tx, rx) = watch::channel(false);
    let manager = LspManager::start_with_options(
        data_dir,
        "test-host".to_string(),
        cfg,
        sampler.clone(),
        Arc::new(StrictOfflineRejectSource),
        rx,
        None,
    );

    let _ = manager
        .query(lang_read_request(
            LspLanguage::Kotlin,
            &wt,
            "src/Main.kt",
            None,
        ))
        .await
        .expect("trip 1 executes and evicts");
    assert!(manager.status().await.degraded_keys.is_empty());

    let _ = manager
        .query(lang_read_request(
            LspLanguage::Kotlin,
            &wt,
            "src/Main.kt",
            None,
        ))
        .await
        .expect("trip 2 executes and opens breaker");

    let st_open = manager.status().await;
    assert_eq!(st_open.degraded_keys.len(), 1);
    assert_eq!(st_open.degraded_keys[0]["oomTrips"], 2);
    assert_eq!(st_open.degraded_keys[0]["cooldownRemainingMs"], 60_000);

    let err_immediate = manager
        .query(lang_read_request(
            LspLanguage::Kotlin,
            &wt,
            "src/Main.kt",
            None,
        ))
        .await
        .expect_err("must block immediately after opening");
    assert_eq!(err_immediate.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(err_immediate.code, "lsp_degraded_oom");

    clock.advance(Duration::from_secs(59));
    let err_before_expiry = manager
        .query(lang_read_request(
            LspLanguage::Kotlin,
            &wt,
            "src/Main.kt",
            None,
        ))
        .await
        .expect_err("must remain blocked before 60s cooldown elapses");
    assert_eq!(err_before_expiry.code, "lsp_degraded_oom");

    clock.advance(Duration::from_secs(1));
    let _ = manager
        .query(lang_read_request(
            LspLanguage::Kotlin,
            &wt,
            "src/Main.kt",
            None,
        ))
        .await
        .expect("half-open probe allowed after 60s");

    let st_retripped = manager.status().await;
    assert_eq!(st_retripped.degraded_keys.len(), 1);
    assert_eq!(st_retripped.degraded_keys[0]["oomTrips"], 3);
    assert_eq!(st_retripped.degraded_keys[0]["cooldownRemainingMs"], 60_000);
    assert_eq!(st_retripped.degraded_keys[0]["probeInFlight"], false);

    let err_after_retrip = manager
        .query(lang_read_request(
            LspLanguage::Kotlin,
            &wt,
            "src/Main.kt",
            None,
        ))
        .await
        .expect_err("re-tripped cooldown must block next request");
    assert_eq!(err_after_retrip.code, "lsp_degraded_oom");

    clock.advance(Duration::from_secs(59));
    let err_still_retripped = manager
        .query(lang_read_request(
            LspLanguage::Kotlin,
            &wt,
            "src/Main.kt",
            None,
        ))
        .await
        .expect_err("re-tripped cooldown must last full 60s");
    assert_eq!(err_still_retripped.code, "lsp_degraded_oom");

    clock.advance(Duration::from_secs(1));
    sampler.set_default_rss(50 * 1024 * 1024);

    let mgr_probe = Arc::clone(&manager);
    let wt_probe = wt.clone();
    let probe_task = tokio::spawn(async move {
        mgr_probe
            .query(lang_read_request(
                LspLanguage::Kotlin,
                &wt_probe,
                "src/Main.kt",
                Some("SLOW_300\n"),
            ))
            .await
    });

    let wait_probe = Instant::now() + Duration::from_secs(3);
    loop {
        let st = manager.status().await;
        if st.active_instances == 1
            && st.instances[0].active_requests == 1
            && st
                .degraded_keys
                .first()
                .and_then(|k| k["probeInFlight"].as_bool())
                == Some(true)
        {
            break;
        }
        assert!(Instant::now() < wait_probe, "probe did not start in time");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }

    let concurrent_blocked = manager
        .query(lang_read_request(
            LspLanguage::Kotlin,
            &wt,
            "src/Main.kt",
            None,
        ))
        .await
        .expect_err("only 1 half-open probe request may run at a time");
    assert_eq!(concurrent_blocked.status, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(concurrent_blocked.code, "lsp_degraded_oom");

    probe_task
        .await
        .unwrap()
        .expect("clean probe completes within RSS limit");

    let st_recovered = manager.status().await;
    assert!(st_recovered.degraded_keys.is_empty());
    assert_eq!(st_recovered.active_instances, 1);

    sampler.set_default_rss(150 * 1024 * 1024);
    let _ = manager
        .query(lang_read_request(
            LspLanguage::Kotlin,
            &wt,
            "src/Main.kt",
            None,
        ))
        .await
        .expect("first OOM after reset must not immediately re-open breaker");
    assert!(manager.status().await.degraded_keys.is_empty());

    let _ = manager
        .query(lang_read_request(
            LspLanguage::Kotlin,
            &wt,
            "src/Main.kt",
            None,
        ))
        .await
        .expect("second OOM after reset opens breaker again");
    let st_reopened = manager.status().await;
    assert_eq!(st_reopened.degraded_keys.len(), 1);
    assert_eq!(st_reopened.degraded_keys[0]["oomTrips"], 2);

    manager.shutdown().await;
}

#[tokio::test]
async fn circuit_breaker_probe_cancel_spawn_failure_and_query_error_retrip_without_wedging() {
    let tmp = TempTestDir::new("cb-probe-failures");
    let data_dir = tmp.path().join("data");
    fs::create_dir_all(&data_dir).unwrap();
    let wt = tmp.create_worktree("wt-kt", &[("src/Main.kt", "fun main() {}\n")]);
    let inner_wrapper = tmp.write_fake_lsp_wrapper(&tmp.path().join("spawns.log"), "utf-16");
    let fail_marker = tmp.path().join("fail-spawn.marker");
    let gated_wrapper = tmp.path().join("fake-lsp-gated.sh");
    fs::write(
        &gated_wrapper,
        format!(
            "#!/bin/sh\nif [ -f '{}' ]; then exit 1; fi\nexec '{}' \"$@\"\n",
            fail_marker.display(),
            inner_wrapper.display()
        ),
    )
    .expect("write gated wrapper");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&gated_wrapper, fs::Permissions::from_mode(0o755))
            .expect("chmod gated wrapper");
    }

    let clock = ManualClock::new();
    let sampler = Arc::new(MockRssSampler::new(150 * 1024 * 1024));
    let mut cfg = config_with_all_fake_languages(&gated_wrapper);
    cfg.per_language_rss_limits
        .insert(LspLanguage::Kotlin, 100 * 1024 * 1024);
    cfg.circuit_breaker_threshold = 2;
    cfg.circuit_breaker_cooldown = Duration::from_secs(60);
    cfg.clock = Some(clock.clone());

    let (_tx, rx) = watch::channel(false);
    let manager = LspManager::start_with_options(
        data_dir,
        "test-host".to_string(),
        cfg,
        sampler.clone(),
        Arc::new(StrictOfflineRejectSource),
        rx,
        None,
    );

    for _ in 0..2 {
        let _ = manager
            .query(lang_read_request(
                LspLanguage::Kotlin,
                &wt,
                "src/Main.kt",
                None,
            ))
            .await
            .expect("initial OOM trip");
    }
    assert_eq!(manager.status().await.degraded_keys.len(), 1);

    clock.advance(Duration::from_secs(60));
    sampler.set_default_rss(50 * 1024 * 1024);

    let mgr_cancel = Arc::clone(&manager);
    let wt_cancel = wt.clone();
    let cancelled_probe = tokio::spawn(async move {
        mgr_cancel
            .query(lang_read_request(
                LspLanguage::Kotlin,
                &wt_cancel,
                "src/Main.kt",
                Some("SLOW_600\n"),
            ))
            .await
    });
    let wait_started = Instant::now() + Duration::from_secs(3);
    loop {
        let st = manager.status().await;
        if st.active_instances == 1
            && st.instances[0].active_requests == 1
            && st
                .degraded_keys
                .first()
                .and_then(|k| k["probeInFlight"].as_bool())
                == Some(true)
        {
            break;
        }
        assert!(
            Instant::now() < wait_started,
            "probe to cancel did not start"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    cancelled_probe.abort();
    let _ = cancelled_probe.await;

    let st_after_cancel = manager.status().await;
    assert_eq!(st_after_cancel.degraded_keys.len(), 1);
    assert_eq!(st_after_cancel.degraded_keys[0]["probeInFlight"], false);
    assert_eq!(
        st_after_cancel.degraded_keys[0]["cooldownRemainingMs"],
        60_000
    );
    let blocked_after_cancel = manager
        .query(lang_read_request(
            LspLanguage::Kotlin,
            &wt,
            "src/Main.kt",
            None,
        ))
        .await
        .expect_err("cancelled probe must re-trip 60s cooldown");
    assert_eq!(blocked_after_cancel.code, "lsp_degraded_oom");

    clock.advance(Duration::from_secs(59));
    let still_blocked_after_cancel = manager
        .query(lang_read_request(
            LspLanguage::Kotlin,
            &wt,
            "src/Main.kt",
            None,
        ))
        .await
        .expect_err("cancelled probe cooldown must hold until 60s");
    assert_eq!(still_blocked_after_cancel.code, "lsp_degraded_oom");

    let _ = manager
        .shutdown_instance(LspLanguage::Kotlin, &wt.display().to_string())
        .await;
    fs::write(&fail_marker, "1").expect("create fail marker");
    clock.advance(Duration::from_secs(1));
    let spawn_err = manager
        .query(lang_read_request(
            LspLanguage::Kotlin,
            &wt,
            "src/Main.kt",
            None,
        ))
        .await
        .expect_err("spawn failure probe must surface spawn/handshake error");
    assert_ne!(spawn_err.code, "lsp_degraded_oom");
    fs::remove_file(&fail_marker).expect("remove fail marker");

    let st_after_spawn_err = manager.status().await;
    assert_eq!(st_after_spawn_err.degraded_keys.len(), 1);
    assert_eq!(st_after_spawn_err.degraded_keys[0]["probeInFlight"], false);
    assert_eq!(
        st_after_spawn_err.degraded_keys[0]["cooldownRemainingMs"],
        60_000
    );
    let blocked_after_spawn_err = manager
        .query(lang_read_request(
            LspLanguage::Kotlin,
            &wt,
            "src/Main.kt",
            None,
        ))
        .await
        .expect_err("spawn failure probe must re-trip 60s cooldown");
    assert_eq!(blocked_after_spawn_err.code, "lsp_degraded_oom");

    clock.advance(Duration::from_secs(59));
    let still_blocked_after_spawn_err = manager
        .query(lang_read_request(
            LspLanguage::Kotlin,
            &wt,
            "src/Main.kt",
            None,
        ))
        .await
        .expect_err("spawn failure cooldown must hold until 60s");
    assert_eq!(still_blocked_after_spawn_err.code, "lsp_degraded_oom");

    clock.advance(Duration::from_secs(1));
    let mut timeout_req =
        lang_read_request(LspLanguage::Kotlin, &wt, "src/Main.kt", Some("SLOW_600\n"));
    timeout_req.timeout_ms = Some(50);
    let query_err = manager
        .query(timeout_req)
        .await
        .expect_err("timed-out probe must return query error");
    assert_eq!(query_err.code, "lsp_request_timeout");

    let st_after_query_err = manager.status().await;
    assert_eq!(st_after_query_err.active_instances, 1);
    assert_eq!(st_after_query_err.degraded_keys.len(), 1);
    assert_eq!(st_after_query_err.degraded_keys[0]["probeInFlight"], false);
    assert_eq!(
        st_after_query_err.degraded_keys[0]["cooldownRemainingMs"],
        60_000
    );
    let blocked_after_query_err = manager
        .query(lang_read_request(
            LspLanguage::Kotlin,
            &wt,
            "src/Main.kt",
            None,
        ))
        .await
        .expect_err(
            "timed-out probe must re-trip cooldown even when instance stays alive within RSS",
        );
    assert_eq!(blocked_after_query_err.code, "lsp_degraded_oom");

    clock.advance(Duration::from_secs(60));
    let recovered = manager
        .query(lang_read_request(
            LspLanguage::Kotlin,
            &wt,
            "src/Main.kt",
            Some("fun clean() {}\n"),
        ))
        .await
        .expect("fresh probe after re-tripped cooldown must succeed and recover");
    assert!(recovered.pid > 0);
    assert!(manager.status().await.degraded_keys.is_empty());

    manager.shutdown().await;
}
