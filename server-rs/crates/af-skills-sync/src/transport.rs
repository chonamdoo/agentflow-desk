use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};

use crate::b64;
use crate::config::{HttpTarget, SyncConfig, TransportConfig};
use crate::error::SyncError;

pub const PROTOCOL_VERSION: &str = "2026-07-28";
pub const PROTOCOL_META_KEY: &str = "io.modelcontextprotocol/protocolVersion";
const MAX_RESPONSE_BYTES: u64 = 32 * 1024 * 1024;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const IO_TIMEOUT: Duration = Duration::from_secs(30);

pub trait McpTransport {
    fn call(
        &mut self,
        method: &str,
        params: Value,
        resource_name: Option<&str>,
    ) -> Result<Value, SyncError>;
}

fn request_body(id: u64, method: &str, mut params: Value) -> String {
    if let Some(map) = params.as_object_mut() {
        map.insert(
            "_meta".to_string(),
            json!({ PROTOCOL_META_KEY: PROTOCOL_VERSION }),
        );
    }
    json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string()
}

fn unwrap_reply(reply: Value) -> Result<Value, SyncError> {
    if let Some(error) = reply.get("error") {
        return Err(SyncError::Rpc {
            code: error.get("code").and_then(Value::as_i64).unwrap_or(0),
            message: error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("no message")
                .to_string(),
        });
    }
    reply
        .get("result")
        .cloned()
        .ok_or_else(|| SyncError::Protocol("reply has neither result nor error".to_string()))
}

fn header_safe(value: &str) -> bool {
    value.bytes().all(|b| (0x21..=0x7e).contains(&b))
}

fn mcp_name_header(name: &str) -> String {
    if name.bytes().all(|b| (0x20..=0x7e).contains(&b)) {
        name.to_string()
    } else {
        format!("=?base64?{}?=", b64::encode(name.as_bytes()))
    }
}

pub struct HttpTransport {
    target: HttpTarget,
    token: String,
    next_id: u64,
}

impl HttpTransport {
    pub fn new(target: HttpTarget, token: String) -> Result<Self, SyncError> {
        if token.is_empty() || !header_safe(&token) {
            return Err(SyncError::Config(
                "the bearer token must be non-empty visible ASCII without spaces".to_string(),
            ));
        }
        Ok(Self {
            target,
            token,
            next_id: 0,
        })
    }

    fn connect(&self) -> Result<TcpStream, SyncError> {
        let authority = self.target.authority();
        let addr = authority
            .to_socket_addrs()
            .map_err(|err| SyncError::Transport(format!("cannot resolve {authority}: {err}")))?
            .next()
            .ok_or_else(|| SyncError::Transport(format!("{authority} has no address")))?;
        if !addr.ip().is_loopback() {
            return Err(SyncError::Transport(format!(
                "{authority} resolves to {}, which is not a loopback address",
                addr.ip()
            )));
        }
        let stream = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT)
            .map_err(|err| SyncError::Transport(format!("cannot connect to {authority}: {err}")))?;
        stream.set_read_timeout(Some(IO_TIMEOUT))?;
        stream.set_write_timeout(Some(IO_TIMEOUT))?;
        Ok(stream)
    }

    fn head(&self, method: &str, resource_name: Option<&str>, length: usize) -> String {
        let mut head = format!(
            "POST {path} HTTP/1.1\r\nHost: {authority}\r\nAuthorization: Bearer {token}\r\nContent-Type: application/json\r\nAccept: application/json, text/event-stream\r\nMCP-Protocol-Version: {PROTOCOL_VERSION}\r\nMcp-Method: {method}\r\n",
            path = self.target.path,
            authority = self.target.authority(),
            token = self.token,
        );
        if let Some(name) = resource_name {
            head.push_str(&format!("Mcp-Name: {}\r\n", mcp_name_header(name)));
        }
        head.push_str(&format!(
            "Content-Length: {length}\r\nConnection: close\r\n\r\n"
        ));
        head
    }
}

impl McpTransport for HttpTransport {
    fn call(
        &mut self,
        method: &str,
        params: Value,
        resource_name: Option<&str>,
    ) -> Result<Value, SyncError> {
        self.next_id += 1;
        let body = request_body(self.next_id, method, params);
        let mut stream = self.connect()?;
        stream
            .write_all(self.head(method, resource_name, body.len()).as_bytes())
            .and_then(|()| stream.write_all(body.as_bytes()))
            .map_err(|err| SyncError::Transport(format!("write failed: {err}")))?;
        let mut raw = Vec::new();
        stream
            .take(MAX_RESPONSE_BYTES + 1)
            .read_to_end(&mut raw)
            .map_err(|err| SyncError::Transport(format!("read failed: {err}")))?;
        if raw.len() as u64 > MAX_RESPONSE_BYTES {
            return Err(SyncError::Transport("response is too large".to_string()));
        }
        unwrap_reply(parse_http_reply(&raw)?)
    }
}

fn parse_http_reply(raw: &[u8]) -> Result<Value, SyncError> {
    let split = raw
        .windows(4)
        .position(|window| window == b"\r\n\r\n")
        .ok_or_else(|| SyncError::Transport("the reply has no header block".to_string()))?;
    let head = std::str::from_utf8(&raw[..split])
        .map_err(|_| SyncError::Transport("the reply header is not UTF-8".to_string()))?;
    let status: u16 = head
        .lines()
        .next()
        .and_then(|line| line.split(' ').nth(1))
        .and_then(|code| code.parse().ok())
        .ok_or_else(|| SyncError::Transport("the status line is malformed".to_string()))?;
    let body = &raw[split + 4..];
    if status != 200 {
        let detail = serde_json::from_slice::<Value>(body)
            .ok()
            .and_then(|value| value["error"]["message"].as_str().map(str::to_string))
            .unwrap_or_default();
        return Err(SyncError::Transport(
            format!("HTTP {status} {detail}").trim_end().to_string(),
        ));
    }
    serde_json::from_slice(body)
        .map_err(|err| SyncError::Protocol(format!("the reply body is not JSON: {err}")))
}

const STDIO_ENV_ALLOWLIST: [&str; 2] = ["PATH", "HOME"];

fn inherited_env() -> Vec<(&'static str, std::ffi::OsString)> {
    STDIO_ENV_ALLOWLIST
        .iter()
        .filter_map(|name| std::env::var_os(name).map(|value| (*name, value)))
        .collect()
}

pub struct StdioTransport {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<std::io::Result<String>>,
    next_id: u64,
}

impl StdioTransport {
    pub fn spawn(command: &str, args: &[String]) -> Result<Self, SyncError> {
        let mut child = Command::new(command)
            .args(args)
            .env_clear()
            .envs(inherited_env())
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|err| SyncError::Transport(format!("cannot start {command}: {err}")))?;
        let stdin = child
            .stdin
            .take()
            .ok_or_else(|| SyncError::Transport("child has no stdin".to_string()))?;
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| SyncError::Transport("child has no stdout".to_string()))?;
        let (sender, lines) = mpsc::channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines() {
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        Ok(Self {
            child,
            stdin,
            lines,
            next_id: 0,
        })
    }
}

impl McpTransport for StdioTransport {
    fn call(
        &mut self,
        method: &str,
        params: Value,
        _resource_name: Option<&str>,
    ) -> Result<Value, SyncError> {
        self.next_id += 1;
        let body = request_body(self.next_id, method, params);
        writeln!(self.stdin, "{body}")
            .and_then(|()| self.stdin.flush())
            .map_err(|err| SyncError::Transport(format!("write failed: {err}")))?;
        let line = self
            .lines
            .recv_timeout(IO_TIMEOUT)
            .map_err(|_| SyncError::Transport("the server did not answer in time".to_string()))?
            .map_err(|err| SyncError::Transport(format!("read failed: {err}")))?;
        let reply: Value = serde_json::from_str(&line)
            .map_err(|err| SyncError::Protocol(format!("the reply is not JSON: {err}")))?;
        unwrap_reply(reply)
    }
}

impl Drop for StdioTransport {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

pub fn open(config: &SyncConfig) -> Result<Box<dyn McpTransport>, SyncError> {
    match &config.transport {
        TransportConfig::Http { target, token_env } => {
            let token = std::env::var(token_env).map_err(|_| {
                SyncError::Config(format!("the token variable {token_env} is not set"))
            })?;
            Ok(Box::new(HttpTransport::new(target.clone(), token)?))
        }
        TransportConfig::Stdio { command, args } => {
            Ok(Box::new(StdioTransport::spawn(command, args)?))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn non_ascii_resource_names_are_wrapped_for_the_header() {
        assert_eq!(mcp_name_header("skill://desk/a"), "skill://desk/a");
        let wrapped = mcp_name_header("skill://desk/é");
        assert!(wrapped.starts_with("=?base64?") && wrapped.ends_with("?="));
    }

    #[test]
    fn header_injection_in_a_token_is_refused() {
        let target = HttpTarget {
            host: "127.0.0.1".to_string(),
            port: 1,
            path: "/mcp".to_string(),
        };
        for bad in ["", "a b", "a\r\nX: 1", "tok\u{e9}"] {
            assert!(
                HttpTransport::new(target.clone(), bad.to_string()).is_err(),
                "{bad:?}"
            );
        }
        assert!(HttpTransport::new(target, "good-token_1".to_string()).is_ok());
    }

    #[test]
    fn replies_map_errors_and_results() {
        assert!(matches!(
            unwrap_reply(json!({"error":{"code":-32602,"message":"bad"}})),
            Err(SyncError::Rpc { code: -32602, .. })
        ));
        assert_eq!(
            unwrap_reply(json!({"result":{"a":1}})).expect("ok"),
            json!({"a":1})
        );
        assert!(unwrap_reply(json!({})).is_err());
    }

    #[test]
    fn a_non_loopback_target_is_refused_before_any_connection() {
        let target = HttpTarget {
            host: "10.255.255.1".to_string(),
            port: 9,
            path: "/mcp".to_string(),
        };
        let mut transport = HttpTransport::new(target, "token".to_string()).expect("transport");
        let started = std::time::Instant::now();
        let error = transport
            .call("ping", json!({}), None)
            .expect_err("refused");
        assert!(
            error.to_string().contains("not a loopback address"),
            "{error}"
        );
        assert!(started.elapsed() < Duration::from_secs(1));
    }

    #[test]
    fn a_stdio_child_sees_only_path_and_home() {
        use std::os::unix::fs::PermissionsExt;
        let dir = std::env::temp_dir().join(format!("af-sync-env-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("dir");
        let script = dir.join("dump-env.sh");
        std::fs::write(&script, "#!/bin/sh\nenv > \"$1\"\ncat > /dev/null\n").expect("script");
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).expect("chmod");
        let dump = dir.join("env.txt");
        let transport = StdioTransport::spawn(
            script.to_str().expect("utf-8"),
            &[dump.to_str().expect("utf-8").to_string()],
        )
        .expect("spawn");
        let deadline = std::time::Instant::now() + Duration::from_secs(10);
        while std::fs::metadata(&dump).map(|meta| meta.len()).unwrap_or(0) == 0 {
            assert!(
                std::time::Instant::now() < deadline,
                "the child never dumped its environment"
            );
            thread::sleep(Duration::from_millis(20));
        }
        drop(transport);
        let seen = std::fs::read_to_string(&dump).expect("dump");
        let names: Vec<&str> = seen
            .lines()
            .filter_map(|line| line.split_once('=').map(|(name, _)| name))
            .filter(|name| !matches!(*name, "PATH" | "HOME" | "PWD" | "SHLVL" | "_" | "OLDPWD"))
            .collect();
        assert!(
            names.is_empty(),
            "unexpected variables reached the child: {names:?}"
        );
        assert!(
            std::env::var_os("CARGO_MANIFEST_DIR").is_some(),
            "the parent has variables the child must not get"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn non_200_replies_are_transport_errors() {
        let raw = b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n";
        let err = parse_http_reply(raw).expect_err("401");
        assert!(err.to_string().contains("401"));
    }
}
