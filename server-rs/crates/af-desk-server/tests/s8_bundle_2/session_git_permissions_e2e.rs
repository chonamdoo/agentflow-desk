#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader, Write};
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

enum Want<'a> {
    Refused(StatusCode, &'a str),
    Committed,
    Pushed { main: &'a str, feat: &'a str },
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

fn git_update_refs(dir: &Path, script: &str) {
    let mut child = command_std_without_git_env("git")
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(["update-ref", "--stdin"])
        .stdin(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("spawn git update-ref");
    child
        .stdin
        .take()
        .expect("stdin")
        .write_all(script.as_bytes())
        .expect("write update-ref stdin");
    let output = child.wait_with_output().expect("wait git update-ref");
    assert!(
        output.status.success(),
        "git update-ref --stdin: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn set_branches(dir: &Path, wanted: &[(&str, &str)]) {
    let current = git(
        dir,
        &["for-each-ref", "--format=%(refname:short)", "refs/heads"],
    );
    let mut script = String::new();
    for name in current.lines() {
        if wanted.iter().all(|(keep, _)| *keep != name) {
            script.push_str(&format!("delete refs/heads/{name}\n"));
        }
    }
    for (name, commit) in wanted {
        script.push_str(&format!("update refs/heads/{name} {commit}\n"));
    }
    git_update_refs(dir, &script);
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
        desk.session = desk.create_session(&desk.project_b, &desk.work).await;
        desk
    }

    async fn create_session(&self, project: &str, folder: &Path) -> String {
        let body = json!({ "role": "worker", "projectId": project, "cwd": folder });
        let created = self.owner_post("/api/sessions", body).await;
        created["session"]["id"]
            .as_str()
            .expect("session id")
            .to_string()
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
        git(&self.work, &["config", "push.default", "simple"]);
        git(
            &self.work,
            &["config", "branch.feat.merge", "refs/heads/feat"],
        );
        let remote = [
            ("main", remote_main),
            ("feat", remote_feat),
            ("diverged", self.diverged.as_str()),
        ];
        set_branches(&self.root.join("origin.git"), &remote);
        set_branches(&self.root.join("second.git"), &[("main", &self.base)]);
        let mut work_refs = format!("update refs/heads/main {}\n", self.base);
        for (name, commit) in remote {
            work_refs.push_str(&format!("update refs/remotes/origin/{name} {commit}\n"));
        }
        git_update_refs(&self.work, &work_refs);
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
        let name = format!("refs/heads/{name}");
        git(
            &self.root.join("origin.git"),
            &["for-each-ref", "--format=%(objectname)", &name],
        )
    }

    fn problem(&self, label: &str, reply: &Reply, before: &Repos, want: &Want) -> Option<String> {
        let after = self.repos();
        let (fine, expected) = match want {
            Want::Refused(status, code) => (
                reply.status == *status && reply.code() == *code && after == *before,
                format!("{} {code}, nothing changed", status.as_u16()),
            ),
            Want::Committed => (
                reply.status == StatusCode::OK
                    && git(&self.work, &["rev-parse", "HEAD^"]) == self.ahead
                    && after.changes == " staged:"
                    && after.origin == before.origin
                    && after.second == before.second,
                "200, one new commit, remotes unchanged".to_string(),
            ),
            Want::Pushed { main, feat } => (
                reply.status == StatusCode::OK
                    && self.origin_branch("main") == *main
                    && self.origin_branch("feat") == *feat
                    && self.origin_branch("diverged") == self.diverged
                    && after.head == before.head
                    && after.second == before.second,
                format!("200, origin main [{main:.7}] feat [{feat:.7}]"),
            ),
        };
        (!fine).then(|| {
            format!(
                "{label} | {} {} | expected {expected} | {}",
                reply.status.as_u16(),
                reply.code(),
                after.changed_from(before)
            )
        })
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

struct GitRequest {
    action: &'static str,
    body: String,
    remote_main: String,
    remote_feat: String,
}

impl Desk {
    fn requests(&self) -> Vec<GitRequest> {
        let (base, diverged) = (self.base.as_str(), self.diverged.as_str());
        let second = json!({ "remote": self.root.join("second.git"), "branch": "feat" });
        [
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
            ("push", second.to_string().as_str(), base, base),
            ("push", r#"{"branch""#, base, base),
        ]
        .into_iter()
        .map(|(action, body, remote_main, remote_feat)| GitRequest {
            action,
            body: body.to_string(),
            remote_main: remote_main.to_string(),
            remote_feat: remote_feat.to_string(),
        })
        .collect()
    }
}

fn assert_no_problems(problems: &[String]) {
    assert!(
        problems.is_empty(),
        "{} requests did not follow the rule:\n{}",
        problems.len(),
        problems.join("\n")
    );
}

const UNREGISTERED: Want<'static> = Want::Refused(StatusCode::BAD_REQUEST, "unregistered_remote");
const BROKEN_JSON: Want<'static> = Want::Refused(StatusCode::BAD_REQUEST, "invalid_json");

#[tokio::test]
async fn owners_keep_commit_and_push_and_refused_connections_change_nothing() {
    let desk = Desk::start().await;
    let base = desk.base.as_str();
    let mut problems = Vec::new();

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

        desk.reset(base, base);
        let before = desk.repos();
        let body = json!({ "remote": desk.root.join("second.git"), "branch": "feat" });
        let reply = desk.session_git(&owner, "push", body).await;
        let label = format!("{who} | push to an unregistered address");
        assert_eq!(reply.status, StatusCode::OK, "{label}: {}", reply.body);
        assert_ne!(desk.repos().second, before.second, "{label}");
    }

    let unauthorized = StatusCode::UNAUTHORIZED;
    let callers = [
        (
            "phone, only proj-a",
            desk.phone("mobile:standard", Some(json!([desk.project_a])))
                .await,
            StatusCode::FORBIDDEN,
            "project_forbidden",
        ),
        (
            "phone, readonly",
            desk.phone("mobile:readonly", None).await,
            StatusCode::FORBIDDEN,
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
    for (who, caller, status, code) in &callers {
        for request in desk.requests() {
            desk.reset(&request.remote_main, &request.remote_feat);
            let before = desk.repos();
            let reply = desk
                .session_git_raw(caller, request.action, &request.body)
                .await;
            let label = format!("{who} | {} {}", request.action, request.body);
            let want = Want::Refused(*status, code);
            problems.extend(desk.problem(&label, &reply, &before, &want));
        }
    }
    assert_no_problems(&problems);
}

#[tokio::test]
async fn phones_commit_and_push_in_allowed_projects() {
    let desk = Desk::start().await;
    let (base, ahead) = (desk.base.as_str(), desk.ahead.as_str());
    let pushed = |main, feat| Want::Pushed { main, feat };
    let mut problems = Vec::new();

    for (who, phone) in [
        ("any project", desk.phone("mobile:standard", None).await),
        (
            "only proj-b",
            desk.phone("mobile:standard", Some(json!([desk.project_b])))
                .await,
        ),
    ] {
        let wanted = [
            Want::Committed,
            BROKEN_JSON,
            pushed(base, ahead),
            pushed(base, ahead),
            pushed(ahead, base),
            pushed("", base),
            pushed(ahead, base),
            pushed(base, ahead),
            UNREGISTERED,
            BROKEN_JSON,
        ];
        let requests = desk.requests();
        assert_eq!(requests.len(), wanted.len());
        for (request, want) in requests.iter().zip(&wanted) {
            desk.reset(&request.remote_main, &request.remote_feat);
            let before = desk.repos();
            let reply = desk
                .session_git_raw(&phone, request.action, &request.body)
                .await;
            let label = format!("{who} | {} {}", request.action, request.body);
            problems.extend(desk.problem(&label, &reply, &before, want));
        }

        desk.reset(base, base);
        let before = desk.repos();
        let body = json!({ "remote": "nowhere" });
        let reply = desk.session_git(&phone, "push", body).await;
        assert_eq!(reply.code(), "unregistered_remote", "{who}: {}", reply.body);
        let label = format!("{who} | push to a remote name that does not exist");
        problems.extend(desk.problem(&label, &reply, &before, &UNREGISTERED));

        desk.reset(base, base);
        git(&desk.work, &["tag", "-f", "feat", base]);
        let before = desk.repos();
        let reply = desk.session_git(&phone, "push", json!({})).await;
        git(&desk.work, &["tag", "-d", "feat"]);
        let label = format!("{who} | push without a branch while a tag has the same name");
        problems.extend(desk.problem(&label, &reply, &before, &pushed(base, ahead)));

        desk.reset(base, base);
        git(&desk.work, &["config", "push.default", "upstream"]);
        git(
            &desk.work,
            &["config", "branch.feat.merge", "refs/heads/main"],
        );
        let before = desk.repos();
        let reply = desk.session_git(&phone, "push", json!({})).await;
        assert_eq!(reply.body["branch"], "feat", "{who}: {}", reply.body);
        let label = format!("{who} | push without a branch, git config points feat at main");
        problems.extend(desk.problem(&label, &reply, &before, &pushed(base, ahead)));

        for body in [json!({}), json!({ "branch": "main" })] {
            desk.reset(base, base);
            git(&desk.work, &["checkout", "-q", "-f", "-B", "main", ahead]);
            let before = desk.repos();
            let reply = desk.session_git(&phone, "push", body.clone()).await;
            let label = format!("{who} | push {body} from main");
            problems.extend(desk.problem(&label, &reply, &before, &pushed(ahead, base)));
        }

        desk.reset(base, base);
        let before = desk.repos();
        let body = json!({ "remote": desk.root.join("origin.git"), "branch": "feat" });
        let reply = desk.session_git(&phone, "push", body).await;
        let label = format!("{who} | push to the address of a registered remote");
        problems.extend(desk.problem(&label, &reply, &before, &pushed(base, ahead)));

        desk.reset(base, base);
        git(&desk.work, &["checkout", "-q", "-f", "--detach", ahead]);
        let before = desk.repos();
        let reply = desk.session_git(&phone, "push", json!({})).await;
        assert_eq!(reply.code(), "detached_head", "{who}: {}", reply.body);
        let label = format!("{who} | push without a branch from a detached HEAD");
        let want = Want::Refused(StatusCode::CONFLICT, "detached_head");
        problems.extend(desk.problem(&label, &reply, &before, &want));
    }
    assert_no_problems(&problems);
}

#[tokio::test]
async fn an_allowed_session_never_changes_another_projects_repository() {
    let mut desk = Desk::start().await;
    let base = desk.base.clone();
    let proj_a = desk.root.join("proj-a");
    let outside = desk.root.join("outside-worktree");
    let inside_a = proj_a.join("borrowed");
    for (folder, branch) in [(&outside, "side"), (&inside_a, "borrowed")] {
        let folder = folder.to_str().expect("path");
        git(&desk.work, &["worktree", "add", "-q", "-b", branch, folder]);
    }
    let nested = proj_a.join("nested");
    fs::create_dir_all(&nested).expect("create nested project");
    git(&nested, &["init", "-q", "-b", "main"]);
    git(&nested, &["config", "user.name", "Test"]);
    git(&nested, &["config", "user.email", "test@example.com"]);
    commit_file(&nested, "tracked.txt");
    let nested_outside = desk.root.join("nested-worktree");
    let nested_inside = proj_a.join("nested-worktree");
    for (folder, branch) in [(&nested_outside, "outside"), (&nested_inside, "inside")] {
        let folder = folder.to_str().expect("path");
        git(&nested, &["worktree", "add", "-q", "-b", branch, folder]);
    }
    let nested_refs = refs(&nested);
    let plain = desk.root.join("plain");
    fs::create_dir_all(&plain).expect("create project without git");
    let body = json!({ "name": "nested", "path": nested });
    desk.owner_post("/api/projects", body).await;
    let project_plain = desk.create_project("plain").await;

    let only_a = desk
        .phone("mobile:standard", Some(json!([desk.project_a])))
        .await;
    let only_b = desk
        .phone("mobile:standard", Some(json!([desk.project_b])))
        .await;
    let any = desk.phone("mobile:standard", None).await;
    let forbidden = Want::Refused(StatusCode::FORBIDDEN, "project_forbidden");
    let mut problems = Vec::new();

    let work = desk.work.clone();
    for (what, folder) in [
        ("the folder of proj-b", &work),
        ("a worktree of proj-b", &outside),
        ("a worktree of proj-b inside proj-a", &inside_a),
        ("a registered project inside proj-a", &nested),
        ("a worktree of the project inside proj-a", &nested_outside),
        (
            "a worktree of the project inside proj-a, in proj-a",
            &nested_inside,
        ),
        ("a registered project without git", &plain),
    ] {
        desk.session = desk.create_session(&desk.project_a, folder).await;
        for request in desk.requests() {
            desk.reset(&request.remote_main, &request.remote_feat);
            fs::write(folder.join("tracked.txt"), "edited\n").expect("edit tracked file");
            let before = desk.repos();
            let reply = desk
                .session_git_raw(&only_a, request.action, &request.body)
                .await;
            let label = format!("{what} | {} {}", request.action, request.body);
            problems.extend(desk.problem(&label, &reply, &before, &forbidden));
        }
    }
    assert_no_problems(&problems);
    assert_eq!(refs(&nested), nested_refs);

    let inside_b = desk.work.join("docs");
    fs::create_dir_all(&inside_b).expect("create a folder in proj-b");
    let own_nested = proj_a.join("own");
    fs::create_dir_all(&own_nested).expect("create a repository in proj-a");
    git(&own_nested, &["init", "-q", "-b", "main"]);
    git(&own_nested, &["config", "user.name", "Test"]);
    git(&own_nested, &["config", "user.email", "test@example.com"]);
    commit_file(&own_nested, "tracked.txt");
    let in_plain = plain.join("derived");
    let folder = in_plain.to_str().expect("path");
    git(
        &desk.work,
        &["worktree", "add", "-q", "-b", "derived", folder],
    );
    let (project_a, project_b) = (desk.project_a.clone(), desk.project_b.clone());
    for (what, caller, project, folder) in [
        ("own worktree", &only_b, &project_b, &outside),
        (
            "own worktree inside another project",
            &only_b,
            &project_b,
            &inside_a,
        ),
        (
            "own worktree inside a project without git",
            &only_b,
            &project_b,
            &in_plain,
        ),
        ("own subfolder", &only_b, &project_b, &inside_b),
        (
            "own repository in a subfolder",
            &only_a,
            &project_a,
            &own_nested,
        ),
        ("own folder", &only_a, &project_a, &proj_a),
        ("a phone without a limit", &any, &project_a, &outside),
    ] {
        desk.reset(&base, &base);
        let top = PathBuf::from(git(folder, &["rev-parse", "--show-toplevel"]));
        fs::write(top.join("tracked.txt"), format!("{what}\n")).expect("edit tracked file");
        let head = git(folder, &["rev-parse", "HEAD"]);
        desk.session = desk.create_session(project, folder).await;
        let reply = desk
            .session_git(caller, "commit", json!({ "message": what }))
            .await;
        assert_eq!(reply.status, StatusCode::OK, "{what}: {}", reply.body);
        assert_eq!(git(folder, &["rev-parse", "HEAD^"]), head, "{what}");
    }

    desk.reset(&base, &base);
    desk.session = desk.create_session(&project_b, &outside).await;
    let reply = desk
        .session_git(&only_b, "push", json!({ "branch": "side" }))
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
    let side = git(&outside, &["rev-parse", "HEAD"]);
    assert_eq!(desk.origin_branch("side"), side);

    let only_plain = desk
        .phone("mobile:standard", Some(json!([project_plain])))
        .await;
    desk.session = desk.create_session(&project_plain, &plain).await;
    for action in ["commit", "push"] {
        let reply = desk
            .session_git(&only_plain, action, json!({ "message": "plain" }))
            .await;
        assert_eq!(reply.status, StatusCode::CONFLICT, "{}", reply.body);
        assert_eq!(reply.code(), "not_a_repo", "{action}");
    }
}

#[tokio::test]
async fn workbench_git_push_sets_upstream_only_for_named_non_delete_pushes() {
    let desk = Desk::start().await;
    let owner = desk.bearer(OWNER_TOKEN);

    git(&desk.work, &["checkout", "-q", "-b", "feat-track", "main"]);
    git(
        &desk.work,
        &["config", "branch.feat-track.remote", "origin"],
    );
    git(
        &desk.work,
        &["config", "branch.feat-track.merge", "refs/heads/main"],
    );
    let track_head = commit_file(&desk.work, "feat-track.txt");

    let push_named = desk
        .session_git(
            &owner,
            "push",
            json!({ "remote": "origin", "branch": "feat-track" }),
        )
        .await;
    assert_eq!(push_named.status, StatusCode::OK, "{}", push_named.body);
    assert_eq!(desk.origin_branch("feat-track"), track_head);
    assert_eq!(
        git(&desk.work, &["config", "--get", "branch.feat-track.remote"]),
        "origin"
    );
    assert_eq!(
        git(&desk.work, &["config", "--get", "branch.feat-track.merge"]),
        "refs/heads/feat-track"
    );

    git(&desk.work, &["checkout", "-q", "-b", "feat-path", "main"]);
    let path_head = commit_file(&desk.work, "feat-path.txt");
    let second = desk.root.join("second.git");
    let second_str = second.to_str().expect("second path");

    let push_path = desk
        .session_git(
            &owner,
            "push",
            json!({ "remote": second_str, "branch": "feat-path" }),
        )
        .await;
    assert_eq!(push_path.status, StatusCode::OK, "{}", push_path.body);
    assert_eq!(
        git(
            &second,
            &[
                "for-each-ref",
                "--format=%(objectname)",
                "refs/heads/feat-path"
            ]
        ),
        path_head
    );
    let unset_remote = command_std_without_git_env("git")
        .current_dir(&desk.work)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(["config", "--get", "branch.feat-path.remote"])
        .output()
        .expect("check unset tracking");
    assert!(!unset_remote.status.success());

    let push_delete = desk
        .session_git(
            &owner,
            "push",
            json!({ "remote": "origin", "branch": ":feat-track" }),
        )
        .await;
    assert_eq!(push_delete.status, StatusCode::OK, "{}", push_delete.body);
    assert_eq!(desk.origin_branch("feat-track"), "");

    let rel_remote = desk.work.join("rel-remote.git");
    fs::create_dir_all(&rel_remote).expect("create relative bare remote");
    git(&rel_remote, &["init", "-q", "--bare"]);
    git(&desk.work, &["checkout", "-q", "-b", "feat-rel", "main"]);
    let rel_head = commit_file(&desk.work, "feat-rel.txt");
    let push_rel = desk
        .session_git(
            &owner,
            "push",
            json!({ "remote": "rel-remote.git", "branch": "feat-rel" }),
        )
        .await;
    assert_eq!(push_rel.status, StatusCode::OK, "{}", push_rel.body);
    assert_eq!(
        git(
            &rel_remote,
            &[
                "for-each-ref",
                "--format=%(objectname)",
                "refs/heads/feat-rel"
            ]
        ),
        rel_head
    );
    let unset_rel_remote = command_std_without_git_env("git")
        .current_dir(&desk.work)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(["config", "--get", "branch.feat-rel.remote"])
        .output()
        .expect("check unset relative tracking");
    assert!(!unset_rel_remote.status.success());

    git(
        &desk.work,
        &["checkout", "-q", "-b", "feat-force-del", "main"],
    );
    commit_file(&desk.work, "feat-force-del.txt");
    let push_fd_seed = desk
        .session_git(
            &owner,
            "push",
            json!({ "remote": "origin", "branch": "feat-force-del" }),
        )
        .await;
    assert_eq!(push_fd_seed.status, StatusCode::OK, "{}", push_fd_seed.body);
    let push_fd = desk
        .session_git(
            &owner,
            "push",
            json!({ "remote": "origin", "branch": "+:feat-force-del" }),
        )
        .await;
    assert_eq!(push_fd.status, StatusCode::OK, "{}", push_fd.body);
    assert_eq!(desk.origin_branch("feat-force-del"), "");

    git(&desk.work, &["checkout", "-q", "-b", "wild-a", "main"]);
    let wild_head = commit_file(&desk.work, "wild-a.txt");
    let push_wild = desk
        .session_git(
            &owner,
            "push",
            json!({ "remote": "origin", "branch": "refs/heads/wild-*:refs/heads/wild-*" }),
        )
        .await;
    assert_eq!(push_wild.status, StatusCode::OK, "{}", push_wild.body);
    assert_eq!(desk.origin_branch("wild-a"), wild_head);
    let unset_wild_remote = command_std_without_git_env("git")
        .current_dir(&desk.work)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .args(["config", "--get", "branch.wild-a.remote"])
        .output()
        .expect("check unset wildcard tracking");
    assert!(!unset_wild_remote.status.success());
}
