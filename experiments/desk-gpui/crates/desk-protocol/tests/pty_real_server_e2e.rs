#![forbid(unsafe_code)]
#![cfg(unix)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use desk_protocol::{DeskClient, DeskConfig, PtyClient, PtyEvent};
use serde_json::Value;

const OWNER_TOKEN: &str = "desk-proto-pty-e2e-token-0123456789abcdef";

struct ServerGuard {
    root: PathBuf,
    child: Child,
}

impl Drop for ServerGuard {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn build_server(repo_root: &Path) -> PathBuf {
    if let Some(bin) = std::env::var_os("AF_DESK_SERVER_BIN").filter(|v| !v.is_empty()) {
        return PathBuf::from(bin);
    }
    let target_dir = repo_root.join("server-rs/target");
    let status = Command::new("cargo")
        .args(["build", "--locked", "--quiet", "--manifest-path"])
        .arg(repo_root.join("server-rs/Cargo.toml"))
        .args(["-p", "af-desk-server", "--bin", "af-desk-server"])
        .arg("--target-dir")
        .arg(&target_dir)
        .status()
        .expect("build af-desk-server");
    assert!(status.success(), "cargo build af-desk-server failed");
    target_dir.join("debug/af-desk-server")
}

fn start_server() -> (String, ServerGuard) {
    let repo_root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..");
    let bin = build_server(&repo_root);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let root = std::env::temp_dir().join(format!(
        "af-desk-proto-pty-e2e-{}-{nanos}",
        std::process::id()
    ));
    for sub in ["lock", "data", "home"] {
        fs::create_dir_all(root.join(sub)).expect("server dir");
    }
    let child = Command::new(bin)
        .args(["--host", "127.0.0.1", "--port", "0", "--lock-home"])
        .arg(root.join("lock"))
        .arg("--data-dir")
        .arg(root.join("data"))
        .arg("--migrations-dir")
        .arg(repo_root.join("server-rs/crates/af-desk-db/migrations"))
        .env("AFDESK_TOKEN", OWNER_TOKEN)
        .env("AFDESK_TEST", "1")
        .env("AFDESK_HOME", &root)
        .env("AF_DESK_HOME", &root)
        .env("HOME", root.join("home"))
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .expect("spawn af-desk-server");
    let mut guard = ServerGuard { root, child };
    let stdout = guard.child.stdout.take().expect("server stdout");
    let mut line = String::new();
    BufReader::new(stdout)
        .read_line(&mut line)
        .expect("read ready line");
    let ready: Value = serde_json::from_str(line.trim()).expect("ready json");
    let url = ready["url"].as_str().expect("ready url").to_string();
    (url, guard)
}

#[tokio::test]
async fn mac_owner_opens_a_working_terminal_on_a_real_server() {
    let (base_url, _guard) = start_server();
    let client =
        DeskClient::new(DeskConfig::new(&base_url, OWNER_TOKEN).expect("config")).expect("client");

    let (terminal, mut events) = PtyClient::open_new(&client, None, 80, 24)
        .await
        .expect("owner terminal must open");
    assert!(terminal.info().pid > 0);
    terminal
        .send_input("printf 'MAC_PTY_%s\\n' \"$((3+4))\"\n")
        .expect("terminal input");

    let mut output = String::new();
    tokio::time::timeout(Duration::from_secs(10), async {
        while !output.contains("MAC_PTY_7") {
            match events.recv().await.expect("terminal closed") {
                PtyEvent::Output { data, .. } => output.push_str(&data),
                PtyEvent::Error { message } => panic!("terminal error: {message}"),
                _ => {}
            }
        }
    })
    .await
    .unwrap_or_else(|_| panic!("no shell output: {output:?}"));
    terminal.kill().expect("close terminal");
}
