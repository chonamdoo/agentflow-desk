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
    let path_env = std::env::var_os("PATH").expect("PATH env");
    std::env::split_paths(&path_env)
        .map(|dir| dir.join("python3"))
        .find(|p| p.is_file())
        .or_else(|| {
            [
                "/usr/bin/python3",
                "/opt/homebrew/bin/python3",
                "/usr/local/bin/python3",
            ]
            .into_iter()
            .map(PathBuf::from)
            .find(|p| p.is_file())
        })
        .expect("missing python3")
}

#[cfg(unix)]
fn sh_single_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\"'\"'"))
}

#[cfg(unix)]
fn parse_call_log(raw: &str) -> BTreeMap<String, String> {
    let mut fields = BTreeMap::new();
    for line in raw.lines() {
        let Some((key, val)) = line.split_once('=') else {
            panic!("malformed call log line");
        };
        assert!(
            fields.insert(key.to_string(), val.to_string()).is_none(),
            "duplicate call log key: {key}"
        );
    }
    fields
}

#[cfg(unix)]
fn assert_no_sensitive_mcp_material(raw: &str) {
    let lower = raw.to_ascii_lowercase();
    for forbidden in [
        "http://",
        "https://",
        "bearer",
        "authorization",
        "headers",
        "mcpservers",
        "mcp_json",
        "token",
        "{",
        "}",
    ] {
        assert!(
            !lower.contains(forbidden),
            "call log leaked forbidden marker '{forbidden}'"
        );
    }
}

#[cfg(unix)]
struct ExpectedCallMcp<'a> {
    acct: &'a str,
    mcp_arg_count: usize,
    servers: &'a [&'a str],
    secret_cfg_ok: bool,
    qa_cfg_ok: bool,
    work_items_cfg_ok: bool,
    mcp_allowed_tools: &'a [&'a str],
    non_mcp_tool_count: usize,
}

#[cfg(unix)]
fn assert_call_mcp_state(raw: &str, expected: &ExpectedCallMcp<'_>) {
    assert_no_sensitive_mcp_material(raw);
    let fields = parse_call_log(raw);
    let get = |k: &str| {
        fields
            .get(k)
            .map(String::as_str)
            .unwrap_or_else(|| panic!("missing call log key {k}: {fields:?}"))
    };
    assert_eq!(get("ACCT_NAME_OK"), "true", "{fields:?}");
    assert_eq!(get("ACCT"), expected.acct, "{fields:?}");
    assert_eq!(get("STRICT_MCP"), "true", "{fields:?}");
    assert_eq!(get("STRICT_MCP_COUNT"), "1", "{fields:?}");
    assert_eq!(
        get("MCP_ARG_COUNT"),
        expected.mcp_arg_count.to_string(),
        "{fields:?}"
    );
    assert_eq!(get("MCP_MISSING_VALUE"), "false", "{fields:?}");
    assert_eq!(get("MCP_READ_OK"), "true", "{fields:?}");
    assert_eq!(get("MCP_PARSE_OK"), "true", "{fields:?}");
    assert_eq!(get("MCP_DUPLICATE_KEY"), "false", "{fields:?}");
    assert_eq!(get("MCP_DUPLICATE_SERVER"), "false", "{fields:?}");
    assert_eq!(get("MCP_UNSAFE_NAME"), "false", "{fields:?}");
    let actual_servers: Vec<&str> = get("MCP_SERVERS")
        .split(',')
        .filter(|s| !s.is_empty())
        .collect();
    assert_eq!(actual_servers, expected.servers, "{fields:?}");
    assert_eq!(
        get("SECRET_CFG_OK"),
        expected.secret_cfg_ok.to_string(),
        "{fields:?}"
    );
    assert_eq!(
        get("QA_CFG_OK"),
        expected.qa_cfg_ok.to_string(),
        "{fields:?}"
    );
    assert_eq!(
        get("WORK_ITEMS_CFG_OK"),
        expected.work_items_cfg_ok.to_string(),
        "{fields:?}"
    );
    assert_eq!(get("MCP_TOOLS_MISSING_VALUE"), "false", "{fields:?}");
    assert_eq!(get("MCP_TOOLS_UNSAFE"), "false", "{fields:?}");
    assert_eq!(get("MCP_TOOLS_DUPLICATE"), "false", "{fields:?}");
    let actual_mcp_tools: Vec<&str> = get("MCP_ALLOWED_TOOLS")
        .split(',')
        .filter(|s| !s.is_empty())
        .collect();
    assert_eq!(actual_mcp_tools, expected.mcp_allowed_tools, "{fields:?}");
    assert_eq!(
        get("NON_MCP_TOOL_COUNT"),
        expected.non_mcp_tool_count.to_string(),
        "{fields:?}"
    );
    assert_eq!(get("NON_MCP_UNEXPECTED"), "false", "{fields:?}");
}

#[cfg(unix)]
fn read_call_log(logs_dir: &Path, stderr_path: &Path, call_index: usize, snap: &Value) -> String {
    let path = logs_dir.join(format!("call-{call_index}.txt"));
    let deadline = Instant::now() + Duration::from_secs(3);
    while !path.exists() {
        if Instant::now() >= deadline {
            let mut entries: Vec<String> = fs::read_dir(logs_dir)
                .ok()
                .into_iter()
                .flatten()
                .flatten()
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect();
            entries.sort();
            let stderr_text = fs::read_to_string(stderr_path).unwrap_or_default();
            panic!(
                "missing fake-claude call log {}: logs_dir={entries:?}\nsnap={snap}\nserver.stderr:\n{stderr_text}",
                path.display()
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
    let fake_claude = bin_dir.join("claude");
    let helper_script = root.join("fake-claude.py");
    let python3_bin = find_python3();
    let py_source = format!(
        r#"import json
import os
import re
import stat
import sys
import time
import urllib.parse

LOCK = {lock:?}
COUNT = {count:?}
LOGS = {logs:?}
LIMIT_FLAG = {lim:?}
DATA_DIR = {data_dir:?}
SECRET_SERVER = {secret_srv:?}
WORK_ITEMS_SERVER = {work_items_srv:?}
QA_SERVER = "afdesk_qa"
SAFE_NAME_RE = re.compile(r"^[A-Za-z0-9_-]{{1,64}}$")
SAFE_MCP_TOOL_RE = re.compile(r"^mcp__[A-Za-z0-9_-]{{1,64}}$")
ATT_ROOT = os.path.join(os.path.realpath(DATA_DIR), "chat-attachments")

def bstr(val):
    return "true" if val else "false"

def load_json_no_dup(text):
    dup = [False]
    def hook(pairs):
        obj = {{}}
        for k, v in pairs:
            if k in obj:
                dup[0] = True
            obj[k] = v
        return obj
    data = json.loads(text, object_pairs_hook=hook)
    return data, dup[0]

def is_valid_loopback_http_bearer_entry(entry):
    if not isinstance(entry, dict):
        return False
    if set(entry.keys()) != {{"type", "url", "headers"}}:
        return False
    if entry.get("type") != "http":
        return False
    raw_url = entry.get("url")
    if not isinstance(raw_url, str):
        return False
    try:
        parsed = urllib.parse.urlsplit(raw_url)
        port = parsed.port
    except ValueError:
        return False
    if (
        parsed.scheme != "http"
        or parsed.hostname != "127.0.0.1"
        or port is None
        or port < 1
        or port > 65535
        or parsed.path != "/mcp"
        or parsed.query
        or parsed.fragment
        or parsed.username is not None
        or parsed.password is not None
    ):
        return False
    headers = entry.get("headers")
    if not isinstance(headers, dict) or set(headers.keys()) != {{"Authorization"}}:
        return False
    auth = headers.get("Authorization")
    if not isinstance(auth, str) or not auth.startswith("Bearer "):
        return False
    tok = auth[7:]
    if not tok or any(ch.isspace() for ch in tok):
        return False
    return True

def is_valid_qa_entry(entry):
    if not isinstance(entry, dict):
        return False
    if set(entry.keys()) != {{"type", "command", "args"}}:
        return False
    if entry.get("type") != "stdio":
        return False
    cmd = entry.get("command")
    if not isinstance(cmd, str) or not cmd:
        return False
    return entry.get("args") == ["qa-mcp"]

def maybe_consume_stdin(args):
    mode = None
    if len(args) >= 2 and "exec" in args and args[-1] == "-":
        mode = "exec"
    elif args and args[0] == "-p":
        second_is_flag = len(args) == 1 or args[1].startswith("--")
        if second_is_flag and "--" not in args and "--input-format" not in args:
            mode = "p"
    if mode is None:
        return args
    data = sys.stdin.read()
    if not data:
        sys.stderr.write("fake cli: empty input\n")
        sys.exit(97)
    if mode == "p":
        return ["-p", data] + args[1:]
    return args[:-1] + [data]

def is_allowed_session_attachment_read_rule(item):
    if not (item.startswith("Read(//") and item.endswith("/**)")):
        return False
    inner = item[6:-4]
    if not inner.startswith("/") or ".." in inner.split("/"):
        return False
    real_inner = os.path.realpath(inner)
    if real_inner != inner:
        return False
    if not real_inner.startswith(ATT_ROOT + os.sep):
        return False
    rel = os.path.relpath(real_inner, ATT_ROOT)
    parts = rel.split(os.sep)
    return len(parts) == 2 and all(SAFE_NAME_RE.match(p) for p in parts)

def record_tools(raw_val, mcp_tools, tools_unsafe, tools_duplicate, tools_missing, non_mcp_unexpected):
    if not raw_val:
        tools_missing[0] = True
        return 0
    non_mcp = 0
    parts = raw_val.split(",")
    for raw_part in parts:
        item = raw_part.strip()
        if not item:
            tools_missing[0] = True
            continue
        if item.startswith("mcp__"):
            if not SAFE_MCP_TOOL_RE.match(item):
                tools_unsafe[0] = True
            elif item in mcp_tools:
                tools_duplicate[0] = True
            else:
                mcp_tools.add(item)
        else:
            non_mcp += 1
            if not is_allowed_session_attachment_read_rule(item):
                non_mcp_unexpected[0] = True
    return non_mcp

args = maybe_consume_stdin(list(sys.argv[1:]))
if args and args[0] in ("--version", "-v"):
    sys.stdout.write("claude 2.0.0-test\n")
    sys.exit(0)
if args and args[0] in ("--help", "-h"):
    sys.stdout.write("claude test help\n")
    sys.exit(0)
if args and args[0] == "auth":
    sys.stdout.write('{{"loggedIn":true,"authMethod":"claude.ai","subscriptionType":"max"}}\n')
    sys.exit(0)

raw_acct = os.path.basename(os.environ.get("CLAUDE_CONFIG_DIR", "").rstrip("/") or "default")
acct_name_ok = bool(SAFE_NAME_RE.match(raw_acct))
acct = raw_acct if acct_name_ok else "UNSAFE"

strict_mcp_count = 0
mcp_arg_count = 0
mcp_missing_value = False
mcp_configs = []
mcp_tools = set()
tools_missing = [False]
tools_unsafe = [False]
tools_duplicate = [False]
non_mcp_unexpected = [False]
non_mcp_tool_count = 0

i = 0
while i < len(args):
    arg = args[i]
    if arg == "--":
        break
    if arg == "--strict-mcp-config":
        strict_mcp_count += 1
        i += 1
        continue
    if arg.startswith("--strict-mcp-config="):
        strict_mcp_count = -1
        i += 1
        continue
    if arg == "--mcp-config":
        mcp_arg_count += 1
        if i + 1 >= len(args) or args[i + 1].startswith("-"):
            mcp_missing_value = True
            i += 1
            continue
        mcp_configs.append(args[i + 1])
        i += 2
        continue
    if arg.startswith("--mcp-config="):
        mcp_arg_count += 1
        val = arg.split("=", 1)[1]
        if not val:
            mcp_missing_value = True
        else:
            mcp_configs.append(val)
        i += 1
        continue
    if arg in ("--allowedTools", "--allowed-tools"):
        if i + 1 >= len(args) or args[i + 1].startswith("-"):
            tools_missing[0] = True
            i += 1
            continue
        non_mcp_tool_count += record_tools(
            args[i + 1], mcp_tools, tools_unsafe, tools_duplicate, tools_missing, non_mcp_unexpected
        )
        i += 2
        continue
    if arg.startswith("--allowedTools=") or arg.startswith("--allowed-tools="):
        non_mcp_tool_count += record_tools(
            arg.split("=", 1)[1], mcp_tools, tools_unsafe, tools_duplicate, tools_missing, non_mcp_unexpected
        )
        i += 1
        continue
    i += 1

mcp_read_ok = not mcp_missing_value
mcp_parse_ok = True
mcp_duplicate_key = False
mcp_duplicate_server = False
mcp_unsafe_name = False
server_names = set()
secret_cfg_ok = False
qa_cfg_ok = False
work_items_cfg_ok = False

for cfg_path in mcp_configs:
    try:
        st = os.lstat(cfg_path)
    except OSError:
        mcp_read_ok = False
        continue
    if not stat.S_ISREG(st.st_mode):
        mcp_read_ok = False
        continue
    try:
        with open(cfg_path, "r", encoding="utf-8") as fh:
            raw_text = fh.read()
    except (OSError, UnicodeDecodeError):
        mcp_read_ok = False
        continue
    try:
        doc, has_dup = load_json_no_dup(raw_text)
    except ValueError:
        mcp_parse_ok = False
        continue
    if has_dup:
        mcp_duplicate_key = True
    if not isinstance(doc, dict) or set(doc.keys()) != {{"mcpServers"}}:
        mcp_parse_ok = False
        continue
    servers_obj = doc["mcpServers"]
    if not isinstance(servers_obj, dict):
        mcp_parse_ok = False
        continue
    for srv_name, srv_entry in servers_obj.items():
        if not isinstance(srv_name, str) or not SAFE_NAME_RE.match(srv_name):
            mcp_unsafe_name = True
            continue
        if srv_name in server_names:
            mcp_duplicate_server = True
            continue
        server_names.add(srv_name)
        if srv_name == SECRET_SERVER:
            secret_cfg_ok = is_valid_loopback_http_bearer_entry(srv_entry)
        elif srv_name == WORK_ITEMS_SERVER:
            work_items_cfg_ok = is_valid_loopback_http_bearer_entry(srv_entry)
        elif srv_name == QA_SERVER:
            qa_cfg_ok = is_valid_qa_entry(srv_entry)

while True:
    try:
        os.mkdir(LOCK)
        break
    except FileExistsError:
        time.sleep(0.01)

try:
    n = 0
    if os.path.isfile(COUNT):
        with open(COUNT, "r", encoding="utf-8") as fh:
            content = fh.read().strip()
            if content:
                n = int(content)
    n += 1
    with open(COUNT, "w", encoding="utf-8") as fh:
        fh.write(str(n))
    lines = [
        f"ACCT_NAME_OK={{bstr(acct_name_ok)}}",
        f"ACCT={{acct}}",
        f"STRICT_MCP={{bstr(strict_mcp_count == 1)}}",
        f"STRICT_MCP_COUNT={{strict_mcp_count}}",
        f"MCP_ARG_COUNT={{mcp_arg_count}}",
        f"MCP_MISSING_VALUE={{bstr(mcp_missing_value)}}",
        f"MCP_READ_OK={{bstr(mcp_read_ok)}}",
        f"MCP_PARSE_OK={{bstr(mcp_parse_ok)}}",
        f"MCP_DUPLICATE_KEY={{bstr(mcp_duplicate_key)}}",
        f"MCP_DUPLICATE_SERVER={{bstr(mcp_duplicate_server)}}",
        f"MCP_UNSAFE_NAME={{bstr(mcp_unsafe_name)}}",
        f"MCP_SERVERS={{','.join(sorted(server_names))}}",
        f"SECRET_CFG_OK={{bstr(secret_cfg_ok)}}",
        f"QA_CFG_OK={{bstr(qa_cfg_ok)}}",
        f"WORK_ITEMS_CFG_OK={{bstr(work_items_cfg_ok)}}",
        f"MCP_TOOLS_MISSING_VALUE={{bstr(tools_missing[0])}}",
        f"MCP_TOOLS_UNSAFE={{bstr(tools_unsafe[0])}}",
        f"MCP_TOOLS_DUPLICATE={{bstr(tools_duplicate[0])}}",
        f"MCP_ALLOWED_TOOLS={{','.join(sorted(mcp_tools))}}",
        f"NON_MCP_TOOL_COUNT={{non_mcp_tool_count}}",
        f"NON_MCP_UNEXPECTED={{bstr(non_mcp_unexpected[0])}}",
    ]
    tmp_path = os.path.join(LOGS, f"call-{{n}}.txt.tmp")
    out_path = os.path.join(LOGS, f"call-{{n}}.txt")
    with open(tmp_path, "w", encoding="utf-8") as fh:
        fh.write("\n".join(lines) + "\n")
    os.replace(tmp_path, out_path)
finally:
    try:
        os.rmdir(LOCK)
    except FileNotFoundError:
        pass

if acct == "acc-t1" and os.path.isfile(LIMIT_FLAG):
    sys.stdout.write('{{"type":"result","is_error":true,"result":"You\x27ve hit your limit · resets 2099-01-01T00:00:00Z"}}\n')
    sys.exit(0)

sys.stdout.write(json.dumps({{"type": "system", "subtype": "init", "session_id": f"s-{{acct}}-{{n}}"}}) + "\n")
sys.stdout.write(json.dumps({{"type": "result", "subtype": "success", "is_error": False, "result": f"ok-{{acct}}-{{n}}", "session_id": f"s-{{acct}}-{{n}}"}}) + "\n")
"#,
        lock = count_lock.to_string_lossy(),
        count = count_file.to_string_lossy(),
        logs = logs_dir.to_string_lossy(),
        lim = limit_flag.to_string_lossy(),
        data_dir = root.join("data").to_string_lossy(),
        secret_srv = SECRET_REQUEST_MCP_SERVER_NAME,
        work_items_srv = SESSION_WORK_ITEMS_MCP_SERVER_NAME,
    );
    fs::write(&helper_script, py_source).expect("write fake claude helper");
    fs::set_permissions(&helper_script, fs::Permissions::from_mode(0o600))
        .expect("chmod fake claude helper");
    let script = format!(
        "#!/bin/sh\nset -eu\nexec {} {} \"$@\"\n",
        sh_single_quote(&python3_bin.to_string_lossy()),
        sh_single_quote(&helper_script.to_string_lossy()),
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
            let err_log = fs::read_to_string(&stderr_path).unwrap_or_default();
            panic!("af-desk-server exited before ready:\n{err_log}");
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

    let secret_allowed_tools = [
        format!("mcp__{SECRET_REQUEST_MCP_SERVER_NAME}__{MCP_TOOL_MATERIALIZE_SECRET_REF}"),
        format!("mcp__{SECRET_REQUEST_MCP_SERVER_NAME}__{MCP_TOOL_REQUEST_SECRET}"),
    ];
    let secret_allowed_tool_refs: Vec<&str> =
        secret_allowed_tools.iter().map(String::as_str).collect();
    let coding_allowed_tools = [
        format!("mcp__{SECRET_REQUEST_MCP_SERVER_NAME}__{MCP_TOOL_MATERIALIZE_SECRET_REF}"),
        format!("mcp__{SECRET_REQUEST_MCP_SERVER_NAME}__{MCP_TOOL_REQUEST_SECRET}"),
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
    let coding_allowed_tool_refs: Vec<&str> =
        coding_allowed_tools.iter().map(String::as_str).collect();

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
    assert_eq!(snap_t1["turns"][0]["status"], "completed", "{snap_t1}");
    assert!(
        snap_t1["items"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|r| r["item"]["text"] == "ok-acc-t1-1"),
        "{snap_t1}"
    );
    let call1 = read_call_log(&logs_dir, &stderr_path, 1, &snap_t1);
    assert_call_mcp_state(
        &call1,
        &ExpectedCallMcp {
            acct: "acc-t1",
            mcp_arg_count: 1,
            servers: &[SECRET_REQUEST_MCP_SERVER_NAME],
            secret_cfg_ok: true,
            qa_cfg_ok: false,
            work_items_cfg_ok: false,
            mcp_allowed_tools: &secret_allowed_tool_refs,
            non_mcp_tool_count: 1,
        },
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
    assert_eq!(snap_t2["turns"][1]["status"], "failed", "{snap_t2}");
    assert_eq!(snap_t2["session"]["accountId"], "acc-t1", "{snap_t2}");
    let call2 = read_call_log(&logs_dir, &stderr_path, 2, &snap_t2);
    assert_call_mcp_state(
        &call2,
        &ExpectedCallMcp {
            acct: "acc-t1",
            mcp_arg_count: 1,
            servers: &[SECRET_REQUEST_MCP_SERVER_NAME],
            secret_cfg_ok: true,
            qa_cfg_ok: false,
            work_items_cfg_ok: false,
            mcp_allowed_tools: &secret_allowed_tool_refs,
            non_mcp_tool_count: 1,
        },
    );

    let (st, sw_out) = http_req(
        port,
        token,
        Method::POST,
        &format!("/api/sessions/{think_sid}/switch-account"),
        Some(json!({ "accountId": "acc-t2" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "switch={sw_out}");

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
    assert_eq!(snap_t3["turns"][2]["status"], "completed", "{snap_t3}");
    assert_eq!(snap_t3["session"]["accountId"], "acc-t2", "{snap_t3}");
    assert!(
        snap_t3["items"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|r| r["item"]["text"] == "ok-acc-t2-3"),
        "{snap_t3}"
    );
    let call3 = read_call_log(&logs_dir, &stderr_path, 3, &snap_t3);
    assert_call_mcp_state(
        &call3,
        &ExpectedCallMcp {
            acct: "acc-t2",
            mcp_arg_count: 1,
            servers: &[SECRET_REQUEST_MCP_SERVER_NAME],
            secret_cfg_ok: true,
            qa_cfg_ok: false,
            work_items_cfg_ok: false,
            mcp_allowed_tools: &secret_allowed_tool_refs,
            non_mcp_tool_count: 1,
        },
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
    assert!(
        snap_code["items"]
            .as_array()
            .into_iter()
            .flatten()
            .any(|r| r["item"]["text"] == "ok-acc-c1-4"),
        "{snap_code}"
    );
    let call4 = read_call_log(&logs_dir, &stderr_path, 4, &snap_code);
    assert_call_mcp_state(
        &call4,
        &ExpectedCallMcp {
            acct: "acc-c1",
            mcp_arg_count: 3,
            servers: &[
                "afdesk_qa",
                SECRET_REQUEST_MCP_SERVER_NAME,
                SESSION_WORK_ITEMS_MCP_SERVER_NAME,
            ],
            secret_cfg_ok: true,
            qa_cfg_ok: true,
            work_items_cfg_ok: true,
            mcp_allowed_tools: &coding_allowed_tool_refs,
            non_mcp_tool_count: 1,
        },
    );
    assert_eq!(
        fs::read_to_string(&count_file)
            .expect("read call count")
            .trim(),
        "4"
    );
}
