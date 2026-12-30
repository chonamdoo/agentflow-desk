#![forbid(unsafe_code)]

#[cfg(unix)]
use std::collections::BTreeMap;
use std::fs;
#[cfg(unix)]
use std::io::{BufRead, BufReader};
#[cfg(unix)]
use std::os::unix::fs::{PermissionsExt, symlink};
#[cfg(unix)]
use std::path::Path;
use std::path::PathBuf;
#[cfg(unix)]
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
#[cfg(unix)]
use std::time::{Duration, Instant};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
#[cfg(unix)]
use af_desk_server::mcp_contract::{
    MCP_TOOL_MATERIALIZE_SECRET_REF, MCP_TOOL_REQUEST_SECRET, MCP_TOOL_WORK_ITEMS_LIST,
    MCP_TOOL_WORK_ITEMS_TRANSITION, MCP_TOOL_WORK_ITEMS_UPSERT, SECRET_REQUEST_MCP_SERVER_NAME,
    SESSION_WORK_ITEMS_MCP_SERVER_NAME,
};
use af_desk_server::server::spawn_server;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

#[cfg(unix)]
const POSIX_UTILITY_ALLOWLIST: &str =
    "sh cat sed sleep env mkdir rmdir rm dirname basename kill printf tr mv";
#[cfg(unix)]
const ALLOWED_PASSTHROUGH_ENV_KEYS: [&str; 3] = ["TMPDIR", "LANG", "LC_ALL"];
#[cfg(unix)]
const FIXED_SERVER_ENV: &str = "AFDESK_TEST=1 AFDESK_DISABLE_LIVE_MODEL_DISCOVERY=1 AFDESK_DISABLE_ROUTINE_SCHEDULER=1 AFDESK_DISABLE_STORAGE_MAINTENANCE=1 NO_PROXY=127.0.0.1,localhost,::1 no_proxy=127.0.0.1,localhost,::1";
#[cfg(unix)]
const PROXY_KEYS: &str = "HTTP_PROXY HTTPS_PROXY ALL_PROXY http_proxy https_proxy all_proxy";

fn unique_temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-desk-think-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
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

fn json_body_summary(body: &Value) -> String {
    match body {
        Value::Null => "null".to_string(),
        Value::Bool(_) => "bool".to_string(),
        Value::Number(_) => "number".to_string(),
        Value::String(s) => format!("string(len={})", s.len()),
        Value::Array(items) => format!("array(len={})", items.len()),
        Value::Object(map) => format!(
            "object(keys={}, error={}, session={}, sessions={}, turns={}, items={})",
            map.len(),
            map.contains_key("error"),
            map.contains_key("session"),
            map.contains_key("sessions"),
            map.contains_key("turns"),
            map.contains_key("items"),
        ),
    }
}

fn assert_status(actual: StatusCode, expected: StatusCode, label: &str, body: &Value) {
    assert_eq!(
        actual,
        expected,
        "{label}: status={actual} expected={expected} {}",
        json_body_summary(body)
    );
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
        enable_ssh_attach: false,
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
    assert_status(proj_st, StatusCode::CREATED, "create project", &proj_body);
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
        assert_status(st, StatusCode::CREATED, "create think session", &created);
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
        assert_status(get_st, StatusCode::OK, "get think session", &detail);
        assert_eq!(detail["session"]["sessionMode"], json!(mode));
        assert_eq!(detail["session"]["lens"], json!(lens));
    }

    let (snap_st, snap_body) = http_req(port, token, Method::GET, "/api/snapshot", None).await;
    assert_status(snap_st, StatusCode::OK, "get snapshot", &snap_body);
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
        assert_status(
            bad_st,
            StatusCode::BAD_REQUEST,
            "reject invalid session",
            &bad_resp,
        );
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
    assert_status(
        pm_masked_st,
        StatusCode::CREATED,
        "create pm masked session",
        &pm_masked,
    );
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
    assert_status(
        code_masked_st,
        StatusCode::CREATED,
        "create code masked session",
        &code_masked,
    );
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
            assert_status(st, StatusCode::OK, "poll session detail", &detail);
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
fn build_sanitized_server_env(root: &Path, migrations_dir: &Path) -> BTreeMap<String, String> {
    let mut env = BTreeMap::new();
    for (k, v) in std::env::vars() {
        if ALLOWED_PASSTHROUGH_ENV_KEYS.contains(&k.as_str()) {
            env.insert(k, v);
        }
    }
    let r = root.display();
    for (k, v) in [
        ("PATH", format!("{r}/bin")),
        ("HOME", format!("{r}/home")),
        ("AFDESK_HOME", format!("{r}/afdesk-home")),
        ("AFDESK_DATA_DIR", format!("{r}/data")),
        ("AFDESK_LOCK_HOME", format!("{r}/lock")),
        ("AFDESK_ISOLATED_BIN_DIR", format!("{r}/bin")),
        (
            "AFDESK_MIGRATIONS_DIR",
            migrations_dir.display().to_string(),
        ),
        ("XDG_CONFIG_HOME", format!("{r}/home/.config")),
        ("XDG_CACHE_HOME", format!("{r}/home/.cache")),
        ("XDG_DATA_HOME", format!("{r}/home/.local/share")),
    ] {
        env.insert(k.to_string(), v);
    }
    for pair in FIXED_SERVER_ENV.split_ascii_whitespace() {
        if let Some((k, v)) = pair.split_once('=') {
            env.insert(k.to_string(), v.to_string());
        }
    }
    for k in PROXY_KEYS.split_ascii_whitespace() {
        env.insert(k.to_string(), "http://127.0.0.1:1".to_string());
    }
    env
}

#[cfg(unix)]
fn find_python3() -> PathBuf {
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|p| std::env::split_paths(&p).collect::<Vec<_>>())
        .map(|d| d.join("python3"))
        .chain(
            [
                "/usr/bin/python3",
                "/opt/homebrew/bin/python3",
                "/usr/local/bin/python3",
            ]
            .into_iter()
            .map(PathBuf::from),
        )
        .find(|p| p.is_file())
        .expect("missing python3")
}

#[cfg(unix)]
fn sh_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\"'\"'"))
}

#[cfg(unix)]
fn safe_status_label(value: &Value) -> &'static str {
    match value.as_str() {
        Some("idle") => "idle",
        Some("running") => "running",
        Some("completed") => "completed",
        Some("failed") => "failed",
        Some("cancelled") => "cancelled",
        Some("error") => "error",
        Some("queued") => "queued",
        Some("pending") => "pending",
        Some("waiting") => "waiting",
        Some(_) => "other",
        None => "missing",
    }
}

#[cfg(unix)]
fn snap_summary(snap: &Value, turn_index: usize, expected_account: Option<&str>) -> String {
    let session_status = safe_status_label(&snap["session"]["status"]);
    let turns = snap["turns"].as_array();
    let turns_len = turns.map_or(0, Vec::len);
    let turn = turns.and_then(|items| items.get(turn_index));
    let turn_status = turn.map_or("missing", |item| safe_status_label(&item["status"]));
    let turn_has_error = turn.is_some_and(|item| !item["error"].is_null());
    let items_len = snap["items"].as_array().map_or(0, Vec::len);
    let actual_account = snap["session"]["accountId"].as_str();
    let account_state = match expected_account {
        Some(expected) if actual_account == Some(expected) => "match",
        Some(_) if actual_account.is_some() => "mismatch",
        Some(_) => "missing",
        None if actual_account.is_some() => "present",
        None => "missing",
    };
    format!(
        "session_status={session_status} account={account_state} turns={turns_len} turn[{turn_index}]={turn_status} turn_has_error={turn_has_error} items={items_len}"
    )
}

#[cfg(unix)]
fn assert_turn_result(
    snap: &Value,
    label: &str,
    turn_index: usize,
    expected_status: &str,
    expected_account: Option<&str>,
    expected_text: Option<&str>,
) {
    let summary = snap_summary(snap, turn_index, expected_account);
    assert!(
        snap["turns"][turn_index]["status"].as_str() == Some(expected_status),
        "{label}: unexpected turn status (expected={expected_status}) {summary}"
    );
    if let Some(expected_acct) = expected_account {
        assert!(
            snap["session"]["accountId"].as_str() == Some(expected_acct),
            "{label}: unexpected accountId {summary}"
        );
    }
    if let Some(text) = expected_text {
        let has_text = snap["items"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|r| r["item"]["text"] == text);
        assert!(
            has_text,
            "{label}: missing expected assistant output {summary}"
        );
    }
}

#[cfg(unix)]
fn stderr_summary(stderr_path: &Path) -> String {
    match fs::read(stderr_path) {
        Ok(bytes) => {
            let line_count = bytes.iter().filter(|&&b| b == b'\n').count()
                + usize::from(!bytes.is_empty() && !bytes.ends_with(b"\n"));
            format!("exists=true bytes={} lines={line_count}", bytes.len())
        }
        Err(err) => format!("exists=false read_err={:?}", err.kind()),
    }
}

#[cfg(unix)]
fn logs_dir_summary(logs_dir: &Path, call_index: usize) -> String {
    let Ok(read_dir) = fs::read_dir(logs_dir) else {
        return "exists=false".to_string();
    };
    let mut total = 0usize;
    let mut call_files = 0usize;
    let mut tmp_files = 0usize;
    let mut has_count = false;
    let mut has_seen = false;
    let mut has_target = false;
    let target_name = format!("call-{call_index}.txt");
    for entry in read_dir.flatten() {
        total += 1;
        let name = entry.file_name();
        let name = name.to_string_lossy();
        if name == target_name {
            has_target = true;
        }
        if name == "call-count.txt" {
            has_count = true;
        } else if name == "seen-bearers.txt" {
            has_seen = true;
        } else if name.ends_with(".tmp") {
            tmp_files += 1;
        } else if name.starts_with("call-") && name.ends_with(".txt") {
            call_files += 1;
        }
    }
    format!(
        "exists=true total={total} call_files={call_files} tmp_files={tmp_files} target_present={has_target} count_present={has_count} seen_present={has_seen}"
    )
}

#[cfg(unix)]
fn flag_state(value: Option<&&str>) -> &'static str {
    match value.copied() {
        Some("1") => "1",
        Some("0") => "0",
        Some(_) => "other",
        None => "missing",
    }
}

#[cfg(unix)]
fn assert_call_mcp(raw: &str, acct: &str, servers: &[&str], mcp_tools: &[&str]) {
    let lower = raw.to_ascii_lowercase();
    for bad in [
        "http://",
        "https://",
        "bearer",
        "authorization",
        "headers",
        "mcpservers",
        "{",
        "}",
    ] {
        assert!(!lower.contains(bad), "call log leaked '{bad}'");
    }
    let fields: BTreeMap<&str, &str> = raw
        .lines()
        .map(|line| line.split_once('=').expect("KEY=VALUE line"))
        .collect();
    let expected_keys = [
        "ACCT",
        "STRICT_OK",
        "MCP_OK",
        "SECRET_OK",
        "TOKEN_UNIQUE",
        "MCP_SERVERS",
        "MCP_TOOLS",
    ];
    let unexpected_keys = fields.keys().filter(|k| !expected_keys.contains(k)).count();
    let actual_servers: Vec<&str> = fields
        .get("MCP_SERVERS")
        .copied()
        .unwrap_or("")
        .split(',')
        .filter(|s| !s.is_empty())
        .collect();
    let actual_tools: Vec<&str> = fields
        .get("MCP_TOOLS")
        .copied()
        .unwrap_or("")
        .split(',')
        .filter(|s| !s.is_empty())
        .collect();
    let summary = format!(
        "fields={} unexpected_keys={unexpected_keys} acct_match={} strict_ok={} mcp_ok={} secret_ok={} token_unique={} servers={}/{} tools={}/{}",
        fields.len(),
        fields.get("ACCT") == Some(&acct),
        flag_state(fields.get("STRICT_OK")),
        flag_state(fields.get("MCP_OK")),
        flag_state(fields.get("SECRET_OK")),
        flag_state(fields.get("TOKEN_UNIQUE")),
        actual_servers.len(),
        servers.len(),
        actual_tools.len(),
        mcp_tools.len(),
    );
    assert!(
        fields.get("ACCT") == Some(&acct),
        "unexpected call account: {summary}"
    );
    assert!(
        fields.get("STRICT_OK") == Some(&"1"),
        "strict MCP check failed: {summary}"
    );
    assert!(
        fields.get("MCP_OK") == Some(&"1"),
        "MCP config check failed: {summary}"
    );
    assert!(
        fields.get("SECRET_OK") == Some(&"1"),
        "secret MCP check failed: {summary}"
    );
    assert!(
        fields.get("TOKEN_UNIQUE") == Some(&"1"),
        "secret MCP token uniqueness failed: {summary}"
    );
    assert!(
        actual_servers == servers,
        "unexpected MCP server set: {summary}"
    );
    assert!(
        actual_tools == mcp_tools,
        "unexpected MCP tool set: {summary}"
    );
}

#[cfg(unix)]
fn read_call_log(
    logs_dir: &Path,
    stderr_path: &Path,
    call_index: usize,
    turn_index: usize,
    snap: &Value,
) -> String {
    let path = logs_dir.join(format!("call-{call_index}.txt"));
    let deadline = Instant::now() + Duration::from_secs(3);
    while !path.exists() {
        if Instant::now() >= deadline {
            let logs = logs_dir_summary(logs_dir, call_index);
            let snap_state = snap_summary(snap, turn_index, None);
            let stderr_state = stderr_summary(stderr_path);
            panic!(
                "missing fake-claude call log index={call_index}: logs=({logs}) snap=({snap_state}) stderr=({stderr_state})"
            );
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    fs::read_to_string(&path).expect("read fake-claude call log")
}

#[cfg(unix)]
#[tokio::test]
async fn real_server_isolates_think_primary_and_failover_from_external_qa_mcp_while_coding_keeps_it()
 {
    let root = unique_temp_dir("mcp-isolation-real");
    for sub in [
        "afdesk-home",
        "bin",
        "home/.config",
        "home/.cache",
        "home/.local/share",
        "lock",
        "data",
        "proj",
        "logs",
    ] {
        fs::create_dir_all(root.join(sub)).expect("mkdir");
    }
    let bin_dir = root.join("bin");
    for util in POSIX_UTILITY_ALLOWLIST.split_ascii_whitespace() {
        let src = ["/bin", "/usr/bin"]
            .into_iter()
            .map(|d| Path::new(d).join(util))
            .find(|p| p.is_file())
            .unwrap_or_else(|| panic!("missing POSIX utility '{util}'"));
        symlink(src, bin_dir.join(util)).expect("symlink POSIX utility");
    }

    let token = "think-mcp-isolation-token-0123456789";
    let token_path = root.join("token.txt");
    fs::write(&token_path, format!("{token}\n")).expect("write token");
    fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod token");

    let limit_flag = root.join("limit-t1.flag");
    let count_file = root.join("logs/call-count.txt");
    let count_lock = root.join("logs/call-count.lock");
    let logs_dir = root.join("logs");
    let main_port_file = root.join("main-port.txt");
    let seen_bearers_file = root.join("logs/seen-bearers.txt");
    let summarizer = root.join("summarize-mcp.py");
    let python3 = find_python3();
    let py = format!(
        r#"import hashlib, json, os, re, stat, sys, urllib.parse
port_file, seen_file, args = sys.argv[1], sys.argv[2], sys.argv[3:]
safe = re.compile(r"^[A-Za-z0-9_-]{{1,64}}$")
safe_tool = re.compile(r"^mcp__[A-Za-z0-9_-]{{1,64}}$")
secret_name = {secret_name:?}
strict_count = 0
strict_bad = False
mcp_ok = True
cfgs = []
tools = set()
def add_tools(raw):
    global mcp_ok
    if not raw:
        mcp_ok = False
        return
    for item in (p.strip() for p in raw.split(",")):
        if not item:
            mcp_ok = False
        elif item.startswith("mcp__"):
            if safe_tool.match(item):
                tools.add(item)
            else:
                mcp_ok = False
i = 0
while i < len(args):
    a = args[i]
    if a == "--":
        break
    if a == "--strict-mcp-config":
        strict_count += 1
        i += 1
    elif a.startswith("--strict-mcp-config="):
        strict_bad = True
        i += 1
    elif a == "--mcp-config":
        i += 1
        start = i
        while i < len(args) and not args[i].startswith("-"):
            cfgs.append(args[i])
            i += 1
        if i == start:
            mcp_ok = False
    elif a.startswith("--mcp-config="):
        v = a.split("=", 1)[1]
        if v:
            cfgs.append(v)
        else:
            mcp_ok = False
        i += 1
    elif a in ("--allowedTools", "--allowed-tools"):
        i += 1
        start = i
        while i < len(args) and not args[i].startswith("-"):
            add_tools(args[i])
            i += 1
        if i == start:
            mcp_ok = False
    elif a.startswith("--allowedTools=") or a.startswith("--allowed-tools="):
        add_tools(a.split("=", 1)[1])
        i += 1
    else:
        i += 1
def no_dup(pairs):
    global mcp_ok
    obj = {{}}
    for k, v in pairs:
        if k in obj:
            mcp_ok = False
        obj[k] = v
    return obj
servers = set()
secret_entry = None
for p in cfgs:
    try:
        st = os.lstat(p)
        if not stat.S_ISREG(st.st_mode):
            mcp_ok = False
            continue
        with open(p, "r", encoding="utf-8") as fh:
            doc = json.loads(fh.read(), object_pairs_hook=no_dup)
    except (OSError, ValueError):
        mcp_ok = False
        continue
    ms = doc.get("mcpServers") if isinstance(doc, dict) else None
    if not isinstance(ms, dict):
        mcp_ok = False
        continue
    for k, v in ms.items():
        if not isinstance(k, str) or not safe.match(k) or k in servers:
            mcp_ok = False
            continue
        servers.add(k)
        if k == secret_name:
            secret_entry = v
try:
    with open(port_file, "r", encoding="utf-8") as fh:
        main_port = int(fh.read().strip())
except (OSError, ValueError):
    main_port = None
secret_ok = False
tok = None
if isinstance(secret_entry, dict) and secret_entry.get("type") == "http":
    try:
        u = urllib.parse.urlsplit(secret_entry.get("url", ""))
        port = u.port
    except (AttributeError, ValueError):
        u = None
        port = None
    hdrs = secret_entry.get("headers")
    auth = hdrs.get("Authorization") if isinstance(hdrs, dict) else None
    if (
        u
        and u.scheme == "http"
        and u.hostname == "127.0.0.1"
        and port is not None
        and 1 <= port <= 65535
        and main_port is not None
        and port != main_port
        and u.path == "/mcp"
        and not u.query
        and not u.fragment
        and u.username is None
        and u.password is None
        and isinstance(auth, str)
        and auth.startswith("Bearer ")
    ):
        cand = auth[7:]
        if cand and not any(c.isspace() for c in cand):
            secret_ok = True
            tok = cand
token_unique = False
if tok is not None:
    digest = hashlib.sha256(tok.encode("utf-8")).hexdigest()
    try:
        seen = set()
        if os.path.exists(seen_file):
            with open(seen_file, "r", encoding="utf-8") as fh:
                seen = set(fh.read().splitlines())
        if digest not in seen:
            with open(seen_file, "a", encoding="utf-8") as fh:
                fh.write(digest + "\n")
            token_unique = True
    except OSError:
        token_unique = False
print(f"STRICT_OK={{1 if strict_count == 1 and not strict_bad else 0}}")
print(f"MCP_OK={{1 if mcp_ok else 0}}")
print(f"MCP_SERVERS={{','.join(sorted(servers))}}")
print(f"SECRET_OK={{1 if secret_ok else 0}}")
print(f"TOKEN_UNIQUE={{1 if token_unique else 0}}")
print(f"MCP_TOOLS={{','.join(sorted(tools))}}")
"#,
        secret_name = SECRET_REQUEST_MCP_SERVER_NAME,
    );
    fs::write(&summarizer, py).expect("write summarizer");
    fs::set_permissions(&summarizer, fs::Permissions::from_mode(0o600)).expect("chmod summarizer");
    let fake_claude = bin_dir.join("claude");
    let script = format!(
        "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
         set -eu\n\
         case \"${{1:-}}\" in\n\
           --version|-v)\n\
             printf 'claude 2.0.0-test\\n'\n\
             exit 0\n\
             ;;\n\
           --help|-h)\n\
             printf 'claude test help\\n'\n\
             exit 0\n\
             ;;\n\
           auth)\n\
             printf '{{\"loggedIn\":true,\"authMethod\":\"claude.ai\",\"subscriptionType\":\"max\"}}\\n'\n\
             exit 0\n\
             ;;\n\
         esac\n\
         acct=$(basename \"${{CLAUDE_CONFIG_DIR:-default}}\")\n\
         trap 'rmdir {lock} 2>/dev/null || true' EXIT\n\
         while ! mkdir {lock} 2>/dev/null; do\n\
           sleep 0.01\n\
         done\n\
         n=0\n\
         if [ -f {count} ]; then\n\
           n=$(cat {count})\n\
         fi\n\
         n=$((n + 1))\n\
         printf '%s' \"$n\" > {count}\n\
         {{\n\
           printf 'ACCT=%s\\n' \"$acct\"\n\
           {py_bin} {sum} {port_file} {seen_file} \"$@\"\n\
         }} > {logs}/call-$n.txt.tmp\n\
         mv {logs}/call-$n.txt.tmp {logs}/call-$n.txt\n\
         rmdir {lock} 2>/dev/null || true\n\
         if [ \"$acct\" = \"acc-t1\" ] && [ -f {lim} ]; then\n\
           printf '%s\\n' '{{\"type\":\"result\",\"is_error\":true,\"result\":\"You'\\''ve hit your limit · resets 2099-01-01T00:00:00Z\"}}'\n\
           exit 0\n\
         fi\n\
         printf '{{\"type\":\"system\",\"subtype\":\"init\",\"session_id\":\"s-%s-%s\"}}\\n' \"$acct\" \"$n\"\n\
         printf '{{\"type\":\"result\",\"subtype\":\"success\",\"is_error\":false,\"result\":\"ok-%s-%s\",\"session_id\":\"s-%s-%s\"}}\\n' \"$acct\" \"$n\" \"$acct\" \"$n\"\n",
        lock = sh_quote(&count_lock.to_string_lossy()),
        count = sh_quote(&count_file.to_string_lossy()),
        logs = sh_quote(&logs_dir.to_string_lossy()),
        lim = sh_quote(&limit_flag.to_string_lossy()),
        py_bin = sh_quote(&python3.to_string_lossy()),
        sum = sh_quote(&summarizer.to_string_lossy()),
        port_file = sh_quote(&main_port_file.to_string_lossy()),
        seen_file = sh_quote(&seen_bearers_file.to_string_lossy()),
    );
    fs::write(&fake_claude, script).expect("write fake claude");
    fs::set_permissions(&fake_claude, fs::Permissions::from_mode(0o755))
        .expect("chmod fake claude");

    let migrations_dir = af_desk_db::test_support::migrations_dir();
    let sanitized_env = build_sanitized_server_env(&root, &migrations_dir);
    let stderr_path = root.join("server.stderr");
    let stderr = fs::File::create(&stderr_path).expect("stderr");
    let mut cmd =
        af_desk_server::git_env::command_std_without_git_env(env!("CARGO_BIN_EXE_af-desk-server"));
    cmd.env_clear().envs(&sanitized_env);

    let mut child = cmd
        .args(["--host", "127.0.0.1", "--port", "0"])
        .args(["--token-file", token_path.to_str().expect("token path")])
        .args([
            "--lock-home",
            root.join("lock").to_str().expect("lock path"),
        ])
        .args(["--data-dir", root.join("data").to_str().expect("data path")])
        .args([
            "--migrations-dir",
            migrations_dir.to_str().expect("migrations path"),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::from(stderr))
        .spawn()
        .expect("spawn real af-desk-server");

    let mut reader = BufReader::new(child.stdout.take().expect("stdout"));
    let port = loop {
        let mut line = String::new();
        let n = reader.read_line(&mut line).expect("ready line");
        if n == 0 {
            let stderr_state = stderr_summary(&stderr_path);
            panic!("af-desk-server exited before ready: stderr=({stderr_state})");
        }
        if let Ok(v) = serde_json::from_str::<Value>(line.trim())
            && v["ready"] == true
            && let Some(p) = v["port"].as_u64().and_then(|num| u16::try_from(num).ok())
            && p > 0
        {
            break p;
        }
    };
    std::thread::spawn(move || {
        let _ = std::io::Read::read_to_end(&mut reader, &mut Vec::new());
    });
    let _guard = RealServerGuard {
        child,
        root: root.clone(),
    };
    fs::write(&main_port_file, port.to_string()).expect("write main port");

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
        assert_status(
            st,
            StatusCode::CREATED,
            &format!("create account {acct_id}"),
            &out,
        );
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
    assert_status(st, StatusCode::OK, "patch settings", &failover_cfg);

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
    assert_status(
        st,
        StatusCode::CREATED,
        "create think session",
        &think_created,
    );
    let think_sid = think_created["sessionId"]
        .as_str()
        .expect("think_sid")
        .to_string();

    let secret_tools = [
        format!("mcp__{SECRET_REQUEST_MCP_SERVER_NAME}__{MCP_TOOL_MATERIALIZE_SECRET_REF}"),
        format!("mcp__{SECRET_REQUEST_MCP_SERVER_NAME}__{MCP_TOOL_REQUEST_SECRET}"),
    ];
    let secret_tool_refs: Vec<&str> = secret_tools.iter().map(String::as_str).collect();
    let coding_tools = [
        secret_tools[0].clone(),
        secret_tools[1].clone(),
        format!(
            "mcp__{SESSION_WORK_ITEMS_MCP_SERVER_NAME}__{}",
            MCP_TOOL_WORK_ITEMS_LIST.replace('.', "_")
        ),
        format!(
            "mcp__{SESSION_WORK_ITEMS_MCP_SERVER_NAME}__{}",
            MCP_TOOL_WORK_ITEMS_TRANSITION.replace('.', "_")
        ),
        format!(
            "mcp__{SESSION_WORK_ITEMS_MCP_SERVER_NAME}__{}",
            MCP_TOOL_WORK_ITEMS_UPSERT.replace('.', "_")
        ),
    ];
    let coding_tool_refs: Vec<&str> = coding_tools.iter().map(String::as_str).collect();

    let (st, _) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/sessions/{think_sid}/messages"),
        Some(json!({ "text": "Primary think turn must allow only afdesk_secret MCP." })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let snap_t1 = wait_session_idle_with_turns(port, token, &think_sid, 1).await;
    assert_turn_result(
        &snap_t1,
        "think-turn-1",
        0,
        "completed",
        None,
        Some("ok-acc-t1-1"),
    );
    let call1 = read_call_log(&logs_dir, &stderr_path, 1, 0, &snap_t1);
    assert_call_mcp(
        &call1,
        "acc-t1",
        &[SECRET_REQUEST_MCP_SERVER_NAME],
        &secret_tool_refs,
    );

    fs::write(&limit_flag, "1").expect("set limit flag");
    let (st, _) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/sessions/{think_sid}/messages"),
        Some(json!({ "text": "Limit think turn must not auto-rotate and must allow only afdesk_secret MCP." })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let snap_t2 = wait_session_idle_with_turns(port, token, &think_sid, 2).await;
    assert_turn_result(&snap_t2, "think-turn-2", 1, "failed", Some("acc-t1"), None);
    let call2 = read_call_log(&logs_dir, &stderr_path, 2, 1, &snap_t2);
    assert_call_mcp(
        &call2,
        "acc-t1",
        &[SECRET_REQUEST_MCP_SERVER_NAME],
        &secret_tool_refs,
    );

    let (st, sw_out) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/sessions/{think_sid}/switch-account"),
        Some(json!({ "accountId": "acc-t2" })),
    )
    .await;
    assert_status(st, StatusCode::OK, "switch account", &sw_out);

    let (st, _) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/sessions/{think_sid}/messages"),
        Some(
            json!({ "text": "Manual switched think turn must also allow only afdesk_secret MCP." }),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let snap_t3 = wait_session_idle_with_turns(port, token, &think_sid, 3).await;
    assert_turn_result(
        &snap_t3,
        "think-turn-3",
        2,
        "completed",
        Some("acc-t2"),
        Some("ok-acc-t2-3"),
    );
    let call3 = read_call_log(&logs_dir, &stderr_path, 3, 2, &snap_t3);
    assert_call_mcp(
        &call3,
        "acc-t2",
        &[SECRET_REQUEST_MCP_SERVER_NAME],
        &secret_tool_refs,
    );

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
    assert_status(
        st,
        StatusCode::CREATED,
        "create coding project",
        &proj_created,
    );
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
    assert_status(
        st,
        StatusCode::CREATED,
        "create coding session",
        &code_created,
    );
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
    assert_turn_result(
        &snap_code,
        "coding-turn-1",
        0,
        "completed",
        None,
        Some("ok-acc-c1-4"),
    );
    let call4 = read_call_log(&logs_dir, &stderr_path, 4, 0, &snap_code);
    assert_call_mcp(
        &call4,
        "acc-c1",
        &[
            "afdesk_qa",
            SECRET_REQUEST_MCP_SERVER_NAME,
            SESSION_WORK_ITEMS_MCP_SERVER_NAME,
        ],
        &coding_tool_refs,
    );
    let count_text = fs::read_to_string(&count_file).expect("read call count");
    let count_trimmed = count_text.trim();
    assert!(
        count_trimmed == "4",
        "unexpected fake-claude call count: parsed={:?} bytes={}",
        count_trimmed.parse::<usize>().ok(),
        count_trimmed.len()
    );
}
