use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use tokio::sync::watch;

use super::install::{LspLanguage, StrictOfflineRejectSource};
use super::jsonrpc::ReadQueryKind;
use super::process::SystemRssSampler;
use super::{BinarySpec, LspManager, LspManagerConfig, LspReadRequest};
use af_desk_base::worktree_identity::{WorktreeIdentity, WorktreeProbe};

const GATED_LSP_PY: &str = r#"import json, os, sys, time

log, gate = sys.argv[1], sys.argv[2]
with open(log, "a", encoding="utf-8") as fh:
    fh.write(f"{os.getpid()}\n")

def read_msg():
    size = 0
    while True:
        line = sys.stdin.buffer.readline()
        if not line:
            return None
        text = line.decode("ascii").strip()
        if not text:
            break
        key, value = text.split(":", 1)
        if key.lower() == "content-length":
            size = int(value)
    return json.loads(sys.stdin.buffer.read(size))

def reply(msg, result):
    raw = json.dumps({"jsonrpc": "2.0", "id": msg["id"], "result": result}).encode("utf-8")
    sys.stdout.buffer.write(f"Content-Length: {len(raw)}\r\n\r\n".encode("ascii") + raw)
    sys.stdout.buffer.flush()

while True:
    msg = read_msg()
    if msg is None or msg.get("method") == "exit":
        break
    if msg.get("method") == "initialize":
        while not os.path.exists(gate):
            time.sleep(0.01)
        reply(msg, {"capabilities": {"documentSymbolProvider": True}})
    elif "id" in msg:
        reply(msg, [] if msg["method"] == "textDocument/documentSymbol" else None)
"#;

struct Fixture {
    root: PathBuf,
    worktree: PathBuf,
    spawn_log: PathBuf,
    gate: PathBuf,
    manager: Arc<LspManager>,
    _shutdown: watch::Sender<bool>,
}

impl Fixture {
    fn new(gate_open: bool) -> Self {
        let root = std::env::temp_dir().join(format!("af-lsp-retire-{}", uuid::Uuid::new_v4()));
        fs::create_dir_all(root.join("data")).expect("data dir");
        let script = root.join("gated_lsp.py");
        fs::write(&script, GATED_LSP_PY).expect("fake server");
        let spawn_log = root.join("spawns.log");
        let gate = root.join("gate");
        let wrapper = root.join("gated-lsp.sh");
        fs::write(
            &wrapper,
            format!(
                "#!/bin/sh\nexec python3 -u '{}' '{}' '{}'\n",
                script.display(),
                spawn_log.display(),
                gate.display()
            ),
        )
        .expect("wrapper");
        fs::set_permissions(&wrapper, fs::Permissions::from_mode(0o755)).expect("chmod");
        let mut config = LspManagerConfig {
            disabled_override: Some(false),
            ..LspManagerConfig::default()
        };
        config.binary_overrides.insert(
            LspLanguage::Rust,
            BinarySpec {
                binary: wrapper,
                args: Vec::new(),
            },
        );
        let (shutdown, shutdown_rx) = watch::channel(false);
        let manager = LspManager::start_with_options(
            root.join("data"),
            "test-host".to_string(),
            config,
            Arc::new(SystemRssSampler),
            Arc::new(StrictOfflineRejectSource),
            shutdown_rx,
            None,
        );
        let fixture = Self {
            worktree: root.join("wt"),
            root,
            spawn_log,
            gate,
            manager,
            _shutdown: shutdown,
        };
        create_worktree(&fixture.worktree);
        if gate_open {
            fixture.open_gate();
        }
        fixture
    }

    fn open_gate(&self) {
        fs::write(&self.gate, "open").expect("open gate");
    }

    fn replace_worktree(&self) {
        fs::rename(&self.worktree, self.root.join("moved")).expect("move original");
        create_worktree(&self.worktree);
    }

    fn identity(&self) -> Arc<WorktreeIdentity> {
        match WorktreeIdentity::capture(&self.worktree) {
            WorktreeProbe::Present(identity) => identity,
            other => panic!("worktree must exist: {other:?}"),
        }
    }

    fn request(&self) -> LspReadRequest {
        LspReadRequest {
            language: LspLanguage::Rust,
            worktree_root: self.worktree.display().to_string(),
            operation: ReadQueryKind::DocumentSymbols,
            raw_method: None,
            path: Some("lib.rs".to_string()),
            line: None,
            character: None,
            include_declaration: None,
            query: None,
            buffer_text: None,
            timeout_ms: Some(5_000),
        }
    }

    async fn query_pid(&self) -> u32 {
        self.manager.query(self.request()).await.expect("query").pid
    }

    async fn active_pids(&self) -> Vec<u32> {
        let status = self.manager.status().await;
        status.instances.iter().map(|inst| inst.pid).collect()
    }

    async fn wait_for_spawns(&self, expected: usize) {
        tokio::time::timeout(Duration::from_secs(10), async {
            while fs::read_to_string(&self.spawn_log)
                .unwrap_or_default()
                .lines()
                .count()
                < expected
            {
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("language server must start");
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn create_worktree(path: &Path) {
    fs::create_dir(path).expect("worktree");
    fs::write(path.join("lib.rs"), "fn a() {}\n").expect("source");
}

#[tokio::test]
async fn retire_by_identity_stops_the_original_and_keeps_the_replacement() {
    let fixture = Fixture::new(true);
    let original = fixture.identity();
    let original_pid = fixture.query_pid().await;
    fixture.replace_worktree();
    let replacement_pid = fixture.query_pid().await;
    assert_ne!(original_pid, replacement_pid);
    assert_eq!(fixture.active_pids().await, vec![replacement_pid]);

    for _ in 0..2 {
        let retired = fixture
            .manager
            .begin_retire_worktree(Arc::clone(&original))
            .await
            .expect("retirement task");
        assert_eq!(retired, 0);
    }
    assert_eq!(fixture.query_pid().await, replacement_pid);

    let retired = fixture
        .manager
        .begin_retire_worktree(fixture.identity())
        .await
        .expect("retirement task");
    assert_eq!(retired, 1);
    assert!(fixture.active_pids().await.is_empty());
    fixture.manager.shutdown().await;
}

#[tokio::test]
async fn retire_by_identity_finishes_after_the_waiter_is_dropped() {
    let fixture = Fixture::new(true);
    fixture.query_pid().await;

    drop(fixture.manager.begin_retire_worktree(fixture.identity()));

    tokio::time::timeout(Duration::from_secs(10), async {
        while !fixture.active_pids().await.is_empty() {
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("retirement must not depend on its waiter");
    fixture.manager.shutdown().await;
}

#[tokio::test]
async fn retire_by_identity_rejects_an_in_flight_spawn_and_allows_the_replacement() {
    let fixture = Fixture::new(false);
    let original = fixture.identity();
    let manager = Arc::clone(&fixture.manager);
    let request = fixture.request();
    let pending = tokio::spawn(async move { manager.query(request).await });
    fixture.wait_for_spawns(1).await;

    fixture
        .manager
        .begin_retire_worktree(original)
        .await
        .expect("retirement task");
    let err = pending
        .await
        .expect("query task")
        .expect_err("a retired spawn must not be published");
    assert_eq!(err.code, "worktree_replaced");
    assert!(fixture.active_pids().await.is_empty());

    fixture.replace_worktree();
    fixture.open_gate();
    let replacement_pid = fixture.query_pid().await;
    assert_eq!(fixture.active_pids().await, vec![replacement_pid]);
    fixture.manager.shutdown().await;
}

#[tokio::test]
async fn retire_by_identity_fence_blocks_new_spawns_but_not_the_replacement() {
    let fixture = Fixture::new(true);
    let original = fixture.identity();
    fixture.query_pid().await;
    let fence = fixture.manager.fence_worktree(&original);
    let overlapping = fixture.manager.fence_worktree(&original);
    let retired = fixture
        .manager
        .begin_retire_worktree(Arc::clone(&original))
        .await
        .expect("retirement task");
    assert_eq!(retired, 1);

    drop(overlapping);
    let err = fixture
        .manager
        .query(fixture.request())
        .await
        .expect_err("a fenced worktree must not start a server");
    assert_eq!(err.code, "worktree_replaced");
    fixture.wait_for_spawns(1).await;
    assert!(fixture.active_pids().await.is_empty());

    fixture.replace_worktree();
    let replacement_pid = fixture.query_pid().await;
    assert_eq!(fixture.active_pids().await, vec![replacement_pid]);
    drop(fence);
    fixture.manager.shutdown().await;
}

#[tokio::test]
async fn retire_by_identity_waits_for_a_displaced_child_to_exit() {
    let fixture = Fixture::new(true);
    let original = fixture.identity();
    fixture.query_pid().await;
    let displaced = super::tracked(&fixture.manager.tracked_instances);
    fixture.replace_worktree();
    let replacement_pid = fixture.query_pid().await;

    let retired = fixture
        .manager
        .begin_retire_worktree(original)
        .await
        .expect("retirement task");

    assert_eq!(retired, 0);
    assert_eq!(displaced.len(), 1);
    assert!(displaced[0].process.lock().await.is_none());
    assert_eq!(fixture.active_pids().await, vec![replacement_pid]);
    fixture.manager.shutdown().await;
}

#[tokio::test]
async fn retire_by_identity_reaper_drops_only_displaced_worktrees() {
    let fixture = Fixture::new(true);
    let pid = fixture.query_pid().await;
    fixture.manager.reap_once().await;
    assert_eq!(fixture.active_pids().await, vec![pid]);

    fixture.replace_worktree();
    fixture.manager.reap_once().await;
    assert!(fixture.active_pids().await.is_empty());
    fixture.manager.shutdown().await;
}
