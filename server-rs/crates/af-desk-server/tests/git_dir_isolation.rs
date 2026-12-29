#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_server::git_env::{GIT_ENV_STRIP_KEYS, command_std_without_git_env, git_std_command};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "git-dir-isolation-test-token-0123456789abcdef";
const CHILD_FLAG_ENV: &str = "AF_GIT_DIR_ISOLATION_CHILD";
const CHILD_WORKDIR_ENV: &str = "AF_GIT_DIR_ISOLATION_WORKDIR";
const CHILD_ENV_AUDIT_FLAG: &str = "AF_GIT_DIR_ENV_AUDIT_CHILD";

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(label: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "af-git-dir-iso-{label}-{}-{seq}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

struct ChildServerGuard {
    child: Child,
    port: u16,
}

impl Drop for ChildServerGuard {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[derive(Debug, PartialEq, Eq)]
struct RepoSnapshot {
    config: String,
    head_file: String,
    head_sha: String,
    refs: String,
    index_bytes: Vec<u8>,
    status: String,
}

fn fixture_git(cwd: &Path, args: &[&str]) -> String {
    let out = git_std_command()
        .current_dir(cwd)
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_NAME", "Fixture")
        .env("GIT_AUTHOR_EMAIL", "fixture@example.com")
        .env("GIT_COMMITTER_NAME", "Fixture")
        .env("GIT_COMMITTER_EMAIL", "fixture@example.com")
        .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00+0000")
        .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00+0000")
        .output()
        .expect("run fixture git");
    assert!(
        out.status.success(),
        "fixture git {:?} in {} failed: {}",
        args,
        cwd.display(),
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn init_fixture_repo(dir: &Path, file_rel: &str, body: &str) {
    fs::create_dir_all(dir).expect("create repo dir");
    let full = dir.join(file_rel);
    if let Some(parent) = full.parent() {
        fs::create_dir_all(parent).expect("create file parent");
    }
    fs::write(&full, body).expect("write seed file");
    fixture_git(dir, &["init", "-b", "main"]);
    fixture_git(dir, &["add", "-A"]);
    fixture_git(dir, &["commit", "-m", "fixture seed"]);
}

fn snapshot_repo(dir: &Path) -> RepoSnapshot {
    let git_dir = dir.join(".git");
    let config = fs::read_to_string(git_dir.join("config")).expect("read .git/config");
    let head_file = fs::read_to_string(git_dir.join("HEAD")).expect("read .git/HEAD");
    let head_sha = fixture_git(dir, &["rev-parse", "HEAD"]);
    let refs = fixture_git(dir, &["for-each-ref"]);
    let index_bytes = fs::read(git_dir.join("index")).expect("read .git/index");
    let status = fixture_git(dir, &["status", "--porcelain"]);
    RepoSnapshot {
        config,
        head_file,
        head_sha,
        refs,
        index_bytes,
        status,
    }
}

fn run_direct_git_sync(cwd: &Path, args: &[&str]) {
    let out = git_std_command()
        .current_dir(cwd)
        .args([
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.hooksPath=/dev/null",
        ])
        .args(args)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .env("GIT_AUTHOR_DATE", "2026-01-01T00:00:00+0000")
        .env("GIT_COMMITTER_DATE", "2026-01-01T00:00:00+0000")
        .output()
        .expect("run git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
}

#[test]
fn child_direct_git_init_probe() {
    if std::env::var(CHILD_FLAG_ENV).ok().as_deref() != Some("1") {
        return;
    }
    let workdir = PathBuf::from(std::env::var(CHILD_WORKDIR_ENV).expect("child workdir"));
    fs::create_dir_all(&workdir).expect("create child workdir");
    run_direct_git_sync(&workdir, &["init"]);
    run_direct_git_sync(&workdir, &["config", "user.email", "test@example.com"]);
    run_direct_git_sync(&workdir, &["config", "user.name", "Test User"]);
    fs::write(workdir.join("README.md"), "hello\n").expect("write readme");
    run_direct_git_sync(&workdir, &["add", "."]);
    run_direct_git_sync(&workdir, &["commit", "-m", "init"]);
}

#[test]
fn git_dir_env_does_not_pollute_outer_repo_on_direct_git_init() {
    let tmp = TempDirGuard::new("direct-git");
    let outer_repo = tmp.path().join("outer");
    let inner_repo = tmp.path().join("inner");
    init_fixture_repo(&outer_repo, "OUTER.txt", "outer-state\n");
    let before = snapshot_repo(&outer_repo);

    let exe = std::env::current_exe().expect("current test exe");
    let out = Command::new(exe)
        .args(["--exact", "child_direct_git_init_probe", "--nocapture"])
        .env(CHILD_FLAG_ENV, "1")
        .env(CHILD_WORKDIR_ENV, &inner_repo)
        .env("GIT_DIR", outer_repo.join(".git"))
        .env("GIT_WORK_TREE", &outer_repo)
        .env("GIT_INDEX_FILE", outer_repo.join(".git/index"))
        .env("GIT_COMMON_DIR", outer_repo.join(".git"))
        .env("GIT_OBJECT_DIRECTORY", outer_repo.join(".git/objects"))
        .env(
            "GIT_ALTERNATE_OBJECT_DIRECTORIES",
            outer_repo.join(".git/objects"),
        )
        .env("GIT_PREFIX", "sub/")
        .output()
        .expect("run child test binary");

    let after = snapshot_repo(&outer_repo);
    assert_eq!(
        after.config, before.config,
        "outer .git/config was mutated under GIT_DIR"
    );
    assert_eq!(
        after.head_file, before.head_file,
        "outer .git/HEAD was mutated under GIT_DIR"
    );
    assert_eq!(
        after.head_sha, before.head_sha,
        "outer HEAD commit was mutated under GIT_DIR"
    );
    assert_eq!(
        after.refs, before.refs,
        "outer refs were mutated under GIT_DIR"
    );
    assert_eq!(
        after.index_bytes, before.index_bytes,
        "outer .git/index was mutated under GIT_DIR"
    );
    assert_eq!(
        after.status, before.status,
        "outer worktree status was mutated under GIT_DIR"
    );
    assert!(
        out.status.success(),
        "child direct git probe failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
    assert!(
        inner_repo.join(".git").exists(),
        "inner repo must have its own .git directory"
    );
    let inner_head = fixture_git(&inner_repo, &["rev-parse", "HEAD"]);
    assert_eq!(inner_head.len(), 40);
}

#[test]
fn child_env_audit_probe() {
    let mode = std::env::var(CHILD_ENV_AUDIT_FLAG).ok();
    match mode.as_deref() {
        Some("parent") => {
            let exe = std::env::current_exe().expect("current test exe");
            let out = command_std_without_git_env(exe)
                .args(["--exact", "child_env_audit_probe", "--nocapture"])
                .env(CHILD_ENV_AUDIT_FLAG, "grandchild")
                .output()
                .expect("run grandchild audit");
            assert!(
                out.status.success(),
                "grandchild audit failed: stdout={} stderr={}",
                String::from_utf8_lossy(&out.stdout),
                String::from_utf8_lossy(&out.stderr)
            );
        }
        Some("grandchild") => {
            for key in GIT_ENV_STRIP_KEYS {
                assert!(
                    std::env::var_os(key).is_none(),
                    "expected {key} to be stripped from child process env"
                );
            }
        }
        _ => {}
    }
}

#[test]
fn command_without_git_env_strips_all_seven_vars_on_spawn() {
    let exe = std::env::current_exe().expect("current test exe");
    let mut cmd = Command::new(exe);
    cmd.args(["--exact", "child_env_audit_probe", "--nocapture"])
        .env(CHILD_ENV_AUDIT_FLAG, "parent");
    for key in GIT_ENV_STRIP_KEYS {
        cmd.env(key, format!("/tmp/polluted-{key}"));
    }
    let out = cmd.output().expect("run parent audit");
    assert!(
        out.status.success(),
        "parent env audit failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

async fn http_call(
    port: u16,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let payload = body
        .map(|v| serde_json::to_vec(&v).expect("encode json"))
        .unwrap_or_default();
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TEST_TOKEN}"))
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(payload)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let bytes = resp.into_body().collect().await.expect("body").to_bytes();
    let val = serde_json::from_slice(&bytes)
        .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&bytes) }));
    (status, val)
}

fn spawn_server_with_polluted_git_dir(
    root: &Path,
    fake_provider: &Path,
    outer_git_dir: &Path,
) -> ChildServerGuard {
    let lock_home = root.join("lock");
    let data_dir = root.join("data");
    let fake_home = root.join("home");
    fs::create_dir_all(&lock_home).expect("lock dir");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&fake_home).expect("home dir");

    let token_path = root.join("token.txt");
    fs::write(&token_path, format!("{TEST_TOKEN}\n")).expect("write token");
    fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod token");

    let mut child = command_std_without_git_env(env!("CARGO_BIN_EXE_af-desk-server"))
        .env("AFDESK_TEST_PROVIDER_BIN", fake_provider)
        .env(
            "AFDESK_MIGRATIONS_DIR",
            af_desk_db::test_support::migrations_dir(),
        )
        .env("AFDESK_HOME", root)
        .env("AF_DESK_HOME", root)
        .env("HOME", &fake_home)
        .env("AFDESK_DISABLE_ROUTINE_SCHEDULER", "1")
        .env("GIT_DIR", outer_git_dir)
        .env_remove("AGY_HOME")
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--token-file",
            token_path.to_str().expect("token utf8"),
            "--lock-home",
            lock_home.to_str().expect("lock utf8"),
            "--data-dir",
            data_dir.to_str().expect("data utf8"),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn af-desk-server");

    let stdout = child.stdout.take().expect("capture stdout");
    let mut reader = BufReader::new(stdout);
    let mut ready_line = String::new();
    let n = reader.read_line(&mut ready_line).expect("read ready line");
    assert!(n > 0, "af-desk-server exited before printing ready line");
    let ready: Value = serde_json::from_str(ready_line.trim()).expect("parse ready line");
    let port = ready["port"].as_u64().expect("ready port") as u16;
    ChildServerGuard { child, port }
}

#[tokio::test]
async fn git_dir_env_does_not_pollute_outer_repo_on_server_derived_sessions_checkpoint() {
    let tmp = TempDirGuard::new("server-cp");
    let outer_repo = tmp.path().join("outer");
    let inner_repo = tmp.path().join("inner");
    let srv_root = tmp.path().join("srv");
    fs::create_dir_all(&srv_root).expect("create srv root");

    init_fixture_repo(&outer_repo, "OUTER.txt", "outer-state\n");
    init_fixture_repo(&inner_repo, "src/lib.rs", "pub fn v() -> i32 { 1 }\n");
    let before = snapshot_repo(&outer_repo);

    let fake_codex = srv_root.join("fake-codex.sh");
    fs::write(
        &fake_codex,
        r#"#!/bin/sh
set -eu
printf '%s\n' '{"type":"thread.started","thread_id":"codex-iso-1"}'
printf '%s\n' '{"type":"item.completed","item":{"type":"agent_message","text":"checkpoint ok"}}'
"#,
    )
    .expect("write fake codex");
    fs::set_permissions(&fake_codex, fs::Permissions::from_mode(0o755)).expect("chmod fake codex");

    let srv = spawn_server_with_polluted_git_dir(&srv_root, &fake_codex, &outer_repo.join(".git"));
    let port = srv.port;

    let (st, proj) = http_call(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "iso-demo", "path": inner_repo })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let project_id = proj["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (st, sess) = http_call(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "agent",
            "provider": "codex",
            "purpose": "Verify checkpoint isolation under GIT_DIR",
            "cwd": inner_repo,
            "input": { "text": "Step 1" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{sess}");
    let sid = sess["sessionId"].as_str().expect("session id").to_string();

    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let (st, body) = http_call(
            port,
            Method::GET,
            &format!("/api/sessions/{sid}/checkpoints"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{body}");
        if body["checkpoints"]
            .as_array()
            .is_some_and(|arr| arr.len() >= 2)
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for checkpoints on {sid}: {body}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    drop(srv);

    let after = snapshot_repo(&outer_repo);
    assert_eq!(
        after.config, before.config,
        "outer .git/config mutated by server"
    );
    assert_eq!(
        after.head_file, before.head_file,
        "outer .git/HEAD mutated by server"
    );
    assert_eq!(
        after.head_sha, before.head_sha,
        "outer HEAD commit mutated by server"
    );
    assert_eq!(
        after.refs, before.refs,
        "outer refs mutated by server (checkpoint refs leaked)"
    );
    assert_eq!(
        after.index_bytes, before.index_bytes,
        "outer .git/index mutated by server"
    );
    assert_eq!(
        after.status, before.status,
        "outer status mutated by server"
    );

    let inner_refs = fixture_git(&inner_repo, &["for-each-ref"]);
    let expected_ref = af_desk_server::routes_batch3::derived_sessions::checkpoint_ref(&sid, 0);
    assert!(
        inner_refs.contains(&expected_ref),
        "expected checkpoint ref {expected_ref} inside inner repo, got: {inner_refs}"
    );
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    let entries = fs::read_dir(dir).expect("read dir");
    for entry in entries {
        let path = entry.expect("dir entry").path();
        if path.is_dir() {
            collect_rs_files(&path, out);
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
}

fn strip_whitespace(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

#[test]
fn source_scan_forbids_raw_git_command_outside_git_env_helper() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let allowed_helper = manifest_dir.join("src/git_env.rs");
    let mut files = Vec::new();
    collect_rs_files(&manifest_dir.join("src"), &mut files);
    collect_rs_files(&manifest_dir.join("tests"), &mut files);
    files.sort();

    let forbidden_git_call = concat!("Command::new(", "\"git\"", ")");
    let mut violations = Vec::new();

    for file in &files {
        if file == &allowed_helper {
            continue;
        }
        let rel = file
            .strip_prefix(&manifest_dir)
            .unwrap_or(file)
            .display()
            .to_string();
        let text = fs::read_to_string(file).expect("read rs source");
        let compact = strip_whitespace(&text);
        if compact.contains(forbidden_git_call) {
            let mut matched_lines = Vec::new();
            for (idx, line) in text.lines().enumerate() {
                if strip_whitespace(line).contains(forbidden_git_call) {
                    matched_lines.push(idx + 1);
                }
            }
            if matched_lines.is_empty() {
                violations.push(format!("{rel}: raw git Command::new detected"));
            } else {
                for line_no in matched_lines {
                    violations.push(format!("{rel}:{line_no}: raw git Command::new detected"));
                }
            }
        }
    }

    for required_key in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_ALTERNATE_OBJECT_DIRECTORIES",
        "GIT_COMMON_DIR",
        "GIT_PREFIX",
    ] {
        assert!(
            GIT_ENV_STRIP_KEYS.contains(&required_key),
            "GIT_ENV_STRIP_KEYS must contain {required_key}"
        );
    }

    let raw_cmd_git_program = concat!("Command::new(", "git_program()", ")");
    let raw_cmd_bin = concat!("Command::new(", "bin", ")");
    let raw_cmd_bin_path = concat!("Command::new(", "bin_path", ")");

    let tamper_gate = manifest_dir.join("src/features/af_cli/tamper_verdict_gate.rs");
    let tamper_compact =
        strip_whitespace(&fs::read_to_string(&tamper_gate).expect("read tamper_verdict_gate.rs"));
    assert!(
        tamper_compact.contains("command_tokio_without_git_env(git_program())")
            && !tamper_compact.contains(raw_cmd_git_program),
        "tamper_verdict_gate.rs must invoke git_program() via git_env::command_tokio_without_git_env"
    );

    let codex_rs = manifest_dir.join("src/providers/codex.rs");
    let codex_compact = strip_whitespace(&fs::read_to_string(&codex_rs).expect("read codex.rs"));
    assert!(
        codex_compact.contains("command_tokio_without_git_env(bin)")
            && codex_compact.contains("command_tokio_without_git_env(bin_path)")
            && !codex_compact.contains(raw_cmd_bin)
            && !codex_compact.contains(raw_cmd_bin_path),
        "providers/codex.rs must strip all 7 GIT_* vars via git_env helper"
    );

    let agy_rs = manifest_dir.join("src/providers/agy.rs");
    let agy_compact = strip_whitespace(&fs::read_to_string(&agy_rs).expect("read agy.rs"));
    assert!(
        agy_compact.contains("command_tokio_without_git_env(bin)")
            && agy_compact.contains("strip_git_env_tokio(&mutcmd)")
            && agy_compact.contains("GIT_ENV_STRIP_KEYS")
            && !agy_compact.contains(raw_cmd_bin)
            && !agy_compact.contains(raw_cmd_bin_path),
        "providers/agy.rs must strip all 7 GIT_* vars via git_env helper"
    );

    let model_discovery_rs = manifest_dir.join("src/model_discovery.rs");
    let discovery_compact = strip_whitespace(
        &fs::read_to_string(&model_discovery_rs).expect("read model_discovery.rs"),
    );
    assert!(
        discovery_compact.contains("strip_git_env_tokio(cmd)"),
        "model_discovery.rs apply_child_discovery_env must strip all 7 GIT_* vars via git_env helper"
    );

    let sealed_rs = manifest_dir.join("../af-desk-tools/src/skill_eval/sealed.rs");
    let sealed_text = fs::read_to_string(&sealed_rs).expect("read sealed.rs");
    for required_key in GIT_ENV_STRIP_KEYS {
        let quoted = format!("\"{required_key}\"");
        assert!(
            sealed_text.contains(&quoted),
            "af-desk-tools/src/skill_eval/sealed.rs must scrub {required_key}"
        );
    }
    assert!(
        strip_whitespace(&sealed_text).contains("strip_git_env(&mutcmd)"),
        "af-desk-tools/src/skill_eval/sealed.rs default_git_probe must use strip_git_env helper"
    );

    let poisoned_parent_env: Vec<(String, String)> = GIT_ENV_STRIP_KEYS
        .iter()
        .map(|k| ((*k).to_string(), format!("/poisoned/{k}")))
        .collect();
    let sanitized = af_desk_server::providers::agy::build_agy_probe_child_env(
        &poisoned_parent_env,
        "/usr/bin",
        Path::new("/tmp/home"),
        &std::collections::BTreeMap::new(),
    );
    for key in GIT_ENV_STRIP_KEYS {
        assert!(
            !sanitized.contains_key(key),
            "build_agy_probe_child_env leaked {key}"
        );
    }
    assert!(
        violations.is_empty(),
        "raw git Command::new calls must go through af_desk_server::git_env:\n{}",
        violations.join("\n")
    );
}

fn push_pattern_violations(
    violations: &mut Vec<String>,
    rel: &str,
    text: &str,
    compact: &str,
    pattern: &str,
    label: &str,
) {
    if !compact.contains(pattern) {
        return;
    }
    let mut matched_lines = Vec::new();
    for (idx, line) in text.lines().enumerate() {
        if strip_whitespace(line).contains(pattern) {
            matched_lines.push(idx + 1);
        }
    }
    if matched_lines.is_empty() {
        violations.push(format!("{rel}: {label}"));
    } else {
        for line_no in matched_lines {
            violations.push(format!("{rel}:{line_no}: {label}"));
        }
    }
}

fn find_unstripped_server_binary_spawns(rel: &str, text: &str) -> Vec<String> {
    let direct_server_spawn = concat!(
        "Command::new(",
        "env!(\"CARGO_BIN_EXE_af-desk-server\")",
        ")"
    );
    let indirect_spawns = [
        concat!("Command::new(", "bin", ")"),
        concat!("Command::new(", "&bin", ")"),
        concat!("Command::new(", "bin_path", ")"),
        concat!("Command::new(", "server_bin", ")"),
        concat!("Command::new(", "&server_bin", ")"),
        concat!("Command::new(", "server_bin()", ")"),
        concat!("Command::new(", "&server_bin()", ")"),
        concat!("Command::new(", "&bundled_server", ")"),
    ];
    let mut violations = Vec::new();
    let compact = strip_whitespace(text);
    push_pattern_violations(
        &mut violations,
        rel,
        text,
        &compact,
        direct_server_spawn,
        "unstripped af-desk-server binary spawn",
    );
    let spawns_server =
        text.contains("CARGO_BIN_EXE_af-desk-server") || text.contains("resolve_server_binary");
    if spawns_server {
        for pattern in indirect_spawns {
            let label = format!("unstripped server spawn ({pattern})");
            push_pattern_violations(&mut violations, rel, text, &compact, pattern, &label);
        }
    }
    violations
}

#[test]
fn server_binary_spawn_scan_catches_ref_and_call_variants_only() {
    let cmd_ctor = "Command::new";
    let marker = "env!(\"CARGO_BIN_EXE_af-desk-server\")";
    for arg in ["&bin", "server_bin()", "&server_bin", "&server_bin()"] {
        let src = format!("let bin = {marker};\nlet _ = {cmd_ctor}({arg});\n");
        let found = find_unstripped_server_binary_spawns("sample.rs", &src);
        assert!(
            found
                .iter()
                .any(|v| v.contains("sample.rs:2:") && v.contains(arg)),
            "expected violation for {arg}, got {found:?}"
        );
    }

    let multiline = format!("let bin = {marker};\nlet _ = {cmd_ctor}(\n    &bin\n);\n");
    let multiline_found = find_unstripped_server_binary_spawns("multi.rs", &multiline);
    assert_eq!(multiline_found.len(), 1, "{multiline_found:?}");

    let unrelated_file = format!(
        "let bin = env!(\"CARGO_BIN_EXE_af-desk-host\");\nlet _ = {cmd_ctor}(&bin);\nlet _ = {cmd_ctor}(server_bin());\n"
    );
    assert!(
        find_unstripped_server_binary_spawns("unrelated.rs", &unrelated_file).is_empty(),
        "non-server tests must remain allowed"
    );

    let unrelated_cmds = format!(
        "let _ = {marker};\n\
         let _ = {cmd_ctor}(&bin_dir);\n\
         let _ = {cmd_ctor}(&cli_bin);\n\
         let _ = {cmd_ctor}(\"/bin/ps\");\n\
         let _ = {cmd_ctor}(server_bin_helper());\n\
         let _ = af_desk_server::git_env::command_std_without_git_env(&bin);\n\
         let _ = af_desk_server::git_env::command_tokio_without_git_env(server_bin());\n"
    );
    assert!(
        find_unstripped_server_binary_spawns("safe.rs", &unrelated_cmds).is_empty(),
        "unrelated and git_env-wrapped commands must remain allowed"
    );
}

#[test]
fn source_scan_forbids_unstripped_server_binary_spawn_in_tests() {
    let manifest_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let mut files = Vec::new();
    collect_rs_files(&manifest_dir.join("tests"), &mut files);
    files.sort();

    let mut violations = Vec::new();
    for file in &files {
        let rel = file
            .strip_prefix(&manifest_dir)
            .unwrap_or(file)
            .display()
            .to_string();
        let text = fs::read_to_string(file).expect("read test source");
        violations.extend(find_unstripped_server_binary_spawns(&rel, &text));
    }

    assert!(
        violations.is_empty(),
        "af-desk-server test binary spawns must go through af_desk_server::git_env:\n{}",
        violations.join("\n")
    );
}
