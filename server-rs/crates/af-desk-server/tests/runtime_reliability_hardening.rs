#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server};
use http::{Method, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "abcdef0123456789abcdef0123456789abcdef0123456789abcdef0123456789";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-rel-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

#[cfg(unix)]
fn write_fake_cli(path: &Path, script: &str) {
    use std::os::unix::fs::PermissionsExt;

    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, script).expect("write fake cli");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod fake cli");
}

async fn spawn_test_server(root: &Path, fake_cli: Option<PathBuf>) -> RunningServer {
    let data_dir = root.join("data");
    let lock_home = root.join("lock");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&lock_home).expect("lock dir");

    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        attach_port: None,
        token: TEST_TOKEN.to_string(),
        host_mode: HostMode::Normal,
        headless_host: true,
        enable_ssh_attach: false,
        instance_id: "inst-rel".to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        resume_cmd: None,
        lock_home,
        data_dir: Some(data_dir),
        migrations_dir: Some(migrations_dir()),
        web_dir: None,
        version: "0.1.0-test".to_string(),
    };
    let server = spawn_server(cfg, None).await.expect("spawn server");
    server.set_test_provider_bin(fake_cli);
    server
}

async fn http_req(
    port: u16,
    method: Method,
    path: &str,
    json_body: Option<Value>,
) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TEST_TOKEN}"));
    let body_bytes = match json_body {
        Some(v) => {
            builder = builder.header("content-type", "application/json");
            serde_json::to_vec(&v).expect("encode body")
        }
        None => Vec::new(),
    };
    let req = builder
        .body(Full::new(bytes::Bytes::from(body_bytes)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes()
        .to_vec();
    let parsed = serde_json::from_slice(&raw).unwrap_or(Value::Null);
    (status, parsed)
}

fn run_git_sync(dir: &Path, args: &[&str]) {
    let out = af_desk_server::git_env::git_std_command()
        .arg("-C")
        .arg(dir)
        .args(args)
        .env("GIT_AUTHOR_NAME", "Test")
        .env("GIT_AUTHOR_EMAIL", "test@example.com")
        .env("GIT_COMMITTER_NAME", "Test")
        .env("GIT_COMMITTER_EMAIL", "test@example.com")
        .output()
        .expect("spawn git");
    assert!(
        out.status.success(),
        "git {:?} failed: {}",
        args,
        String::from_utf8_lossy(&out.stderr)
    );
}

fn init_temp_git_repo(root: &Path, name: &str) -> PathBuf {
    let repo = root.join(name);
    fs::create_dir_all(&repo).expect("create repo dir");
    run_git_sync(&repo, &["init"]);
    fs::write(repo.join("README.md"), "initial\n").expect("write readme");
    run_git_sync(&repo, &["add", "README.md"]);
    run_git_sync(&repo, &["commit", "-m", "init"]);
    repo
}

#[cfg(unix)]
#[tokio::test]
async fn agy_probe_requires_manual_refresh_and_probe_all_excludes_agy_without_spawning_cli() {
    let root = temp_dir("agy-manual-probe");
    if std::env::var("AFDESK_AGY_PROBE_CHILD").as_deref() != Ok("1") {
        let test_name = std::thread::current().name().expect("test name").to_owned();
        let result = std::process::Command::new(std::env::current_exe().expect("test binary"))
            .args(["--exact", &test_name, "--nocapture"])
            .env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &root)
            .env("AFDESK_TEST", "1")
            .env("AFDESK_AGY_PROBE_CHILD", "1")
            .env("AFDESK_ISOLATED_BIN_DIR", root.join("bin"))
            .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
            .output()
            .expect("isolated quota test");
        fs::remove_dir_all(&root).expect("cleanup");
        assert!(
            result.status.success() && String::from_utf8_lossy(&result.stdout).contains("1 passed"),
            "isolated test: {result:?}"
        );
        return;
    }
    let agy_marker = root.join("agy-was-called.marker");
    let fake_agy =
        PathBuf::from(std::env::var_os("AFDESK_ISOLATED_BIN_DIR").expect("isolated bin"))
            .join("agy");
    write_fake_cli(
        &fake_agy,
        &format!("#!/bin/sh\ntouch \"{}\"\nexit 99\n", agy_marker.display()),
    );
    let server = spawn_test_server(&root, Some(fake_agy)).await;
    let port = server.port();

    for (id, kind) in [
        ("acc-agy-1", "agy"),
        ("acc-antigravity-1", "antigravity"),
        ("acc-codex-1", "codex"),
    ] {
        let (st, _) = http_req(
            port,
            Method::POST,
            "/api/provider-accounts",
            Some(json!({
                "id": id,
                "label": id,
                "providerKind": kind,
                "authMode": "subscription_cli",
                "enabled": true
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
    }

    for target in ["acc-agy-1", "acc-antigravity-1", "default:agy"] {
        let (st_empty, err_empty) = http_req(
            port,
            Method::POST,
            &format!("/api/provider-accounts/{target}/probe"),
            None,
        )
        .await;
        assert_eq!(st_empty, StatusCode::BAD_REQUEST, "{target}: {err_empty}");
        assert_eq!(err_empty["error"]["code"], "manual_refresh_required");

        let (st_auto_body, err_auto_body) = http_req(
            port,
            Method::POST,
            &format!("/api/provider-accounts/{target}/probe"),
            Some(json!({ "refresh": "auto" })),
        )
        .await;
        assert_eq!(st_auto_body, StatusCode::BAD_REQUEST);
        assert_eq!(err_auto_body["error"]["code"], "manual_refresh_required");

        let (st_auto_q, err_auto_q) = http_req(
            port,
            Method::POST,
            &format!("/api/provider-accounts/{target}/probe?refresh=auto"),
            None,
        )
        .await;
        assert_eq!(st_auto_q, StatusCode::BAD_REQUEST);
        assert_eq!(err_auto_q["error"]["code"], "manual_refresh_required");

        let (st_manual_body, ok_body) = http_req(
            port,
            Method::POST,
            &format!("/api/provider-accounts/{target}/probe"),
            Some(json!({ "refresh": "manual" })),
        )
        .await;
        assert_eq!(st_manual_body, StatusCode::OK, "{target}: {ok_body}");
        assert_eq!(ok_body["id"], target);

        let (st_manual_q, ok_q) = http_req(
            port,
            Method::POST,
            &format!("/api/provider-accounts/{target}/probe?refresh=manual"),
            None,
        )
        .await;
        assert_eq!(st_manual_q, StatusCode::OK, "{target}: {ok_q}");
        assert_eq!(ok_q["id"], target);
    }

    let (st_all, all_resp) =
        http_req(port, Method::POST, "/api/provider-accounts/probe-all", None).await;
    assert_eq!(st_all, StatusCode::OK);
    let results = all_resp["results"].as_array().expect("results array");
    assert!(
        !results.iter().any(|r| r["id"] == "acc-agy-1"
            || r["id"] == "acc-antigravity-1"
            || r["id"] == "default:agy"),
        "probe-all must exclude agy/antigravity: {results:?}"
    );

    assert!(
        !agy_marker.exists(),
        "agy CLI must never be spawned during quota probes"
    );

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[cfg(unix)]
#[tokio::test]
async fn http_session_messages_queue_idempotency_and_archive_worktree_safety() {
    let root = temp_dir("http-idemp-wt");
    let approved = init_temp_git_repo(&root, "approved-repo");
    let external = init_temp_git_repo(&root, "external-repo");
    let call_log = root.join("calls.log");
    let calls_dir = root.join("calls");
    let gate_file = root.join("release.gate");
    let cli = root.join("fake-claude");
    write_fake_cli(
        &cli,
        &format!(
            "#!/bin/sh\n\
             set -eu\n\
             call_log=\"{}\"\n\
             calls_dir=\"{}\"\n\
             gate_file=\"{}\"\n\
             /bin/mkdir -p \"$calls_dir\"\n\
             n=0\n\
             if [ -f \"$call_log\" ]; then\n\
               n=$(wc -l < \"$call_log\" | tr -d ' ')\n\
             fi\n\
             n=$((n + 1))\n\
             printf 'call-%s\\n' \"$n\" >> \"$call_log\"\n\
             has_input_format=0\n\
             for arg in \"$@\"; do\n\
               if [ \"$arg\" = \"--input-format\" ]; then\n\
                 has_input_format=1\n\
                 break\n\
               fi\n\
             done\n\
             if [ \"$has_input_format\" -eq 1 ]; then\n\
               IFS= read -r payload || payload=''\n\
             else\n\
               payload=$(/bin/cat)\n\
             fi\n\
             printf '%s' \"$payload\" > \"$calls_dir/$n.txt\"\n\
             i=0\n\
             while [ ! -f \"$gate_file\" ] && [ \"$i\" -lt 150 ]; do\n\
               /bin/sleep 0.02\n\
               i=$((i + 1))\n\
             done\n\
             printf '{{\"type\":\"result\",\"result\":\"reply-%s\"}}\\n' \"$n\"\n",
            call_log.display(),
            calls_dir.display(),
            gate_file.display()
        ),
    );
    let server = spawn_test_server(&root, Some(cli)).await;
    let port = server.port();

    let (pst, proj_resp) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "Rel Project",
            "path": approved.display().to_string()
        })),
    )
    .await;
    assert_eq!(pst, StatusCode::CREATED);
    let project_id = proj_resp["project"]["id"]
        .as_str()
        .or_else(|| proj_resp["id"].as_str())
        .expect("project id")
        .to_string();

    let (sst, sess_resp) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "worker",
            "provider": "claude",
            "cwd": approved.display().to_string()
        })),
    )
    .await;
    assert_eq!(sst, StatusCode::CREATED);
    let sid = sess_resp["sessionId"].as_str().expect("sid").to_string();

    let (m1_st, m1) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({
            "text": "first turn",
            "clientMessageId": "http-cmid-1"
        })),
    )
    .await;
    assert_eq!(m1_st, StatusCode::OK);
    assert_eq!(m1["status"], "running");

    let (m1_dup_st, m1_dup) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({
            "text": "first turn",
            "clientMessageId": "http-cmid-1",
            "whenBusy": "reject"
        })),
    )
    .await;
    assert_eq!(m1_dup_st, StatusCode::OK);
    assert_eq!(m1_dup["duplicate"], true);
    assert_eq!(m1_dup["turnId"], m1["turnId"]);

    let (q1_st, q1) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/queue"),
        Some(json!({
            "input": { "text": "queued step" },
            "clientMessageId": "q-http-1"
        })),
    )
    .await;
    assert_eq!(q1_st, StatusCode::CREATED);
    assert_eq!(q1["messages"].as_array().map(Vec::len), Some(1));

    let (q2_st, q2) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/queue"),
        Some(json!({
            "input": { "text": "queued step" },
            "clientMessageId": "q-http-1"
        })),
    )
    .await;
    assert_eq!(q2_st, StatusCode::CREATED);
    assert_eq!(q2["messages"].as_array().map(Vec::len), Some(1));
    assert_eq!(q2["message"]["id"], q1["message"]["id"]);

    let queue = format!("/api/sessions/{sid}/queue");
    let messages = format!("/api/sessions/{sid}/messages");
    let (edit_st, edit_first) = http_req(
        port,
        Method::POST,
        &messages,
        Some(json!({"text":"edit this","clientMessageId":"edit-me"})),
    )
    .await;
    assert_eq!(edit_st, StatusCode::OK, "{edit_first}");
    assert_eq!(edit_first["status"], "queued");
    let (edit_dup_st, edit_dup) = http_req(
        port,
        Method::POST,
        &messages,
        Some(json!({"text":"edit this","clientMessageId":"edit-me"})),
    )
    .await;
    assert_eq!(edit_dup_st, StatusCode::OK, "{edit_dup}");
    assert_eq!(edit_dup["status"], "queued");
    assert_eq!(edit_dup["duplicate"], true);
    assert_eq!(edit_dup["turnId"], edit_first["turnId"]);
    assert_eq!(edit_dup["itemId"], edit_first["itemId"]);
    let (del_st, del_first) = http_req(
        port,
        Method::POST,
        &messages,
        Some(json!({"text":"discard this","clientMessageId":"delete-me"})),
    )
    .await;
    assert_eq!(del_st, StatusCode::OK, "{del_first}");
    assert_eq!(del_first["status"], "queued");
    let (status, listed) = http_req(port, Method::GET, &queue, None).await;
    assert_eq!(status, StatusCode::OK, "{listed}");
    let rows = listed["messages"].as_array().unwrap();
    let queued_texts: Vec<&str> = rows
        .iter()
        .map(|row| row["input"]["text"].as_str().unwrap())
        .collect();
    assert_eq!(
        queued_texts,
        vec!["queued step", "edit this", "discard this"],
        "{rows:?}"
    );
    let path = |text: &str| {
        let row = rows
            .iter()
            .find(|row| row["input"]["text"] == text)
            .unwrap();
        format!("{queue}/{}", row["id"].as_str().unwrap())
    };
    let edit = path("edit this");
    let delete = path("discard this");
    let (bad_status, invalid) = http_req(
        port,
        Method::PATCH,
        &edit,
        Some(json!({"text":"forged","origin":"owner"})),
    )
    .await;
    assert_eq!(bad_status, StatusCode::BAD_REQUEST);
    assert_eq!(invalid["error"]["code"], "invalid_message");
    let (edited_status, edited) = http_req(
        port,
        Method::PATCH,
        &edit,
        Some(json!({"text":"edited text"})),
    )
    .await;
    assert_eq!(edited_status, StatusCode::OK, "{edited}");
    assert_eq!(edited["input"]["text"], "edited text");
    let (removed_status, removed) = http_req(port, Method::DELETE, &delete, None).await;
    assert_eq!(removed_status, StatusCode::OK, "{removed}");
    assert_eq!(removed["messages"].as_array().unwrap().len(), 2);
    let (dup_del_st, dup_del_err) = http_req(port, Method::DELETE, &delete, None).await;
    assert_eq!(dup_del_st, StatusCode::CONFLICT, "{dup_del_err}");
    assert_eq!(dup_del_err["error"]["code"], "already_sent");
    let (del_send_st, del_send_err) = http_req(
        port,
        Method::POST,
        &format!("{delete}/send-now"),
        Some(json!({})),
    )
    .await;
    assert_eq!(del_send_st, StatusCode::CONFLICT, "{del_send_err}");
    assert_eq!(del_send_err["error"]["code"], "already_sent");
    let (_, pending) = http_req(port, Method::GET, &queue, None).await;
    let pending_texts: Vec<&str> = pending["messages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|row| row["input"]["text"].as_str().unwrap())
        .collect();
    assert_eq!(pending_texts, vec!["queued step", "edited text"]);
    fs::write(&gate_file, "go").expect("release turn");
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    let snap = loop {
        let (snap_st, snap) = http_req(
            port,
            Method::GET,
            &format!("/api/sessions/{sid}/snapshot"),
            None,
        )
        .await;
        assert_eq!(snap_st, StatusCode::OK, "{snap}");
        if snap["session"]["status"] == "idle" && server.active_turn_count() == 0 {
            break snap;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "turn did not finish: {snap:#}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    };
    let call_lines: Vec<String> = fs::read_to_string(&call_log)
        .expect("read call log")
        .lines()
        .map(ToString::to_string)
        .collect();
    assert_eq!(call_lines, vec!["call-1", "call-2", "call-3"]);
    let payloads: Vec<String> = (1..=3)
        .map(|n| fs::read_to_string(calls_dir.join(format!("{n}.txt"))).expect("read payload"))
        .collect();
    assert!(payloads[0].contains("first turn"), "{payloads:?}");
    assert!(payloads[1].contains("queued step"), "{payloads:?}");
    assert!(payloads[2].contains("edited text"), "{payloads:?}");
    for payload in &payloads {
        assert!(!payload.contains("edit this"), "{payloads:?}");
        assert!(!payload.contains("discard this"), "{payloads:?}");
    }
    let items = snap["items"].as_array().expect("items array");
    let item_text = |turn: &Value, kind: &str, pointer: &str| {
        items
            .iter()
            .find(|row| row["turnId"] == turn["id"] && row["item"]["kind"] == kind)
            .and_then(|row| row["item"].pointer(pointer))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    };
    let turns_summary: Vec<(String, String, String)> = snap["turns"]
        .as_array()
        .expect("turns array")
        .iter()
        .map(|turn| {
            (
                item_text(turn, "user_message", "/input/text"),
                turn["status"].as_str().unwrap_or_default().to_string(),
                item_text(turn, "assistant_message", "/text"),
            )
        })
        .collect();
    assert_eq!(
        turns_summary,
        vec![
            (
                "first turn".to_string(),
                "completed".to_string(),
                "reply-1".to_string()
            ),
            (
                "queued step".to_string(),
                "completed".to_string(),
                "reply-2".to_string()
            ),
            (
                "edited text".to_string(),
                "completed".to_string(),
                "reply-3".to_string()
            ),
            ("".to_string(), "interrupted".to_string(), "".to_string()),
        ]
    );
    let (_, remaining) = http_req(port, Method::GET, &queue, None).await;
    assert_eq!(remaining["messages"].as_array().unwrap().len(), 0);
    let (late, conflict) = http_req(port, Method::PATCH, &edit, Some(json!({"text":"late"}))).await;
    assert_eq!(late, StatusCode::CONFLICT, "{conflict}");
    assert_eq!(conflict["error"]["code"], "already_sent");
    let (late_send_st, late_send_err) = http_req(
        port,
        Method::POST,
        &format!("{delete}/send-now"),
        Some(json!({})),
    )
    .await;
    assert_eq!(late_send_st, StatusCode::CONFLICT, "{late_send_err}");
    assert_eq!(late_send_err["error"]["code"], "already_sent");

    let db_for_wt = DeskDb::open(&root.join("data/agentflow.db"), Some(&migrations_dir()))
        .expect("open server db for worktree fixture");

    let wt_dirty = root.join("wt-http-dirty");
    run_git_sync(
        &approved,
        &[
            "worktree",
            "add",
            "-b",
            "http-dirty",
            wt_dirty.to_str().unwrap(),
        ],
    );
    fs::write(wt_dirty.join("untracked.txt"), "keep me\n").expect("write untracked");
    let (_, dirty_sess) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "worker",
            "provider": "claude",
            "cwd": wt_dirty.display().to_string()
        })),
    )
    .await;
    let dirty_sid = dirty_sess["sessionId"].as_str().expect("dirty sid");
    db_for_wt
        .with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET worktree_path = ?2 WHERE id = ?1",
                af_desk_db::rusqlite::params![dirty_sid, wt_dirty.display().to_string()],
            )?;
            Ok(())
        })
        .expect("bind dirty worktree_path");
    let (arch_dirty_st, arch_dirty) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{dirty_sid}/archive"),
        None,
    )
    .await;
    assert_eq!(arch_dirty_st, StatusCode::OK);
    assert_eq!(arch_dirty["worktree"]["status"], "skipped_external");
    assert_eq!(arch_dirty["worktree"]["reason"], "unknown_origin");
    assert!(arch_dirty["session"]["worktreeRemovedAt"].is_null());
    assert!(wt_dirty.join("untracked.txt").exists());

    let wt_ext = root.join("wt-http-ext");
    run_git_sync(
        &external,
        &[
            "worktree",
            "add",
            "-b",
            "http-ext",
            wt_ext.to_str().unwrap(),
        ],
    );
    let (_, ext_sess) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "worker",
            "provider": "claude",
            "cwd": wt_ext.display().to_string()
        })),
    )
    .await;
    let ext_sid = ext_sess["sessionId"].as_str().expect("ext sid");
    db_for_wt
        .with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET worktree_path = ?2 WHERE id = ?1",
                af_desk_db::rusqlite::params![ext_sid, wt_ext.display().to_string()],
            )?;
            Ok(())
        })
        .expect("bind ext worktree_path");
    let (arch_ext_st, arch_ext) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{ext_sid}/archive"),
        None,
    )
    .await;
    assert_eq!(arch_ext_st, StatusCode::OK);
    assert_eq!(arch_ext["worktree"]["status"], "skipped_external");
    assert!(wt_ext.exists());

    let wt_clean = root.join("wt-http-clean");
    run_git_sync(
        &approved,
        &[
            "worktree",
            "add",
            "-b",
            "http-clean",
            wt_clean.to_str().unwrap(),
        ],
    );
    let (_, clean_sess) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": project_id,
            "role": "worker",
            "provider": "claude",
            "cwd": wt_clean.display().to_string()
        })),
    )
    .await;
    let clean_sid = clean_sess["sessionId"].as_str().expect("clean sid");
    db_for_wt
        .with_conn(|conn| {
            conn.execute(
                "UPDATE sessions SET worktree_path = ?2 WHERE id = ?1",
                af_desk_db::rusqlite::params![clean_sid, wt_clean.display().to_string()],
            )?;
            Ok(())
        })
        .expect("bind clean worktree_path");
    drop(db_for_wt);
    let (arch_clean_st, arch_clean) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{clean_sid}/archive"),
        None,
    )
    .await;
    assert_eq!(arch_clean_st, StatusCode::OK);
    assert_eq!(arch_clean["worktree"]["status"], "skipped_external");
    assert_eq!(arch_clean["worktree"]["reason"], "unknown_origin");
    assert!(arch_clean["session"]["worktreeRemovedAt"].is_null());
    assert!(wt_clean.exists());

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
