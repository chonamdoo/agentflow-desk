use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::net::TcpStream;

pub const TEST_TOKEN: &str = "codemode-contract-e2e-token-0123456789ab";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

pub fn unique_temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-desk-cm1-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

pub fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

pub struct ChildServer {
    child: Child,
    pub port: u16,
    pub data_dir: PathBuf,
}

impl Drop for ChildServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub async fn http_req_with_bearer(
    port: u16,
    method: Method,
    path: &str,
    bearer: &str,
    body: Option<Value>,
) -> Result<(StatusCode, Value), String> {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .map_err(|e| format!("connect: {e}"))?;
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .map_err(|e| format!("handshake: {e}"))?;
    tokio::spawn(async move {
        let _ = conn.await;
    });

    let body_bytes = match body {
        Some(v) => serde_json::to_vec(&v).expect("encode json"),
        None => Vec::new(),
    };
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {bearer}"))
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(body_bytes)))
        .expect("build request");

    let resp = sender
        .send_request(req)
        .await
        .map_err(|e| format!("send: {e}"))?;
    let status = resp.status();
    let collected = resp
        .into_body()
        .collect()
        .await
        .map_err(|e| format!("collect: {e}"))?
        .to_bytes();
    let parsed = if collected.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&collected)
            .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&collected).into_owned()))
    };
    Ok((status, parsed))
}

pub async fn spawn_server_subprocess(
    root: &Path,
    fake_provider_bin: Option<&Path>,
    extra_env: &[(&str, Option<&str>)],
) -> ChildServer {
    spawn_server_with_token(root, fake_provider_bin, extra_env, TEST_TOKEN).await
}

pub async fn spawn_server_with_token(
    root: &Path,
    fake_provider_bin: Option<&Path>,
    extra_env: &[(&str, Option<&str>)],
    token: &str,
) -> ChildServer {
    let lock_home = root.join("lock");
    let data_dir = root.join("data");
    fs::create_dir_all(&lock_home).expect("lock dir");
    fs::create_dir_all(&data_dir).expect("data dir");

    let token_path = root.join("token.txt");
    fs::write(&token_path, format!("{token}\n")).expect("write token");
    fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod 0600");

    let bin = env!("CARGO_BIN_EXE_af-desk-server");
    let mut cmd = af_desk_server::git_env::command_std_without_git_env(bin);
    cmd.env("AFDESK_MIGRATIONS_DIR", migrations_dir())
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .env_remove("AFDESK_B_OFF")
        .env_remove("AF_B_OFF")
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--token-file",
            token_path.to_str().expect("utf8 token path"),
            "--lock-home",
            lock_home.to_str().expect("utf8 lock path"),
            "--data-dir",
            data_dir.to_str().expect("utf8 data path"),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if let Some(provider_bin) = fake_provider_bin {
        cmd.env("AFDESK_TEST_PROVIDER_BIN", provider_bin);
    }
    for (k, v) in extra_env {
        match v {
            Some(val) => {
                cmd.env(k, val);
            }
            None => {
                cmd.env_remove(k);
            }
        }
    }

    let mut child = cmd.spawn().expect("spawn af-desk-server subprocess");
    let stdout = child.stdout.take().expect("stdout pipe");
    let mut srv = ChildServer {
        child,
        port: 0,
        data_dir,
    };
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("read ready line");
    assert!(n > 0, "af-desk-server exited before printing ready line");
    let ready: Value = serde_json::from_str(line.trim()).expect("parse ready line");
    srv.port = ready["port"].as_u64().expect("ready port") as u16;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok((status, _)) =
            http_req_with_bearer(srv.port, Method::GET, "/api/health", token, None).await
            && status == StatusCode::OK
        {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "server did not become healthy on port {}",
            srv.port
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    srv
}

pub fn agy_probe_measurement() -> Value {
    let evidence_path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../../docs/evidence/w7c-tier2-live/agy-probe-measurement.json");
    let raw = fs::read_to_string(&evidence_path).expect("read agy probe measurement");
    serde_json::from_str(&raw).expect("parse agy probe measurement")
}

pub fn agy_measured_acp_responses() -> Value {
    let evidence = agy_probe_measurement();
    let messages = evidence["acp_promptless"]["messages"]
        .as_array()
        .expect("measured acp messages");
    let initialize = messages[0]["result"].clone();
    assert_eq!(
        initialize["agentCapabilities"]["mcpCapabilities"]["http"],
        json!(true),
        "measured agy agentCapabilities must advertise http MCP: {initialize}"
    );
    json!({
        "initialize": initialize,
        "session/new": messages[1]["result"].clone(),
        "session/set_config_option": messages[2]["result"].clone(),
    })
}

pub fn grok_fake_acp_responses() -> Value {
    json!({
        "initialize": {
            "protocolVersion": 1,
            "agentCapabilities": {
                "mcpCapabilities": { "http": true, "sse": true }
            }
        },
        "session/new": {
            "sessionId": "grok-qa-1"
        },
        "_x.ai/hooks/list": {
            "result": {
                "hooks": [
                    {
                        "name": "plugin/desk-ask-first/shell",
                        "matcher": "^Bash$",
                        "disabled": false
                    },
                    {
                        "name": "plugin/desk-ask-first/other",
                        "matcher": "^(Edit|Write|Delete|WebFetch|Task|[Mm]onitor|mcp__.*)$",
                        "disabled": false
                    }
                ]
            }
        }
    })
}

pub fn write_recording_fake_provider(
    root: &Path,
    provider: &str,
    fetch_skill: bool,
) -> (PathBuf, PathBuf) {
    let record_path = root.join(format!("{provider}-record.json"));
    let responses = match provider {
        "agy" => Some(agy_measured_acp_responses()),
        "grok" => Some(grok_fake_acp_responses()),
        _ => None,
    };
    let path = root.join("bin").join(provider);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::copy(env!("CARGO_BIN_EXE_fake_provider"), &path).unwrap();
    fs::write(
        path.with_extension("json"),
        json!({
            "provider":provider,"fetch":fetch_skill,"record":record_path,"responses":responses
        })
        .to_string(),
    )
    .unwrap();
    (path, record_path)
}

pub async fn wait_for_record_file(path: &Path) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    loop {
        if path.is_file() {
            let content = fs::read_to_string(path).expect("read provider record");
            let record: Value = serde_json::from_str(&content).expect("parse provider record");
            assert!(
                record.get("skillFetchError").is_none(),
                "skill fetch failed: {}",
                record["skillFetchError"]
            );
            return record;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for recorded provider payload {}",
            path.display()
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

pub async fn send_provider_task(
    root: &Path,
    srv: &ChildServer,
    provider: &str,
    task: &str,
) -> String {
    let (st_sess, sess) = http_req_with_bearer(
        srv.port,
        Method::POST,
        "/api/sessions",
        TEST_TOKEN,
        Some(json!({
            "provider": provider,
            "role": "worker",
            "cwd": root.to_str().expect("utf8 root"),
        })),
    )
    .await
    .expect("create provider session");
    assert_eq!(st_sess, StatusCode::CREATED, "{provider}: sess={sess}");
    let sid = sess["sessionId"].as_str().expect("sid").to_string();

    let (st_msg, msg) = http_req_with_bearer(
        srv.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        TEST_TOKEN,
        Some(json!({ "text": task })),
    )
    .await
    .expect("send message");
    assert!(
        st_msg.is_success(),
        "{provider}: send message failed: {st_msg} {msg}"
    );
    sid
}
