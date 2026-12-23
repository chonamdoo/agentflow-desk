use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

pub const TOKEN: &str = "gpui-keep-saved-values-token-0123456789";

pub struct RealServer {
    child: Child,
    root: PathBuf,
    address: String,
}

impl Drop for RealServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

impl RealServer {
    pub fn start() -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("clock")
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "af-gpui-keep-values-{}-{nanos}",
            std::process::id()
        ));
        let [home, lock, data, bin] = ["home", "lock", "data", "bin"].map(|name| root.join(name));
        for dir in [&home, &lock, &data, &bin] {
            std::fs::create_dir_all(dir).expect("mkdir");
        }
        let mut child = Command::new(crate::test_server_bin::af_desk_server_bin())
            .env("HOME", &home)
            .env("AFDESK_HOME", &home)
            .env("AFDESK_TEST", "1")
            .env("AFDESK_ISOLATED_BIN_DIR", &bin)
            .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
            .env("AFDESK_TOKEN", TOKEN)
            .env_remove("AFDESK_B_OFF")
            .args(["--host", "127.0.0.1", "--port", "0"])
            .arg("--lock-home")
            .arg(&lock)
            .arg("--data-dir")
            .arg(&data)
            .arg("--migrations-dir")
            .arg(crate::test_server_bin::migrations_dir())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("spawn af-desk-server");
        let stdout = child.stdout.take().expect("server stdout");
        let mut server = Self {
            child,
            root,
            address: String::new(),
        };
        server.address = BufReader::new(stdout)
            .lines()
            .take(40)
            .map(|line| line.expect("read ready line"))
            .find_map(|line| {
                let ready: Value = serde_json::from_str(line.trim()).ok()?;
                (ready["ready"] == true).then(|| ready["url"].as_str().map(str::to_string))?
            })
            .expect("af-desk-server ready JSON")
            .trim_start_matches("http://")
            .trim_end_matches('/')
            .to_string();
        server
    }

    pub fn folder(&self, name: &str) -> PathBuf {
        let folder = self.root.join(name);
        std::fs::create_dir_all(&folder).expect("make a project folder");
        folder
    }

    pub fn add_conversation(&self, id: &str, project: &str, provider: &str) {
        let output = Command::new("sqlite3")
            .args(["-cmd", ".timeout 5000"])
            .arg(self.root.join("data/agentflow.db"))
            .arg(format!(
                "INSERT INTO sessions (id, project_id, role, started_by, purpose, work_key, scope, title, provider, autonomy, plan_mode, status, cwd, created_at, updated_at) VALUES ('{id}', '{project}', 'coding', '{{\"kind\":\"human\"}}', 'work', '{id}', '{{}}', '{id}', '{provider}', 'supervised', 0, 'idle', '{}', '2026-12-23T00:00:00Z', '2026-12-23T00:00:00Z');",
                self.folder("project").display()
            ))
            .output()
            .expect("run sqlite3");
        assert!(
            output.status.success(),
            "add a conversation: {}",
            String::from_utf8_lossy(&output.stderr)
        );
    }

    pub fn direct(&self) -> Direct {
        Direct(self.address.clone())
    }

    pub fn relay(&self) -> Relay {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind relay");
        let url = format!("http://{}", listener.local_addr().expect("relay address"));
        let refused = Arc::new(Mutex::new(None));
        let rule = Arc::clone(&refused);
        let upstream = self.address.clone();
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let (rule, upstream) = (Arc::clone(&rule), upstream.clone());
                std::thread::spawn(move || {
                    let _ = pass_on(stream, &upstream, &rule);
                });
            }
        });
        Relay { url, refused }
    }
}

#[derive(Clone)]
pub struct Direct(String);

impl Direct {
    pub fn ask(&self, method: &str, path: &str, body: Option<&Value>) -> (u16, Value) {
        let payload = body.map(Value::to_string).unwrap_or_default();
        let mut stream = TcpStream::connect(&self.0).expect("connect to the server");
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: {}\r\nAuthorization: Bearer {TOKEN}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{payload}",
            self.0,
            payload.len()
        )
        .expect("send request");
        let mut response = String::new();
        stream.read_to_string(&mut response).expect("read response");
        let (head, body) = response.split_once("\r\n\r\n").expect("response head");
        let status = head
            .split_whitespace()
            .nth(1)
            .and_then(|code| code.parse().ok())
            .expect("response status");
        (status, serde_json::from_str(body).unwrap_or(Value::Null))
    }

    pub fn ok(&self, method: &str, path: &str, body: Option<&Value>) -> Value {
        let (status, reply) = self.ask(method, path, body);
        assert!(
            (200..300).contains(&status),
            "{method} {path} answered {status}: {reply}"
        );
        reply
    }
}

type RefusedRequest = Arc<Mutex<Option<(String, String)>>>;

#[derive(Clone)]
pub struct Relay {
    pub url: String,
    refused: RefusedRequest,
}

impl Relay {
    pub fn refuse(&self, method: &str, path: &str) {
        *self.refused.lock().expect("relay rule") = Some((method.to_string(), path.to_string()));
    }

    pub fn allow_all(&self) {
        *self.refused.lock().expect("relay rule") = None;
    }
}

fn pass_on(mut client: TcpStream, upstream: &str, rule: &RefusedRequest) -> std::io::Result<()> {
    let mut head = Vec::new();
    let mut byte = [0_u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        if client.read(&mut byte)? == 0 {
            return Ok(());
        }
        head.push(byte[0]);
    }
    let head = String::from_utf8_lossy(&head).to_string();
    let mut lines = head.lines();
    let first = lines.next().unwrap_or_default().to_string();
    let mut words = first.split_whitespace();
    let method = words.next().unwrap_or_default().to_string();
    let target = words.next().unwrap_or_default();
    let path = target.split('?').next().unwrap_or_default().to_string();
    let headers: Vec<&str> = lines.filter(|line| !line.is_empty()).collect();
    let named = |line: &str, name: &str| {
        line.split_once(':')
            .is_some_and(|(key, _)| key.eq_ignore_ascii_case(name))
    };
    let length = headers
        .iter()
        .find(|line| named(line, "content-length"))
        .and_then(|line| line.split_once(':'))
        .and_then(|(_, value)| value.trim().parse::<usize>().ok())
        .unwrap_or(0);
    let mut body = vec![0_u8; length];
    client.read_exact(&mut body)?;
    if rule.lock().expect("relay rule").as_ref() == Some(&(method, path)) {
        let reply = json!({"error": {"code": "unreachable", "message": "잠시 읽을 수 없음"}});
        let reply = reply.to_string();
        return write!(
            client,
            "HTTP/1.1 503 Service Unavailable\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
            reply.len()
        );
    }
    let mut server = TcpStream::connect(upstream)?;
    write!(
        server,
        "{first}\r\nHost: {upstream}\r\nConnection: close\r\n"
    )?;
    for line in headers
        .into_iter()
        .filter(|line| !named(line, "host") && !named(line, "connection"))
    {
        write!(server, "{line}\r\n")?;
    }
    write!(server, "\r\n")?;
    server.write_all(&body)?;
    std::io::copy(&mut server, &mut client)?;
    Ok(())
}
