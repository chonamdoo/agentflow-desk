use std::collections::BTreeMap;
use std::fmt::Display;
use std::fs::{self, OpenOptions};
use std::io::{BufRead, ErrorKind, Read, Stdout, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use url::Host;

use crate::sandbox::validate_loopback_url;

pub const SUPPORTED_PROVIDERS: [&str; 4] = ["claude", "codex", "agy", "cursor"];
pub const SESSION_PROVIDERS: [&str; 3] = ["claude", "codex", "agy"];
const DANGEROUS_FLAG_PREFIX: &str = "--dangerously-";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FakeAction {
    #[default]
    Ok,
    #[serde(rename = "fail_exit_17")]
    FailExit17,
    #[serde(rename = "fail_429_rate_limit")]
    Fail429RateLimit,
    WriteWorkspaceFile,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct FakeProviderSpec {
    pub mode: FakeAction,
    pub response_text: Option<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct FakeMcpCall {
    pub server: Option<String>,
    pub tool: String,
    pub arguments: Value,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
pub struct FakeScriptRule {
    pub provider: Option<String>,
    pub seq: Option<u64>,
    pub prompt_contains: Option<String>,
    pub account_contains: Option<String>,
    pub action: FakeAction,
    pub response_text: Option<String>,
    pub file_path: Option<String>,
    pub file_content: Option<String>,
    pub delay_ms: Option<u64>,
    pub fetch_urls: Vec<String>,
    pub mcp_calls: Vec<FakeMcpCall>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FakeCliStateConfig {
    pub sandbox_root: String,
    pub providers: BTreeMap<String, FakeProviderSpec>,
    pub audit_env: bool,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InvocationRecord {
    pub seq: u64,
    pub ts_ms: u64,
    pub provider: String,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub account_env_key: Option<String>,
    pub instructions_text: Option<String>,
    pub prompt_text: String,
    pub resume_token: Option<String>,
    pub sandbox_flags: Vec<String>,
    #[serde(default)]
    pub bypass_flags: Vec<String>,
    pub readable_dirs: Vec<String>,
    pub mcp_targets: Vec<String>,
    pub cwd: Option<String>,
    pub mcp_calls: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AfInvocationRecord {
    pub seq: u64,
    pub ts_ms: u64,
    pub command: String,
    pub composition: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub effort: Option<String>,
    pub argv: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GhInvocationRecord {
    pub seq: u64,
    pub ts_ms: u64,
    pub command: String,
    pub argv: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FakeAfBoardState {
    pub mode: String,
    pub run_seq: u64,
    pub active_run: Option<String>,
    pub origin: Option<String>,
    pub request_id: Option<String>,
    pub done_sha: Option<String>,
    #[serde(default)]
    pub cost_unknown: bool,
    #[serde(default)]
    pub cost_usd: Option<f64>,
}

struct CliCtx<'a> {
    dir: &'a Path,
    cfg: &'a FakeCliStateConfig,
    rules: &'a [FakeScriptRule],
}

fn s(e: impl Display) -> String {
    e.to_string()
}

fn fval(args: &[String], flag: &str) -> Option<String> {
    args.windows(2).find(|w| w[0] == flag).map(|w| w[1].clone())
}

fn fvals(args: &[String], flag: &str) -> Vec<String> {
    let it = args.windows(2).filter(|w| w[0] == flag);
    it.map(|w| w[1].clone()).collect()
}

const CLAUDE_VALUE_FLAGS: &[&str] = &[
    "--output-format",
    "--input-format",
    "--settings",
    "--setting-sources",
    "--append-system-prompt",
    "--system-prompt",
    "--resume",
    "--model",
    "--effort",
    "--tools",
    "--permission-mode",
    "--allowedTools",
    "--disallowedTools",
    "--permission-prompt-tool",
    "--add-dir",
    "--mcp-config",
    "--max-turns",
];

const CURSOR_VALUE_FLAGS: &[&str] = &["--output-format", "--resume", "--model", "--mode"];

const CODEX_VALUE_FLAGS: &[&str] = &[
    "-c",
    "--config",
    "-m",
    "--model",
    "-i",
    "--image",
    "--sandbox",
    "-s",
    "--enable",
    "--disable",
    "--add-dir",
    "-a",
    "--ask-for-approval",
    "-C",
    "--cd",
    "-p",
    "--profile",
    "-o",
    "--output-last-message",
    "--output-schema",
];

fn collect_dangerous_flags(args: &[String], value_flags: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "--" {
            break;
        }
        if value_flags.contains(&arg) {
            i += 2;
            continue;
        }
        if arg.starts_with(DANGEROUS_FLAG_PREFIX) {
            out.push(args[i].clone());
        }
        i += 1;
    }
    out
}

fn is_print_turn_invocation(args: &[String], value_flags: &[&str]) -> bool {
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "--" {
            break;
        }
        if arg == "-p" || arg == "--print" || arg.starts_with("--print=") {
            return true;
        }
        if value_flags.contains(&arg) {
            i += 2;
            continue;
        }
        i += 1;
    }
    false
}

fn extract_print_prompt(args: &[String], value_flags: &[&str]) -> String {
    let mut parts = Vec::new();
    let mut i = 0;
    let mut after_double_dash = false;
    while i < args.len() {
        let arg = args[i].as_str();
        if after_double_dash {
            parts.push(arg);
            i += 1;
            continue;
        }
        if arg == "--" {
            after_double_dash = true;
            i += 1;
            continue;
        }
        if arg == "-p" || arg == "--print" {
            i += 1;
            continue;
        }
        if let Some(val) = arg.strip_prefix("--print=") {
            if !val.is_empty() {
                parts.push(val);
            }
            i += 1;
            continue;
        }
        if value_flags.contains(&arg) {
            i += 2;
            continue;
        }
        if arg.starts_with('-') {
            i += 1;
            continue;
        }
        parts.push(arg);
        i += 1;
    }
    parts.join(" ")
}

const EMPTY_INPUT: &str = "fake cli: empty input";

fn piped_text<R: Read>(stdin: R) -> Result<String, String> {
    let text = std::io::read_to_string(stdin).map_err(s)?;
    if text.is_empty() {
        return Err(EMPTY_INPUT.into());
    }
    Ok(text)
}

fn codex_prompt_text<R: Read>(args: &[String], stdin: R) -> Result<String, String> {
    match args.last() {
        Some(last) if last == "-" => piped_text(stdin),
        last => Ok(last.cloned().unwrap_or_default()),
    }
}

fn claude_prompt_text<R: BufRead>(args: &[String], mut stdin: R) -> Result<String, String> {
    let argv_prompt = extract_print_prompt(args, CLAUDE_VALUE_FLAGS);
    if fval(args, "--input-format").as_deref() != Some("stream-json") {
        if !argv_prompt.is_empty() || args.iter().any(|a| a == "--version" || a == "--help") {
            return Ok(argv_prompt);
        }
        return piped_text(stdin);
    }
    let mut line = String::new();
    stdin.read_line(&mut line).map_err(s)?;
    let frame = serde_json::from_str::<Value>(line.trim()).unwrap_or_default();
    let stdin_prompt = if frame["type"] == "user" {
        frame["message"]["content"].as_str().unwrap_or_default()
    } else {
        ""
    };
    Ok([argv_prompt.as_str(), stdin_prompt]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join("\n"))
}

fn is_claude_turn_invocation(args: &[String]) -> bool {
    is_print_turn_invocation(args, CLAUDE_VALUE_FLAGS)
}

fn is_cursor_turn_invocation(args: &[String]) -> bool {
    is_print_turn_invocation(args, CURSOR_VALUE_FLAGS)
}

fn is_codex_turn_invocation(args: &[String]) -> bool {
    let mut i = 0;
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "--" {
            break;
        }
        if CODEX_VALUE_FLAGS.contains(&arg) {
            i += 2;
            continue;
        }
        if arg.starts_with('-') {
            i += 1;
            continue;
        }
        return arg == "exec";
    }
    false
}

pub fn read_invocations_jsonl(path: &Path) -> Result<Vec<InvocationRecord>, String> {
    if !path.is_file() {
        return Ok(Vec::new());
    }
    read_invocations_strict(path)
}

pub fn read_invocations_strict(path: &Path) -> Result<Vec<InvocationRecord>, String> {
    let meta = fs::symlink_metadata(path)
        .map_err(|e| format!("invocations file '{}' unreadable: {e}", path.display()))?;
    if !meta.file_type().is_file() {
        return Err(format!(
            "invocations path '{}' is not a regular file",
            path.display()
        ));
    }
    let raw = fs::read_to_string(path).map_err(s)?;
    raw.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).map_err(s))
        .collect()
}

pub fn read_af_invocations_jsonl(path: &Path) -> Result<Vec<AfInvocationRecord>, String> {
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let raw = fs::read_to_string(path).map_err(s)?;
    raw.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).map_err(s))
        .collect()
}

pub fn read_gh_invocations_jsonl(path: &Path) -> Result<Vec<GhInvocationRecord>, String> {
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let raw = fs::read_to_string(path).map_err(s)?;
    raw.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).map_err(s))
        .collect()
}

fn load_fake_script_rules(path: &Path) -> Result<Vec<FakeScriptRule>, String> {
    match fs::read(path) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(s),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(Vec::new()),
        Err(err) => Err(s(err)),
    }
}

pub fn write_workspace_file_confined(
    sandbox_root: &Path,
    cwd: &Path,
    rel_path: &str,
    content: &str,
) -> Result<PathBuf, String> {
    if rel_path.is_empty() {
        return Err("empty filePath".into());
    }
    let raw = Path::new(rel_path);
    if raw.is_absolute() {
        return Err(format!("absolute filePath rejected: {rel_path}"));
    }
    let mut comps = raw.components().peekable();
    if comps.peek().is_none() || !comps.all(|c| matches!(c, Component::Normal(_))) {
        return Err(format!("non-normal filePath rejected: {rel_path}"));
    }
    let canon_root = fs::canonicalize(sandbox_root).map_err(s)?;
    let canon_cwd = fs::canonicalize(cwd).map_err(s)?;
    if !canon_cwd.starts_with(&canon_root) {
        return Err("cwd escapes sandbox_root".into());
    }
    let mut cur = canon_cwd.clone();
    for comp in raw.components() {
        cur.push(comp.as_os_str());
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(format!("symlink escape blocked: {rel_path}"));
                }
                if !fs::canonicalize(&cur).map_err(s)?.starts_with(&canon_cwd) {
                    return Err(format!("path escapes workspace: {rel_path}"));
                }
            }
            Err(err) if err.kind() == ErrorKind::NotFound => break,
            Err(err) => return Err(s(err)),
        }
    }
    let target = canon_cwd.join(raw);
    if let Some(par) = target.parent()
        && par != canon_cwd
    {
        fs::create_dir_all(par).map_err(s)?;
        if !fs::canonicalize(par).map_err(s)?.starts_with(&canon_cwd) {
            return Err(format!("parent escapes workspace: {rel_path}"));
        }
    }
    if let Ok(meta) = fs::symlink_metadata(&target)
        && meta.file_type().is_symlink()
    {
        return Err(format!("symlink target blocked: {rel_path}"));
    }
    fs::write(&target, content).map_err(s)?;
    Ok(target)
}

pub fn run_fake_cli_main(args: &[String]) -> i32 {
    let run = || -> Result<i32, String> {
        let sep = args.iter().position(|a| a == "--").unwrap_or(args.len());
        let (head, cli) = (&args[..sep], args.get(sep + 1..).unwrap_or(&[]));
        let provider = fval(head, "--provider").ok_or("missing --provider")?;
        if !SUPPORTED_PROVIDERS.contains(&provider.as_str()) {
            return Err(format!("unsupported provider: {provider}"));
        }
        let dir = PathBuf::from(fval(head, "--state-dir").ok_or("missing --state-dir")?);
        let raw = fs::read(dir.join("state.json")).map_err(s)?;
        let cfg: FakeCliStateConfig = serde_json::from_slice(&raw).map_err(s)?;
        let rules = load_fake_script_rules(&dir.join("fake-script.json"))?;
        if cfg.audit_env {
            dump_env_audit(&dir, &provider)?;
        }
        let ctx = CliCtx {
            dir: &dir,
            cfg: &cfg,
            rules: &rules,
        };
        match provider.as_str() {
            "claude" => run_claude(&ctx, cli),
            "codex" => run_codex(&ctx, cli),
            "agy" => run_agy(&ctx, cli),
            "cursor" => run_cursor(&ctx, cli),
            other => Err(format!("unsupported provider: {other}")),
        }
    };
    run().unwrap_or_else(|e| {
        eprintln!("fake-cli error: {e}");
        if e == EMPTY_INPUT { 97 } else { 1 }
    })
}

fn dump_env_audit(dir: &Path, provider: &str) -> Result<(), String> {
    let mut names: Vec<String> = std::env::vars().map(|(k, _)| k).collect();
    names.sort();
    let np = dir.join(format!("env-names-{provider}.log"));
    fs::write(np, format!("{}\n", names.join("\n"))).map_err(s)?;
    let keys = "HOME PATH AFDESK_DATA_DIR HTTP_PROXY HTTPS_PROXY ALL_PROXY CLAUDE_CONFIG_DIR CODEX_HOME AGY_HOME CURSOR_CONFIG_DIR";
    let mut paths = Vec::new();
    for k in keys.split_ascii_whitespace() {
        if let Ok(v) = std::env::var(k) {
            paths.push(format!("{k}={v}"));
        }
    }
    let pp = dir.join(format!("sandbox-paths-{provider}.log"));
    fs::write(pp, format!("{}\n", paths.join("\n"))).map_err(s)
}

fn rel_acct(provider: &str, sandbox_root: &str) -> Option<String> {
    let key = match provider {
        "claude" => "CLAUDE_CONFIG_DIR",
        "codex" => "CODEX_HOME",
        "agy" => "AGY_HOME",
        "cursor" => "CURSOR_CONFIG_DIR",
        _ => return None,
    };
    let val = std::env::var(key).ok()?;
    let t = val.trim();
    if t.is_empty() {
        return None;
    }
    Some(match Path::new(t).strip_prefix(sandbox_root) {
        Ok(rel) => rel.to_string_lossy().replace('\\', "/"),
        Err(_) => "<outside-sandbox>".into(),
    })
}

fn record_cwd(sandbox_root: &str) -> Option<String> {
    let cwd = std::env::current_dir().ok()?;
    let canon_cwd = fs::canonicalize(&cwd).unwrap_or(cwd);
    let canon_root = fs::canonicalize(sandbox_root).unwrap_or_else(|_| PathBuf::from(sandbox_root));
    Some(match canon_cwd.strip_prefix(&canon_root) {
        Ok(rel) => rel.to_string_lossy().replace('\\', "/"),
        Err(_) => canon_cwd.to_string_lossy().into_owned(),
    })
}

fn decode_chunked(mut raw: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    loop {
        let Some(pos) = raw.windows(2).position(|w| w == b"\r\n") else {
            return Err("invalid chunked header".into());
        };
        let sz_str = std::str::from_utf8(&raw[..pos]).map_err(s)?;
        let hex = sz_str.split(';').next().unwrap_or("").trim();
        let len = usize::from_str_radix(hex, 16).map_err(s)?;
        raw = &raw[pos + 2..];
        if len == 0 {
            break;
        }
        if raw.len() < len + 2 {
            return Err("truncated chunk".into());
        }
        out.extend_from_slice(&raw[..len]);
        raw = &raw[len + 2..];
    }
    Ok(out)
}

fn sync_loopback_http(
    method: &str,
    raw_url: &str,
    headers: &[(&str, String)],
    body: &[u8],
) -> Result<(u16, String), String> {
    let u = validate_loopback_url(raw_url).map_err(|e| format!("{raw_url}: {e:?}"))?;
    let host = u.host_str().unwrap_or("127.0.0.1");
    let port = u.port_or_known_default().unwrap_or(80);
    let mut sock = match u.host() {
        Some(Host::Ipv4(ip)) => TcpStream::connect(SocketAddr::from((ip, port))).map_err(s)?,
        Some(Host::Ipv6(ip)) => TcpStream::connect(SocketAddr::from((ip, port))).map_err(s)?,
        Some(Host::Domain(_)) => TcpStream::connect(("localhost", port)).map_err(s)?,
        None => return Err(format!("missing host: {raw_url}")),
    };
    sock.set_read_timeout(Some(Duration::from_secs(5)))
        .map_err(s)?;
    sock.set_write_timeout(Some(Duration::from_secs(5)))
        .map_err(s)?;
    let uri = u
        .query()
        .map_or_else(|| u.path().to_string(), |q| format!("{}?{q}", u.path()));
    let mut req = format!(
        "{method} {uri} HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\nContent-Length: {}\r\n",
        body.len()
    );
    for (k, v) in headers {
        req.push_str(&format!("{k}: {v}\r\n"));
    }
    req.push_str("\r\n");
    sock.write_all(req.as_bytes()).map_err(s)?;
    if !body.is_empty() {
        sock.write_all(body).map_err(s)?;
    }
    let mut resp_bytes = Vec::new();
    sock.read_to_end(&mut resp_bytes).map_err(s)?;
    let sep = resp_bytes
        .windows(4)
        .position(|w| w == b"\r\n\r\n")
        .ok_or("malformed http response")?;
    let head = String::from_utf8_lossy(&resp_bytes[..sep]);
    let status = head
        .lines()
        .next()
        .and_then(|l| l.split_whitespace().nth(1))
        .and_then(|c| c.parse::<u16>().ok())
        .ok_or("missing status")?;
    let raw_body = &resp_bytes[sep + 4..];
    let chunked = head.lines().any(|l| {
        l.to_ascii_lowercase()
            .contains("transfer-encoding: chunked")
    });
    let body_bytes = if chunked {
        decode_chunked(raw_body)?
    } else {
        raw_body.to_vec()
    };
    Ok((status, String::from_utf8_lossy(&body_bytes).into_owned()))
}

fn call_mcp_tool(
    endpoints: &BTreeMap<String, (String, Option<String>)>,
    call: &FakeMcpCall,
) -> Result<String, String> {
    let srv = call.server.as_deref().unwrap_or("afdesk_ro");
    let (url, token) = endpoints
        .get(srv)
        .ok_or_else(|| format!("missing mcp endpoint '{srv}'"))?;
    let payload = json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": {
            "name": call.tool,
            "arguments": call.arguments
        }
    });
    let body = serde_json::to_vec(&payload).map_err(s)?;
    let mut hdrs = vec![
        ("Content-Type", "application/json".to_string()),
        ("MCP-Protocol-Version", "2025-11-25".to_string()),
    ];
    if let Some(tok) = token {
        hdrs.push(("Authorization", format!("Bearer {tok}")));
    }
    let (status, resp_txt) = sync_loopback_http("POST", url, &hdrs, &body)?;
    if status != 200 {
        return Err(format!("mcp {} status {status}: {resp_txt}", call.tool));
    }
    let resp: Value = serde_json::from_str(&resp_txt).map_err(s)?;
    if !resp["error"].is_null() || resp["result"]["isError"] == Value::Bool(true) {
        return Err(format!("mcp {} rpc error: {resp_txt}", call.tool));
    }
    Ok(call.tool.clone())
}

fn extract_claude_mcp_endpoints(paths: &[String]) -> BTreeMap<String, (String, Option<String>)> {
    let mut out = BTreeMap::new();
    for p in paths {
        let config = if p.trim_start().starts_with('{') {
            serde_json::from_str::<Value>(p).ok()
        } else {
            fs::read_to_string(p)
                .ok()
                .and_then(|raw| serde_json::from_str(&raw).ok())
        };
        let Some(val) = config else {
            continue;
        };
        let Some(map) = val["mcpServers"].as_object() else {
            continue;
        };
        for (name, cfg) in map {
            let Some(url) = cfg["url"].as_str() else {
                continue;
            };
            let token = cfg["headers"]["Authorization"]
                .as_str()
                .and_then(|h| h.strip_prefix("Bearer "))
                .and_then(|token| {
                    if name == "afdesk" && token == "${AFDESK_ROOM_ROUTE_TOKEN}" {
                        std::env::var("AFDESK_ROOM_ROUTE_TOKEN").ok()
                    } else {
                        Some(token.to_owned())
                    }
                });
            out.insert(name.clone(), (url.to_string(), token));
        }
    }
    out
}

impl CliCtx<'_> {
    fn record(
        &self,
        mut rec: InvocationRecord,
        mcp_endpoints: &BTreeMap<String, (String, Option<String>)>,
    ) -> Result<(u64, FakeAction, String, u64), String> {
        let seq = with_dir_lock(self.dir, "seq.lock", || {
            let sf = self.dir.join("seq.txt");
            let prev = fs::read_to_string(&sf).ok();
            let next = prev.and_then(|t| t.trim().parse::<u64>().ok()).unwrap_or(0) + 1;
            fs::write(&sf, next.to_string()).map_err(s)?;
            Ok(next)
        })?;
        rec.seq = seq;
        rec.ts_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        let matched = self.rules.iter().find(|r| {
            r.provider.as_deref().is_none_or(|p| p == rec.provider)
                && r.seq.is_none_or(|n| n == seq)
                && r.prompt_contains
                    .as_deref()
                    .is_none_or(|n| rec.prompt_text.contains(n))
                && r.account_contains.as_deref().is_none_or(|p| {
                    rec.account_env_key
                        .as_deref()
                        .is_some_and(|a| a.contains(p))
                })
        });
        let ok_msg = || "journey fake ok".to_string();
        let (act, mut reply, delay_ms) = match matched {
            Some(r) => (
                r.action,
                r.response_text.clone().unwrap_or_else(ok_msg),
                r.delay_ms.unwrap_or(0),
            ),
            None => {
                let sp = self.cfg.providers.get(&rec.provider);
                let txt = sp
                    .and_then(|x| x.response_text.clone())
                    .unwrap_or_else(ok_msg);
                (sp.map_or(FakeAction::Ok, |x| x.mode), txt, 0)
            }
        };
        let mut fetched_chunks = Vec::new();
        if let Some(r) = matched {
            for url in &r.fetch_urls {
                let (st, body) = sync_loopback_http("GET", url, &[], &[])?;
                if !(200..300).contains(&st) {
                    return Err(format!("fetch {url} status {st}"));
                }
                fetched_chunks.push(body);
            }
            for call in &r.mcp_calls {
                rec.mcp_calls.push(call_mcp_tool(mcp_endpoints, call)?);
            }
        }
        let fetched = fetched_chunks.join("\n");
        if !fetched.is_empty() {
            reply = reply.replace("$FETCHED_CONTENT", &fetched);
        }
        with_dir_lock(self.dir, "inv.lock", || {
            let line = serde_json::to_string(&rec).map_err(s)?;
            let mut f = OpenOptions::new()
                .create(true)
                .append(true)
                .open(self.dir.join("invocations.jsonl"))
                .map_err(s)?;
            f.write_all(format!("{line}\n").as_bytes()).map_err(s)
        })?;
        if let Some(r) = matched
            && r.action == FakeAction::WriteWorkspaceFile
        {
            let cwd = std::env::current_dir().map_err(s)?;
            let rel = r.file_path.as_deref().ok_or("missing filePath")?;
            let content = r
                .file_content
                .as_deref()
                .unwrap_or("")
                .replace("$FETCHED_CONTENT", &fetched);
            write_workspace_file_confined(Path::new(&self.cfg.sandbox_root), &cwd, rel, &content)?;
        }
        Ok((seq, act, reply, delay_ms))
    }
}

fn emit_result_json(
    session_prefix: &str,
    seq: u64,
    act: FakeAction,
    reply: &str,
) -> Result<i32, String> {
    match act {
        FakeAction::FailExit17 | FakeAction::Fail429RateLimit => {
            let (code, cl) = if act == FakeAction::FailExit17 {
                (17, "simulated failure")
            } else {
                (1, "You've hit your limit · resets 2099-01-01T00:00:00Z")
            };
            println!(
                "{}",
                json!({"type": "result", "is_error": true, "result": cl})
            );
            Ok(if act == FakeAction::Fail429RateLimit {
                0
            } else {
                code
            })
        }
        _ => {
            println!(
                "{}",
                json!({"type": "result", "result": reply, "session_id": format!("{session_prefix}-{seq}")})
            );
            Ok(0)
        }
    }
}

fn emit(codex: bool, seq: u64, act: FakeAction, reply: &str) -> Result<i32, String> {
    if !codex {
        return emit_result_json("claude-s", seq, act, reply);
    }
    match act {
        FakeAction::FailExit17 | FakeAction::Fail429RateLimit => {
            let (code, cx) = if act == FakeAction::FailExit17 {
                (17, "simulated failure")
            } else {
                (
                    1,
                    "HTTP 429 Too Many Requests · resets 2099-01-01T00:00:00Z",
                )
            };
            eprintln!("{cx}");
            Ok(code)
        }
        _ => {
            println!(
                "{}",
                json!({"type": "thread.started", "thread_id": format!("codex-th-{seq}")})
            );
            println!(
                "{}",
                json!({"type": "item.completed", "item": {"type": "agent_message", "text": reply}})
            );
            println!(
                r#"{{"type":"turn.completed","usage":{{"input_tokens":1,"output_tokens":1}}}}"#
            );
            Ok(0)
        }
    }
}

fn is_claude_probe_invocation(args: &[String]) -> bool {
    args.iter()
        .any(|a| matches!(a.as_str(), "--version" | "-v" | "-V" | "--help" | "-h"))
        || args.first().map(String::as_str) == Some("auth")
}

fn is_codex_probe_invocation(args: &[String]) -> bool {
    args.iter()
        .any(|a| matches!(a.as_str(), "--version" | "-v" | "-V" | "--help" | "-h"))
        || args.first().map(String::as_str) == Some("login")
}

fn is_agy_probe_invocation(args: &[String]) -> bool {
    args.iter()
        .any(|a| matches!(a.as_str(), "--version" | "-v" | "-V" | "--help" | "-h"))
        || matches!(
            args.first().map(String::as_str),
            Some("auth" | "login" | "status" | "whoami" | "models" | "usage")
        )
}

fn is_cursor_probe_invocation(args: &[String]) -> bool {
    args.iter()
        .any(|a| matches!(a.as_str(), "--version" | "-v" | "-V" | "--help" | "-h"))
        || matches!(
            args.first().map(String::as_str),
            Some("auth" | "login" | "status" | "whoami" | "models")
        )
}

fn run_cursor(ctx: &CliCtx<'_>, args: &[String]) -> Result<i32, String> {
    if !is_cursor_turn_invocation(args) {
        if is_cursor_probe_invocation(args) {
            if args
                .iter()
                .any(|a| a == "--version" || a == "-v" || a == "-V")
            {
                println!("cursor-cli 1.0.0-fake");
            } else if matches!(args.first().map(String::as_str), Some("auth" | "login")) {
                println!("{}", json!({"loggedIn": true}));
            }
            return Ok(0);
        }
        let rec = InvocationRecord {
            provider: "cursor".into(),
            account_env_key: rel_acct("cursor", &ctx.cfg.sandbox_root),
            prompt_text: args.join(" "),
            cwd: record_cwd(&ctx.cfg.sandbox_root),
            ..InvocationRecord::default()
        };
        let _ = ctx.record(rec, &BTreeMap::new());
        return Err(format!("unexpected non-turn cursor invocation: {args:?}"));
    }
    let flags = fvals(args, "--mode")
        .into_iter()
        .map(|v| format!("--mode={v}"))
        .collect();
    let bypass_flags = collect_dangerous_flags(args, CURSOR_VALUE_FLAGS);
    let rec = InvocationRecord {
        provider: "cursor".into(),
        model: fval(args, "--model"),
        account_env_key: rel_acct("cursor", &ctx.cfg.sandbox_root),
        prompt_text: extract_print_prompt(args, CURSOR_VALUE_FLAGS),
        resume_token: fval(args, "--resume"),
        sandbox_flags: flags,
        bypass_flags,
        cwd: record_cwd(&ctx.cfg.sandbox_root),
        ..InvocationRecord::default()
    };
    let (seq, act, reply, delay_ms) = ctx.record(rec, &BTreeMap::new())?;
    if delay_ms > 0 {
        thread::sleep(Duration::from_millis(delay_ms));
    }
    emit_result_json("cursor-s", seq, act, &reply)
}

fn run_claude(ctx: &CliCtx<'_>, args: &[String]) -> Result<i32, String> {
    if !is_claude_turn_invocation(args) {
        if is_claude_probe_invocation(args) {
            if args
                .iter()
                .any(|a| a == "--version" || a == "-v" || a == "-V")
            {
                println!("1.0.0-fake (Claude Code)");
            } else if args.first().map(String::as_str) == Some("auth") {
                println!("{}", json!({"loggedIn": true}));
            }
            return Ok(0);
        }
        let rec = InvocationRecord {
            provider: "claude".into(),
            account_env_key: rel_acct("claude", &ctx.cfg.sandbox_root),
            prompt_text: args.join(" "),
            cwd: record_cwd(&ctx.cfg.sandbox_root),
            ..InvocationRecord::default()
        };
        let _ = ctx.record(rec, &BTreeMap::new());
        return Err(format!("unexpected non-turn claude invocation: {args:?}"));
    }
    let mut flags = Vec::new();
    for f in ["--tools", "--permission-mode", "--allowedTools"] {
        flags.extend(fvals(args, f).into_iter().map(|v| format!("{f}={v}")));
    }
    let bypass_flags = collect_dangerous_flags(args, CLAUDE_VALUE_FLAGS);
    let mcp_targets = fvals(args, "--mcp-config");
    let mcp_endpoints = extract_claude_mcp_endpoints(&mcp_targets);
    let rec = InvocationRecord {
        provider: "claude".into(),
        model: fval(args, "--model"),
        effort: fval(args, "--effort"),
        account_env_key: rel_acct("claude", &ctx.cfg.sandbox_root),
        instructions_text: fval(args, "--append-system-prompt"),
        prompt_text: claude_prompt_text(args, std::io::stdin().lock())?,
        resume_token: fval(args, "--resume"),
        sandbox_flags: flags,
        bypass_flags,
        readable_dirs: fvals(args, "--add-dir"),
        mcp_targets,
        cwd: record_cwd(&ctx.cfg.sandbox_root),
        ..InvocationRecord::default()
    };
    let (seq, act, reply, delay_ms) = ctx.record(rec, &mcp_endpoints)?;
    if delay_ms > 0 {
        thread::sleep(Duration::from_millis(delay_ms));
    }
    emit(false, seq, act, &reply)
}

fn rpc_to<W: Write>(out: &mut W, id: &Value, key: &str, val: Value) -> Result<(), String> {
    writeln!(out, r#"{{"jsonrpc":"2.0","id":{id},"{key}":{val}}}"#).map_err(s)?;
    out.flush().map_err(s)
}

fn codex_home_is_authenticated_at(home: Option<&str>) -> bool {
    let Some(trimmed) = home.map(str::trim).filter(|s| !s.is_empty()) else {
        return true;
    };
    let dir = Path::new(trimmed);
    dir.join("auth.json").is_file() || dir.join("credentials.json").is_file()
}

fn read_codex_credentials_store(home: Option<&str>) -> String {
    let Some(trimmed) = home.map(str::trim).filter(|s| !s.is_empty()) else {
        return "auto".to_string();
    };
    let Ok(raw) = fs::read_to_string(Path::new(trimmed).join("config.toml")) else {
        return "auto".to_string();
    };
    for line in raw.lines() {
        let cleaned = line.split('#').next().unwrap_or("").trim();
        let Some((key, val)) = cleaned.split_once('=') else {
            continue;
        };
        if key.trim() == "cli_auth_credentials_store" {
            let parsed = val.trim().trim_matches('"').trim_matches('\'').trim();
            if !parsed.is_empty() {
                return parsed.to_string();
            }
        }
    }
    "auto".to_string()
}

fn codex_home_is_authenticated() -> bool {
    let env_home = std::env::var("CODEX_HOME").ok();
    codex_home_is_authenticated_at(env_home.as_deref())
}

fn run_codex_app_server_io<R: BufRead, W: Write>(
    ctx: &CliCtx<'_>,
    stdin: R,
    out: &mut W,
) -> Result<i32, String> {
    let env_home = std::env::var("CODEX_HOME").ok();
    run_codex_app_server_io_with_home(ctx, stdin, out, env_home.as_deref())
}

fn run_codex_app_server_io_with_home<R: BufRead, W: Write>(
    ctx: &CliCtx<'_>,
    stdin: R,
    out: &mut W,
    codex_home: Option<&str>,
) -> Result<i32, String> {
    for line in stdin.lines() {
        let Ok(msg) = serde_json::from_str::<Value>(line.map_err(s)?.trim()) else {
            continue;
        };
        let (id, p, m) = (
            &msg["id"],
            &msg["params"],
            msg["method"].as_str().unwrap_or(""),
        );
        if id.is_null() {
            continue;
        }
        let res = match m {
            "initialize" => {
                let mut map = serde_json::Map::new();
                map.insert("userAgent".into(), json!("codex-fake/1.0"));
                if let Some(home) = codex_home.map(str::trim).filter(|s| !s.is_empty()) {
                    map.insert("codexHome".into(), json!(home));
                }
                Value::Object(map)
            }
            "config/read" => json!({
                "config": { "cli_auth_credentials_store": read_codex_credentials_store(codex_home) }
            }),
            "account/read" => {
                if codex_home_is_authenticated_at(codex_home) {
                    let acct = codex_home
                        .map(str::trim)
                        .and_then(|h| {
                            Path::new(h)
                                .file_name()
                                .map(|n| n.to_string_lossy().to_string())
                        })
                        .filter(|s| !s.is_empty())
                        .unwrap_or_else(|| "default".to_string());
                    json!({
                        "account": {
                            "type": "chatgpt",
                            "planType": "pro",
                            "email": format!("{acct}@fake.local"),
                            "userId": format!("uid-{acct}")
                        },
                        "requiresOpenaiAuth": true
                    })
                } else {
                    json!({
                        "account": Value::Null,
                        "requiresOpenaiAuth": true
                    })
                }
            }
            "account/rateLimits/read" => json!({
                "rateLimitsByLimitId": {
                    "codex": { "limitId": "codex", "primary": { "used_percent": 30.0 } }
                }
            }),
            "model/list" => json!({ "data": [] }),
            "turn/start" => {
                let prompt = p["input"]
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter_map(|item| item["text"].as_str())
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| p.to_string());
                let rec = InvocationRecord {
                    provider: "codex".into(),
                    model: p["model"].as_str().map(ToString::to_string),
                    account_env_key: rel_acct("codex", &ctx.cfg.sandbox_root),
                    instructions_text: Some(prompt.clone()),
                    prompt_text: prompt,
                    cwd: record_cwd(&ctx.cfg.sandbox_root),
                    ..InvocationRecord::default()
                };
                let (seq, _act, _reply, delay_ms) = ctx.record(rec, &BTreeMap::new())?;
                if delay_ms > 0 {
                    thread::sleep(Duration::from_millis(delay_ms));
                }
                json!({ "turn": { "id": format!("codex-app-turn-{seq}") } })
            }
            _ => json!({}),
        };
        rpc_to(out, id, "result", res)?;
    }
    Ok(0)
}

fn run_codex_app_server(ctx: &CliCtx<'_>) -> Result<i32, String> {
    let stdin = std::io::stdin();
    let mut out = std::io::stdout();
    run_codex_app_server_io(ctx, stdin.lock(), &mut out)
}

struct CodexMcpEndpoints {
    urls: Vec<String>,
    endpoints: BTreeMap<String, (String, Option<String>)>,
}

fn extract_codex_mcp_endpoints(
    cv: &[String],
    env_get: impl Fn(&str) -> Option<String>,
) -> CodexMcpEndpoints {
    let mut token_vars = BTreeMap::new();
    for v in cv {
        if let Some((k, var_raw)) = v.split_once(".bearer_token_env_var=")
            && let Some(name) = k.strip_prefix("mcp_servers.")
        {
            let var_name = var_raw.trim_matches('"').to_string();
            if !var_name.is_empty() {
                token_vars.insert(name.to_string(), var_name);
            }
        }
    }
    let mut urls = Vec::new();
    let mut endpoints = BTreeMap::new();
    for v in cv {
        if let Some((k, u)) = v.split_once(".url=") {
            let url = u.trim_matches('"').to_string();
            urls.push(url.clone());
            if let Some(name) = k.strip_prefix("mcp_servers.") {
                let token = token_vars
                    .get(name)
                    .filter(|var_name| crate::sandbox::is_allowed_child_env_key(var_name))
                    .and_then(|var_name| env_get(var_name));
                endpoints.insert(name.to_string(), (url, token));
            }
        }
    }
    CodexMcpEndpoints { urls, endpoints }
}

fn run_codex(ctx: &CliCtx<'_>, args: &[String]) -> Result<i32, String> {
    if args.first().map(String::as_str) == Some("app-server") {
        return run_codex_app_server(ctx);
    }
    if !is_codex_turn_invocation(args) {
        if is_codex_probe_invocation(args) {
            if args
                .iter()
                .any(|a| a == "--version" || a == "-V" || a == "-v")
            {
                println!("codex-cli 1.0.0-fake");
            } else if args.first().map(String::as_str) == Some("login") {
                if codex_home_is_authenticated() {
                    println!("Logged in using ChatGPT");
                    return Ok(0);
                }
                println!("Not logged in");
                return Ok(1);
            }
            return Ok(0);
        }
        let rec = InvocationRecord {
            provider: "codex".into(),
            account_env_key: rel_acct("codex", &ctx.cfg.sandbox_root),
            prompt_text: args.join(" "),
            cwd: record_cwd(&ctx.cfg.sandbox_root),
            ..InvocationRecord::default()
        };
        let _ = ctx.record(rec, &BTreeMap::new());
        return Err(format!("unexpected non-turn codex invocation: {args:?}"));
    }
    let cv = fvals(args, "-c");
    let effort = cv
        .iter()
        .find_map(|v| v.strip_prefix("model_reasoning_effort="))
        .map(|e| e.trim_matches('"').into());
    let CodexMcpEndpoints {
        urls: mcp,
        endpoints: mcp_endpoints,
    } = extract_codex_mcp_endpoints(&cv, |k| std::env::var(k).ok());
    let keep = |a: &&String| matches!(a.as_str(), "--search" | "--json" | "--skip-git-repo-check");
    let mut flags: Vec<String> = args.iter().filter(keep).cloned().collect();
    for f in ["-i", "--sandbox", "--enable"] {
        flags.extend(fvals(args, f).into_iter().map(|v| format!("{f}={v}")));
    }
    let bypass_flags = collect_dangerous_flags(args, CODEX_VALUE_FLAGS);
    let prompt = codex_prompt_text(args, std::io::stdin().lock())?;
    let rec = InvocationRecord {
        provider: "codex".into(),
        model: fval(args, "-m").or_else(|| fval(args, "--model")),
        effort,
        account_env_key: rel_acct("codex", &ctx.cfg.sandbox_root),
        instructions_text: Some(prompt.clone()),
        prompt_text: prompt,
        resume_token: fval(args, "resume"),
        sandbox_flags: flags,
        bypass_flags,
        readable_dirs: fvals(args, "--add-dir"),
        mcp_targets: mcp,
        cwd: record_cwd(&ctx.cfg.sandbox_root),
        ..InvocationRecord::default()
    };
    let (seq, act, reply, delay_ms) = ctx.record(rec, &mcp_endpoints)?;
    if delay_ms > 0 {
        thread::sleep(Duration::from_millis(delay_ms));
    }
    emit(true, seq, act, &reply)
}

fn rpc(out: &mut Stdout, id: &Value, key: &str, val: Value) -> Result<(), String> {
    writeln!(out, r#"{{"jsonrpc":"2.0","id":{id},"{key}":{val}}}"#).map_err(s)?;
    out.flush().map_err(s)
}

fn run_agy(ctx: &CliCtx<'_>, args: &[String]) -> Result<i32, String> {
    if args.first().map(String::as_str) != Some("acp") {
        if is_agy_probe_invocation(args) {
            if args
                .iter()
                .any(|a| a == "--version" || a == "-V" || a == "-v")
            {
                println!("agy 1.0.0-fake");
            }
            return Ok(0);
        }
        let rec = InvocationRecord {
            provider: "agy".into(),
            account_env_key: rel_acct("agy", &ctx.cfg.sandbox_root),
            prompt_text: args.join(" "),
            cwd: record_cwd(&ctx.cfg.sandbox_root),
            ..InvocationRecord::default()
        };
        let _ = ctx.record(rec, &BTreeMap::new());
        return Err(format!("unexpected non-turn agy invocation: {args:?}"));
    }
    let flags: Vec<String> = args.iter().filter(|a| *a == "--sandbox").cloned().collect();
    let bypass_flags = collect_dangerous_flags(args, &["--add-dir"]);
    let dirs = fvals(args, "--add-dir");
    let (mut model, mut effort, mut resume, mut mcp) = (None, None, None, Vec::new());
    let mut mcp_endpoints = BTreeMap::new();
    let (stdin, mut out) = (std::io::stdin(), std::io::stdout());
    for line in stdin.lock().lines() {
        let Ok(msg) = serde_json::from_str::<Value>(line.map_err(s)?.trim()) else {
            continue;
        };
        let (id, p, m) = (
            &msg["id"],
            &msg["params"],
            msg["method"].as_str().unwrap_or(""),
        );
        let res = match m {
            "initialize" => {
                json!({
                    "protocolVersion": 1,
                    "agentCapabilities": {
                        "loadSession": true,
                        "promptCapabilities": {"image": true},
                        "mcpCapabilities": {"http": true},
                        "sessionCapabilities": {"close": {}}
                    }
                })
            }
            "session/new" | "session/load" => {
                if m == "session/load" {
                    resume = p["sessionId"].as_str().map(String::from);
                }
                if let Some(arr) = p["mcpServers"].as_array() {
                    for x in arr {
                        let Some(url) = x["url"].as_str().map(String::from) else {
                            continue;
                        };
                        mcp.push(url.clone());
                        if let Some(name) = x["name"].as_str() {
                            let tok = x["headers"]
                                .as_array()
                                .and_then(|hs| {
                                    hs.iter().find(|h| {
                                        h["name"].as_str().is_some_and(|n| {
                                            n.eq_ignore_ascii_case("authorization")
                                        })
                                    })
                                })
                                .and_then(|h| h["value"].as_str())
                                .and_then(|v| v.strip_prefix("Bearer "))
                                .map(str::to_string);
                            mcp_endpoints.insert(name.to_string(), (url, tok));
                        }
                    }
                }
                let sid = resume.as_deref().unwrap_or("agy-s-1");
                json!({"sessionId":sid,"modes":{"currentModeId":"default","availableModes":[{"id":"default","name":"Default"},{"id":"plan","name":"Plan"}]},"configOptions":[{"id":"model","options":[{"value":"gemini-2.5-pro"},{"value":"gemini-4-neon"}]},{"id":"thought_level","options":[{"value":"low"},{"value":"medium"},{"value":"high"}]}]})
            }
            "session/set_model" => {
                let mv = p["modelId"].as_str().unwrap_or("default");
                model = Some(mv.into());
                json!({"models":{"currentModelId":mv}})
            }
            "session/set_config_option" => {
                let (cid, val) = (
                    p["configId"].as_str().unwrap_or(""),
                    p["value"].as_str().unwrap_or(""),
                );
                if cid == "thought_level" {
                    effort = Some(val.into());
                } else if cid == "model" {
                    model = Some(val.into());
                }
                json!({"configOptions":[{"id":cid,"currentValue":val}]})
            }
            "session/set_mode" => {
                json!({"modes":{"currentModeId":p["modeId"].as_str().unwrap_or("plan")}})
            }
            "session/prompt" => {
                let mut parts = Vec::new();
                let mut turn_flags = flags.clone();
                if let Some(bs) = p["prompt"].as_array() {
                    for b in bs {
                        if let Some(t) = b["text"].as_str() {
                            parts.push(t);
                        }
                        if b["type"].as_str() == Some("image")
                            && b["data"].as_str().is_some_and(|d| !d.is_empty())
                        {
                            let mime = b["mimeType"].as_str().unwrap_or("");
                            turn_flags.push(format!("acp-image:{mime}"));
                        }
                    }
                }
                let prompt = parts.join("\n");
                let rec = InvocationRecord {
                    provider: "agy".into(),
                    model: model.clone(),
                    effort: effort.clone(),
                    account_env_key: rel_acct("agy", &ctx.cfg.sandbox_root),
                    instructions_text: Some(prompt.clone()),
                    prompt_text: prompt,
                    resume_token: resume.clone(),
                    sandbox_flags: turn_flags,
                    bypass_flags: bypass_flags.clone(),
                    readable_dirs: dirs.clone(),
                    mcp_targets: mcp.clone(),
                    cwd: record_cwd(&ctx.cfg.sandbox_root),
                    ..InvocationRecord::default()
                };
                let (_, act, reply, delay_ms) = ctx.record(rec, &mcp_endpoints)?;
                if delay_ms > 0 {
                    thread::sleep(Duration::from_millis(delay_ms));
                }
                if matches!(act, FakeAction::FailExit17 | FakeAction::Fail429RateLimit) {
                    let (exit, code, msg) = if act == FakeAction::FailExit17 {
                        (17, -32000, "simulated failure")
                    } else {
                        (
                            1,
                            -32000,
                            "RESOURCE_EXHAUSTED: You've hit your limit · resets 2099-01-01T00:00:00Z",
                        )
                    };
                    rpc(&mut out, id, "error", json!({"code":code,"message":msg}))?;
                    return Ok(exit);
                }
                let sid = p["sessionId"].as_str().unwrap_or("agy-s-1");
                let upd = json!({"jsonrpc":"2.0","method":"session/update","params":{"sessionId":sid,"update":{"sessionUpdate":"agent_message_chunk","content":{"type":"text","text":reply}}}});
                writeln!(out, "{upd}").map_err(s)?;
                out.flush().map_err(s)?;
                json!({"stopReason":"end_turn"})
            }
            "session/close" => {
                rpc(&mut out, id, "result", json!({}))?;
                return Ok(0);
            }
            _ => continue,
        };
        rpc(&mut out, id, "result", res)?;
    }
    Ok(0)
}

fn with_dir_lock<R>(
    dir: &Path,
    lock_name: &str,
    f: impl FnOnce() -> Result<R, String>,
) -> Result<R, String> {
    let lock = dir.join(lock_name);
    let mut locked = false;
    for _ in 0..400 {
        if fs::create_dir(&lock).is_ok() {
            locked = true;
            break;
        }
        thread::sleep(Duration::from_millis(5));
    }
    if !locked {
        return Err(format!("timed out acquiring {lock_name}"));
    }
    let res = f();
    let _ = fs::remove_dir(&lock);
    res
}

pub fn atomic_write_bytes(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().ok_or("missing parent dir")?;
    let name = path
        .file_name()
        .and_then(|n| n.to_str())
        .ok_or("invalid file name")?;
    let ns = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let tmp = parent.join(format!(".{name}.tmp.{}.{ns}", std::process::id()));
    fs::write(&tmp, bytes).map_err(s)?;
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(s(err));
    }
    Ok(())
}

fn append_locked_jsonl<T: Serialize>(
    dir: &Path,
    stem: &str,
    mut make_rec: impl FnMut(u64, u64) -> T,
) -> Result<(), String> {
    with_dir_lock(dir, &format!("{stem}-seq.lock"), || {
        let sf = dir.join(format!("{stem}-seq.txt"));
        let prev = fs::read_to_string(&sf).ok();
        let next = prev.and_then(|t| t.trim().parse::<u64>().ok()).unwrap_or(0) + 1;
        atomic_write_bytes(&sf, next.to_string().as_bytes())?;
        let ts_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_millis() as u64;
        let rec = make_rec(next, ts_ms);
        let line = serde_json::to_string(&rec).map_err(s)?;
        let mut f = OpenOptions::new()
            .create(true)
            .append(true)
            .open(dir.join(format!("{stem}-invocations.jsonl")))
            .map_err(s)?;
        f.write_all(format!("{line}\n").as_bytes()).map_err(s)
    })
}

fn record_af_invocation(dir: &Path, mut rec: AfInvocationRecord) -> Result<(), String> {
    append_locked_jsonl(dir, "af", |seq, ts_ms| {
        rec.seq = seq;
        rec.ts_ms = ts_ms;
        rec.clone()
    })
}

fn record_gh_invocation(dir: &Path, mut rec: GhInvocationRecord) -> Result<(), String> {
    append_locked_jsonl(dir, "gh", |seq, ts_ms| {
        rec.seq = seq;
        rec.ts_ms = ts_ms;
        rec.clone()
    })
}

pub fn read_af_board_state(dir: &Path) -> Result<FakeAfBoardState, String> {
    match fs::read(dir.join("af-board.json")) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(s),
        Err(err) if err.kind() == ErrorKind::NotFound => Ok(FakeAfBoardState::default()),
        Err(err) => Err(s(err)),
    }
}

pub fn write_af_board_state(dir: &Path, st: &FakeAfBoardState) -> Result<(), String> {
    let bytes = serde_json::to_vec(st).map_err(s)?;
    atomic_write_bytes(&dir.join("af-board.json"), &bytes)
}

pub fn update_af_board_state(
    dir: &Path,
    f: impl FnOnce(&mut FakeAfBoardState),
) -> Result<FakeAfBoardState, String> {
    with_dir_lock(dir, "af-board.lock", || {
        let mut st = read_af_board_state(dir)?;
        f(&mut st);
        write_af_board_state(dir, &st)?;
        Ok(st)
    })
}

fn parse_decl_nodes(yaml: &str) -> (String, String, Vec<Value>) {
    let mut id = "custom".to_string();
    let mut entry = "plan".to_string();
    let mut nodes = Vec::new();
    let mut in_nodes = false;
    for line in yaml.lines() {
        let trim = line.trim();
        if trim.is_empty() || trim.starts_with('#') {
            continue;
        }
        if !line.starts_with(' ') {
            in_nodes = false;
            if let Some(v) = trim.strip_prefix("id:") {
                id = v.trim().to_string();
            } else if let Some(v) = trim.strip_prefix("entry:") {
                entry = v.trim().to_string();
            } else if trim == "nodes:" {
                in_nodes = true;
            }
        } else if in_nodes && let Some((name, rest)) = trim.split_once(':') {
            let kind = rest
                .split("kind:")
                .nth(1)
                .and_then(|r| r.split([',', '}']).next())
                .map_or("agent_step", str::trim);
            let params = if kind == "done" {
                json!({"disposition": "pr"})
            } else {
                json!({})
            };
            nodes.push(json!({
                "name": name.trim(),
                "kind": kind,
                "phase": Value::Null,
                "scope": "run",
                "collector": false,
                "params": params
            }));
        }
    }
    if nodes.is_empty() {
        nodes.push(json!({"name": "plan", "kind": "plan", "phase": "planned", "scope": "run", "collector": false, "params": {}}));
        nodes.push(json!({"name": "done", "kind": "done", "phase": Value::Null, "scope": "run", "collector": false, "params": {"disposition": "pr"}}));
    }
    (id, entry, nodes)
}

fn normalize_fake_cost_usd(raw: f64) -> Result<f64, String> {
    if !raw.is_finite() || raw < 0.0 {
        return Err(format!("invalid fake cost_usd: {raw}"));
    }
    Ok(if raw == 0.0 { 0.0 } else { raw })
}

pub fn build_fake_cost_payload(cli: &[String], board: &FakeAfBoardState) -> Result<Value, String> {
    let by = fval(cli, "--by")
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "run".into());
    let run_arg = fval(cli, "--run")
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty());
    let board_run = board
        .active_run
        .as_deref()
        .map(str::trim)
        .filter(|v| !v.is_empty())
        .map(str::to_string);
    if board.cost_unknown {
        let run_key = run_arg
            .or(board_run)
            .unwrap_or_else(|| "run-unknown".into());
        return Ok(json!({
            "format": "af-cost/1",
            "currency": "USD",
            "by": by,
            "summary": {
                "calls": 1,
                "usd": Value::Null,
                "known_usd": 0.0,
                "usd_missing": 1
            },
            "calls": [{ "run": run_key, "usd": Value::Null }],
            "groups": []
        }));
    }
    let known_usd = match board.cost_usd {
        Some(raw) => Some(normalize_fake_cost_usd(raw)?),
        None => None,
    };
    let run_key = run_arg.or(board_run);
    match known_usd {
        Some(usd) => {
            let effective_run = run_key.unwrap_or_else(|| "run-1".into());
            let groups = if by == "run" {
                json!([{
                    "key": effective_run,
                    "usd": usd,
                    "known_usd": usd,
                    "usd_missing": 0
                }])
            } else {
                json!([])
            };
            Ok(json!({
                "format": "af-cost/1",
                "currency": "USD",
                "by": by,
                "summary": {
                    "calls": 1,
                    "usd": usd,
                    "known_usd": usd,
                    "usd_missing": 0
                },
                "calls": [{ "run": effective_run, "usd": usd }],
                "groups": groups
            }))
        }
        None => Ok(json!({
            "format": "af-cost/1",
            "currency": "USD",
            "by": by,
            "summary": {
                "calls": 0,
                "usd": 0.0,
                "known_usd": 0.0,
                "usd_missing": 0
            },
            "calls": [],
            "groups": []
        })),
    }
}

#[derive(Debug, Default, PartialEq, Eq)]
struct ParsedAfStartArgs {
    composition: Option<String>,
    provider: Option<String>,
    model: Option<String>,
    effort: Option<String>,
    request_id: Option<String>,
    origin: Option<String>,
}

fn split_flag_token(token: &str) -> (&str, Option<&str>) {
    match token.split_once('=') {
        Some((flag, value)) if flag.starts_with('-') => (flag, Some(value)),
        _ => (token, None),
    }
}

fn take_flag_value(
    args: &[String],
    idx: &mut usize,
    flag: &str,
    inline: Option<&str>,
) -> Result<String, String> {
    if let Some(value) = inline {
        return Ok(value.to_string());
    }
    *idx += 1;
    args.get(*idx)
        .cloned()
        .ok_or_else(|| format!("{flag} needs a value"))
}

fn validate_exec_pin_value(flag: &str, value: &str) -> Result<String, String> {
    if value.is_empty() || value.starts_with('-') {
        return Err(format!("{flag} has invalid value: {value}"));
    }
    Ok(value.to_string())
}

fn extract_worker_pin_from_exec_args(
    provider: Option<&str>,
    exec_args: &[String],
) -> Result<(Option<String>, Option<String>), String> {
    if exec_args.is_empty() {
        return Ok((None, None));
    }
    let normalized_provider = provider
        .map(|p| p.trim().to_ascii_lowercase())
        .filter(|p| !p.is_empty());
    let mut model = None;
    let mut effort = None;
    let mut idx = 0;
    match normalized_provider.as_deref() {
        Some("claude") | None => {
            while idx < exec_args.len() {
                let raw = exec_args[idx].as_str();
                let (flag, inline) = split_flag_token(raw);
                match flag {
                    "--model" => {
                        let val = take_flag_value(exec_args, &mut idx, flag, inline)?;
                        model = Some(format!("worker={}", validate_exec_pin_value(flag, &val)?));
                    }
                    "--effort" => {
                        let val = take_flag_value(exec_args, &mut idx, flag, inline)?;
                        effort = Some(format!("worker={}", validate_exec_pin_value(flag, &val)?));
                    }
                    f if CLAUDE_VALUE_FLAGS.contains(&f) => {
                        let _ = take_flag_value(exec_args, &mut idx, f, inline)?;
                    }
                    "--dangerously-skip-permissions" => {}
                    _ => return Err(format!("unexpected claude --exec-arg: {raw}")),
                }
                idx += 1;
            }
        }
        Some("codex") => {
            while idx < exec_args.len() {
                let raw = exec_args[idx].as_str();
                let (flag, inline) = split_flag_token(raw);
                match flag {
                    "-m" | "--model" => {
                        let val = take_flag_value(exec_args, &mut idx, flag, inline)?;
                        model = Some(format!("worker={}", validate_exec_pin_value(flag, &val)?));
                    }
                    "-c" | "--config" => {
                        let val = take_flag_value(exec_args, &mut idx, flag, inline)?;
                        if let Some(raw_eff) = val.strip_prefix("model_reasoning_effort=") {
                            let cleaned = raw_eff.trim().trim_matches('"').trim_matches('\'');
                            effort = Some(format!(
                                "worker={}",
                                validate_exec_pin_value("model_reasoning_effort", cleaned)?
                            ));
                        }
                    }
                    f if CODEX_VALUE_FLAGS.contains(&f) => {
                        let _ = take_flag_value(exec_args, &mut idx, f, inline)?;
                    }
                    "--dangerously-bypass-approvals-and-sandbox"
                    | "--search"
                    | "--json"
                    | "--skip-git-repo-check" => {}
                    _ => return Err(format!("unexpected codex --exec-arg: {raw}")),
                }
                idx += 1;
            }
        }
        Some(other) => {
            return Err(format!(
                "unsupported provider '{other}' for --exec-arg worker pin"
            ));
        }
    }
    Ok((model, effort))
}

fn parse_af_start_args(cli: &[String]) -> Result<ParsedAfStartArgs, String> {
    let args = cli.get(1..).unwrap_or(&[]);
    let mut parsed = ParsedAfStartArgs::default();
    let mut flow = None;
    let mut exec_args = Vec::new();
    let mut idx = 0;
    while idx < args.len() {
        let raw = args[idx].as_str();
        let (flag, inline) = split_flag_token(raw);
        match flag {
            "--composition" => {
                parsed.composition = Some(take_flag_value(args, &mut idx, flag, inline)?);
            }
            "--flow" => {
                flow = Some(take_flag_value(args, &mut idx, flag, inline)?);
            }
            "--provider" => {
                parsed.provider = Some(take_flag_value(args, &mut idx, flag, inline)?);
            }
            "--model" => {
                parsed.model = Some(take_flag_value(args, &mut idx, flag, inline)?);
            }
            "--effort" => {
                parsed.effort = Some(take_flag_value(args, &mut idx, flag, inline)?);
            }
            "--request-id" => {
                parsed.request_id = Some(take_flag_value(args, &mut idx, flag, inline)?);
            }
            "--origin" => {
                parsed.origin = Some(take_flag_value(args, &mut idx, flag, inline)?);
            }
            "--exec-arg" => {
                exec_args.push(take_flag_value(args, &mut idx, flag, inline)?);
            }
            "--route" | "--reason" | "--spec" | "--profile" | "--budget" | "--title" | "--host" => {
                let _ = take_flag_value(args, &mut idx, flag, inline)?;
            }
            "--managed"
            | "--allow-dirty"
            | "--reuse-existing-worktree"
            | "--no-approval"
            | "--harness"
            | "--json" => {}
            _ if idx + 1 == args.len() && !raw.trim_start().starts_with('-') => {}
            _ => return Err(format!("unexpected af start argument: {raw}")),
        }
        idx += 1;
    }
    if parsed.composition.is_none() {
        parsed.composition = flow;
    }
    let (exec_model, exec_effort) =
        extract_worker_pin_from_exec_args(parsed.provider.as_deref(), &exec_args)?;
    parsed.model = parsed.model.or(exec_model);
    parsed.effort = parsed.effort.or(exec_effort);
    Ok(parsed)
}

pub fn run_fake_af_main(args: &[String]) -> i32 {
    let run = || -> Result<i32, String> {
        let sep = args.iter().position(|a| a == "--").unwrap_or(args.len());
        let (head, cli) = (&args[..sep], args.get(sep + 1..).unwrap_or(&[]));
        let dir = PathBuf::from(fval(head, "--state-dir").ok_or("missing --state-dir")?);
        let raw = fs::read(dir.join("state.json")).map_err(s)?;
        let cfg: FakeCliStateConfig = serde_json::from_slice(&raw).map_err(s)?;
        let cli_vec: Vec<String> = cli.to_vec();
        let cmd = cli.first().map(String::as_str).unwrap_or("");
        match cmd {
            "state-root" => {
                let sr = PathBuf::from(&cfg.sandbox_root).join("af-state");
                println!("{}", json!({"resolved": sr.display().to_string()}));
                Ok(0)
            }
            "host" if cli.get(1).map(String::as_str) == Some("id") => {
                println!("0190a1b2-c3d4-7e5f-8a9b-00000000f00d");
                Ok(0)
            }
            "decl"
                if cli.get(1).map(String::as_str) == Some("check")
                    && cli.get(2).map(String::as_str) == Some("composition") =>
            {
                let file = cli.get(3).ok_or("missing composition path")?;
                let yaml = fs::read_to_string(file).map_err(s)?;
                let (id, entry, nodes) = parse_decl_nodes(&yaml);
                record_af_invocation(
                    &dir,
                    AfInvocationRecord {
                        command: "decl check composition".into(),
                        composition: Some(id.clone()),
                        argv: cli_vec,
                        ..AfInvocationRecord::default()
                    },
                )?;
                if yaml.contains("INVALID_YAML") {
                    println!(
                        "{}",
                        json!({"ok":false,"digest":"0000000000000000000000000000000000000000000000000000000000000000","errors":[{"code":"V02","message":"invalid composition yaml"}]})
                    );
                    return Ok(2);
                }
                let digest = "a".repeat(64);
                println!(
                    "{}",
                    json!({"ok":true,"digest":digest,"digest_expanded":"exp1","fuel_bound":nodes.len(),"expanded":{"id":id,"version":1,"entry":entry,"nodes":nodes,"edges":[]},"errors":[]})
                );
                Ok(0)
            }
            "start" => {
                let parsed = parse_af_start_args(cli)?;
                let comp = parsed.composition;
                let prov = parsed.provider;
                let model = parsed.model;
                let effort = parsed.effort;
                let req = parsed
                    .request_id
                    .unwrap_or_else(|| "0190a1b2-c3d4-4e5f-8a9b-000000000001".into());
                let origin = parsed.origin.unwrap_or_else(|| "desk:1".into());
                let board = update_af_board_state(&dir, |board| {
                    board.run_seq = board.run_seq.saturating_add(1);
                    let run_id = if origin.starts_with("desk:") && board.run_seq == 1 {
                        "0190a1b2-c3d4-7e5f-8a9b-000000000001".to_string()
                    } else {
                        format!("0190a1b2-c3d4-7e5f-8a9b-{:012}", board.run_seq)
                    };
                    board.mode = "live".into();
                    board.active_run = Some(run_id);
                    board.origin = Some(origin.clone());
                    board.request_id = Some(req.clone());
                })?;
                let run_id = board.active_run.unwrap_or_default();
                let wt = PathBuf::from(&cfg.sandbox_root).join("af-wt");
                record_af_invocation(
                    &dir,
                    AfInvocationRecord {
                        command: "start".into(),
                        composition: comp,
                        provider: prov,
                        model,
                        effort,
                        argv: cli_vec,
                        ..AfInvocationRecord::default()
                    },
                )?;
                println!("{}", json!({"requested":req,"origin":origin,"run":run_id}));
                println!(
                    "{}",
                    json!({"run":run_id,"branch":"af/journey-run","worktree":wt.display().to_string()})
                );
                Ok(0)
            }
            "status" => {
                if cli.iter().any(|a| a == "--watch") {
                    return Ok(0);
                }
                if cli.iter().any(|a| a == "--all") {
                    let all_board = dir.join("af-all-board.json");
                    if all_board.is_file() {
                        let raw = fs::read_to_string(&all_board).map_err(s)?;
                        println!("{}", raw.trim());
                    } else {
                        println!(r#"{{"schema":"af-board/1","projects":[],"global":{{}}}}"#);
                    }
                } else if cli.iter().any(|a| a == "--summary") {
                    let run_id = fval(cli, "--run").unwrap_or_default();
                    let board = read_af_board_state(&dir)?;
                    let sha = board.done_sha.unwrap_or_else(|| "a".repeat(40));
                    println!(
                        "{}",
                        json!({"summary":{"schema":1,"run":run_id,"outcome":"done","sha":sha}})
                    );
                } else {
                    let board = read_af_board_state(&dir)?;
                    let runs = match (board.mode.as_str(), board.active_run.as_deref()) {
                        ("live" | "done" | "aborted", Some(r)) => {
                            let (desired, card_state) = match board.mode.as_str() {
                                "done" => ("done", "DONE"),
                                "aborted" => ("aborted", "ABORTED"),
                                _ => ("live", "IDLE"),
                            };
                            vec![json!({
                                "run": r,
                                "origin": board.origin,
                                "request_id": board.request_id,
                                "desired": desired,
                                "waiting": {"kind": "none"},
                                "card_state": card_state
                            })]
                        }
                        _ => Vec::new(),
                    };
                    println!(
                        "{}",
                        json!({"schema":"af-board/1","runs":runs,"requests":[],"prs":[]})
                    );
                }
                Ok(0)
            }
            "publish" => {
                let run_id = fval(cli, "--run");
                let board = read_af_board_state(&dir)?;
                let sha = board.done_sha.unwrap_or_else(|| "a".repeat(40));
                record_af_invocation(
                    &dir,
                    AfInvocationRecord {
                        command: "publish".into(),
                        composition: run_id,
                        argv: cli_vec,
                        ..AfInvocationRecord::default()
                    },
                )?;
                println!(
                    "{}",
                    json!({"url":"https://github.com/acme/demo/pull/77","number":77,"sha":sha})
                );
                Ok(0)
            }
            "abort" => {
                let run_id = fval(cli, "--run");
                update_af_board_state(&dir, |board| {
                    board.mode = "aborted".into();
                })?;
                record_af_invocation(
                    &dir,
                    AfInvocationRecord {
                        command: "abort".into(),
                        composition: run_id,
                        argv: cli_vec,
                        ..AfInvocationRecord::default()
                    },
                )?;
                println!(r#"{{"ok":true}}"#);
                Ok(0)
            }
            "cost" => {
                let board = read_af_board_state(&dir)?;
                let payload = build_fake_cost_payload(cli, &board)?;
                println!("{payload}");
                Ok(0)
            }
            "doctor" => {
                println!(r#"{{"ok":true}}"#);
                Ok(0)
            }
            other => Err(format!("unsupported fake-af subcommand: {other}")),
        }
    };
    run().unwrap_or_else(|e| {
        eprintln!("fake-af error: {e}");
        1
    })
}

pub fn run_fake_gh_main(args: &[String]) -> i32 {
    let run = || -> Result<i32, String> {
        let sep = args.iter().position(|a| a == "--").unwrap_or(args.len());
        let (head, cli) = (&args[..sep], args.get(sep + 1..).unwrap_or(&[]));
        let dir = PathBuf::from(fval(head, "--state-dir").ok_or("missing --state-dir")?);
        let cli_vec: Vec<String> = cli.to_vec();
        let c0 = cli.first().map(String::as_str).unwrap_or("");
        let c1 = cli.get(1).map(String::as_str).unwrap_or("");
        match (c0, c1) {
            ("api", "user") => {
                record_gh_invocation(
                    &dir,
                    GhInvocationRecord {
                        command: "api user".into(),
                        argv: cli_vec,
                        ..GhInvocationRecord::default()
                    },
                )?;
                println!(r#"{{"login":"af-factory"}}"#);
                Ok(0)
            }
            ("issue", "list") => {
                record_gh_invocation(
                    &dir,
                    GhInvocationRecord {
                        command: "issue list".into(),
                        argv: cli_vec,
                        ..GhInvocationRecord::default()
                    },
                )?;
                let raw =
                    fs::read_to_string(dir.join("gh-issues.json")).unwrap_or_else(|_| "[]".into());
                println!("{raw}");
                Ok(0)
            }
            ("issue", "view") => {
                record_gh_invocation(
                    &dir,
                    GhInvocationRecord {
                        command: "issue view".into(),
                        argv: cli_vec,
                        ..GhInvocationRecord::default()
                    },
                )?;
                let num = cli.get(2).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
                let raw = fs::read(dir.join("gh-issues.json")).unwrap_or_else(|_| b"[]".to_vec());
                let issues: Vec<Value> = serde_json::from_slice(&raw).map_err(s)?;
                if let Some(found) = issues
                    .into_iter()
                    .find(|i| i["number"].as_u64() == Some(num))
                {
                    println!("{found}");
                    Ok(0)
                } else {
                    eprintln!("could not resolve to an issue");
                    Ok(1)
                }
            }
            ("pr", "view") => {
                record_gh_invocation(
                    &dir,
                    GhInvocationRecord {
                        command: "pr view".into(),
                        argv: cli_vec,
                        ..GhInvocationRecord::default()
                    },
                )?;
                let num = cli.get(2).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
                let raw = fs::read(dir.join("gh-prs.json")).unwrap_or_else(|_| b"[]".to_vec());
                let prs: Vec<Value> = serde_json::from_slice(&raw).map_err(s)?;
                if let Some(mut found) = prs.into_iter().find(|p| p["number"].as_u64() == Some(num))
                {
                    let sha = read_af_board_state(&dir)?
                        .done_sha
                        .unwrap_or_else(|| "a".repeat(40));
                    if found["headRefOid"].as_str() == Some("DYNAMIC") {
                        found["headRefOid"] = Value::String(sha.clone());
                    }
                    if let Some(checks) = found["statusCheckRollup"].as_array_mut() {
                        for chk in checks {
                            if chk["headSha"].as_str() == Some("DYNAMIC") {
                                chk["headSha"] = Value::String(sha.clone());
                            }
                        }
                    }
                    println!("{found}");
                    Ok(0)
                } else {
                    eprintln!("no pull requests found");
                    Ok(1)
                }
            }
            ("run", "list") => {
                record_gh_invocation(
                    &dir,
                    GhInvocationRecord {
                        command: "run list".into(),
                        argv: cli_vec,
                        ..GhInvocationRecord::default()
                    },
                )?;
                let sha = fval(cli, "--commit").unwrap_or_else(|| "a".repeat(40));
                println!(
                    "{}",
                    json!([{"name":"ci","status":"COMPLETED","conclusion":"SUCCESS","headSha":sha}])
                );
                Ok(0)
            }
            _ => Err(format!("unsupported fake-gh subcommand: {c0} {c1}")),
        }
    };
    run().unwrap_or_else(|e| {
        eprintln!("fake-gh error: {e}");
        1
    })
}

#[cfg(test)]
mod tests {
    use std::os::unix::fs::symlink;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    static TEST_SEQ: AtomicU64 = AtomicU64::new(1);

    fn temp_root(tag: &str) -> PathBuf {
        let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let ns = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!(
            "af-fake-cli-{tag}-{}-{seq}-{ns}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("mkdir");
        dir
    }

    #[test]
    fn write_workspace_file_blocks_absolute_parent_and_symlink_escapes() {
        let root = temp_root("confined");
        let outside = temp_root("outside");
        let cwd = root.join("repos/main");
        fs::create_dir_all(&cwd).expect("cwd");

        let abs_target = outside.join("abs.txt");
        assert!(
            write_workspace_file_confined(&root, &cwd, &abs_target.display().to_string(), "x")
                .is_err()
        );
        assert!(!abs_target.exists());

        assert!(write_workspace_file_confined(&root, &cwd, "", "x").is_err());
        assert!(write_workspace_file_confined(&root, &cwd, "../escape.txt", "x").is_err());
        assert!(write_workspace_file_confined(&root, &cwd, "sub/../../escape.txt", "x").is_err());
        assert!(write_workspace_file_confined(&root, &cwd, "./dot.txt", "x").is_err());
        assert!(!root.join("repos/escape.txt").exists());

        symlink(&outside, cwd.join("linkdir")).expect("symlink dir");
        assert!(write_workspace_file_confined(&root, &cwd, "linkdir/pwn.txt", "x").is_err());
        assert!(!outside.join("pwn.txt").exists());

        let outside_file = outside.join("target.txt");
        symlink(&outside_file, cwd.join("linkfile")).expect("symlink file");
        assert!(write_workspace_file_confined(&root, &cwd, "linkfile", "x").is_err());
        assert!(!outside_file.exists());

        assert!(write_workspace_file_confined(&root, &outside, "ok.txt", "x").is_err());

        let written = write_workspace_file_confined(&root, &cwd, "nested/report.md", "ok")
            .expect("confined write");
        assert_eq!(fs::read_to_string(written).expect("read"), "ok");

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&outside);
    }

    #[test]
    fn run_fake_cli_rejects_unknown_provider_before_audit_and_malformed_script() {
        let root = temp_root("script-and-provider");
        let state_dir = root.join("fake");
        fs::create_dir_all(&state_dir).expect("state_dir");
        let cfg = FakeCliStateConfig {
            sandbox_root: root.display().to_string(),
            providers: BTreeMap::new(),
            audit_env: true,
        };
        fs::write(
            state_dir.join("state.json"),
            serde_json::to_vec(&cfg).expect("state json"),
        )
        .expect("write state");

        let bad_args: Vec<String> = [
            "--provider",
            "../evil",
            "--state-dir",
            &state_dir.display().to_string(),
        ]
        .into_iter()
        .map(String::from)
        .collect();
        assert_ne!(run_fake_cli_main(&bad_args), 0);
        assert!(!root.join("env-names-evil.log").exists());
        assert!(!state_dir.join("env-names-../evil.log").exists());

        assert!(
            load_fake_script_rules(&state_dir.join("fake-script.json"))
                .expect("missing allowed")
                .is_empty()
        );

        let dir_as_script = state_dir.join("dir-script");
        fs::create_dir_all(&dir_as_script).expect("dir script");
        assert!(load_fake_script_rules(&dir_as_script).is_err());

        fs::write(state_dir.join("fake-script.json"), "{not-valid-json").expect("malformed");
        assert!(load_fake_script_rules(&state_dir.join("fake-script.json")).is_err());
        let ok_provider_args: Vec<String> = [
            "--provider",
            "claude",
            "--state-dir",
            &state_dir.display().to_string(),
            "--",
            "-p",
            "hi",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        assert_ne!(run_fake_cli_main(&ok_provider_args), 0);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn fake_action_serde_renames_match_wire_names() {
        assert_eq!(
            serde_json::to_string(&FakeAction::FailExit17).expect("ser"),
            r#""fail_exit_17""#
        );
        assert_eq!(
            serde_json::to_string(&FakeAction::Fail429RateLimit).expect("ser"),
            r#""fail_429_rate_limit""#
        );
        assert_eq!(
            serde_json::from_str::<FakeAction>(r#""fail_exit_17""#).expect("de"),
            FakeAction::FailExit17
        );
        assert_eq!(
            serde_json::from_str::<FakeAction>(r#""fail_429_rate_limit""#).expect("de"),
            FakeAction::Fail429RateLimit
        );
    }

    #[test]
    fn run_fake_af_records_decl_check_and_start() {
        let root = temp_root("fake-af");
        let state_dir = root.join("fake");
        fs::create_dir_all(&state_dir).expect("state_dir");
        let cfg = FakeCliStateConfig {
            sandbox_root: root.display().to_string(),
            providers: BTreeMap::new(),
            audit_env: false,
        };
        fs::write(
            state_dir.join("state.json"),
            serde_json::to_vec(&cfg).expect("state json"),
        )
        .expect("write state");
        let yaml_path = root.join("flow.yaml");
        fs::write(
            &yaml_path,
            "id: j3-flow\nversion: 1\nkind: graph\nentry: plan\nnodes:\n  plan: {kind: plan}\n  done: {kind: done, disposition: pr}\n",
        )
        .expect("write yaml");
        let sd = state_dir.display().to_string();
        let yp = yaml_path.display().to_string();
        let decl_args: Vec<String> = [
            "--state-dir",
            sd.as_str(),
            "--",
            "decl",
            "check",
            "composition",
            yp.as_str(),
        ]
        .into_iter()
        .map(String::from)
        .collect();
        assert_eq!(run_fake_af_main(&decl_args), 0);
        let start_args: Vec<String> = [
            "--state-dir",
            sd.as_str(),
            "--",
            "start",
            "--composition",
            "j3-flow",
            "--provider",
            "claude",
            "run",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        assert_eq!(run_fake_af_main(&start_args), 0);
        let recs =
            read_af_invocations_jsonl(&state_dir.join("af-invocations.jsonl")).expect("read");
        assert_eq!(recs.len(), 2);
        assert_eq!(recs[0].command, "decl check composition");
        assert_eq!(recs[0].composition.as_deref(), Some("j3-flow"));
        assert_eq!(recs[1].command, "start");
        assert_eq!(recs[1].provider.as_deref(), Some("claude"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn run_fake_af_start_records_identical_model_and_effort_for_linux_and_macos_exec_args() {
        let root = temp_root("fake-af-macos-exec-arg");
        let state_dir = root.join("fake");
        fs::create_dir_all(&state_dir).expect("state_dir");
        let cfg = FakeCliStateConfig {
            sandbox_root: root.display().to_string(),
            providers: BTreeMap::new(),
            audit_env: false,
        };
        fs::write(
            state_dir.join("state.json"),
            serde_json::to_vec(&cfg).expect("state json"),
        )
        .expect("write state");
        let sd = state_dir.display().to_string();
        let make_args = |tail: &[&str]| -> Vec<String> {
            ["--state-dir", sd.as_str(), "--"]
                .into_iter()
                .chain(tail.iter().copied())
                .map(String::from)
                .collect()
        };

        assert_eq!(
            run_fake_af_main(&make_args(&[
                "start",
                "--composition",
                "j3-custom-flow",
                "--provider",
                "claude",
                "--model",
                "worker=claude-sonnet-4-6",
                "--effort",
                "worker=low",
                "Execute j3-custom-flow",
            ])),
            0
        );
        assert_eq!(
            run_fake_af_main(&make_args(&[
                "start",
                "--composition",
                "j3-custom-flow",
                "--provider",
                "claude",
                "--exec-arg",
                "--permission-mode",
                "--exec-arg",
                "auto",
                "--exec-arg",
                "--model",
                "--exec-arg",
                "claude-sonnet-4-6",
                "--exec-arg",
                "--effort",
                "--exec-arg",
                "low",
                "Execute j3-custom-flow",
            ])),
            0
        );
        assert_eq!(
            run_fake_af_main(&make_args(&[
                "start",
                "--composition",
                "j3-custom-flow",
                "--provider",
                "codex",
                "--model",
                "worker=gpt-5.4",
                "--effort",
                "worker=high",
                "Execute codex",
            ])),
            0
        );
        assert_eq!(
            run_fake_af_main(&make_args(&[
                "start",
                "--composition",
                "j3-custom-flow",
                "--provider",
                "codex",
                "--exec-arg",
                "-c",
                "--exec-arg",
                "sandbox_mode=\"workspace-write\"",
                "--exec-arg",
                "-c",
                "--exec-arg",
                "approval_policy=\"never\"",
                "--exec-arg",
                "-m",
                "--exec-arg",
                "gpt-5.4",
                "--exec-arg",
                "-c",
                "--exec-arg",
                "model_reasoning_effort=\"high\"",
                "Execute codex",
            ])),
            0
        );
        assert_eq!(
            run_fake_af_main(&make_args(&[
                "start",
                "--composition",
                "j3-custom-flow",
                "--provider",
                "claude",
                "--exec-arg",
                "--permission-mode",
                "--exec-arg",
                "auto",
                "No model pin",
            ])),
            0
        );

        assert_ne!(
            run_fake_af_main(&make_args(&[
                "start",
                "--provider",
                "claude",
                "--unknown-flag",
                "x",
                "bad top flag",
            ])),
            0
        );
        assert_ne!(
            run_fake_af_main(&make_args(&[
                "start",
                "--provider",
                "claude",
                "--exec-arg",
                "--unknown-cli-flag",
                "bad exec flag",
            ])),
            0
        );
        assert_ne!(
            run_fake_af_main(&make_args(&[
                "start",
                "--provider",
                "claude",
                "--exec-arg",
                "--model",
                "dangling model flag",
            ])),
            0
        );

        let recs =
            read_af_invocations_jsonl(&state_dir.join("af-invocations.jsonl")).expect("read");
        assert_eq!(recs.len(), 5);
        assert_eq!(recs[0].model.as_deref(), Some("worker=claude-sonnet-4-6"));
        assert_eq!(recs[0].effort.as_deref(), Some("worker=low"));
        assert_eq!(recs[1].model, recs[0].model);
        assert_eq!(recs[1].effort, recs[0].effort);
        assert_eq!(recs[2].model.as_deref(), Some("worker=gpt-5.4"));
        assert_eq!(recs[2].effort.as_deref(), Some("worker=high"));
        assert_eq!(recs[3].model, recs[2].model);
        assert_eq!(recs[3].effort, recs[2].effort);
        assert_eq!(recs[4].model, None);
        assert_eq!(recs[4].effort, None);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn build_fake_cost_payload_handles_known_default_override_and_unknown() {
        let legacy: FakeAfBoardState =
            serde_json::from_str(r#"{"mode":"live","runSeq":2,"activeRun":"run-live"}"#)
                .expect("legacy af-board.json");
        assert!(!legacy.cost_unknown);
        assert_eq!(legacy.cost_usd, None);

        let default_cli = vec!["cost".into(), "--by".into(), "run".into()];
        let default_payload =
            build_fake_cost_payload(&default_cli, &FakeAfBoardState::default()).expect("default");
        assert_eq!(default_payload["format"], "af-cost/1");
        assert_eq!(default_payload["currency"], "USD");
        assert_eq!(default_payload["by"], "run");
        assert_eq!(default_payload["summary"]["calls"], 0);
        assert_eq!(default_payload["summary"]["usd"], 0.0);
        assert_eq!(default_payload["summary"]["known_usd"], 0.0);
        assert_eq!(default_payload["summary"]["usd_missing"], 0);
        assert_eq!(default_payload["calls"], json!([]));
        assert_eq!(default_payload["groups"], json!([]));

        let mut board_usd = FakeAfBoardState {
            active_run: Some("run-board".into()),
            cost_usd: Some(2.75),
            ..FakeAfBoardState::default()
        };
        let run_cli = vec![
            "cost".into(),
            "--run".into(),
            "run-flag".into(),
            "--by".into(),
            "run".into(),
        ];
        let run_payload = build_fake_cost_payload(&run_cli, &board_usd).expect("run override");
        assert_eq!(run_payload["summary"]["calls"], 1);
        assert_eq!(run_payload["summary"]["usd"], 2.75);
        assert_eq!(run_payload["summary"]["known_usd"], 2.75);
        assert_eq!(run_payload["summary"]["usd_missing"], 0);
        assert_eq!(
            run_payload["calls"],
            json!([{"run": "run-flag", "usd": 2.75}])
        );
        assert_eq!(
            run_payload["groups"],
            json!([{"key": "run-flag", "usd": 2.75, "known_usd": 2.75, "usd_missing": 0}])
        );

        let day_cli = vec!["cost".into(), "--by".into(), "day".into()];
        let day_payload = build_fake_cost_payload(&day_cli, &board_usd).expect("by day");
        assert_eq!(day_payload["by"], "day");
        assert_eq!(
            day_payload["calls"],
            json!([{"run": "run-board", "usd": 2.75}])
        );
        assert_eq!(day_payload["groups"], json!([]));

        board_usd.cost_usd = Some(-0.0);
        let neg_zero_payload = build_fake_cost_payload(&default_cli, &board_usd).expect("neg zero");
        assert_eq!(neg_zero_payload["summary"]["usd"], 0.0);

        board_usd.cost_usd = Some(-1.0);
        assert!(build_fake_cost_payload(&default_cli, &board_usd).is_err());
        board_usd.cost_usd = Some(f64::NAN);
        assert!(build_fake_cost_payload(&default_cli, &board_usd).is_err());

        let unknown_board = FakeAfBoardState {
            active_run: Some("run-unk".into()),
            cost_unknown: true,
            cost_usd: Some(5.0),
            ..FakeAfBoardState::default()
        };
        let unknown_payload =
            build_fake_cost_payload(&default_cli, &unknown_board).expect("unknown");
        assert_eq!(unknown_payload["format"], "af-cost/1");
        assert_eq!(unknown_payload["currency"], "USD");
        assert_eq!(unknown_payload["by"], "run");
        assert_eq!(unknown_payload["summary"]["calls"], 1);
        assert!(unknown_payload["summary"]["usd"].is_null());
        assert_eq!(unknown_payload["summary"]["known_usd"], 0.0);
        assert_eq!(unknown_payload["summary"]["usd_missing"], 1);
        assert_eq!(
            unknown_payload["calls"],
            json!([{"run": "run-unk", "usd": Value::Null}])
        );
        assert_eq!(unknown_payload["groups"], json!([]));
    }

    #[test]
    fn run_fake_af_cost_returns_zero_when_valid_and_nonzero_on_invalid_cost_usd() {
        let root = temp_root("fake-af-cost");
        let state_dir = root.join("fake");
        fs::create_dir_all(&state_dir).expect("state_dir");
        let cfg = FakeCliStateConfig {
            sandbox_root: root.display().to_string(),
            providers: BTreeMap::new(),
            audit_env: false,
        };
        fs::write(
            state_dir.join("state.json"),
            serde_json::to_vec(&cfg).expect("state json"),
        )
        .expect("write state");
        let sd = state_dir.display().to_string();
        let cost_args: Vec<String> = [
            "--state-dir",
            sd.as_str(),
            "--",
            "cost",
            "--since",
            "2026-01-01T00:00:00Z",
            "--by",
            "run",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        assert_eq!(run_fake_af_main(&cost_args), 0);

        update_af_board_state(&state_dir, |board| {
            board.cost_unknown = true;
        })
        .expect("update unknown");
        assert_eq!(run_fake_af_main(&cost_args), 0);

        update_af_board_state(&state_dir, |board| {
            board.cost_unknown = false;
            board.cost_usd = Some(-2.0);
        })
        .expect("update invalid");
        assert_ne!(run_fake_af_main(&cost_args), 0);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn codex_mcp_endpoints_scope_tokens_by_declared_bearer_token_env_var() {
        let cv: Vec<String> = [
            "mcp_servers.afdesk_ro.url=\"http://127.0.0.1:4100/mcp\"",
            "mcp_servers.afdesk_ro.bearer_token_env_var=\"AFDESK_RO_TOKEN\"",
            "mcp_servers.unconfigured.url=\"http://127.0.0.1:4101/mcp\"",
            "mcp_servers.forbidden.url=\"http://127.0.0.1:4102/mcp\"",
            "mcp_servers.forbidden.bearer_token_env_var=\"ANTHROPIC_API_KEY\"",
        ]
        .into_iter()
        .map(String::from)
        .collect();
        let CodexMcpEndpoints { urls, endpoints } = extract_codex_mcp_endpoints(&cv, |k| match k {
            "AFDESK_RO_TOKEN" => Some("ro-secret".into()),
            "ANTHROPIC_API_KEY" => Some("paid-secret".into()),
            _ => None,
        });
        assert_eq!(urls.len(), 3);
        assert_eq!(
            endpoints.get("afdesk_ro"),
            Some(&("http://127.0.0.1:4100/mcp".into(), Some("ro-secret".into())))
        );
        assert_eq!(
            endpoints.get("unconfigured"),
            Some(&("http://127.0.0.1:4101/mcp".into(), None))
        );
        assert_eq!(
            endpoints.get("forbidden"),
            Some(&("http://127.0.0.1:4102/mcp".into(), None))
        );
    }

    #[test]
    fn fake_cli_records_claude_and_codex_full_bypass_flags() {
        const CLAUDE_BYPASS: &str = "--dangerously-skip-permissions";
        const CODEX_BYPASS: &str = "--dangerously-bypass-approvals-and-sandbox";

        let root = temp_root("bypass-flags");
        let state_dir = root.join("fake");
        fs::create_dir_all(&state_dir).expect("state_dir");
        let cfg = FakeCliStateConfig {
            sandbox_root: root.display().to_string(),
            providers: BTreeMap::from([
                ("claude".into(), FakeProviderSpec::default()),
                ("codex".into(), FakeProviderSpec::default()),
                ("agy".into(), FakeProviderSpec::default()),
            ]),
            audit_env: false,
        };
        fs::write(
            state_dir.join("state.json"),
            serde_json::to_vec(&cfg).expect("state json"),
        )
        .expect("write state");
        fs::write(state_dir.join("invocations.jsonl"), "").expect("init jsonl");
        let sd = state_dir.display().to_string();
        let to_vec = |items: &[&str]| items.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();

        for probe in [
            vec![
                "--provider",
                "claude",
                "--state-dir",
                &sd,
                "--",
                "--version",
            ],
            vec![
                "--provider",
                "claude",
                "--state-dir",
                &sd,
                "--",
                "auth",
                "status",
            ],
            vec!["--provider", "codex", "--state-dir", &sd, "--", "--version"],
            vec![
                "--provider",
                "codex",
                "--state-dir",
                &sd,
                "--",
                "login",
                "status",
            ],
            vec!["--provider", "agy", "--state-dir", &sd, "--", "--version"],
        ] {
            assert_eq!(run_fake_cli_main(&to_vec(&probe)), 0, "{probe:?}");
        }
        assert!(
            read_invocations_strict(&state_dir.join("invocations.jsonl"))
                .expect("strict read")
                .is_empty()
        );

        let eq_setting = format!("--settings={CLAUDE_BYPASS}");
        assert_eq!(
            run_fake_cli_main(&to_vec(&[
                "--provider",
                "claude",
                "--state-dir",
                &sd,
                "--",
                "-p",
                "safe claude",
                "--output-format",
                "stream-json",
                "--settings",
                CLAUDE_BYPASS,
                "--setting-sources",
                CLAUDE_BYPASS,
                "--disallowedTools",
                CLAUDE_BYPASS,
                &eq_setting,
                "--permission-mode",
                "dontAsk",
                "--",
                CLAUDE_BYPASS,
            ])),
            0
        );
        assert_eq!(
            run_fake_cli_main(&to_vec(&[
                "--provider",
                "claude",
                "--state-dir",
                &sd,
                "--",
                "-p",
                "bypass claude",
                "--output-format",
                "stream-json",
                "--verbose",
                "--strict-mcp-config",
                "--settings",
                "{}",
                "--model",
                "claude-sonnet-4-6",
                CLAUDE_BYPASS,
            ])),
            0
        );
        let eq_disable = format!("--disable={CODEX_BYPASS}");
        assert_eq!(
            run_fake_cli_main(&to_vec(&[
                "--provider",
                "codex",
                "--state-dir",
                &sd,
                "--",
                "exec",
                "--json",
                "--skip-git-repo-check",
                "--disable",
                CODEX_BYPASS,
                &eq_disable,
                "--",
                CODEX_BYPASS,
            ])),
            0
        );
        assert_eq!(
            run_fake_cli_main(&to_vec(&[
                "--provider",
                "codex",
                "--state-dir",
                &sd,
                "--",
                "exec",
                "resume",
                CODEX_BYPASS,
                "th-1",
                "prompt",
            ])),
            0
        );
        assert_eq!(
            run_fake_cli_main(&to_vec(&[
                "--provider",
                "codex",
                "--state-dir",
                &sd,
                "--",
                "exec",
                "--json",
                CODEX_BYPASS,
            ])),
            0
        );
        assert_eq!(
            run_fake_cli_main(&to_vec(&[
                "--provider",
                "codex",
                "--state-dir",
                &sd,
                "--",
                "--search",
                "exec",
                "resume",
                "th-2",
                "--json",
                "--skip-git-repo-check",
                "--disable",
                "browser_use",
                "-m",
                "gpt-5.4",
                CODEX_BYPASS,
                "--",
                "bot prompt",
            ])),
            0
        );

        let recs = read_invocations_strict(&state_dir.join("invocations.jsonl")).expect("read");
        assert_eq!(recs.len(), 6);

        assert_eq!(recs[0].provider, "claude");
        assert!(recs[0].bypass_flags.is_empty());
        assert!(!recs[0].sandbox_flags.iter().any(|f| f == CLAUDE_BYPASS));

        assert_eq!(recs[1].provider, "claude");
        assert_eq!(recs[1].bypass_flags, vec![CLAUDE_BYPASS]);
        assert!(!recs[1].sandbox_flags.iter().any(|f| f == CLAUDE_BYPASS));

        assert_eq!(recs[2].provider, "codex");
        assert!(recs[2].bypass_flags.is_empty());
        assert!(!recs[2].sandbox_flags.iter().any(|f| f == CODEX_BYPASS));

        assert_eq!(recs[3].provider, "codex");
        assert_eq!(recs[3].bypass_flags, vec![CODEX_BYPASS]);
        assert!(!recs[3].sandbox_flags.iter().any(|f| f == CODEX_BYPASS));

        assert_eq!(recs[4].provider, "codex");
        assert_eq!(recs[4].bypass_flags, vec![CODEX_BYPASS]);
        assert!(!recs[4].sandbox_flags.iter().any(|f| f == CODEX_BYPASS));

        assert_eq!(recs[5].provider, "codex");
        assert_eq!(recs[5].bypass_flags, vec![CODEX_BYPASS]);
        assert!(!recs[5].sandbox_flags.iter().any(|f| f == CODEX_BYPASS));

        assert!(read_invocations_strict(&state_dir.join("missing.jsonl")).is_err());
        let dir_path = state_dir.join("dir-not-file");
        fs::create_dir_all(&dir_path).expect("dir");
        assert!(read_invocations_strict(&dir_path).is_err());
        let sym_path = state_dir.join("sym.jsonl");
        symlink(state_dir.join("invocations.jsonl"), &sym_path).expect("sym");
        assert!(read_invocations_strict(&sym_path).is_err());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn fake_cli_records_codex_app_server_turn_start_and_fails_closed_on_unknown_non_turn() {
        let root = std::env::temp_dir().join(format!(
            "af-fake-cli-pr6-guard-{}",
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let state_dir = root.join("state");
        fs::create_dir_all(&state_dir).expect("mkdir");
        let cfg = FakeCliStateConfig {
            sandbox_root: root.display().to_string(),
            audit_env: false,
            providers: BTreeMap::from([(
                "codex".to_string(),
                FakeProviderSpec {
                    mode: FakeAction::Ok,
                    response_text: None,
                },
            )]),
        };
        fs::write(
            state_dir.join("state.json"),
            serde_json::to_string(&cfg).expect("cfg"),
        )
        .expect("write state");
        fs::write(state_dir.join("script.json"), "[]").expect("write script");
        fs::write(state_dir.join("invocations.jsonl"), "").expect("init inv");

        let to_vec = |xs: &[&str]| xs.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        let sd = state_dir.display().to_string();

        assert_eq!(
            run_fake_cli_main(&to_vec(&[
                "--provider",
                "codex",
                "--state-dir",
                &sd,
                "--",
                "--version",
            ])),
            0
        );
        assert!(
            read_invocations_strict(&state_dir.join("invocations.jsonl"))
                .expect("strict read")
                .is_empty()
        );

        let ctx = CliCtx {
            dir: &state_dir,
            cfg: &cfg,
            rules: &[],
        };
        let rpc_input = concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"turn/start","params":{"model":"gpt-5.4","input":[{"type":"text","text":"DRAW_IMAGE_TEST"}]}}"#,
            "\n"
        );
        let mut rpc_out = Vec::new();
        assert_eq!(
            run_codex_app_server_io(&ctx, std::io::Cursor::new(rpc_input), &mut rpc_out)
                .expect("app-server io"),
            0
        );
        let recs_after_rpc =
            read_invocations_strict(&state_dir.join("invocations.jsonl")).expect("read rpc inv");
        assert_eq!(recs_after_rpc.len(), 1);
        assert_eq!(recs_after_rpc[0].provider, "codex");
        assert_eq!(recs_after_rpc[0].model.as_deref(), Some("gpt-5.4"));
        assert_eq!(recs_after_rpc[0].prompt_text, "DRAW_IMAGE_TEST");

        assert_ne!(
            run_fake_cli_main(&to_vec(&[
                "--provider",
                "codex",
                "--state-dir",
                &sd,
                "--",
                "unknown-subcommand",
                "payload",
            ])),
            0
        );
        let recs_after_bad =
            read_invocations_strict(&state_dir.join("invocations.jsonl")).expect("read bad inv");
        assert_eq!(recs_after_bad.len(), 2);
        assert!(recs_after_bad[1].prompt_text.contains("unknown-subcommand"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn codex_app_server_reports_codex_home_and_isolates_canary_dirs() {
        let root = temp_root("codex-home-isolation");
        let state_dir = root.join("fake");
        let seeded_home = root.join("profiles/acc-x1");
        let canary_home = root.join("canary");
        fs::create_dir_all(&state_dir).expect("mkdir state");
        fs::create_dir_all(&seeded_home).expect("mkdir seeded");
        fs::create_dir_all(&canary_home).expect("mkdir canary");
        fs::write(seeded_home.join("credentials.json"), br#"{"token":"ok"}"#).expect("seed creds");
        fs::write(
            canary_home.join("config.toml"),
            b"cli_auth_credentials_store = \"keyring\"\n",
        )
        .expect("canary config");

        assert!(codex_home_is_authenticated_at(None));
        assert!(codex_home_is_authenticated_at(seeded_home.to_str()));
        assert!(!codex_home_is_authenticated_at(canary_home.to_str()));

        let cfg = FakeCliStateConfig {
            sandbox_root: root.display().to_string(),
            providers: BTreeMap::new(),
            audit_env: false,
        };
        let ctx = CliCtx {
            dir: &state_dir,
            cfg: &cfg,
            rules: &[],
        };
        let rpc_input = concat!(
            r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":2,"method":"config/read","params":{}}"#,
            "\n",
            r#"{"jsonrpc":"2.0","id":3,"method":"account/read","params":{}}"#,
            "\n"
        );

        let mut seeded_out = Vec::new();
        assert_eq!(
            run_codex_app_server_io_with_home(
                &ctx,
                std::io::Cursor::new(rpc_input),
                &mut seeded_out,
                seeded_home.to_str()
            )
            .expect("seeded rpc"),
            0
        );
        let seeded_lines: Vec<Value> = String::from_utf8(seeded_out)
            .expect("utf8")
            .lines()
            .map(|l| serde_json::from_str(l).expect("json"))
            .collect();
        assert_eq!(
            seeded_lines[0]["result"]["codexHome"].as_str(),
            seeded_home.to_str()
        );
        assert_eq!(
            seeded_lines[1]["result"]["config"]["cli_auth_credentials_store"],
            "auto"
        );
        assert_eq!(
            seeded_lines[2]["result"]["account"]["email"],
            "acc-x1@fake.local"
        );
        assert_eq!(seeded_lines[2]["result"]["account"]["userId"], "uid-acc-x1");
        assert_eq!(seeded_lines[2]["result"]["requiresOpenaiAuth"], true);

        let mut canary_out = Vec::new();
        assert_eq!(
            run_codex_app_server_io_with_home(
                &ctx,
                std::io::Cursor::new(rpc_input),
                &mut canary_out,
                canary_home.to_str()
            )
            .expect("canary rpc"),
            0
        );
        let canary_lines: Vec<Value> = String::from_utf8(canary_out)
            .expect("utf8")
            .lines()
            .map(|l| serde_json::from_str(l).expect("json"))
            .collect();
        assert_eq!(
            canary_lines[0]["result"]["codexHome"].as_str(),
            canary_home.to_str()
        );
        assert_eq!(
            canary_lines[1]["result"]["config"]["cli_auth_credentials_store"],
            "keyring"
        );
        assert!(canary_lines[2]["result"]["account"].is_null());
        assert_eq!(canary_lines[2]["result"]["requiresOpenaiAuth"], true);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn fake_cli_records_cursor_turns_and_probes() {
        let root = temp_root("cursor-provider");
        let state_dir = root.join("fake");
        fs::create_dir_all(&state_dir).expect("state_dir");
        let cfg = FakeCliStateConfig {
            sandbox_root: root.display().to_string(),
            providers: BTreeMap::from([("cursor".into(), FakeProviderSpec::default())]),
            audit_env: false,
        };
        fs::write(
            state_dir.join("state.json"),
            serde_json::to_vec(&cfg).expect("state json"),
        )
        .expect("write state");
        fs::write(state_dir.join("invocations.jsonl"), "").expect("init jsonl");
        let sd = state_dir.display().to_string();
        let to_vec = |items: &[&str]| items.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();

        assert_eq!(
            run_fake_cli_main(&to_vec(&[
                "--provider",
                "cursor",
                "--state-dir",
                &sd,
                "--",
                "--version",
            ])),
            0
        );
        assert!(
            read_invocations_strict(&state_dir.join("invocations.jsonl"))
                .expect("strict read")
                .is_empty()
        );

        assert_eq!(
            run_fake_cli_main(&to_vec(&[
                "--provider",
                "cursor",
                "--state-dir",
                &sd,
                "--",
                "-p",
                "cursor prompt text",
                "--output-format",
                "json",
                "--model",
                "cursor-fast",
                "--mode",
                "plan",
            ])),
            0
        );

        assert_ne!(
            run_fake_cli_main(&to_vec(&[
                "--provider",
                "cursor",
                "--state-dir",
                &sd,
                "--",
                "unknown-subcommand",
                "payload",
            ])),
            0
        );

        let recs = read_invocations_strict(&state_dir.join("invocations.jsonl")).expect("read");
        assert_eq!(recs.len(), 2);
        assert_eq!(recs[0].provider, "cursor");
        assert_eq!(recs[0].prompt_text, "cursor prompt text");
        assert_eq!(recs[0].model.as_deref(), Some("cursor-fast"));
        assert!(recs[0].sandbox_flags.iter().any(|f| f == "--mode=plan"));
        assert_eq!(recs[1].provider, "cursor");
        assert!(recs[1].prompt_text.contains("unknown-subcommand"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn fake_cli_claude_prompt_reads_stdin_user_frame_only_for_stream_json_input() {
        let to_vec = |items: &[&str]| items.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
        let frame = format!(
            "{}\n",
            json!({"type": "user", "message": {"role": "user", "content": "stdin prompt"}})
        );
        let supervised = to_vec(&[
            "-p",
            "--output-format",
            "stream-json",
            "--input-format",
            "stream-json",
        ]);
        assert_eq!(
            claude_prompt_text(&supervised, frame.as_bytes()).expect("stdin prompt"),
            "stdin prompt"
        );
        let mut duplicated = supervised.clone();
        duplicated.insert(1, "stdin prompt".to_string());
        assert_eq!(
            claude_prompt_text(&duplicated, frame.as_bytes()).expect("duplicated prompt"),
            "stdin prompt\nstdin prompt"
        );
        let piped = to_vec(&["-p", "--output-format", "stream-json"]);
        assert_eq!(
            claude_prompt_text(&piped, "piped prompt\nsecond line".as_bytes())
                .expect("piped prompt"),
            "piped prompt\nsecond line"
        );
        let argv_only = to_vec(&["-p", "argv prompt", "--output-format", "stream-json"]);
        assert_eq!(
            claude_prompt_text(&argv_only, frame.as_bytes()).expect("argv prompt"),
            "argv prompt"
        );
    }

    #[test]
    fn fake_cli_refuses_empty_piped_text() {
        let to_vec = |items: &[&str]| items.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();
        let claude = to_vec(&["-p", "--output-format", "stream-json"]);
        let codex = to_vec(&["exec", "--json", "-"]);
        let refused = Err(EMPTY_INPUT.to_string());
        assert_eq!(claude_prompt_text(&claude, "".as_bytes()), refused);
        assert_eq!(codex_prompt_text(&codex, "".as_bytes()), refused);
        assert_eq!(
            codex_prompt_text(&codex, " --help\ntwo\n".as_bytes()),
            Ok(" --help\ntwo\n".to_string())
        );
    }

    #[test]
    fn fake_cli_claude_print_flag_handles_bypass_and_probe_args() {
        const CLAUDE_BYPASS: &str = "--dangerously-skip-permissions";
        let root = temp_root("claude-print-flag");
        let state_dir = root.join("fake");
        fs::create_dir_all(&state_dir).expect("state_dir");
        let cfg = FakeCliStateConfig {
            sandbox_root: root.display().to_string(),
            providers: BTreeMap::from([("claude".into(), FakeProviderSpec::default())]),
            audit_env: false,
        };
        fs::write(
            state_dir.join("state.json"),
            serde_json::to_vec(&cfg).expect("state json"),
        )
        .expect("write state");
        fs::write(state_dir.join("invocations.jsonl"), "").expect("init jsonl");
        let sd = state_dir.display().to_string();
        let to_vec = |items: &[&str]| items.iter().map(|s| (*s).to_string()).collect::<Vec<_>>();

        assert_eq!(
            run_fake_cli_main(&to_vec(&[
                "--provider",
                "claude",
                "--state-dir",
                &sd,
                "--",
                "-p",
                CLAUDE_BYPASS,
                "--output-format",
                "stream-json",
                "real prompt",
            ])),
            0
        );

        assert_eq!(
            run_fake_cli_main(&to_vec(&[
                "--provider",
                "claude",
                "--state-dir",
                &sd,
                "--",
                "-p",
                "--version",
            ])),
            0
        );

        assert_eq!(
            run_fake_cli_main(&to_vec(&[
                "--provider",
                "claude",
                "--state-dir",
                &sd,
                "--",
                "-p",
                "--",
                "--version",
            ])),
            0
        );

        assert_eq!(
            run_fake_cli_main(&to_vec(&[
                "--provider",
                "claude",
                "--state-dir",
                &sd,
                "--",
                "-p",
                "--output-format",
                "stream-json",
                "--model",
                "claude-sonnet-4-6",
                "--help",
            ])),
            0
        );

        assert_eq!(
            run_fake_cli_main(&to_vec(&[
                "--provider",
                "claude",
                "--state-dir",
                &sd,
                "--",
                "-p",
                "--",
                CLAUDE_BYPASS,
            ])),
            0
        );

        let recs = read_invocations_strict(&state_dir.join("invocations.jsonl")).expect("read");
        assert_eq!(recs.len(), 5);

        assert_eq!(recs[0].provider, "claude");
        assert_eq!(recs[0].bypass_flags, vec![CLAUDE_BYPASS]);
        assert_eq!(recs[0].prompt_text, "real prompt");

        assert_eq!(recs[1].provider, "claude");
        assert!(recs[1].bypass_flags.is_empty());

        assert_eq!(recs[2].provider, "claude");
        assert_eq!(recs[2].prompt_text, "--version");
        assert!(recs[2].bypass_flags.is_empty());

        assert_eq!(recs[3].provider, "claude");
        assert_eq!(recs[3].model.as_deref(), Some("claude-sonnet-4-6"));

        assert_eq!(recs[4].provider, "claude");
        assert_eq!(recs[4].prompt_text, CLAUDE_BYPASS);
        assert!(recs[4].bypass_flags.is_empty());

        let _ = fs::remove_dir_all(&root);
    }
}
