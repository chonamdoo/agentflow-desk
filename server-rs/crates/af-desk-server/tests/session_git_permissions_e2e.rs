#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};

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

struct Phone {
    caller: Caller,
    key: BiometricKey,
}

struct BiometricKey {
    pem: PathBuf,
    public: String,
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
    other_session: String,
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

fn openssl(args: &[&str]) -> String {
    let output = Command::new("openssl")
        .args(args)
        .output()
        .expect("run openssl");
    assert!(
        output.status.success(),
        "openssl {args:?}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).trim().to_string()
}

fn with_proof(mut body: Value, proof: &Value) -> Value {
    for field in ["biometricChallengeId", "biometricSignature"] {
        body[field] = proof[field].clone();
    }
    body
}

impl BiometricKey {
    fn generate(dir: &Path, name: &str) -> Self {
        let pem = dir.join(format!("{name}.pem"));
        let der = dir.join(format!("{name}.der"));
        let (pem_arg, der_arg) = (pem.to_str().expect("path"), der.to_str().expect("path"));
        openssl(&[
            "ecparam",
            "-name",
            "prime256v1",
            "-genkey",
            "-noout",
            "-out",
            pem_arg,
        ]);
        openssl(&[
            "ec", "-in", pem_arg, "-pubout", "-outform", "DER", "-out", der_arg,
        ]);
        let public = openssl(&["base64", "-A", "-in", der_arg]);
        Self { pem, public }
    }

    fn sign(&self, payload: &str) -> String {
        let message = self.pem.with_extension("msg");
        let signature = self.pem.with_extension("sig");
        fs::write(&message, payload).expect("write signing payload");
        let signature = signature.to_str().expect("path");
        openssl(&[
            "dgst",
            "-sha256",
            "-sign",
            self.pem.to_str().expect("path"),
            "-out",
            signature,
            message.to_str().expect("path"),
        ]);
        openssl(&["base64", "-A", "-in", signature])
    }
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
            other_session: String::new(),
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
        desk.session = desk.create_session().await;
        desk.other_session = desk.create_session().await;
        desk.set_default_branch(json!("main")).await;
        desk
    }

    async fn create_session(&self) -> String {
        let body = json!({ "role": "worker", "projectId": self.project_b, "cwd": self.work });
        let created = self.owner_post("/api/sessions", body).await;
        created["session"]["id"]
            .as_str()
            .expect("session id")
            .to_string()
    }

    async fn patch_default_branch(&self, caller: &Caller, branch: &Value) -> Reply {
        let path = format!("/api/projects/{}", self.project_b);
        let body = json!({ "defaultBranch": branch }).to_string();
        send(caller, Method::PATCH, &path, body).await
    }

    async fn set_default_branch(&self, branch: Value) {
        let owner = self.bearer(OWNER_TOKEN);
        let reply = self.patch_default_branch(&owner, &branch).await;
        assert_eq!(reply.status, StatusCode::OK, "{}", reply.body);
        assert_eq!(reply.body["defaultBranch"], branch, "{}", reply.body);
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
        self.pair(scope, projects, None).await
    }

    async fn phone_with_key(&self, name: &str, projects: Option<Value>) -> Phone {
        let key = BiometricKey::generate(&self.root, name);
        let caller = self
            .pair("mobile:standard", projects, Some((name, &key.public)))
            .await;
        Phone { caller, key }
    }

    async fn pair(
        &self,
        scope: &str,
        projects: Option<Value>,
        key: Option<(&str, &str)>,
    ) -> Caller {
        let mut request = json!({ "scope": scope, "allowLoopback": true });
        if let Some(projects) = projects {
            request["projectIds"] = projects;
        }
        let issued = self.owner_post("/api/network/mobile-pair", request).await;
        let mut exchange =
            json!({ "code": issued["code"], "deviceName": "test phone", "scope": scope });
        if let Some((name, public)) = key {
            exchange["deviceId"] = json!(name);
            exchange["deviceName"] = json!(name);
            exchange["biometricPublicKey"] = json!(public);
        }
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
        send(caller, Method::POST, &path, body.to_string()).await
    }

    async fn proof(&self, phone: &Phone, body: &Value) -> Result<Value, String> {
        let reply = self
            .session_git(&phone.caller, "push-challenge", body.clone())
            .await;
        let id = &reply.body["biometricChallengeId"];
        let Some(payload) = reply.body["signingPayload"].as_str() else {
            return Err(format!(
                "no biometric challenge for {body}: {} {}",
                reply.status.as_u16(),
                reply.code()
            ));
        };
        Ok(json!({
            "biometricChallengeId": id,
            "biometricSignature": phone.key.sign(payload),
            "signingPayload": payload,
        }))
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
        git(&self.work, &["update-ref", "refs/heads/main", &self.base]);
        git(&self.work, &["config", "push.default", "simple"]);
        git(
            &self.work,
            &["config", "branch.feat.merge", "refs/heads/feat"],
        );
        self.point_origin_head_at("trunk");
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
        let name = format!("refs/heads/{name}");
        git(
            &self.root.join("origin.git"),
            &["for-each-ref", "--format=%(objectname)", &name],
        )
    }

    fn point_origin_head_at(&self, branch: &str) {
        let target = format!("refs/heads/{branch}");
        git(
            &self.root.join("origin.git"),
            &["symbolic-ref", "HEAD", &target],
        );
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
        let old_rule = if reply.code() == "owner_required" {
            "[old owner-only code] "
        } else {
            ""
        };
        (!fine).then(|| {
            format!(
                "{old_rule}{label} | {} {} | expected {expected} | {}",
                reply.status.as_u16(),
                reply.code(),
                after.changed_from(before)
            )
        })
    }
}

async fn post(caller: &Caller, path: &str, body: Value) -> Reply {
    send(caller, Method::POST, path, body.to_string()).await
}

async fn send(caller: &Caller, method: Method, path: &str, body: String) -> Reply {
    let stream = TcpStream::connect(("127.0.0.1", caller.port))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(conn);
    let mut request = Request::builder()
        .method(method)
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

const BIOMETRIC: Want<'static> = Want::Refused(StatusCode::FORBIDDEN, "biometric_required");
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
        problems.extend(desk.problem(&label, &reply, &before, &UNREGISTERED));
    }

    let unauthorized = StatusCode::UNAUTHORIZED;
    let callers = [
        (
            "phone, only proj-a",
            desk.phone("mobile:standard", Some(json!([desk.project_a])))
                .await,
            StatusCode::NOT_FOUND,
            "session_not_found",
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
async fn phones_push_the_work_branch_directly_and_risky_pushes_need_biometrics() {
    let desk = Desk::start().await;
    let (base, ahead) = (desk.base.as_str(), desk.ahead.as_str());
    let work_branch = Want::Pushed {
        main: base,
        feat: ahead,
    };
    let mut problems = Vec::new();

    for (who, phone) in [
        (
            "phone, any project",
            desk.phone_with_key("any-project", None).await,
        ),
        (
            "phone, only proj-b",
            desk.phone_with_key("only-proj-b", Some(json!([desk.project_b])))
                .await,
        ),
    ] {
        let wanted = [
            &Want::Committed,
            &BROKEN_JSON,
            &work_branch,
            &work_branch,
            &BIOMETRIC,
            &BIOMETRIC,
            &BIOMETRIC,
            &BIOMETRIC,
            &UNREGISTERED,
            &BROKEN_JSON,
        ];
        let requests = desk.requests();
        assert_eq!(requests.len(), wanted.len());
        for (request, want) in requests.iter().zip(wanted) {
            desk.reset(&request.remote_main, &request.remote_feat);
            let before = desk.repos();
            let reply = desk
                .session_git_raw(&phone.caller, request.action, &request.body)
                .await;
            let label = format!("{who} | {} {}", request.action, request.body);
            problems.extend(desk.problem(&label, &reply, &before, want));
        }

        desk.reset(base, base);
        git(&desk.work, &["config", "push.default", "upstream"]);
        git(
            &desk.work,
            &["config", "branch.feat.merge", "refs/heads/main"],
        );
        let before = desk.repos();
        let reply = desk.session_git(&phone.caller, "push", json!({})).await;
        let label = format!("{who} | push without a branch, git config points feat at main");
        problems.extend(desk.problem(&label, &reply, &before, &work_branch));

        for body in [json!({}), json!({ "branch": "main" })] {
            desk.reset(base, base);
            git(&desk.work, &["checkout", "-q", "-f", "-B", "main", ahead]);
            let before = desk.repos();
            let reply = desk.session_git(&phone.caller, "push", body.clone()).await;
            let label = format!("{who} | push {body}, shared folder is on main");
            problems.extend(desk.problem(&label, &reply, &before, &BIOMETRIC));
        }

        desk.reset(base, base);
        desk.point_origin_head_at("main");
        let elsewhere = json!("elsewhere");
        let changed = desk.patch_default_branch(&phone.caller, &elsewhere).await;
        if !changed.status.is_success() {
            desk.set_default_branch(elsewhere).await;
        }
        let before = desk.repos();
        let body = json!({ "branch": "HEAD:main" });
        let reply = desk.session_git(&phone.caller, "push", body).await;
        let label = format!(
            "{who} | push HEAD:main after the phone changed defaultBranch ({})",
            changed.status.as_u16()
        );
        problems.extend(desk.problem(&label, &reply, &before, &BIOMETRIC));
        desk.set_default_branch(json!("main")).await;

        desk.reset(base, base);
        desk.point_origin_head_at("feat");
        let before = desk.repos();
        let reply = desk.session_git(&phone.caller, "push", json!({})).await;
        let label = format!("{who} | push feat, only the remote says feat is the default");
        problems.extend(desk.problem(&label, &reply, &before, &BIOMETRIC));

        desk.reset(base, base);
        desk.set_default_branch(Value::Null).await;
        git(
            &desk.root.join("origin.git"),
            &["update-ref", "--no-deref", "HEAD", base],
        );
        let before = desk.repos();
        let reply = desk.session_git(&phone.caller, "push", json!({})).await;
        let label = format!("{who} | push feat, default branch unknown");
        problems.extend(desk.problem(&label, &reply, &before, &BIOMETRIC));
        desk.set_default_branch(json!("main")).await;
    }
    assert_no_problems(&problems);
}

#[tokio::test]
async fn one_biometric_proof_covers_one_push_request_once() {
    let desk = Desk::start().await;
    let (base, ahead) = (desk.base.as_str(), desk.ahead.as_str());
    let diverged = desk.diverged.as_str();
    let phone = desk.phone_with_key("phone-one", None).await;
    let other = desk.phone_with_key("phone-two", None).await;
    let mut problems = Vec::new();

    for (body, remote_main, remote_feat, main, feat) in [
        (json!({ "branch": "HEAD:main" }), base, base, ahead, base),
        (json!({ "branch": ":main" }), base, base, "", base),
        (
            json!({ "branch": "+HEAD:main" }),
            diverged,
            base,
            ahead,
            base,
        ),
        (
            json!({ "remote": "origin", "branch": "feat", "forceWithLease": true }),
            base,
            diverged,
            base,
            ahead,
        ),
    ] {
        desk.reset(remote_main, remote_feat);
        let proof = match desk.proof(&phone, &body).await {
            Ok(proof) => proof,
            Err(missing) => {
                problems.push(missing);
                continue;
            }
        };
        let signed = with_proof(body.clone(), &proof);
        let before = desk.repos();
        let reply = desk
            .session_git(&phone.caller, "push", signed.clone())
            .await;
        let label = format!("first use of a proof | push {body}");
        let want = Want::Pushed { main, feat };
        problems.extend(desk.problem(&label, &reply, &before, &want));

        desk.reset(remote_main, remote_feat);
        let before = desk.repos();
        let reply = desk.session_git(&phone.caller, "push", signed).await;
        let label = format!("second use of the same proof | push {body}");
        problems.extend(desk.problem(&label, &reply, &before, &BIOMETRIC));
    }

    let to_main = json!({ "branch": "HEAD:main" });
    let force_feat = json!({ "branch": "feat", "forceWithLease": true });
    for (label, proved, sent) in [
        ("proof for another branch", &force_feat, &to_main),
        (
            "proof for a push, used to delete",
            &to_main,
            &json!({ "branch": ":main" }),
        ),
        (
            "proof for a plain push, used to force",
            &to_main,
            &json!({ "branch": "+HEAD:main" }),
        ),
    ] {
        desk.reset(base, base);
        match desk.proof(&phone, proved).await {
            Ok(proof) => {
                let before = desk.repos();
                let body = with_proof(sent.clone(), &proof);
                let reply = desk.session_git(&phone.caller, "push", body).await;
                problems.extend(desk.problem(label, &reply, &before, &BIOMETRIC));
            }
            Err(missing) => problems.push(format!("{label} | {missing}")),
        }
    }

    for label in [
        "a new commit after the proof",
        "proof from another phone",
        "proof from another conversation",
        "signature over other text",
    ] {
        desk.reset(base, base);
        let prover = if label == "proof from another phone" {
            &other
        } else {
            &phone
        };
        let mut proof = match desk.proof(prover, &to_main).await {
            Ok(proof) => proof,
            Err(missing) => {
                problems.push(format!("{label} | {missing}"));
                continue;
            }
        };
        let mut session = desk.session.as_str();
        match label {
            "a new commit after the proof" => {
                commit_file(&desk.work, "later.txt");
            }
            "proof from another conversation" => session = desk.other_session.as_str(),
            "signature over other text" => {
                proof["biometricSignature"] = json!(phone.key.sign("something else"));
            }
            _ => {}
        }
        let before = desk.repos();
        let path = format!("/api/sessions/{session}/git/push");
        let reply = post(&phone.caller, &path, with_proof(to_main.clone(), &proof)).await;
        problems.extend(desk.problem(label, &reply, &before, &BIOMETRIC));
    }

    desk.reset(base, base);
    let before = desk.repos();
    let keyless = desk.phone("mobile:standard", None).await;
    let reply = desk
        .session_git(&keyless, "push-challenge", to_main.clone())
        .await;
    let want = Want::Refused(StatusCode::FORBIDDEN, "biometric_key_missing");
    let label = "challenge for a phone without a biometric key";
    problems.extend(desk.problem(label, &reply, &before, &want));

    let unregistered = json!({ "remote": desk.root.join("second.git"), "branch": "feat" });
    let reply = desk
        .session_git(&phone.caller, "push-challenge", unregistered)
        .await;
    let label = "challenge for an unregistered address";
    problems.extend(desk.problem(label, &reply, &before, &UNREGISTERED));

    assert_no_problems(&problems);
}
