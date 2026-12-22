#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};

use af_desk_db::DeskDb;
use af_desk_server::git_env::command_std_without_git_env;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const OWNER_TOKEN: &str = "session-git-permissions-owner-0123456789abcdef";
const FORWARD_HOST: &str = "127.0.0.1:54329";

struct Caller {
    port: u16,
    headers: Vec<(&'static str, String)>,
}

struct Reply {
    status: StatusCode,
    cookie: Option<String>,
    body: Value,
}

impl Reply {
    fn code(&self) -> &str {
        self.body["error"]["code"].as_str().unwrap_or("none")
    }
}

#[derive(PartialEq)]
struct Repos {
    head: String,
    branches: String,
    changes: String,
    origin: String,
    second: String,
}

impl Repos {
    fn changed_from(&self, before: &Self) -> String {
        let changed: Vec<String> = [
            ("HEAD", &before.head, &self.head),
            ("branches", &before.branches, &self.branches),
            ("changes", &before.changes, &self.changes),
            ("origin", &before.origin, &self.origin),
            ("second", &before.second, &self.second),
        ]
        .into_iter()
        .filter(|(_, old, new)| old != new)
        .map(|(name, old, new)| format!("{name} [{old}] -> [{new}]"))
        .collect();
        if changed.is_empty() {
            "nothing changed".to_string()
        } else {
            changed.join("; ")
        }
    }
}

struct Desk {
    child: Child,
    port: u16,
    attach_port: u16,
    root: PathBuf,
    work: PathBuf,
    session: String,
    project_a: String,
    project_b: String,
    base: String,
    ahead: String,
    diverged: String,
}

impl Drop for Desk {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn git(dir: &Path, args: &[&str]) -> String {
    let output = command_std_without_git_env("git")
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(args)
        .output()
        .expect("run git");
    assert!(
        output.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn commit_file(dir: &Path, name: &str) -> String {
    fs::write(dir.join(name), format!("{name}\n")).expect("write file");
    git(dir, &["add", name]);
    git(dir, &["commit", "-q", "-m", name]);
    git(dir, &["rev-parse", "HEAD"])
}

fn refs(dir: &Path) -> String {
    let format = "--format=%(refname:short)=%(objectname:short)";
    git(dir, &["for-each-ref", format, "refs/heads", "refs/tags"]).replace('\n', " ")
}

fn set_branches(dir: &Path, wanted: &[(&str, &str)]) {
    let current = git(
        dir,
        &["for-each-ref", "--format=%(refname:short)", "refs/heads"],
    );
    for name in current.lines() {
        if wanted.iter().all(|(keep, _)| *keep != name) {
            git(dir, &["update-ref", "-d", &format!("refs/heads/{name}")]);
        }
    }
    for (name, commit) in wanted {
        git(dir, &["update-ref", &format!("refs/heads/{name}"), commit]);
    }
}

impl Desk {
    async fn start() -> Self {
        let root = std::env::temp_dir().join(format!("af-session-git-{}", uuid::Uuid::new_v4()));
        for dir in [
            "data",
            "lock",
            "home",
            "bin",
            "proj-a",
            "proj-b",
            "origin.git",
            "second.git",
        ] {
            fs::create_dir_all(root.join(dir)).expect("create sandbox dir");
        }
        fs::write(root.join("host-mode"), "normal\n").expect("write host mode");
        for name in ["origin.git", "second.git"] {
            git(&root.join(name), &["init", "-q", "--bare"]);
            git(
                &root.join(name),
                &["symbolic-ref", "HEAD", "refs/heads/trunk"],
            );
        }
        for name in ["proj-a", "proj-b"] {
            let dir = root.join(name);
            git(&dir, &["init", "-q", "-b", "main"]);
            git(&dir, &["config", "user.name", "Test"]);
            git(&dir, &["config", "user.email", "test@example.com"]);
            commit_file(&dir, "tracked.txt");
        }
        let work = root.join("proj-b");
        let base = git(&work, &["rev-parse", "HEAD"]);
        git(&work, &["checkout", "-q", "-b", "diverged"]);
        let diverged = commit_file(&work, "diverged.txt");
        git(&work, &["checkout", "-q", "-b", "feat", &base]);
        let ahead = commit_file(&work, "ahead.txt");
        let origin = root.join("origin.git");
        let second = root.join("second.git");
        git(
            &work,
            &["remote", "add", "origin", origin.to_str().expect("path")],
        );
        git(&work, &["push", "-q", "origin", "main", "diverged"]);
        git(
            &work,
            &["push", "-q", second.to_str().expect("path"), "main"],
        );
        git(&work, &["config", "branch.feat.remote", "origin"]);
        git(&work, &["config", "branch.feat.merge", "refs/heads/feat"]);

        let attach_port = std::net::TcpListener::bind(("127.0.0.1", 0))
            .and_then(|listener| listener.local_addr())
            .expect("free attach port")
            .port();
        let mut child = command_std_without_git_env(env!("CARGO_BIN_EXE_af-desk-server"))
            .current_dir(&root)
            .env("HOME", root.join("home"))
            .env("AFDESK_HOME", root.join("home"))
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env(
                "PATH",
                format!("{}:/usr/bin:/bin", root.join("bin").display()),
            )
            .env("AFDESK_TOKEN", OWNER_TOKEN)
            .env("AFDESK_ISOLATED_BIN_DIR", root.join("bin"))
            .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
            .args(["--host", "127.0.0.1", "--port", "0", "--headless-host"])
            .arg("--host-mode-file")
            .arg(root.join("host-mode"))
            .arg("--attach-port")
            .arg(attach_port.to_string())
            .arg("--data-dir")
            .arg(root.join("data"))
            .arg("--lock-home")
            .arg(root.join("lock"))
            .arg("--migrations-dir")
            .arg(af_desk_db::test_support::migrations_dir())
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .spawn()
            .expect("spawn af-desk-server");
        let mut reader = BufReader::new(child.stdout.take().expect("server stdout"));
        let mut desk = Self {
            child,
            port: 0,
            attach_port,
            root,
            work,
            session: String::new(),
            project_a: String::new(),
            project_b: String::new(),
            base,
            ahead,
            diverged,
        };
        let mut line = String::new();
        reader.read_line(&mut line).expect("ready line");
        let ready: Value = serde_json::from_str(line.trim()).expect("ready json");
        desk.port = ready["port"]
            .as_u64()
            .and_then(|port| u16::try_from(port).ok())
            .expect("ready port");
        std::thread::spawn(move || {
            let _ = std::io::copy(&mut reader, &mut std::io::sink());
        });
        desk.project_a = desk.create_project("proj-a").await;
        desk.project_b = desk.create_project("proj-b").await;
        let body = json!({ "role": "worker", "projectId": desk.project_b, "cwd": desk.work });
        let created = desk.owner_post("/api/sessions", body).await;
        desk.session = created["session"]["id"]
            .as_str()
            .expect("session id")
            .to_string();
        desk
    }

    fn bearer(&self, token: &str) -> Caller {
        let mut headers = vec![("host", format!("127.0.0.1:{}", self.port))];
        if !token.is_empty() {
            headers.push(("authorization", format!("Bearer {token}")));
        }
        Caller {
            port: self.port,
            headers,
        }
    }

    async fn owner_post(&self, path: &str, body: Value) -> Value {
        let reply = post(&self.bearer(OWNER_TOKEN), path, body).await;
        assert!(reply.status.is_success(), "{path}: {}", reply.body);
        reply.body
    }

    async fn create_project(&self, name: &str) -> String {
        let body = json!({ "name": name, "path": self.root.join(name) });
        let created = self.owner_post("/api/projects", body).await;
        created["id"]
            .as_str()
            .or_else(|| created["project"]["id"].as_str())
            .expect("project id")
            .to_string()
    }

    async fn phone(&self, scope: &str, projects: Option<Value>) -> Caller {
        let mut request = json!({ "scope": scope, "allowLoopback": true });
        if let Some(projects) = projects {
            request["projectIds"] = projects;
        }
        let issued = self.owner_post("/api/network/mobile-pair", request).await;
        let exchange =
            json!({ "code": issued["code"], "deviceName": "test phone", "scope": scope });
        let reply = post(&self.bearer(""), "/api/auth/pair/exchange", exchange).await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
        self.bearer(reply.body["sessionToken"].as_str().expect("session token"))
    }

    async fn ssh_owner(&self) -> Caller {
        let issued = self
            .owner_post("/api/auth/device/issue", json!({ "label": "test desktop" }))
            .await;
        let mut caller = Caller {
            port: self.attach_port,
            headers: vec![
                ("host", FORWARD_HOST.to_string()),
                ("origin", format!("http://{FORWARD_HOST}")),
            ],
        };
        let exchange = json!({ "code": issued["code"], "deviceLabel": "test desktop" });
        let reply = post(&caller, "/api/auth/device/exchange", exchange).await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
        caller
            .headers
            .push(("cookie", reply.cookie.expect("attach cookie")));
        caller
    }

    async fn session_git(&self, caller: &Caller, action: &str, body: Value) -> Reply {
        self.session_git_raw(caller, action, &body.to_string())
            .await
    }

    async fn session_git_raw(&self, caller: &Caller, action: &str, body: &str) -> Reply {
        let path = format!("/api/sessions/{}/git/{action}", self.session);
        send(caller, &path, body.to_string()).await
    }

    async fn mcp_caller(&self, role: &str, subject: &str) -> Caller {
        let token = format!("{role}-token-0123456789abcdef");
        DeskDb::open(&self.root.join("data/agentflow.db"), None)
            .expect("open db")
            .issue_mcp_token(&token, role, subject, None)
            .expect("issue mcp token");
        let caller = self.bearer(&token);
        let list = json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" });
        let reply = post(&caller, "/mcp", list).await;
        assert_eq!(reply.status, StatusCode::OK, "{role}: {}", reply.body);
        assert!(reply.body["result"]["tools"].is_array(), "{}", reply.body);
        caller
    }

    fn reset(&self, remote_main: &str, remote_feat: &str) {
        git(
            &self.work,
            &["checkout", "-q", "-f", "-B", "feat", &self.ahead],
        );
        let remote = [
            ("main", remote_main),
            ("feat", remote_feat),
            ("diverged", self.diverged.as_str()),
        ];
        set_branches(&self.root.join("origin.git"), &remote);
        set_branches(&self.root.join("second.git"), &[("main", &self.base)]);
        for (name, commit) in remote {
            let tracking = format!("refs/remotes/origin/{name}");
            git(&self.work, &["update-ref", &tracking, commit]);
        }
        fs::write(self.work.join("tracked.txt"), "edited\n").expect("edit tracked file");
    }

    fn repos(&self) -> Repos {
        Repos {
            head: git(&self.work, &["rev-parse", "--short", "HEAD"]),
            branches: refs(&self.work),
            changes: git(&self.work, &["diff", "HEAD", "--name-only"])
                + " staged:"
                + &git(&self.work, &["diff", "--cached", "--name-only"]),
            origin: refs(&self.root.join("origin.git")),
            second: refs(&self.root.join("second.git")),
        }
    }

    fn origin_branch(&self, name: &str) -> String {
        git(
            &self.root.join("origin.git"),
            &["rev-parse", &format!("refs/heads/{name}")],
        )
    }
}

async fn post(caller: &Caller, path: &str, body: Value) -> Reply {
    send(caller, path, body.to_string()).await
}

async fn send(caller: &Caller, path: &str, body: String) -> Reply {
    let stream = TcpStream::connect(("127.0.0.1", caller.port))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(conn);
    let mut request = Request::builder()
        .method(Method::POST)
        .uri(path)
        .header("content-type", "application/json");
    for (name, value) in &caller.headers {
        request = request.header(*name, value);
    }
    let request = request
        .body(Full::new(bytes::Bytes::from(body)))
        .expect("request");
    let response = sender.send_request(request).await.expect("send");
    let status = response.status();
    let cookie = response
        .headers()
        .get("set-cookie")
        .and_then(|raw| raw.to_str().ok())
        .and_then(|raw| raw.split(';').next())
        .map(ToString::to_string);
    let raw = response
        .into_body()
        .collect()
        .await
        .expect("collect")
        .to_bytes();
    Reply {
        status,
        cookie,
        body: serde_json::from_slice(&raw).unwrap_or(Value::Null),
    }
}

#[tokio::test]
async fn only_owner_connections_commit_and_push_from_a_session() {
    let desk = Desk::start().await;
    let (base, diverged) = (desk.base.as_str(), desk.diverged.as_str());

    for (who, owner) in [
        ("desktop owner", desk.bearer(OWNER_TOKEN)),
        ("ssh owner", desk.ssh_owner().await),
    ] {
        desk.reset(base, base);
        let second = desk.repos().second;
        let reply = desk
            .session_git(&owner, "commit", json!({ "message": "owner commit" }))
            .await;
        assert_eq!(reply.status, StatusCode::OK, "{who}: {}", reply.body);
        let committed = git(&desk.work, &["rev-parse", "HEAD"]);
        assert_eq!(reply.body["sha"], json!(committed), "{who}");
        assert_eq!(git(&desk.work, &["rev-parse", "HEAD^"]), desk.ahead);

        let reply = desk.session_git(&owner, "push", json!({})).await;
        assert_eq!(reply.status, StatusCode::OK, "{who}: {}", reply.body);
        assert_eq!(desk.origin_branch("feat"), committed, "{who}");
        assert_eq!(desk.origin_branch("main"), base, "{who}");

        desk.reset(base, base);
        let mac = json!({ "remote": "origin", "branch": "feat", "forceWithLease": false });
        let reply = desk.session_git(&owner, "push", mac).await;
        assert_eq!(reply.status, StatusCode::OK, "{who}: {}", reply.body);
        assert_eq!(desk.origin_branch("feat"), desk.ahead, "{who}");
        assert_eq!(desk.origin_branch("main"), base, "{who}");
        assert_eq!(desk.repos().second, second, "{who}");
    }

    let forbidden = StatusCode::FORBIDDEN;
    let unauthorized = StatusCode::UNAUTHORIZED;
    let callers = [
        (
            "phone, any project",
            desk.phone("mobile:standard", None).await,
            forbidden,
            "owner_required",
        ),
        (
            "phone, only proj-a",
            desk.phone("mobile:standard", Some(json!([desk.project_a])))
                .await,
            forbidden,
            "owner_required",
        ),
        (
            "phone, only proj-b",
            desk.phone("mobile:standard", Some(json!([desk.project_b])))
                .await,
            forbidden,
            "owner_required",
        ),
        (
            "phone, readonly",
            desk.phone("mobile:readonly", None).await,
            forbidden,
            "forbidden",
        ),
        (
            "bot token",
            desk.mcp_caller("bot", "bot-1").await,
            unauthorized,
            "unauthorized",
        ),
        (
            "session token",
            desk.mcp_caller("session", &desk.session).await,
            unauthorized,
            "unauthorized",
        ),
        ("no token", desk.bearer(""), unauthorized, "unauthorized"),
    ];
    let second_push =
        json!({ "remote": desk.root.join("second.git"), "branch": "feat" }).to_string();
    let requests = [
        ("commit", r#"{"message":"phone commit"}"#, base, base),
        ("commit", r#"{"message""#, base, base),
        ("push", "{}", base, base),
        ("push", r#"{"branch":"feat"}"#, base, base),
        ("push", r#"{"branch":"HEAD:main"}"#, base, base),
        ("push", r#"{"branch":":main"}"#, base, base),
        ("push", r#"{"branch":"+HEAD:main"}"#, diverged, base),
        (
            "push",
            r#"{"remote":"origin","branch":"feat","forceWithLease":true}"#,
            base,
            diverged,
        ),
        ("push", second_push.as_str(), base, base),
        ("push", r#"{"branch""#, base, base),
    ];
    let mut leaks = Vec::new();
    for (who, caller, status, code) in &callers {
        for (action, body, remote_main, remote_feat) in &requests {
            desk.reset(remote_main, remote_feat);
            let before = desk.repos();
            let reply = desk.session_git_raw(caller, action, body).await;
            let after = desk.repos();
            if reply.status != *status || reply.code() != *code || after != before {
                leaks.push(format!(
                    "{who} | {action} {body} | {} {}, expected {} {code} | {}",
                    reply.status.as_u16(),
                    reply.code(),
                    status.as_u16(),
                    after.changed_from(&before)
                ));
            }
        }
    }
    assert!(
        leaks.is_empty(),
        "{} requests got through:\n{}",
        leaks.len(),
        leaks.join("\n")
    );
}
