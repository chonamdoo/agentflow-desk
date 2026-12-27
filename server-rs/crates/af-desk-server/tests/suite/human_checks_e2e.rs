use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::rusqlite::Connection;
use af_desk_server::auth::IngressMode;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::human_checks::ask::ASK_USER_MESSAGE;
use af_desk_server::human_checks::routes::handle_human_checks_route;
use af_desk_server::routes_batch3::Batch3Context;
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use af_desk_server::setup_status::SetupProbeEnv;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "human-checks-test-token-0123456789abcdef";
const PNG_1X1_B64: &str =
    "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(label: &str) -> Self {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let ns = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "af-desk-hc-{label}-{}-{seq}-{ns}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("mkdir");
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

fn install_fake_provider(bin_dir: &Path, state_dir: &Path) -> PathBuf {
    fs::create_dir_all(bin_dir).expect("bin");
    fs::create_dir_all(state_dir).expect("state");
    for tool in ["sh", "cat", "sleep"] {
        let src = [Path::new("/bin"), Path::new("/usr/bin")]
            .into_iter()
            .map(|d| d.join(tool))
            .find(|p| p.is_file())
            .expect("tool");
        if !bin_dir.join(tool).exists() {
            symlink(src, bin_dir.join(tool)).expect("link");
        }
    }
    let path = bin_dir.join("claude");
    let script = format!(
        "#!/bin/sh\nset -eu\nD=\"{}\"\n[ \"${{1:-}}\" = \"--version\" ] && {{ printf '2.1.277 (fake)\\n'; exit 0; }}\ncase \" $* \" in *\" -p \"*) ;; *) exit 0 ;; esac\nafm=p; [ \"$#\" -gt 1 ] && case \"$2\" in --*) ;; *) afm= ;; esac\nfor a in \"$@\"; do case \"$a\" in --|--input-format) afm= ;; esac; done\np=\"\"\nif [ -n \"$afm\" ]; then p=$(cat); else prev=\"\"; for a in \"$@\"; do [ \"$prev\" = \"-p\" ] && {{ p=\"$a\"; break; }}; prev=\"$a\"; done; fi\nn=0; [ -f \"$D/count\" ] && n=$(cat \"$D/count\"); n=$((n + 1))\nprintf '%s\\n' \"$n\" > \"$D/count\"; printf '%s' \"$p\" > \"$D/prompt-$n.txt\"\nif [ -f \"$D/reply-$n.json\" ]; then cat \"$D/reply-$n.json\"; else printf '{{\"type\":\"result\",\"subtype\":\"success\",\"session_id\":\"hc-1\",\"result\":\"ok\"}}\\n'; fi\n",
        state_dir.display()
    );
    fs::write(&path, script).expect("write fake");
    fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).expect("chmod");
    path
}

fn queue_reply(state_dir: &Path, idx: usize, text: &str) {
    let line =
        json!({ "type": "result", "subtype": "success", "session_id": "hc-1", "result": text });
    fs::write(
        state_dir.join(format!("reply-{idx}.json")),
        format!("{line}\n"),
    )
    .expect("reply");
}

fn call_count(state_dir: &Path) -> usize {
    fs::read_to_string(state_dir.join("count"))
        .ok()
        .and_then(|s| s.trim().parse().ok())
        .unwrap_or(0)
}

fn logged_prompt(state_dir: &Path, idx: usize) -> String {
    fs::read_to_string(state_dir.join(format!("prompt-{idx}.txt"))).expect("prompt")
}

fn init_git_repo(dir: &Path) {
    fs::create_dir_all(dir).expect("repo");
    fs::write(dir.join("app.txt"), "v1\n").expect("app.txt");
    for args in [
        &["init", "-q"][..],
        &["add", "app.txt"][..],
        &["commit", "-q", "-m", "init"][..],
    ] {
        let out = af_desk_server::git_env::git_std_command()
            .arg("-C")
            .arg(dir)
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@example.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .output()
            .expect("git");
        assert!(out.status.success(), "git {args:?}: {out:?}");
    }
}

async fn http_call_with_token(
    port: u16,
    token: Option<&str>,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("hs");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let bytes = body
        .map(|v| serde_json::to_vec(&v).expect("json"))
        .unwrap_or_default();
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("content-type", "application/json");
    if let Some(tok) = token {
        builder = builder.header("authorization", format!("Bearer {tok}"));
    }
    let req = builder
        .body(Full::new(bytes::Bytes::from(bytes)))
        .expect("req");
    let resp = sender.send_request(req).await.expect("send");
    let status = resp.status();
    let raw = resp.into_body().collect().await.expect("body").to_bytes();
    (status, serde_json::from_slice(&raw).unwrap_or(Value::Null))
}

async fn http_call(
    port: u16,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    http_call_with_token(port, Some(TEST_TOKEN), method, path, body).await
}

async fn pair_mobile_token(port: u16, scope: &str, project_ids: &[&str], label: &str) -> String {
    let (st, issued) = http_call(
        port,
        Method::POST,
        "/api/network/mobile-pair",
        Some(json!({
            "allowLoopback": true,
            "scope": scope,
            "projectIds": project_ids
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "pair issue ({scope}): {issued}");
    let code = issued["code"].as_str().expect("code").to_string();
    let env_id = issued["environmentId"]
        .as_str()
        .expect("environmentId")
        .to_string();
    let (st, exchanged) = http_call_with_token(
        port,
        None,
        Method::POST,
        "/api/auth/pair/exchange",
        Some(json!({
            "code": code,
            "deviceName": label,
            "platform": "android",
            "env": env_id,
            "scope": scope,
            "projectIds": project_ids
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "pair exchange ({scope}): {exchanged}");
    exchanged["sessionToken"]
        .as_str()
        .expect("sessionToken")
        .to_string()
}

async fn wait_idle(srv: &RunningServer, sid: &str) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let (st, snap) = http_call(
            srv.port(),
            Method::GET,
            &format!("/api/sessions/{sid}/snapshot"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{snap}");
        if snap["session"]["status"] == "idle" && srv.active_turn_count() == 0 {
            return snap;
        }
        assert!(tokio::time::Instant::now() < deadline, "timeout: {snap}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[tokio::test]
async fn human_checks_ask_differs_photo_ask_fix_dedup_and_bot_forbidden() {
    let root = TempDirGuard::new("flow");
    let (fake_state, repo) = (root.path().join("fake-state"), root.path().join("repo"));
    let fake_cli = install_fake_provider(&root.path().join("bin"), &fake_state);
    init_git_repo(&repo);
    for dir in ["lock", "data", "home"] {
        fs::create_dir_all(root.path().join(dir)).expect("dir");
    }
    let cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: TEST_TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home: root.path().join("lock"),
        data_dir: Some(root.path().join("data")),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        version: "0.2.0-test".to_string(),
        instance_id: "hc-inst".to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server_with_isolated_discovery(
        cfg,
        root.path().join("home"),
        root.path().join("bin"),
        true,
    )
    .await
    .expect("srv");
    srv.set_test_provider_bin(Some(fake_cli));
    srv.set_test_setup_probe_env(
        Some(SetupProbeEnv::for_isolated_path(
            root.path().join("bin"),
            root.path().join("home"),
            Duration::from_secs(2),
        )),
        Some(Duration::from_secs(60)),
    );
    srv.set_test_human_checks_enabled(true);
    let port = srv.port();

    let (st, sess) = http_call(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({ "provider": "claude", "role": "worker", "cwd": repo, "title": "HC" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{sess}");
    let sid = sess["session"]["id"].as_str().expect("sid").to_string();

    queue_reply(
        &fake_state,
        1,
        "확인해요.\n```human-check\n{\"extra\":1,\"items\":[{\"question\":\"저장 버튼이 보이나요?\",\"how\":\"하단을 눌러 보세요.\",\"device\":\"iPhone\",\"drop\":true}]}\n```",
    );
    let ask_path = format!("/api/sessions/{sid}/human-checks");
    let (st, bad_req_id) = http_call(
        port,
        Method::POST,
        &ask_path,
        Some(json!({ "requestId": "" })),
    )
    .await;
    assert_eq!(
        (st, &bad_req_id["error"]["code"]),
        (StatusCode::BAD_REQUEST, &json!("invalid_request_id")),
        "{bad_req_id}"
    );
    let (st, asked) = http_call(
        port,
        Method::POST,
        &ask_path,
        Some(json!({ "requestId": "req-1" })),
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{asked}");
    let snap = wait_idle(&srv, &sid).await;
    let user_text = snap["items"]
        .as_array()
        .expect("items")
        .iter()
        .find(|r| r["item"]["kind"] == "user_message")
        .and_then(|r| r["item"]["input"]["text"].as_str())
        .expect("text");
    assert_eq!(user_text, ASK_USER_MESSAGE);
    assert!(logged_prompt(&fake_state, 1).contains("[Direct Human Check Output Format]"));

    let (st, dup_ask) = http_call(
        port,
        Method::POST,
        &ask_path,
        Some(json!({ "requestId": "req-1" })),
    )
    .await;
    assert_eq!(
        (st, &dup_ask["duplicate"]),
        (StatusCode::OK, &json!(true)),
        "{dup_ask}"
    );
    assert_eq!(call_count(&fake_state), 1);

    let (st, state) = http_call(port, Method::GET, &ask_path, None).await;
    assert_eq!(
        (
            st,
            &state["lastRequest"]["status"],
            &state["isRunDoneTruth"]
        ),
        (StatusCode::OK, &json!("ready"), &json!(false)),
        "{state}"
    );
    let commit_sha = state["commitSha"].as_str().expect("sha").to_string();
    let code_state = state["codeState"].as_str().expect("cs").to_string();
    let item = &state["lists"][0]["items"][0];
    assert_eq!(item["question"], "저장 버튼이 보이나요?");
    assert!(item.get("drop").is_none());
    let check_id = item["id"].as_str().expect("check_id").to_string();
    let result_path = format!("{ask_path}/{check_id}/result");
    let fix_path = format!("{ask_path}/{check_id}/ask-fix");

    let (err_st, err_body) = http_call(
        port,
        Method::PUT,
        &result_path,
        Some(json!({ "result": "invalid" })),
    )
    .await;
    assert_eq!(
        (err_st, &err_body["error"]["code"]),
        (
            StatusCode::BAD_REQUEST,
            &json!("invalid_human_check_result")
        ),
        "{err_body}"
    );
    let (err_st, err_body) = http_call(port, Method::PUT, &result_path, Some(json!({ "result": "matches", "attachments": [{ "name": "n.txt", "mimeType": "text/plain", "dataBase64": "aGVsbG8=" }] }))).await;
    assert_eq!(
        (err_st, &err_body["error"]["code"]),
        (
            StatusCode::UNSUPPORTED_MEDIA_TYPE,
            &json!("unsupported_attachment_type")
        ),
        "{err_body}"
    );
    let (err_st, err_body) = http_call(
        port,
        Method::PUT,
        &format!("{ask_path}/missing-check/result"),
        Some(json!({ "result": "matches" })),
    )
    .await;
    assert_eq!(
        (err_st, &err_body["error"]["code"]),
        (StatusCode::NOT_FOUND, &json!("human_check_not_found")),
        "{err_body}"
    );
    let (err_st, err_body) = http_call(
        port,
        Method::POST,
        &fix_path,
        Some(json!({ "requestId": "fix-before-differs" })),
    )
    .await;
    assert_eq!(
        (err_st, &err_body["error"]["code"]),
        (StatusCode::CONFLICT, &json!("check_not_differs")),
        "{err_body}"
    );

    let (st, saved) = http_call(
        port, Method::PUT, &result_path,
        Some(json!({ "result": "differs", "note": "버튼이 가려져요", "codeState": code_state, "approvedBy": "spoofed", "attachments": [{ "name": "shot.png", "mimeType": "image/png", "dataBase64": PNG_1X1_B64 }] })),
    ).await;
    assert_eq!(st, StatusCode::OK, "{saved}");
    assert_eq!(
        (
            &saved["result"]["approvedBy"],
            &saved["result"]["approvedByKind"],
            &saved["result"]["stale"]
        ),
        (
            &json!("local-human"),
            &json!("desktop_owner"),
            &json!(false)
        )
    );
    assert_eq!(
        saved["result"]["attachmentIds"].as_array().map(Vec::len),
        Some(1)
    );
    assert_eq!(call_count(&fake_state), 1);

    let (st, fix) = http_call(
        port,
        Method::POST,
        &fix_path,
        Some(json!({ "requestId": "fix-1" })),
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED, "{fix}");
    wait_idle(&srv, &sid).await;
    assert_eq!(call_count(&fake_state), 2);
    let fp = logged_prompt(&fake_state, 2);
    assert!(
        fp.contains("저장 버튼이 보이나요?")
            && fp.contains("하단을 눌러 보세요.")
            && fp.contains("버튼이 가려져요")
            && fp.contains(&commit_sha)
            && fp.contains("첨부 사진: 1장")
    );

    let (st, dup_fix) = http_call(
        port,
        Method::POST,
        &fix_path,
        Some(json!({ "requestId": "fix-1" })),
    )
    .await;
    assert_eq!(
        (st, &dup_fix["duplicate"]),
        (StatusCode::OK, &json!(true)),
        "{dup_fix}"
    );
    let (st, conflict_fix) = http_call(
        port,
        Method::POST,
        &format!("{ask_path}/other-check/ask-fix"),
        Some(json!({ "requestId": "fix-1" })),
    )
    .await;
    assert_eq!(
        (st, &conflict_fix["error"]["code"]),
        (StatusCode::CONFLICT, &json!("human_check_request_conflict")),
        "{conflict_fix}"
    );
    assert_eq!(call_count(&fake_state), 2);

    let ss = srv.state();
    for (actor, expected_code) in [
        ("bot:test-bot", "owner_required"),
        ("mobile:readonly:dev-1", "forbidden"),
    ] {
        let ctx = Batch3Context {
            model_discovery: &ss.model_discovery,
            db: ss.db.as_ref().expect("db"),
            b2: &ss.batch2_state,
            state: &ss.batch3_state,
            realtime: &ss.batch4_state,
            data_dir: ss.data_dir.as_deref().expect("data_dir"),
            host_state: &ss.host_state,
            ingress_mode: &IngressMode::Local,
            actor,
            install_token: &ss.auth.token,
            version: "0.2.0-test",
            port,
            csp_host: None,
            skip_csp: true,
            bearer_token: None,
            raw_query: None,
            body: br#"{"requestId":"denied-1"}"#,
        };
        let resp = handle_human_checks_route(&Method::POST, &sid, "", &ctx)
            .await
            .expect("matched");
        assert_eq!(resp.status(), StatusCode::FORBIDDEN, "{actor}");
        let body: Value =
            serde_json::from_slice(&resp.into_body().collect().await.expect("b").to_bytes())
                .expect("j");
        assert_eq!(body["error"]["code"], expected_code, "{actor}");
    }

    assert!(!root.path().join("data/af-calls.jsonl").exists());
    let conn = Connection::open(root.path().join("data/agentflow.db")).expect("sqlite");
    let run_done: i64 = conn
        .query_row(
            "SELECT COUNT(*) FROM events WHERE type = 'run.done'",
            [],
            |r| r.get(0),
        )
        .expect("count");
    assert_eq!(run_done, 0);
    srv.shutdown().await;
}

#[tokio::test]
async fn human_checks_disabled_double_slash_mobile_scope_stale_ask_fix_and_tampered_photo() {
    let root = TempDirGuard::new("sec");
    let (fake_state, proj_a, proj_b) = (
        root.path().join("fake-state"),
        root.path().join("proj-a"),
        root.path().join("proj-b"),
    );
    let fake_cli = install_fake_provider(&root.path().join("bin"), &fake_state);
    init_git_repo(&proj_a);
    init_git_repo(&proj_b);
    for dir in ["lock", "data", "home"] {
        fs::create_dir_all(root.path().join(dir)).expect("dir");
    }
    let cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: TEST_TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home: root.path().join("lock"),
        data_dir: Some(root.path().join("data")),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        version: "0.2.0-test".to_string(),
        instance_id: "hc-sec".to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server_with_isolated_discovery(
        cfg,
        root.path().join("home"),
        root.path().join("bin"),
        true,
    )
    .await
    .expect("srv");
    srv.set_test_provider_bin(Some(fake_cli));
    srv.set_test_setup_probe_env(
        Some(SetupProbeEnv::for_isolated_path(
            root.path().join("bin"),
            root.path().join("home"),
            Duration::from_secs(2),
        )),
        Some(Duration::from_secs(60)),
    );
    let port = srv.port();

    let (st, pa) = http_call(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "PA", "path": proj_a, "kind": "repo" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{pa}");
    let pid_a = pa["project"]["id"].as_str().expect("pid_a").to_string();

    let (st, pb) = http_call(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "PB", "path": proj_b, "kind": "repo" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{pb}");
    let pid_b = pb["project"]["id"].as_str().expect("pid_b").to_string();

    let (st, sa) = http_call(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({ "provider": "claude", "role": "worker", "projectId": pid_a, "cwd": proj_a, "title": "A" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{sa}");
    let sid_a = sa["session"]["id"].as_str().expect("sid_a").to_string();

    let (st, sb) = http_call(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({ "provider": "claude", "role": "worker", "projectId": pid_b, "cwd": proj_b, "title": "B" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{sb}");
    let sid_b = sb["session"]["id"].as_str().expect("sid_b").to_string();

    let (st, disabled_post) = http_call(
        port,
        Method::POST,
        &format!("/api/sessions/{sid_a}/human-checks"),
        Some(json!({ "requestId": "off-1" })),
    )
    .await;
    assert_eq!(
        (st, &disabled_post["error"]["code"]),
        (
            StatusCode::SERVICE_UNAVAILABLE,
            &json!("capability_unavailable")
        ),
        "{disabled_post}"
    );
    let (st, dbl_slash) = http_call(
        port,
        Method::POST,
        &format!("/api/sessions/{sid_a}/human-checks//"),
        Some(json!({ "requestId": "off-dbl" })),
    )
    .await;
    assert!(
        matches!(st, StatusCode::NOT_FOUND | StatusCode::SERVICE_UNAVAILABLE),
        "double-slash bypassed gate: {st} {dbl_slash}"
    );
    assert_eq!(call_count(&fake_state), 0);

    srv.set_test_human_checks_enabled(true);
    let (st, dbl_slash_on) = http_call(
        port,
        Method::POST,
        &format!("/api/sessions/{sid_a}/human-checks//"),
        Some(json!({ "requestId": "on-dbl" })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{dbl_slash_on}");

    let std_tok = pair_mobile_token(port, "mobile:standard", &[&pid_a], "Std-A").await;
    let ro_tok = pair_mobile_token(port, "mobile:readonly", &[&pid_a], "Ro-A").await;

    let (st, cross_get) = http_call_with_token(
        port,
        Some(&std_tok),
        Method::GET,
        &format!("/api/sessions/{sid_b}/human-checks"),
        None,
    )
    .await;
    assert_eq!(
        (st, &cross_get["error"]["code"]),
        (StatusCode::NOT_FOUND, &json!("session_not_found")),
        "{cross_get}"
    );
    let (st, cross_post) = http_call_with_token(
        port,
        Some(&std_tok),
        Method::POST,
        &format!("/api/sessions/{sid_b}/human-checks"),
        Some(json!({ "requestId": "cross-1" })),
    )
    .await;
    assert_eq!(
        (st, &cross_post["error"]["code"]),
        (StatusCode::NOT_FOUND, &json!("session_not_found")),
        "{cross_post}"
    );

    let (st, ro_post) = http_call_with_token(
        port,
        Some(&ro_tok),
        Method::POST,
        &format!("/api/sessions/{sid_a}/human-checks"),
        Some(json!({ "requestId": "ro-1" })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{ro_post}");
    let (st, ro_put) = http_call_with_token(
        port,
        Some(&ro_tok),
        Method::PUT,
        &format!("/api/sessions/{sid_a}/human-checks/c1/result"),
        Some(json!({ "result": "matches" })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{ro_put}");
    let (st, ro_fix) = http_call_with_token(
        port,
        Some(&ro_tok),
        Method::POST,
        &format!("/api/sessions/{sid_a}/human-checks/c1/ask-fix"),
        Some(json!({ "requestId": "ro-fix" })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{ro_fix}");

    let db = srv.state().db.clone().expect("db");
    let data_dir = root.path().join("data");
    let af_desk_db::human_checks::ReserveHumanCheckListOutcome::Reserved(req) = db
        .reserve_human_check_list_request(&sid_a, "seed-list")
        .expect("reserve list")
    else {
        panic!("expected reserved");
    };
    let af_desk_db::human_checks::StoreHumanCheckListOutcome::Stored { list, .. } = db
        .store_human_check_list(
            &sid_a,
            &req.id,
            &[af_desk_db::human_checks::NewHumanCheckItem {
                question: "재시도 검증".into(),
                how: None,
                device: None,
            }],
        )
        .expect("store list")
    else {
        panic!("expected stored");
    };
    let check_id = list.items[0].item.id.clone();
    let result_path = format!("/api/sessions/{sid_a}/human-checks/{check_id}/result");
    let (st, saved) = http_call(
        port,
        Method::PUT,
        &result_path,
        Some(json!({
            "result": "differs",
            "note": "사진 변조 테스트",
            "attachments": [{ "name": "shot.png", "mimeType": "image/png", "dataBase64": PNG_1X1_B64 }]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{saved}");
    let att_id = saved["result"]["attachmentIds"][0]
        .as_str()
        .expect("att_id")
        .to_string();
    let art = db.get_artifact(&att_id).expect("artifact");
    let art_path = data_dir.join(&art.path);
    let orig_bytes = fs::read(&art_path).expect("read original");
    let tampered_bytes: Vec<u8> = orig_bytes.iter().map(|b| b ^ 0xFF).collect();
    assert_eq!(tampered_bytes.len(), orig_bytes.len());
    assert_ne!(tampered_bytes, orig_bytes);
    fs::write(&art_path, &tampered_bytes).expect("tamper same size");

    let (st, tampered_http) = http_call(
        port,
        Method::POST,
        &format!("/api/sessions/{sid_a}/human-checks/{check_id}/ask-fix"),
        Some(json!({ "requestId": "tampered-fix-1" })),
    )
    .await;
    assert!(
        !st.is_success(),
        "same-size tampered photo must reject HTTP ask-fix: {st} {tampered_http}"
    );
    assert_eq!(call_count(&fake_state), 0);

    let rehydrated = af_desk_server::chat_attachments::rehydrate_saved_attachments(
        &[json!({
            "id": art.id,
            "path": art_path.to_string_lossy(),
            "mimeType": art.media_type,
            "sizeBytes": orig_bytes.len(),
            "sha256": art.sha256,
        })],
        &data_dir,
        Some(&db),
    );
    assert!(
        rehydrated.is_empty(),
        "rehydrate_saved_attachments must drop same-size tampered file"
    );

    let af_desk_db::human_checks::ReserveHumanCheckAskFixOutcome::Reserved { .. } = db
        .reserve_human_check_ask_fix_expected(&sid_a, &check_id, "waiting-fix-1", None)
        .expect("reserve waiting fix")
    else {
        panic!("expected reserved waiting fix");
    };
    let (st, updated_matches) = http_call(
        port,
        Method::PUT,
        &result_path,
        Some(json!({ "result": "matches", "note": "고쳐짐" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{updated_matches}");
    let (st, stale_retry) = http_call(
        port,
        Method::POST,
        &format!("/api/sessions/{sid_a}/human-checks/{check_id}/ask-fix"),
        Some(json!({ "requestId": "waiting-fix-1" })),
    )
    .await;
    assert_eq!(
        (st, &stale_retry["error"]["code"]),
        (StatusCode::CONFLICT, &json!("check_not_differs")),
        "{stale_retry}"
    );
    assert_eq!(call_count(&fake_state), 0);

    srv.shutdown().await;
}
