#![forbid(unsafe_code)]
#![cfg(unix)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;
use std::process::{Child, Stdio};

use af_desk_db::DeskDb;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const OWNER_TOKEN: &str = "pr-merge-permissions-owner-0123456789abcdef";
const HEAD_SHA: &str = "deadbeef11112222333344445555666677778888";
const OTHER_SHA: &str = "0000000011112222333344445555666677778888";
const FORWARD_HOST: &str = "127.0.0.1:54328";
const PR_NUMBERS: [i64; 5] = [7, 8, 9, 10, 11];

struct Desk {
    child: Child,
    port: u16,
    attach_port: u16,
    root: PathBuf,
    project_a: String,
    project_b: String,
}

impl Drop for Desk {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.root);
    }
}

impl Desk {
    async fn start() -> Self {
        let root = std::env::temp_dir().join(format!("af-pr-merge-{}", uuid::Uuid::new_v4()));
        for dir in ["data", "lock", "home", "bin", "proj-a/.git", "proj-b/.git"] {
            fs::create_dir_all(root.join(dir)).expect("create sandbox dir");
        }
        for name in ["proj-a", "proj-b"] {
            fs::write(
                root.join(name).join(".git/config"),
                format!("[core]\n\trepositoryformatversion = 0\n[remote \"origin\"]\n\turl = https://github.com/example/{name}.git\n"),
            )
            .expect("write git config");
        }
        fs::write(root.join("host-mode"), "normal\n").expect("write host mode");
        let prs: Vec<Value> = PR_NUMBERS.iter().map(|number| pr_json(*number)).collect();
        fs::write(root.join("prs.json"), json!(prs).to_string()).expect("write prs");
        let gh = root.join("bin/gh");
        fs::write(
            &gh,
            format!(
                r#"#!/bin/sh
echo "$@" >> "{root}/gh.log"
case "$1 $2" in
  "api user") echo '{{"login":"octocat"}}' ;;
  "issue list") echo '[]' ;;
  "issue create") echo 'https://github.com/example/proj-a/issues/42' ;;
  "pr list") /bin/cat "{root}/prs.json" ;;
  "pr view") echo '{view}' ;;
  "pr merge") echo "Merged" ;;
  *) exit 1 ;;
esac
"#,
                root = root.display(),
                view = pr_json(7),
            ),
        )
        .expect("write fake gh");
        fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).expect("chmod fake gh");

        let attach_port = std::net::TcpListener::bind(("127.0.0.1", 0))
            .and_then(|listener| listener.local_addr())
            .expect("free attach port")
            .port();
        let mut child = af_desk_server::git_env::command_std_without_git_env(env!(
            "CARGO_BIN_EXE_af-desk-server"
        ))
        .current_dir(&root)
        .env("HOME", root.join("home"))
        .env("AFDESK_HOME", root.join("home"))
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin", root.join("bin").display()),
        )
        .env("AFDESK_TOKEN", OWNER_TOKEN)
        .env("AFDESK_TEST_GH_BIN", &gh)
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
            project_a: String::new(),
            project_b: String::new(),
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
        let sync = format!("/api/projects/{}/github/sync", desk.project_b);
        let (status, synced) = desk.bearer(OWNER_TOKEN, &sync, json!({})).await;
        assert_eq!(status, StatusCode::OK, "{synced}");
        desk
    }

    async fn create_project(&self, name: &str) -> String {
        let body = json!({ "name": name, "path": self.root.join(name) });
        let (status, created) = self.bearer(OWNER_TOKEN, "/api/projects", body).await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        created["id"]
            .as_str()
            .or_else(|| created["project"]["id"].as_str())
            .expect("project id")
            .to_string()
    }

    async fn bearer(&self, token: &str, path: &str, body: Value) -> (StatusCode, Value) {
        let host = format!("127.0.0.1:{}", self.port);
        let auth = format!("Bearer {token}");
        let mut headers = vec![("host", host.as_str())];
        if !token.is_empty() {
            headers.push(("authorization", auth.as_str()));
        }
        let (status, _, value) = post(self.port, path, &headers, body).await;
        (status, value)
    }

    async fn phone(&self, scope: &str, projects: Option<Value>) -> String {
        let mut request = json!({ "scope": scope, "allowLoopback": true });
        if let Some(projects) = projects {
            request["projectIds"] = projects;
        }
        let (status, issued) = self
            .bearer(OWNER_TOKEN, "/api/network/mobile-pair", request)
            .await;
        assert_eq!(status, StatusCode::OK, "{issued}");
        let exchange =
            json!({ "code": issued["code"], "deviceName": "test phone", "scope": scope });
        let (status, exchanged) = self.bearer("", "/api/auth/pair/exchange", exchange).await;
        assert_eq!(status, StatusCode::OK, "{exchanged}");
        exchanged["sessionToken"]
            .as_str()
            .expect("session token")
            .to_string()
    }

    async fn merge(&self, token: &str, number: i64, body: Value) -> (StatusCode, Value) {
        let path = format!("/api/prs/{}:{number}/merge", self.project_b);
        self.bearer(token, &path, body).await
    }

    fn all_gh_calls(&self) -> Vec<String> {
        fs::read_to_string(self.root.join("gh.log"))
            .unwrap_or_default()
            .lines()
            .map(ToString::to_string)
            .collect()
    }

    fn gh_calls(&self) -> Vec<String> {
        fs::read_to_string(self.root.join("gh.log"))
            .unwrap_or_default()
            .lines()
            .filter(|line| line.starts_with("pr merge") || line.starts_with("pr view"))
            .map(ToString::to_string)
            .collect()
    }

    fn merges(&self) -> Vec<String> {
        let mut calls = self.gh_calls();
        calls.retain(|line| line.starts_with("pr merge"));
        calls
    }

    fn state(&self, number: i64) -> String {
        let db = DeskDb::open(&self.root.join("data/agentflow.db"), None).expect("open db");
        let pr = db
            .find_github_pr(&number.to_string(), Some(&self.project_b))
            .expect("stored PR");
        pr["state"].as_str().expect("PR state").to_string()
    }
}

fn pr_json(number: i64) -> Value {
    json!({
        "number": number,
        "title": "Fix pipeline",
        "state": "OPEN",
        "isDraft": false,
        "url": format!("https://github.com/example/proj-b/pull/{number}"),
        "headRefName": "feat/fix",
        "baseRefName": "main",
        "headRefOid": HEAD_SHA,
        "statusCheckRollup": [],
        "mergeable": "MERGEABLE",
        "createdAt": "2026-12-01T00:00:00Z",
        "updatedAt": "2026-12-03T00:00:00Z",
    })
}

async fn send(
    port: u16,
    method: Method,
    path: &str,
    headers: &[(&str, &str)],
    body: Option<Value>,
) -> (StatusCode, Option<String>, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(conn);
    let mut request = Request::builder().method(method).uri(path);
    let payload = match body {
        Some(value) => {
            request = request.header("content-type", "application/json");
            bytes::Bytes::from(value.to_string())
        }
        None => bytes::Bytes::new(),
    };
    for (name, value) in headers {
        request = request.header(*name, *value);
    }
    let request = request.body(Full::new(payload)).expect("request");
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
    (
        status,
        cookie,
        serde_json::from_slice(&raw).unwrap_or(Value::Null),
    )
}

async fn post(
    port: u16,
    path: &str,
    headers: &[(&str, &str)],
    body: Value,
) -> (StatusCode, Option<String>, Value) {
    send(port, Method::POST, path, headers, Some(body)).await
}

async fn bearer_req(
    port: u16,
    token: &str,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let host = format!("127.0.0.1:{port}");
    let auth = format!("Bearer {token}");
    let mut headers = vec![("host", host.as_str())];
    if !token.is_empty() {
        headers.push(("authorization", auth.as_str()));
    }
    let (status, _, value) = send(port, method, path, &headers, body).await;
    (status, value)
}

#[tokio::test]
async fn phones_merge_pull_requests_in_allowed_projects() {
    let desk = Desk::start().await;
    let any_project = desk.phone("mobile:standard", None).await;
    let only_a = desk
        .phone("mobile:standard", Some(json!([desk.project_a])))
        .await;
    let only_b = desk
        .phone("mobile:standard", Some(json!([desk.project_b])))
        .await;
    let readonly = desk.phone("mobile:readonly", None).await;

    let before = desk.gh_calls();
    let forbidden = StatusCode::FORBIDDEN;
    for (who, token, status, code) in [
        ("only proj-a", &only_a, forbidden, "project_forbidden"),
        ("readonly", &readonly, forbidden, "forbidden"),
        (
            "no token",
            &String::new(),
            StatusCode::UNAUTHORIZED,
            "unauthorized",
        ),
    ] {
        for body in [
            json!({}),
            json!({ "sha": HEAD_SHA }),
            json!({ "sha": OTHER_SHA }),
            json!({ "method": "merge", "projectId": desk.project_b }),
        ] {
            let (got, reply) = desk.merge(token, 7, body.clone()).await;
            assert_eq!(got, status, "{who} {body}: {reply}");
            assert_eq!(reply["error"]["code"], code, "{who} {body}: {reply}");
            assert_eq!(desk.gh_calls(), before, "{who} {body}");
            assert_eq!(desk.state(7), "open", "{who} {body}");
        }
    }

    for token in [OWNER_TOKEN, &any_project, &only_b] {
        let (status, stale) = desk.merge(token, 7, json!({ "sha": OTHER_SHA })).await;
        assert_eq!(status, StatusCode::CONFLICT, "{stale}");
        assert_eq!(stale["error"]["code"], "head_sha_mismatch", "{stale}");
        assert!(desk.merges().is_empty(), "{:?}", desk.merges());
        assert_eq!(desk.state(7), "open");
    }

    let (status, merged) = desk.merge(OWNER_TOKEN, 7, json!({ "sha": HEAD_SHA })).await;
    assert_eq!(status, StatusCode::OK, "{merged}");
    assert_eq!(merged["merged"], true, "{merged}");
    let merges_before_missing = desk.merges();
    let (status, missing) = desk.merge(OWNER_TOKEN, 8, json!({})).await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{missing}");
    assert_eq!(missing["error"]["code"], "missing_head_sha", "{missing}");
    assert_eq!(desk.merges(), merges_before_missing);
    assert_eq!(desk.state(8), "open");
    let (status, merged) = desk.merge(OWNER_TOKEN, 8, json!({ "sha": HEAD_SHA })).await;
    assert_eq!(status, StatusCode::OK, "{merged}");

    let (status, issued) = desk
        .bearer(
            OWNER_TOKEN,
            "/api/auth/device/issue",
            json!({ "label": "test desktop" }),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{issued}");
    let origin = format!("http://{FORWARD_HOST}");
    let forward = [("host", FORWARD_HOST), ("origin", origin.as_str())];
    let exchange = json!({ "code": issued["code"], "deviceLabel": "test desktop" });
    let (status, cookie, exchanged) = post(
        desk.attach_port,
        "/api/auth/device/exchange",
        &forward,
        exchange,
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{exchanged}");
    let cookie = cookie.expect("attach cookie");
    let ssh_owner = [forward[0], forward[1], ("cookie", cookie.as_str())];
    let path = format!("/api/prs/{}:9/merge", desk.project_b);
    let body = json!({ "sha": HEAD_SHA });
    let (status, _, merged) = post(desk.attach_port, &path, &ssh_owner, body).await;
    assert_eq!(status, StatusCode::OK, "{merged}");

    let merges_before_missing = desk.merges();
    let (status, missing) = desk
        .merge(&only_b, 11, json!({ "projectId": desk.project_b }))
        .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{missing}");
    assert_eq!(missing["error"]["code"], "missing_head_sha", "{missing}");
    assert_eq!(desk.merges(), merges_before_missing);
    assert_eq!(desk.state(11), "open");

    for (token, number, body) in [
        (&any_project, 10, json!({ "sha": HEAD_SHA })),
        (
            &only_b,
            11,
            json!({ "projectId": desk.project_b, "sha": HEAD_SHA }),
        ),
    ] {
        let (status, merged) = desk.merge(token, number, body).await;
        assert_eq!(status, StatusCode::OK, "{merged}");
        assert_eq!(merged["merged"], true, "{merged}");
    }

    let repo = "--repo example/proj-b --squash";
    assert_eq!(
        desk.merges(),
        [
            format!("pr merge 7 {repo} --match-head-commit {HEAD_SHA}"),
            format!("pr merge 8 {repo} --match-head-commit {HEAD_SHA}"),
            format!("pr merge 9 {repo} --match-head-commit {HEAD_SHA}"),
            format!("pr merge 10 {repo} --match-head-commit {HEAD_SHA}"),
            format!("pr merge 11 {repo} --match-head-commit {HEAD_SHA}"),
        ]
    );
    for number in PR_NUMBERS {
        assert_eq!(desk.state(number), "merged");
    }
}

#[tokio::test]
async fn restricted_phone_cannot_read_or_write_foreign_github_routes_including_padded_ids() {
    let desk = Desk::start().await;
    let only_a = desk
        .phone("mobile:standard", Some(json!([desk.project_a])))
        .await;
    let any_project = desk.phone("mobile:standard", None).await;
    let before = desk.all_gh_calls();

    for (method, path, body) in [
        (Method::GET, format!("/api/prs/{}:7", desk.project_b), None),
        (
            Method::GET,
            format!("/api/prs/7?projectId={}", desk.project_b),
            None,
        ),
        (
            Method::GET,
            format!("/api/prs/{}:7/diff", desk.project_b),
            None,
        ),
        (
            Method::GET,
            format!("/api/projects/{}/github/prs", desk.project_b),
            None,
        ),
        (
            Method::GET,
            format!("/api/projects/{}/github/issues", desk.project_b),
            None,
        ),
        (
            Method::GET,
            format!("/api/projects/{}/github/issues/1", desk.project_b),
            None,
        ),
        (
            Method::POST,
            format!("/api/projects/{}/github/issues", desk.project_b),
            Some(json!({ "title": "Foreign issue" })),
        ),
        (
            Method::POST,
            format!("/api/projects/{}/github/sync", desk.project_b),
            Some(json!({})),
        ),
        (
            Method::POST,
            format!("/api/projects/{}%20/github/issues", desk.project_b),
            Some(json!({ "title": "Padded foreign issue" })),
        ),
        (
            Method::POST,
            format!("/api/projects/{}%20/github/sync", desk.project_b),
            Some(json!({})),
        ),
    ] {
        let (status, answer) = bearer_req(desk.port, &only_a, method.clone(), &path, body).await;
        assert_eq!(status, StatusCode::NOT_FOUND, "{method} {path}: {answer}");
    }
    assert_eq!(
        desk.all_gh_calls(),
        before,
        "foreign github/pr requests must make zero gh calls"
    );

    let (status, allowed_issue) = bearer_req(
        desk.port,
        &only_a,
        Method::POST,
        &format!("/api/projects/{}/github/issues", desk.project_a),
        Some(json!({ "title": "Allowed issue" })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{allowed_issue}");

    for token in [&any_project, OWNER_TOKEN] {
        let (status, prs) = bearer_req(
            desk.port,
            token,
            Method::GET,
            &format!("/api/projects/{}/github/prs", desk.project_b),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{prs}");
        let (status, pr) = bearer_req(
            desk.port,
            token,
            Method::GET,
            &format!("/api/prs/{}:7", desk.project_b),
            None,
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{pr}");
    }

    let before_reserved = desk.all_gh_calls();
    let (miss_st, miss_body) = bearer_req(
        desk.port,
        &only_a,
        Method::POST,
        "/api/projects/board/github/sync",
        Some(json!({})),
    )
    .await;
    assert_eq!(miss_st, StatusCode::NOT_FOUND, "{miss_body}");
    assert_eq!(
        miss_body["error"]["code"], "project_not_found",
        "{miss_body}"
    );
    let board_dir = desk.root.join("proj-board");
    fs::create_dir_all(board_dir.join(".git")).expect("mkdir proj-board");
    fs::write(
        board_dir.join(".git/config"),
        "[core]\n\trepositoryformatversion = 0\n[remote \"origin\"]\n\turl = https://github.com/example/proj-board.git\n",
    )
    .expect("write proj-board git config");
    let db = DeskDb::open(&desk.root.join("data/agentflow.db"), None).expect("open db");
    db.create_project(&json!({"id": "board", "name": "Board", "path": board_dir}))
        .expect("create board project");
    drop(db);
    let (foreign_st, foreign_body) = bearer_req(
        desk.port,
        &only_a,
        Method::POST,
        "/api/projects/board/github/sync",
        Some(json!({})),
    )
    .await;
    assert_eq!(foreign_st, StatusCode::NOT_FOUND, "{foreign_body}");
    assert_eq!(
        foreign_body, miss_body,
        "reserved project id must not reveal existence"
    );
    assert_eq!(
        desk.all_gh_calls(),
        before_reserved,
        "reserved project id requests must make zero gh calls"
    );
}
