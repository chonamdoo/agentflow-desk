use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use sha2::{Digest, Sha256};
use tokio::sync::watch;
use uuid::Uuid;

use crate::install::{
    InstallArtifactSource, InstallBinding, InstallSourceSpec, LspLanguage, write_bytes_cancellable,
};
use crate::{BinarySpec, LspError, LspManager, LspManagerConfig};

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

pub struct TempTestDir {
    root: PathBuf,
}

impl TempTestDir {
    pub fn new(label: &str) -> Self {
        let root = std::env::temp_dir().join(format!("af-lsp-test-{label}-{}", Uuid::new_v4()));
        fs::create_dir_all(&root).expect("create temp test dir");
        Self { root }
    }

    pub fn path(&self) -> &Path {
        &self.root
    }

    pub fn create_worktree(&self, name: &str, files: &[(&str, &str)]) -> PathBuf {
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

    pub fn write_fake_lsp_wrapper(&self, spawn_log: &Path, encoding: &str) -> PathBuf {
        self.write_fake_lsp_wrapper_with_typedef(spawn_log, encoding, false)
    }

    pub fn write_fake_lsp_wrapper_with_typedef(
        &self,
        spawn_log: &Path,
        encoding: &str,
        type_definition: bool,
    ) -> PathBuf {
        self.write_fake_lsp_wrapper_with_flags(spawn_log, encoding, type_definition, false)
    }

    pub fn write_fake_lsp_wrapper_push_only(&self, spawn_log: &Path) -> PathBuf {
        self.write_fake_lsp_wrapper_with_flags(spawn_log, "utf-16", false, true)
    }

    pub fn write_fake_lsp_wrapper_with_flags(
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

pub struct LocalFakeArtifactSource {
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

    pub fn fetches(&self) -> u64 {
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

pub fn sha256_hex_bytes(data: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(data);
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for b in digest {
        out.push_str(&format!("{b:02x}"));
    }
    out
}

pub fn config_with_fake_rust(wrapper: PathBuf) -> LspManagerConfig {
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

pub fn owner_binding(manager: &LspManager) -> InstallBinding {
    manager.install_binding_for("desktop_owner:local-human")
}
