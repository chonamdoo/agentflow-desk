#![forbid(unsafe_code)]

use std::fs;
#[cfg(unix)]
use std::io::{BufRead, BufReader};
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
#[cfg(unix)]
use std::process::{Child, Stdio};
#[cfg(unix)]
use std::time::Duration;
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::spawn_server;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!("af-desk-think-{label}-{nanos}"));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

async fn http_req(
    port: u16,
    token: &str,
    method: Method,
    path: &str,
    body: Option<Value>,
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
    let bytes = body
        .map(|v| serde_json::to_vec(&v).expect("serialize body"))
        .unwrap_or_default();
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(bytes)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let parsed = serde_json::from_slice::<Value>(&raw).unwrap_or(Value::Null);
    (status, parsed)
}

#[tokio::test]
async fn post_sessions_persists_and_round_trips_think_mode_and_lens_and_rejects_invalid() {
    let temp = unique_temp_dir("http");
    let lock_home = temp.join("home");
    let data_dir = temp.join("data");
    let proj_dir = temp.join("proj");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&proj_dir).expect("proj dir");

    let token = "think-http-test-token-0123456789";
    let config = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: token.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        version: "0.2.0-test".to_string(),
        instance_id: "think-inst".to_string(),
        attach_port: None,
        headless_host: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };

    let srv = spawn_server(config, None).await.expect("spawn server");
    let port = srv.port();

    let (proj_st, proj_body) = http_req(
        port,
        token,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "think-proj",
            "path": proj_dir.to_string_lossy()
        })),
    )
    .await;
    assert_eq!(proj_st, StatusCode::CREATED, "body={proj_body}");
    let proj_id = proj_body["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    for (mode, lens) in [
        ("ideation", "free_brainstorm"),
        ("ideation", "devils_advocate"),
        ("ideation", "decision_2x2"),
        ("doc", "writing_planning"),
        ("general", "life_career_ops"),
    ] {
        let (st, created) = http_req(
            port,
            token,
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": null,
                "role": "agent",
                "provider": "claude",
                "sessionMode": mode,
                "lens": lens
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "body={created}");
        let sid = created["sessionId"]
            .as_str()
            .or_else(|| created["session"]["id"].as_str())
            .expect("session id");
        assert_eq!(created["session"]["sessionMode"], json!(mode));
        assert_eq!(created["session"]["lens"], json!(lens));

        let (get_st, detail) = http_req(
            port,
            token,
            Method::GET,
            &format!("/api/sessions/{sid}"),
            None,
        )
        .await;
        assert_eq!(get_st, StatusCode::OK, "detail={detail}");
        assert_eq!(detail["session"]["sessionMode"], json!(mode));
        assert_eq!(detail["session"]["lens"], json!(lens));
    }

    let (snap_st, snap_body) = http_req(port, token, Method::GET, "/api/snapshot", None).await;
    assert_eq!(snap_st, StatusCode::OK, "snap={snap_body}");
    let sessions = snap_body["sessions"].as_array().expect("snapshot sessions");
    assert!(
        sessions.iter().any(|s| {
            s["sessionMode"] == json!("ideation") && s["lens"] == json!("decision_2x2")
        })
    );

    for (bad_body, expected_code) in [
        (
            json!({ "provider": "claude", "role": "agent", "sessionMode": "invalid_mode" }),
            "invalid_session_mode",
        ),
        (
            json!({
                "provider": "claude",
                "role": "agent",
                "sessionMode": "code",
                "lens": "decision_2x2"
            }),
            "invalid_session_mode",
        ),
        (
            json!({
                "provider": "claude",
                "role": "agent",
                "sessionMode": "ideation",
                "lens": "bad_lens"
            }),
            "invalid_lens",
        ),
        (
            json!({
                "projectId": proj_id,
                "provider": "claude",
                "role": "agent",
                "sessionMode": "ideation",
                "lens": "free_brainstorm"
            }),
            "invalid_session_mode",
        ),
        (
            json!({
                "projectId": null,
                "provider": "claude",
                "role": "pm",
                "sessionMode": "general",
                "lens": "free_brainstorm"
            }),
            "invalid_session_mode",
        ),
    ] {
        let (bad_st, bad_resp) =
            http_req(port, token, Method::POST, "/api/sessions", Some(bad_body)).await;
        assert_eq!(bad_st, StatusCode::BAD_REQUEST, "resp={bad_resp}");
        assert_eq!(bad_resp["error"]["code"], json!(expected_code));
    }

    let (pm_masked_st, pm_masked) = http_req(
        port,
        token,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": proj_id,
            "role": "pm",
            "provider": "claude",
            "sessionMode": null,
            "lens": null,
            "startMeta": {
                "sessionMode": "ideation",
                "session_mode": "doc",
                "lens": "decision_2x2",
                "meta": {
                    "sessionMode": "general",
                    "lens": "free_brainstorm"
                }
            }
        })),
    )
    .await;
    assert_eq!(pm_masked_st, StatusCode::CREATED, "body={pm_masked}");
    assert_eq!(pm_masked["session"]["sessionMode"], Value::Null);
    assert_eq!(pm_masked["session"]["lens"], Value::Null);

    let (code_masked_st, code_masked) = http_req(
        port,
        token,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": null,
            "role": "agent",
            "provider": "claude",
            "sessionMode": "code",
            "lens": null,
            "startMeta": {
                "meta": {
                    "sessionMode": "ideation",
                    "lens": "decision_2x2"
                }
            }
        })),
    )
    .await;
    assert_eq!(code_masked_st, StatusCode::CREATED, "body={code_masked}");
    assert_eq!(code_masked["session"]["sessionMode"], json!("code"));
    assert_eq!(code_masked["session"]["lens"], Value::Null);

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&temp);
}

#[cfg(unix)]
struct RealServerGuard {
    child: Child,
    root: PathBuf,
}

#[cfg(unix)]
impl Drop for RealServerGuard {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[cfg(unix)]
async fn wait_session_idle_with_turns(
    port: u16,
    token: &str,
    sid: &str,
    min_turns: usize,
) -> Value {
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let (st, detail) = http_req(
                port,
                token,
                Method::GET,
                &format!("/api/sessions/{sid}"),
                None,
            )
            .await;
            assert_eq!(st, StatusCode::OK, "detail={detail}");
            let status = detail["session"]["status"].as_str().unwrap_or("");
            let turns = detail["turns"].as_array().map_or(0, Vec::len);
            if turns >= min_turns && status != "running" {
                return detail;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("session turn terminal")
}

#[cfg(unix)]
#[tokio::test]
async fn real_server_isolates_think_primary_and_failover_from_external_qa_mcp_while_coding_keeps_it()
 {
    let root = unique_temp_dir("mcp-isolation-real");
    for sub in ["bin", "home", "lock", "data", "proj", "logs"] {
        fs::create_dir_all(root.join(sub)).expect("mkdir");
    }
    let token = "think-mcp-isolation-token-0123456789";
    let token_path = root.join("token.txt");
    fs::write(&token_path, format!("{token}\n")).expect("write token");
    fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod token");

    let limit_flag = root.join("limit-t1.flag");
    let count_file = root.join("logs/call-count.log");
    let logs_dir = root.join("logs");
    let fake_claude = root.join("bin/claude");
    let script = format!(
        "#!/bin/sh\n\
         set -eu\n\
         echo call >> \"{count}\"\n\
         n=$(wc -l < \"{count}\" | tr -d ' ')\n\
         acct=$(basename \"${{CLAUDE_CONFIG_DIR:-default}}\")\n\
         mcp_seen=0\n\
         strict_mcp=0\n\
         mcp_cfg=\"\"\n\
         prev=\"\"\n\
         for arg in \"$@\"; do\n\
           if [ \"$prev\" = \"--mcp-config\" ]; then mcp_cfg=\"$arg\"; fi\n\
           if [ \"$arg\" = \"--mcp-config\" ]; then mcp_seen=1; fi\n\
           if [ \"$arg\" = \"--strict-mcp-config\" ]; then strict_mcp=1; fi\n\
           prev=\"$arg\"\n\
         done\n\
         {{\n\
           printf 'ACCT=%s\\n' \"$acct\"\n\
           printf 'MCP_SEEN=%s\\n' \"$mcp_seen\"\n\
           printf 'STRICT_MCP=%s\\n' \"$strict_mcp\"\n\
           if [ -n \"$mcp_cfg\" ] && [ -f \"$mcp_cfg\" ]; then\n\
             printf 'MCP_JSON=%s\\n' \"$(tr '\\n' ' ' < \"$mcp_cfg\")\"\n\
           fi\n\
         }} > \"{logs}/call-$n.txt\"\n\
         if [ \"$acct\" = \"acc-t1\" ] && [ -f \"{lim}\" ]; then\n\
           printf '%s\\n' '{{\"type\":\"result\",\"is_error\":true,\"result\":\"You'\\''ve hit your limit · resets 2099-01-01T00:00:00Z\"}}'\n\
           exit 0\n\
         fi\n\
         printf '{{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"s-%s-%s\"}}\\n' \"$acct\" \"$n\"\n\
         printf '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"ok-%s-%s\",\"session_id\":\"s-%s-%s\"}}\\n' \"$acct\" \"$n\" \"$acct\" \"$n\"\n",
        count = count_file.display(),
        logs = logs_dir.display(),
        lim = limit_flag.display(),
    );
    fs::write(&fake_claude, script).expect("write fake claude");
    fs::set_permissions(&fake_claude, fs::Permissions::from_mode(0o755))
        .expect("chmod fake claude");

    let stderr = fs::File::create(root.join("server.stderr")).expect("stderr");
    let mut cmd =
        af_desk_server::git_env::command_std_without_git_env(env!("CARGO_BIN_EXE_af-desk-server"));
    cmd.env(
        "AFDESK_MIGRATIONS_DIR",
        af_desk_db::test_support::migrations_dir(),
    )
    .env("HOME", root.join("home"))
    .env(
        "PATH",
        format!("{}:/usr/bin:/bin", root.join("bin").display()),
    )
    .env_remove("AFDESK_TEST_PROVIDER_BIN")
    .env_remove("AFDESK_B_OFF")
    .env_remove("AFDESK_QA_MCP_OFF");

    let mut child = cmd
        .args(["--host", "127.0.0.1", "--port", "0"])
        .args(["--token-file", token_path.to_str().expect("token path")])
        .args([
            "--lock-home",
            root.join("lock").to_str().expect("lock path"),
        ])
        .args(["--data-dir", root.join("data").to_str().expect("data path")])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::from(stderr))
        .spawn()
        .expect("spawn real af-desk-server");

    let mut reader = BufReader::new(child.stdout.take().expect("stdout"));
    let mut line = String::new();
    assert!(reader.read_line(&mut line).expect("ready line") > 0);
    let ready: Value = serde_json::from_str(line.trim()).expect("parse ready json");
    let port = ready["port"].as_u64().expect("port") as u16;
    std::thread::spawn(move || {
        let _ = std::io::Read::read_to_end(&mut reader, &mut Vec::new());
    });
    let _guard = RealServerGuard {
        child,
        root: root.clone(),
    };

    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            if let Ok(stream) = TcpStream::connect(("127.0.0.1", port)).await {
                drop(stream);
                let (st, _) = http_req(port, token, Method::GET, "/api/health", None).await;
                if st == StatusCode::OK {
                    return;
                }
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("real server healthy");

    for (acct_id, label) in [
        ("acc-t1", "think-primary"),
        ("acc-t2", "think-backup"),
        ("acc-c1", "code-primary"),
    ] {
        fs::create_dir_all(root.join("data/profiles").join(acct_id)).expect("profile dir");
        let (st, out) = http_req(
            port,
            token,
            Method::POST,
            "/api/provider-accounts",
            Some(json!({
                "id": acct_id,
                "providerKind": "claude",
                "label": label,
                "authMode": "subscription_cli",
                "profileIsolation": "isolated_dir",
                "profileDir": format!("profiles/{acct_id}")
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "account {acct_id}: {out}");
    }

    let (st, failover_cfg) = http_req(
        port,
        token,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "providers": {
                "accountFailover": {
                    "claude": {
                        "autoSwitchOnLimit": true,
                        "backupAccountIds": ["acc-t2"]
                    }
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "settings={failover_cfg}");

    let (st, think_created) = http_req(
        port,
        token,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": null,
            "role": "agent",
            "provider": "claude",
            "accountId": "acc-t1",
            "sessionMode": "ideation",
            "lens": "decision_2x2"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "think={think_created}");
    let think_sid = think_created["sessionId"]
        .as_str()
        .expect("think_sid")
        .to_string();

    let (st, _) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/sessions/{think_sid}/messages"),
        Some(json!({ "text": "Primary think turn must have zero MCP." })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let snap_t1 = wait_session_idle_with_turns(port, token, &think_sid, 1).await;
    assert_eq!(snap_t1["turns"][0]["status"], "completed", "{snap_t1}");
    let call1 = fs::read_to_string(logs_dir.join("call-1.txt")).expect("call-1");
    assert!(call1.contains("ACCT=acc-t1"), "{call1}");
    assert!(call1.contains("MCP_SEEN=0"), "{call1}");
    assert!(call1.contains("STRICT_MCP=1"), "{call1}");

    fs::write(&limit_flag, "1").expect("set limit flag");
    let (st, _) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/sessions/{think_sid}/messages"),
        Some(json!({ "text": "Failover think turn must also have zero MCP." })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let snap_t2 = wait_session_idle_with_turns(port, token, &think_sid, 2).await;
    assert_eq!(snap_t2["turns"][1]["status"], "completed", "{snap_t2}");
    assert_eq!(snap_t2["session"]["accountId"], "acc-t2", "{snap_t2}");
    let call2 = fs::read_to_string(logs_dir.join("call-2.txt")).expect("call-2");
    let call3 = fs::read_to_string(logs_dir.join("call-3.txt")).expect("call-3");
    assert!(call2.contains("ACCT=acc-t1"), "{call2}");
    assert!(call2.contains("MCP_SEEN=0"), "{call2}");
    assert!(call2.contains("STRICT_MCP=1"), "{call2}");
    assert!(call3.contains("ACCT=acc-t2"), "{call3}");
    assert!(call3.contains("MCP_SEEN=0"), "{call3}");
    assert!(call3.contains("STRICT_MCP=1"), "{call3}");

    let (st, proj_created) = http_req(
        port,
        token,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "coding-control",
            "path": root.join("proj").to_string_lossy()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "proj={proj_created}");
    let proj_id = proj_created["project"]["id"]
        .as_str()
        .expect("proj id")
        .to_string();

    let (st, code_created) = http_req(
        port,
        token,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": proj_id,
            "role": "agent",
            "provider": "claude",
            "accountId": "acc-c1",
            "sessionMode": "code"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "code={code_created}");
    let code_sid = code_created["sessionId"]
        .as_str()
        .expect("code_sid")
        .to_string();

    let (st, _) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/sessions/{code_sid}/messages"),
        Some(json!({ "text": "Coding session control must keep external QA MCP." })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let snap_code = wait_session_idle_with_turns(port, token, &code_sid, 1).await;
    assert_eq!(snap_code["turns"][0]["status"], "completed", "{snap_code}");
    let call4 = fs::read_to_string(logs_dir.join("call-4.txt")).expect("call-4");
    assert!(call4.contains("ACCT=acc-c1"), "{call4}");
    assert!(call4.contains("MCP_SEEN=1"), "{call4}");
    assert!(call4.contains("STRICT_MCP=1"), "{call4}");
    assert!(call4.contains("afdesk_qa"), "{call4}");
}
