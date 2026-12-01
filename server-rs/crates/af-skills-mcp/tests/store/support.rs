use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, Output, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};

use af_skill_bundle::tree::sha256_lower_hex;
use serde_json::{Value, json};

pub const PROTOCOL_META_KEY: &str = "io.modelcontextprotocol/protocolVersion";
pub const PROTOCOL_VERSION: &str = "2026-07-28";
#[cfg(feature = "sep2640-beta")]
pub const TOKEN: &str = "store-test-token-Q7x";
pub const CHANNEL: &str = "stable";

static SEQ: AtomicU64 = AtomicU64::new(0);

pub struct TestDir(PathBuf);

impl TestDir {
    pub fn new(label: &str) -> Self {
        let seq = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
            .join(format!("desk-store-{label}-{}-{seq}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create test dir");
        Self(dir)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }

    pub fn store(&self) -> PathBuf {
        self.0.join("store")
    }

    pub fn source_root(&self) -> PathBuf {
        self.0.join("src")
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[cfg(unix)]
fn make_writable(path: &Path) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(path, fs::Permissions::from_mode(0o644))
}

#[cfg(not(unix))]
fn make_writable(path: &Path) -> std::io::Result<()> {
    let mut permissions = fs::metadata(path)?.permissions();
    permissions.set_readonly(false);
    fs::set_permissions(path, permissions)
}

pub fn overwrite(path: impl AsRef<Path>, bytes: impl AsRef<[u8]>) -> std::io::Result<()> {
    let path = path.as_ref();
    if path.exists() {
        make_writable(path)?;
    }
    fs::write(path, bytes)
}

pub fn skill_md(name: &str, body: &str) -> String {
    format!("---\nname: {name}\ndescription: Skill {name} for store tests\n---\n# {name}\n{body}\n")
}

pub fn make_skill(root: &Path, name: &str, body: &str, extra: &[(&str, &[u8])]) -> PathBuf {
    let dir = root.join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("skill dir");
    fs::write(dir.join("SKILL.md"), skill_md(name, body)).expect("SKILL.md");
    for (rel, bytes) in extra {
        let path = dir.join(rel);
        fs::create_dir_all(path.parent().expect("parent")).expect("mkdir");
        fs::write(path, bytes).expect("write extra");
    }
    dir
}

#[cfg(feature = "sep2640-beta")]
pub fn make_skill_with_md(root: &Path, name: &str, markdown: &str) -> PathBuf {
    let dir = root.join(name);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("skill dir");
    fs::write(dir.join("SKILL.md"), markdown).expect("SKILL.md");
    dir
}

#[cfg(feature = "sep2640-beta")]
pub fn replace_with_binary(dir: &TestDir, name: &str, version: &str, rel: &str, bytes: &[u8]) {
    let base = dir.store().join(format!("releases/{name}/{version}"));
    overwrite(base.join("files").join(rel), bytes).expect("write binary file");
    let mut manifest: Value =
        serde_json::from_slice(&fs::read(base.join("release.json")).expect("release.json"))
            .expect("manifest json");
    let entry = manifest["files"]
        .as_array_mut()
        .expect("files")
        .iter_mut()
        .find(|entry| entry["path"] == rel)
        .expect("entry for the replaced file");
    entry["sha256"] = json!(sha256_lower_hex(bytes));
    entry["size"] = json!(bytes.len());
    overwrite(
        base.join("release.json"),
        serde_json::to_vec_pretty(&manifest).expect("encode"),
    )
    .expect("rewrite release.json");
}

pub fn cli(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_desk-skills"))
        .args(args)
        .env_clear()
        .stdin(Stdio::null())
        .output()
        .expect("run desk-skills")
}

pub fn stdout_json(output: &Output) -> Value {
    assert!(
        output.status.success(),
        "command failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    serde_json::from_slice(&output.stdout).expect("stdout json")
}

pub fn stderr_text(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

pub fn path_str(path: &Path) -> &str {
    path.to_str().expect("utf-8 path")
}

pub fn release_add(store: &Path, from: &Path, version: &str) -> Output {
    cli(&[
        "release",
        "add",
        "--store",
        path_str(store),
        "--from",
        path_str(from),
        "--version",
        version,
    ])
}

pub fn channel_set(store: &Path, skill: &str, version: &str, expect: u64) -> Output {
    cli(&[
        "channel",
        "set",
        "--store",
        path_str(store),
        "--channel",
        CHANNEL,
        "--skill",
        skill,
        "--version",
        version,
        "--expect-revision",
        &expect.to_string(),
    ])
}

pub fn publish(dir: &TestDir, name: &str, version: &str, body: &str, extra: &[(&str, &[u8])]) {
    let src = make_skill(&dir.source_root(), name, body, extra);
    let out = release_add(&dir.store(), &src, version);
    assert!(out.status.success(), "{}", stderr_text(&out));
}

pub fn activate(dir: &TestDir, name: &str, version: &str, expect: u64) {
    let out = channel_set(&dir.store(), name, version, expect);
    assert!(out.status.success(), "{}", stderr_text(&out));
}

pub fn tree_snapshot(root: &Path) -> BTreeMap<PathBuf, Option<Vec<u8>>> {
    let mut out = BTreeMap::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries {
            let path = entry.expect("entry").path();
            if path.is_dir() {
                out.insert(path.clone(), None);
                stack.push(path);
            } else {
                let bytes = fs::read(&path).expect("read");
                out.insert(path, Some(bytes));
            }
        }
    }
    out
}

#[cfg(feature = "sep2640-beta")]
pub fn native_uri(version: &str, name: &str, rel: &str) -> String {
    format!("skill://desk/releases/{version}/{name}/{rel}")
}

pub fn digest_of(bytes: &[u8]) -> String {
    format!("sha256:{}", sha256_lower_hex(bytes))
}

#[cfg(feature = "sep2640-beta")]
pub fn base64_decode(encoded: &str) -> Vec<u8> {
    let value = |b: u8| match b {
        b'A'..=b'Z' => b - b'A',
        b'a'..=b'z' => b - b'a' + 26,
        b'0'..=b'9' => b - b'0' + 52,
        b'+' => 62,
        b'/' => 63,
        other => panic!("bad base64 byte {other}"),
    };
    let bytes = encoded.as_bytes();
    assert_eq!(bytes.len() % 4, 0, "base64 length");
    let mut out = Vec::new();
    for chunk in bytes.chunks(4) {
        let pad = chunk.iter().filter(|b| **b == b'=').count();
        let mut acc = 0u32;
        for &b in &chunk[..4 - pad] {
            acc = (acc << 6) | u32::from(value(b));
        }
        acc <<= 6 * pad as u32;
        out.extend_from_slice(&acc.to_be_bytes()[1..4 - pad]);
    }
    out
}

pub trait Rpc {
    fn call(&mut self, method: &str, params: Value) -> Value;

    fn result(&mut self, method: &str, params: Value) -> Value {
        let reply = self.call(method, params);
        assert!(reply.get("error").is_none(), "{method} failed: {reply}");
        reply["result"].clone()
    }

    fn error_code(&mut self, method: &str, params: Value) -> i64 {
        let reply = self.call(method, params);
        reply["error"]["code"]
            .as_i64()
            .unwrap_or_else(|| panic!("{method} should fail: {reply}"))
    }

    #[cfg(feature = "sep2640-beta")]
    fn list(&mut self) -> Vec<Value> {
        self.result("skills/list", json!({}))["skills"]
            .as_array()
            .expect("skills array")
            .clone()
    }

    #[cfg(feature = "sep2640-beta")]
    fn list_uris(&mut self) -> Vec<String> {
        self.list()
            .iter()
            .map(|skill| skill["uri"].as_str().expect("uri").to_string())
            .collect()
    }

    fn read(&mut self, uri: &str) -> Value {
        self.result("resources/read", json!({ "uri": uri }))["contents"][0].clone()
    }
}

pub fn native(mut params: Value) -> Value {
    params["_meta"] = json!({ PROTOCOL_META_KEY: PROTOCOL_VERSION });
    params
}

pub struct StdioServer {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
    stderr: ChildStderr,
}

impl StdioServer {
    pub fn start(dir: &TestDir, extra: &[&str]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_desk-skills"))
            .args(["--store", path_str(&dir.store()), "--channel", CHANNEL])
            .args(extra)
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn desk-skills");
        let stdin = child.stdin.take().expect("stdin");
        let stderr = child.stderr.take().expect("stderr");
        let stdout = BufReader::new(child.stdout.take().expect("stdout"));
        Self {
            child,
            stdin,
            stdout,
            stderr,
        }
    }

    pub fn finish_and_collect_stderr(mut self) -> String {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let mut rest = String::new();
        let _ = self.stderr.read_to_string(&mut rest);
        rest
    }
}

impl Rpc for StdioServer {
    fn call(&mut self, method: &str, params: Value) -> Value {
        let request = json!({"jsonrpc":"2.0","id":1,"method":method,"params":native(params)});
        writeln!(self.stdin, "{request}").expect("write request");
        self.stdin.flush().expect("flush");
        let mut line = String::new();
        let read = self.stdout.read_line(&mut line).expect("read response");
        assert!(read > 0, "server closed stdout");
        serde_json::from_str(&line).expect("response json")
    }
}

impl Drop for StdioServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(feature = "sep2640-beta")]
pub struct HttpServer {
    child: Child,
    port: u16,
}

#[cfg(feature = "sep2640-beta")]
impl HttpServer {
    pub fn start(dir: &TestDir) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_desk-skills"))
            .args(["--store", path_str(&dir.store()), "--channel", CHANNEL])
            .args(["--listen-local", "127.0.0.1:0"])
            .env_clear()
            .env("DESK_SKILLS_TOKEN", TOKEN)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("spawn desk-skills");
        let mut stderr = BufReader::new(child.stderr.take().expect("stderr"));
        let mut banner = String::new();
        stderr.read_line(&mut banner).expect("banner");
        let port = banner
            .trim()
            .strip_prefix("desk-skills listening on http://127.0.0.1:")
            .and_then(|rest| rest.strip_suffix("/mcp"))
            .and_then(|port| port.parse().ok())
            .unwrap_or_else(|| panic!("unexpected banner: {banner}"));
        Self { child, port }
    }
}

#[cfg(feature = "sep2640-beta")]
impl Rpc for HttpServer {
    fn call(&mut self, method: &str, params: Value) -> Value {
        use std::io::Read;
        use std::net::TcpStream;
        use std::time::Duration;

        let params = native(params);
        let body = json!({"jsonrpc":"2.0","id":7,"method":method,"params":params}).to_string();
        let mut head = format!(
            "POST /mcp HTTP/1.1\r\nHost: 127.0.0.1\r\nAuthorization: Bearer {TOKEN}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nMCP-Protocol-Version: {PROTOCOL_VERSION}\r\nMcp-Method: {method}\r\n"
        );
        if method == "resources/read" {
            let uri = params["uri"].as_str().expect("uri");
            head.push_str(&format!("Mcp-Name: {uri}\r\n"));
        }
        head.push_str(&format!("Content-Length: {}\r\n\r\n", body.len()));
        let mut stream = TcpStream::connect(("127.0.0.1", self.port)).expect("connect");
        stream
            .set_read_timeout(Some(Duration::from_secs(10)))
            .expect("timeout");
        stream.write_all(head.as_bytes()).expect("write head");
        stream.write_all(body.as_bytes()).expect("write body");
        let mut raw = Vec::new();
        let _ = stream.read_to_end(&mut raw);
        let split = raw
            .windows(4)
            .position(|window| window == b"\r\n\r\n")
            .unwrap_or_else(|| panic!("no response head: {:?}", String::from_utf8_lossy(&raw)));
        let status_line = std::str::from_utf8(&raw[..split]).expect("head");
        assert!(status_line.starts_with("HTTP/1.1 200"), "{status_line}");
        serde_json::from_slice(&raw[split + 4..]).expect("body json")
    }
}

#[cfg(feature = "sep2640-beta")]
impl Drop for HttpServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}
