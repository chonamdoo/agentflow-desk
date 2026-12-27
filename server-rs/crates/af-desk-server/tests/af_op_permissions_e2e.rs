#![forbid(unsafe_code)]
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::{PermissionsExt, symlink};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::git_env::command_std_without_git_env;
use af_desk_server::providers::SupportedProvider;
use af_desk_server::server::{RunningServer, spawn_server_with_isolated_discovery};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const OWNER_TOKEN: &str = "af-op-permissions-owner-token-0123456789abcdef";
const FORWARD_HOST: &str = "127.0.0.1:54327";
const FORWARD_ORIGIN: &str = "http://127.0.0.1:54327";
const RUN_ID: &str = "019a1b2c-3d4e-7f80-9123-456789abcdef";
const OTHER_RUN_ID: &str = "019a1b2c-3d4e-7f80-9123-456789abcdf0";
const APPROVAL_RUN_ID: &str = "019a1b2c-3d4e-7f80-9123-456789abcdf2";
const OTHER_APPROVAL_RUN_ID: &str = "019a1b2c-3d4e-7f80-9123-456789abcdf3";
const UNKNOWN_RUN_ID: &str = "019a1b2c-3d4e-7f80-9123-456789abcdf1";
const PR_HEAD: &str = "0123456789abcdef0123456789abcdef01234567";
const NEW_PR_HEAD: &str = "89abcdef0123456789abcdef0123456789abcdef";
const REQUEST_ID: &str = "5b3c1d2e-8f9a-4b0c-9d1e-2f3a4b5c6d7e";
const HOST_ID: &str = "11111111-1111-4111-8111-111111111111";
const BACKGROUND_CALLS: [&str; 7] = [
    "[status][--all]",
    "[status][--project]",
    "[capabilities]",
    "[host][id]",
    "[project][list]",
    "[--version]",
    "[state-root]",
];
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

#[derive(Clone)]
enum Caller {
    Bearer(String),
    SshAttach(String),
}

struct Harness {
    root: PathBuf,
    data_dir: PathBuf,
    repo_a: PathBuf,
    repo_b: PathBuf,
    log: PathBuf,
    alias_a: String,
    alias_b: String,
    server: RunningServer,
}

impl Harness {
    async fn start(label: &str) -> Self {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let root = std::env::temp_dir().join(format!(
            "af-op-perm-{label}-{}-{}-{nanos}",
            std::process::id(),
            TEMP_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        for dir in ["data", "home", "bin", "lock", "state", "proj-a/nested"] {
            fs::create_dir_all(root.join(dir)).expect("create sandbox dir");
        }
        let root = root.canonicalize().expect("canonical root");
        let (data_dir, repo_a, repo_b, log) = (
            root.join("data"),
            root.join("proj-a"),
            root.join("proj-b"),
            root.join("af.log"),
        );
        let repo_c = root.join("renamed-folder");
        for repo in [&repo_a, &repo_b, &repo_c] {
            fs::create_dir_all(repo).expect("repo dir");
            let init = command_std_without_git_env("git")
                .args(["init", "-q"])
                .arg(repo)
                .status()
                .expect("git init");
            assert!(init.success());
        }
        symlink(&repo_b, repo_a.join("link-to-b")).expect("symlink to repo b");
        let work = |run: &str, waiting: &str| {
            json!({
                "cards": [{
                    "key": "card-approval",
                    "origin": "card:card-approval",
                    "title": "approval",
                    "run": waiting,
                    "card_state": "NEEDS_YOU",
                }],
                "runs": [
                    { "run": run, "desired": "done", "card_state": "DONE" },
                    {
                        "run": waiting,
                        "desired": "live",
                        "card_state": "NEEDS_YOU",
                        "actions": [{
                            "op": "approve",
                            "label": "approve",
                            "approval_id": "tok",
                            "argv": ["continue", "--run", waiting, "--approve", "tok"],
                        }],
                    },
                ],
            })
        };
        let board = json!({
            "schema": "af-board/1",
            "state_root": root.join("state"),
            "projects": [
                { "id": "proj-a", "path": repo_a, "board": work(RUN_ID, APPROVAL_RUN_ID) },
                { "id": "proj-b", "path": repo_b, "board": work(OTHER_RUN_ID, OTHER_APPROVAL_RUN_ID) },
                { "id": "proj-c", "path": repo_c, "board": { "cards": [], "runs": [] } },
            ]
        });
        fs::write(root.join("board.json"), board.to_string()).expect("board");
        install_fake_af(&root, &data_dir, &log);

        let server = spawn_server_with_isolated_discovery(
            Config {
                port: 0,
                host: "127.0.0.1".to_string(),
                token: OWNER_TOKEN.to_string(),
                allowed_origins: Vec::new(),
                legacy_upstream: None,
                shadow_log: None,
                lock_home: root.join("lock"),
                data_dir: Some(data_dir.clone()),
                web_dir: None,
                migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
                version: "0.7.11-af-op-permissions".to_string(),
                instance_id: format!("inst-af-op-{label}"),
                attach_port: Some(0),
                headless_host: true,
                enable_ssh_attach: false,
                host_mode: HostMode::Normal,
                resume_cmd: None,
            },
            root.join("home"),
            root.join("bin"),
            true,
        )
        .await
        .expect("spawn server");
        let mut h = Self {
            root,
            data_dir,
            repo_a,
            repo_b,
            log,
            alias_a: String::new(),
            alias_b: String::new(),
            server,
        };
        h.alias_a = h.create_desk_project(&h.repo_a).await;
        h.alias_b = h.create_desk_project(&h.repo_b).await;
        h.create_desk_project(&repo_c).await;
        let report = af_desk_db::ProjectionWriter::for_data_dir(&h.data_dir)
            .apply_snapshot_json(&board.to_string())
            .expect("apply board");
        assert!(report.is_complete(), "{report:?}");
        h
    }

    async fn create_desk_project(&self, path: &Path) -> String {
        let (status, created) = self
            .send(
                &owner(),
                Method::POST,
                "/api/projects",
                Some(json!({ "path": path })),
            )
            .await;
        assert!(status.is_success(), "{created}");
        created["id"]
            .as_str()
            .or_else(|| created["project"]["id"].as_str())
            .unwrap_or_else(|| panic!("desk project id missing: {created}"))
            .to_string()
    }

    async fn send(
        &self,
        caller: &Caller,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> (StatusCode, Value) {
        let mut builder = Request::builder().method(method).uri(path);
        let port = match caller {
            Caller::Bearer(token) => {
                let port = self.server.port();
                builder = builder.header("host", format!("127.0.0.1:{port}"));
                if !token.is_empty() {
                    builder = builder.header("authorization", format!("Bearer {token}"));
                }
                port
            }
            Caller::SshAttach(cookie) => {
                builder = builder
                    .header("host", FORWARD_HOST)
                    .header("origin", FORWARD_ORIGIN);
                if !cookie.is_empty() {
                    builder = builder.header("cookie", cookie);
                }
                self.server.ssh_attach_port().expect("ssh attach port")
            }
        };
        let stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .expect("handshake");
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let payload = body.map_or_else(Vec::new, |value| value.to_string().into_bytes());
        let response = sender
            .send_request(
                builder
                    .header("content-type", "application/json")
                    .body(Full::new(bytes::Bytes::from(payload)))
                    .expect("request"),
            )
            .await
            .expect("send");
        let status = response.status();
        let set_cookie = response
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
        let mut parsed: Value = serde_json::from_slice(&raw).unwrap_or(Value::Null);
        if let (Some(cookie), Some(object)) = (set_cookie, parsed.as_object_mut()) {
            object.insert("testCookie".to_string(), json!(cookie));
        }
        (status, parsed)
    }

    async fn af(&self, caller: &Caller, op: &str, body: Value) -> (StatusCode, Value) {
        self.send(caller, Method::POST, &format!("/api/af/{op}"), Some(body))
            .await
    }

    async fn phone(&self, scope: &str, projects: Option<Value>) -> Caller {
        let mut request = json!({ "scope": scope, "allowLoopback": true });
        if let Some(projects) = projects {
            request["projectIds"] = projects;
        }
        let (status, issued) = self
            .send(
                &owner(),
                Method::POST,
                "/api/network/mobile-pair",
                Some(request),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{issued}");
        let (status, exchanged) = self
            .send(
                &Caller::Bearer(String::new()),
                Method::POST,
                "/api/auth/pair/exchange",
                Some(json!({ "code": issued["code"], "deviceName": "test phone", "scope": scope })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{exchanged}");
        Caller::Bearer(
            exchanged["sessionToken"]
                .as_str()
                .expect("session token")
                .to_string(),
        )
    }

    async fn approval(&self, caller: &Caller, project: &str) -> Value {
        let (status, inbox) = self.send(caller, Method::GET, "/api/inbox", None).await;
        assert_eq!(status, StatusCode::OK, "{inbox}");
        let id = format!("af:{project}:card-approval:approval:0");
        let items = inbox.as_array().expect("inbox items");
        let item = items
            .iter()
            .find(|item| item["id"] == id)
            .unwrap_or_else(|| panic!("{id} missing: {inbox}"));
        assert_eq!(item["resolution"]["af"]["endpoint"], "/api/af/act");
        item["resolution"]["af"]["body"].clone()
    }

    async fn ssh_owner(&self) -> Caller {
        let (status, issued) = self
            .send(
                &owner(),
                Method::POST,
                "/api/auth/device/issue",
                Some(json!({ "label": "test desktop" })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{issued}");
        let (status, exchanged) = self
            .send(
                &Caller::SshAttach(String::new()),
                Method::POST,
                "/api/auth/device/exchange",
                Some(json!({
                    "code": issued["code"],
                    "deviceLabel": "test desktop",
                    "instanceId": self.server.instance_id(),
                })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{exchanged}");
        Caller::SshAttach(
            exchanged["testCookie"]
                .as_str()
                .expect("attach cookie")
                .to_string(),
        )
    }

    fn calls(&self) -> Vec<String> {
        fs::read_to_string(&self.log)
            .unwrap_or_default()
            .lines()
            .filter(|line| {
                let args = line.splitn(3, '|').nth(2).unwrap_or_default();
                !args.contains("[--help]")
                    && !BACKGROUND_CALLS.iter().any(|noise| args.starts_with(noise))
            })
            .map(ToString::to_string)
            .collect()
    }

    fn call(&self, human: bool, cwd: &Path, args: &[&str]) -> String {
        let args: String = args.iter().map(|arg| format!("[{arg}]")).collect();
        let human = if human { "1" } else { "unset" };
        format!("{human}|{}|{args}", cwd.display())
    }

    async fn stop(self) {
        self.server.shutdown().await;
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn install_fake_af(root: &Path, data_dir: &Path, log: &Path) {
    let bin = root.join("bin/af");
    let script = format!(
        r#"#!/bin/sh
line="${{AF_HUMAN_SURFACE:-unset}}|$PWD|"
for arg in "$@"; do line="$line[$arg]"; done
printf '%s\n' "$line" >> "{log}"
case "$1" in
  host) echo '{HOST_ID}' ;;
  state-root) echo '{{"resolved":"{root}/state"}}' ;;
  status) /bin/cat "{root}/board.json" ;;
  project) echo '{{"project":{{"id":"proj-new","path":"'"$3"'"}}}}' ;;
  merge)
    [ -f "{root}/github-head" ] || {{ echo '{{"ok":true}}'; exit 0; }}
    "{root}/bin/gh" pr merge 1 --match-head-commit "$5" || {{
      echo 'af: sha_mismatch: the PR head is not the confirmed commit' >&2
      exit 2
    }}
    [ "$("{root}/bin/gh" pr view 1)" = MERGED ] || {{
      echo 'af: merge_unconfirmed: could not confirm the merge' >&2
      exit 4
    }}
    echo '{{"ok":true}}' ;;
  *) echo '{{"ok":true}}' ;;
esac
"#,
        log = log.display(),
        root = root.display(),
    );
    fs::write(&bin, script).expect("fake af");
    fs::set_permissions(&bin, fs::Permissions::from_mode(0o755)).expect("chmod fake af");
    let gh = root.join("bin/gh");
    let script = format!(
        r#"#!/bin/sh
printf '%s\n' "$*" >> "{root}/gh.log"
case "$2" in
  merge) [ "$5" = "$(/bin/cat "{root}/github-head")" ] ;;
  view) /bin/cat "{root}/github-state" ;;
esac
"#,
        root = root.display(),
    );
    fs::write(&gh, script).expect("fake gh");
    fs::set_permissions(&gh, fs::Permissions::from_mode(0o755)).expect("chmod fake gh");
    fs::write(
        data_dir.join("tools.lock.json"),
        json!({ "schema": 1, "af": { "path": bin } }).to_string(),
    )
    .expect("tools lock");
}

fn owner() -> Caller {
    Caller::Bearer(OWNER_TOKEN.to_string())
}

fn read_body(path: &str, field: &str, project: &str) -> Value {
    let mut body = json!({ field: project });
    if path == "cost" {
        body["run"] = json!(RUN_ID);
    }
    body
}

fn assert_refused(label: &str, response: &(StatusCode, Value), status: StatusCode, code: &str) {
    assert_eq!(response.0, status, "{label}: {}", response.1);
    assert_eq!(response.1["error"]["code"], code, "{label}: {}", response.1);
}

fn project_requests(project: &Value) -> Vec<(&'static str, Value)> {
    let mut requests: Vec<(&'static str, Value)> = [
        "publish",
        "pause",
        "resume",
        "unhold",
        "approve",
        "decide",
        "retro",
        "reconcile",
        "abort-run",
        "close",
    ]
    .into_iter()
    .map(|op| (op, json!({ "project": project, "run": RUN_ID })))
    .collect();
    requests.extend([
        (
            "merge",
            json!({ "project": project, "run": RUN_ID, "expect": PR_HEAD }),
        ),
        ("hold", json!({ "project": project, "mode": "pause" })),
        (
            "abort",
            json!({ "project": project, "request_id": REQUEST_ID }),
        ),
        ("claim", json!({ "project": project, "card": "c-1" })),
        ("install", json!({ "project": project })),
        (
            "start",
            json!({ "project": project, "request_id": REQUEST_ID, "task": "t", "noApproval": true }),
        ),
        (
            "pm-start",
            json!({ "project": project, "request_id": REQUEST_ID, "task": "t" }),
        ),
        ("project-remove", json!({ "id": project })),
    ]);
    requests
}

fn owner_only_requests() -> Vec<(&'static str, Value)> {
    vec![("future-op", json!({ "project": "proj-a", "run": RUN_ID }))]
}

fn every_request() -> Vec<(&'static str, Value)> {
    let mut requests = project_requests(&json!("proj-a"));
    requests.push(("hold-global", json!({ "mode": "clear" })));
    requests.push((
        "act",
        json!({ "project": "proj-a", "run": RUN_ID, "op": "approve", "action_key": "k" }),
    ));
    requests.extend(owner_only_requests());
    requests
}

fn expected_args(op: &str) -> Vec<&'static str> {
    match op {
        "publish" | "pause" | "resume" | "unhold" | "approve" | "decide" | "retro" => {
            vec!["--run", RUN_ID]
        }
        "merge" => vec!["--run", RUN_ID, "--expect", PR_HEAD],
        "reconcile" => vec!["reconcile", "--project", "proj-a", "--run", RUN_ID],
        "abort-run" => vec!["abort", "--run", RUN_ID],
        "close" => vec!["reconcile", "--run", RUN_ID, "--end-workers"],
        "hold" => vec!["hold", "--pause"],
        "abort" => vec!["abort", "--request", REQUEST_ID],
        "claim" => vec!["host", "claim", "--origin", "card:c-1"],
        "install" => vec!["install", "--project", "proj-a"],
        "start" | "pm-start" => vec!["--request-id", REQUEST_ID],
        "project-remove" => vec!["project", "remove", "proj-a"],
        "hold-global" => vec!["hold", "--global", "--clear"],
        other => panic!("no expectation for {other}"),
    }
}

#[tokio::test]
async fn phones_run_the_same_af_ops_as_an_owner() {
    for name in ["owner", "phone", "restricted phone"] {
        let h = Harness::start("same-ops").await;
        let caller = match name {
            "owner" => owner(),
            "phone" => h.phone("mobile:standard", None).await,
            _ => h.phone("mobile:standard", Some(json!(["proj-a"]))).await,
        };
        let mut requests = vec![("hold-global", json!({ "mode": "clear" }))];
        requests.extend(project_requests(&json!("proj-a")));
        assert_eq!(requests.len(), 19);
        let mut wrong = Vec::new();
        for (op, body) in requests {
            let before = h.calls().len();
            let (status, response) = h.af(&caller, op, body).await;
            let calls = h.calls().split_off(before);
            if name == "restricted phone" && op == "hold-global" {
                if status != StatusCode::FORBIDDEN
                    || response["error"]["code"] != "project_forbidden"
                    || !calls.is_empty()
                {
                    wrong.push(format!("{op}: {status} {response} calls={calls:?}"));
                }
                continue;
            }
            let cwd = if matches!(op, "hold-global" | "project-remove") {
                &h.data_dir
            } else {
                &h.repo_a
            };
            let mut args = expected_args(op);
            if args[0].starts_with("--") {
                args.insert(0, op);
            }
            let expected = h.call(true, cwd, &args);
            if status != StatusCode::OK || !calls.iter().any(|call| call.starts_with(&expected)) {
                wrong.push(format!(
                    "{op}: {status} {response} calls={calls:?} expected={expected}"
                ));
            }
        }
        assert!(wrong.is_empty(), "{name}: {wrong:#?}");
        h.stop().await;
    }
}

#[tokio::test]
async fn phones_start_the_workflow_they_picked_in_allowed_projects() {
    let h = Harness::start("picked-flow").await;
    let restricted = h.phone("mobile:standard", Some(json!(["proj-a"]))).await;
    let starts = || -> Vec<String> {
        h.calls()
            .into_iter()
            .filter(|call| call.contains("|[start]"))
            .collect()
    };
    let flows = ["full-feature", ".agent-flow/compositions/mine.yaml"];
    for caller in [
        owner(),
        h.phone("mobile:standard", None).await,
        restricted.clone(),
    ] {
        for flow in flows {
            for provider in [Value::Null, json!("claude"), json!("codex")] {
                let before = starts().len();
                let body = json!({
                    "project": "proj-a",
                    "task": "t",
                    "composition": flow,
                    "provider": provider,
                });
                let (status, response) = h.af(&caller, "start", body.clone()).await;
                assert_eq!(status, StatusCode::OK, "{body}: {response}");
                let started = starts().split_off(before);
                assert_eq!(started.len(), 1, "{body}: {started:?}");
                assert!(
                    started[0].starts_with(&h.call(true, &h.repo_a, &["start"])),
                    "{started:?}"
                );
                assert!(
                    started[0].contains(&format!("[--composition][{flow}]")),
                    "{started:?}"
                );
            }
        }
    }
    let providers = SupportedProvider::ALL
        .iter()
        .map(|provider| {
            let capabilities = &provider.descriptor().capabilities;
            (provider.id(), capabilities.af_coding_delegation)
        })
        .chain([("first-seen-model", false)]);
    for (provider, delegates) in providers {
        let mut answers = Vec::new();
        for caller in [owner(), restricted.clone()] {
            let before = starts().len();
            let body = json!({
                "project": "proj-a",
                "task": "t",
                "composition": flows[0],
                "provider": provider,
            });
            let (status, response) = h.af(&caller, "start", body).await;
            let started = starts().split_off(before);
            assert_eq!(
                status == StatusCode::OK,
                delegates,
                "{provider}: {response}"
            );
            assert_eq!(started.len(), usize::from(delegates), "{provider}");
            answers.push((status, response["error"]["code"].clone()));
        }
        assert_eq!(answers[0], answers[1], "{provider}");
    }
    let before = starts();
    let readonly = h.phone("mobile:readonly", None).await;
    for flow in flows {
        let elsewhere = json!({ "project": "proj-b", "task": "t", "composition": flow });
        assert_refused(
            "another project",
            &h.af(&restricted, "start", elsewhere).await,
            StatusCode::FORBIDDEN,
            "project_forbidden",
        );
        let body = json!({ "project": "proj-a", "task": "t", "composition": flow });
        assert_refused(
            "readonly",
            &h.af(&readonly, "start", body).await,
            StatusCode::FORBIDDEN,
            "forbidden",
        );
    }
    assert_eq!(starts(), before);
    h.stop().await;
}

#[tokio::test]
async fn restricted_phones_cannot_leave_their_project() {
    let h = Harness::start("restricted").await;
    let restricted = h.phone("mobile:standard", Some(json!(["proj-a"]))).await;
    let mut requests = Vec::new();
    for project in [
        json!("proj-b"),
        json!(h.alias_b),
        json!(h.repo_a),
        json!(h.repo_b),
        json!(format!("{}/../proj-b", h.repo_a.display())),
        json!(h.repo_a.join("link-to-b")),
        json!(h.repo_a.join("nested")),
        json!("../proj-b"),
        json!(".."),
        json!(" proj-a/../proj-b"),
        json!("missing"),
        json!(""),
    ] {
        requests.extend(project_requests(&project));
    }
    for project in [Value::Null, json!(["proj-a"])] {
        requests.extend(
            project_requests(&project)
                .into_iter()
                .map(|(op, mut body)| {
                    if body.get("run").is_some() {
                        body["run"] = json!(OTHER_RUN_ID);
                    }
                    (op, body)
                }),
        );
    }
    for (op, body) in project_requests(&json!("proj-a")) {
        if body.get("run").is_none() {
            continue;
        }
        let mut other_run = body.clone();
        other_run["run"] = json!(OTHER_RUN_ID);
        requests.push((op, other_run));
        for run in [
            json!(OTHER_RUN_ID),
            json!(UNKNOWN_RUN_ID),
            json!("--all"),
            Value::Null,
        ] {
            requests.push((op, json!({ "run": run })));
        }
    }
    requests.extend([
        ("hold-global", json!({ "mode": "pause" })),
        (
            "hold-global",
            json!({ "mode": "pause", "project": "proj-a" }),
        ),
        (
            "hold",
            json!({ "project": "proj-a", "mode": "pause", "global": true }),
        ),
        ("hold", json!({ "mode": "pause", "run": RUN_ID })),
        ("reconcile", json!({ "all": true })),
        ("install", json!({})),
        ("install", json!({ "run": RUN_ID })),
        ("install", json!({ "path": h.repo_b })),
        ("install", json!({ "project": "proj-a", "path": h.repo_b })),
        ("pm-start", json!({ "task": "t", "run": RUN_ID })),
        ("start", json!({ "task": "t", "run": RUN_ID })),
        ("project-remove", json!({ "project": "proj-b" })),
        (
            "project-remove",
            json!({ "id": "proj-b", "project": "proj-a" }),
        ),
        (
            "project-remove",
            json!({ "id": 5, "project": "proj-b", "run": RUN_ID }),
        ),
        (
            "project-remove",
            json!({ "id": " ", "project": "proj-b", "run": RUN_ID }),
        ),
    ]);
    let mut wrong = Vec::new();
    for (op, body) in requests {
        let before = h.calls().len();
        let (status, response) = h.af(&restricted, op, body.clone()).await;
        let calls = h.calls().split_off(before);
        if status != StatusCode::FORBIDDEN
            || response["error"]["code"] != "project_forbidden"
            || !calls.is_empty()
        {
            wrong.push(format!("{op} {body}: {status} {response} calls={calls:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");

    for (op, body) in project_requests(&json!(h.alias_a)) {
        let before = h.calls();
        let response = h.af(&restricted, op, body).await;
        if op == "start" {
            assert_eq!(response.0, StatusCode::OK, "{op}: {}", response.1);
            let expected = h.call(true, &h.repo_a, &["start", "--request-id", REQUEST_ID]);
            assert!(
                h.calls().iter().any(|call| call.starts_with(&expected)),
                "{:?}",
                h.calls()
            );
            continue;
        }
        assert_refused(op, &response, StatusCode::NOT_FOUND, "project_not_found");
        assert_eq!(h.calls(), before, "{op}");
    }
    h.stop().await;
}

#[tokio::test]
async fn a_dash_leading_task_reaches_af_as_text() {
    let h = Harness::start("dash-task").await;
    for caller in [
        owner(),
        h.ssh_owner().await,
        h.phone("mobile:standard", None).await,
        h.phone("mobile:standard", Some(json!(["proj-a"]))).await,
    ] {
        for op in ["start", "pm-start"] {
            for (task, sent) in [
                ("fix login", "fix login"),
                ("- fix login", "할 일:\n- fix login"),
                (
                    "--exec-arg=--dangerously-skip-permissions",
                    "할 일:\n--exec-arg=--dangerously-skip-permissions",
                ),
            ] {
                let _ = fs::remove_file(&h.log);
                let body = json!({ "project": "proj-a", "request_id": REQUEST_ID, "task": task });
                let (status, response) = h.af(&caller, op, body).await;
                assert_eq!(status, StatusCode::OK, "{op} {task}: {response}");
                let log = fs::read_to_string(&h.log).expect("af log");
                assert!(log.contains(&format!("[{sent}]\n")), "{op} {task}: {log}");
                assert!(!log.contains(&format!("[{task}]")) || task == sent, "{log}");
            }
        }
    }
    h.stop().await;
}

#[tokio::test]
async fn a_dash_leading_task_is_the_same_text_for_every_provider() {
    let h = Harness::start("dash-task-provider").await;
    let phone = h.phone("mobile:standard", None).await;
    let registered = SupportedProvider::ALL.map(|provider| {
        let refusal = (!provider.descriptor().capabilities.af_coding_delegation)
            .then_some("unsupported_af_coding_provider");
        (Some(provider.id()), refusal)
    });
    let unseen = [(None, None), (Some("local-llm"), Some("invalid_provider"))];
    for (provider, refusal) in registered.into_iter().chain(unseen) {
        for caller in [owner(), phone.clone()] {
            let _ = fs::remove_file(&h.log);
            let mut body =
                json!({ "project": "proj-a", "request_id": REQUEST_ID, "task": "- fix login" });
            if let Some(provider) = provider {
                body["provider"] = json!(provider);
            }
            let (status, response) = h.af(&caller, "start", body).await;
            let log = fs::read_to_string(&h.log).unwrap_or_default();
            if let Some(code) = refusal {
                assert!(status.is_client_error(), "{provider:?}: {response}");
                assert_eq!(response["error"]["code"], code, "{provider:?}: {response}");
                assert!(!log.contains(REQUEST_ID), "{provider:?}: {log}");
            } else {
                assert_eq!(status, StatusCode::OK, "{provider:?}: {response}");
                assert!(
                    log.contains("[할 일:\n- fix login]\n"),
                    "{provider:?}: {log}"
                );
            }
        }
    }
    h.stop().await;
}

#[tokio::test]
async fn a_run_not_on_the_board_yet_only_runs_inside_the_allowed_project() {
    let h = Harness::start("new-run").await;
    let restricted = h.phone("mobile:standard", Some(json!(["proj-a"]))).await;
    for op in ["pause", "resume", "publish", "decide", "retro"] {
        let body = json!({ "project": "proj-a", "run": UNKNOWN_RUN_ID });
        let (status, response) = h.af(&restricted, op, body).await;
        assert_eq!(status, StatusCode::OK, "{op}: {response}");
        assert_eq!(
            h.calls().last(),
            Some(&h.call(true, &h.repo_a, &[op, "--run", UNKNOWN_RUN_ID]))
        );
        let before = h.calls();
        for body in [
            json!({ "run": UNKNOWN_RUN_ID }),
            json!({ "project": "proj-b", "run": UNKNOWN_RUN_ID }),
        ] {
            let response = h.af(&restricted, op, body).await;
            assert_refused(op, &response, StatusCode::FORBIDDEN, "project_forbidden");
        }
        assert_eq!(h.calls(), before);
    }
    h.stop().await;
}

#[tokio::test]
async fn class_b_off_refuses_a_dash_leading_task_and_starts_the_rest() {
    if std::env::var("AFDESK_B_OFF").as_deref() != Ok("1") {
        let rerun = command_std_without_git_env(std::env::current_exe().expect("test binary"))
            .args([
                "--exact",
                "class_b_off_refuses_a_dash_leading_task_and_starts_the_rest",
                "--nocapture",
            ])
            .env("AFDESK_B_OFF", "1")
            .output()
            .expect("run with class B off");
        let text = String::from_utf8_lossy(&rerun.stdout);
        assert!(
            rerun.status.success() && text.contains("1 passed"),
            "{text}\n{}",
            String::from_utf8_lossy(&rerun.stderr)
        );
        return;
    }
    let h = Harness::start("class-b-off").await;
    let phone = h.phone("mobile:standard", None).await;
    for caller in [owner(), phone] {
        for op in ["start", "pm-start"] {
            let request =
                |task: &str| json!({ "project": "proj-a", "request_id": REQUEST_ID, "task": task });
            let _ = fs::remove_file(&h.log);
            let response = h.af(&caller, op, request("- fix login")).await;
            assert_refused(op, &response, StatusCode::BAD_REQUEST, "invalid_request");
            let log = fs::read_to_string(&h.log).unwrap_or_default();
            assert!(!log.contains(REQUEST_ID), "{op}: {log}");

            let (status, response) = h.af(&caller, op, request("fix login")).await;
            assert_eq!(status, StatusCode::OK, "{op}: {response}");
            let log = fs::read_to_string(&h.log).expect("af log");
            assert!(log.contains("[fix login]\n"), "{op}: {log}");
        }
    }
    h.stop().await;
}

#[tokio::test]
async fn only_restricted_phones_keep_start_files_inside_the_project() {
    let h = Harness::start("start-files").await;
    for repo in [&h.repo_a.join("nested"), &h.repo_b] {
        fs::write(repo.join("plan.md"), "plan").expect("start file");
    }
    symlink(h.repo_b.join("plan.md"), h.repo_a.join("linked.md")).expect("link to repo b file");
    symlink(h.repo_b.join("missing.md"), h.repo_a.join("dangling.md")).expect("dangling link");
    let restricted = h.phone("mobile:standard", Some(json!(["proj-a"]))).await;
    let phone = h.phone("mobile:standard", None).await;
    let inside = [
        "nested/plan.md".to_string(),
        "nested/../nested/plan.md".to_string(),
        "missing.md".to_string(),
        "nested/new/missing.md".to_string(),
        h.repo_a.join("nested/plan.md").display().to_string(),
    ];
    let outside = [
        h.repo_b.join("plan.md").display().to_string(),
        h.repo_b.join("missing.md").display().to_string(),
        "../proj-b/plan.md".to_string(),
        "../proj-b/missing.md".to_string(),
        "link-to-b/plan.md".to_string(),
        "link-to-b/missing.md".to_string(),
        "link-to-b/new/missing.md".to_string(),
        "dangling.md".to_string(),
        "dangling.md/".to_string(),
        "dangling.md/.".to_string(),
        "linked.md/".to_string(),
        "linked.md/.".to_string(),
        "linked.md/missing.md".to_string(),
        "linked.md".to_string(),
    ];
    let mut wrong = Vec::new();
    for (name, caller, limited) in [
        ("owner", owner(), false),
        ("phone", phone, false),
        ("restricted phone", restricted, true),
    ] {
        for (files, refused) in [(&inside[..], false), (&outside[..], limited)] {
            for file in files {
                for field in ["spec", "route"] {
                    for op in ["start", "pm-start"] {
                        let mut body = json!({
                            "project": "proj-a",
                            "request_id": REQUEST_ID,
                            "task": "t",
                        });
                        body[field] = json!(file);
                        let before = h.calls().len();
                        let (status, response) = h.af(&caller, op, body).await;
                        let calls = h.calls().split_off(before);
                        let passed = format!("[--{field}][{file}]");
                        let fine = if refused {
                            status == StatusCode::FORBIDDEN
                                && response["error"]["code"] == "project_forbidden"
                                && calls.is_empty()
                        } else {
                            status == StatusCode::OK
                                && calls.iter().any(|call| call.contains(&passed))
                        };
                        if !fine {
                            wrong.push(format!(
                                "{name} {op} {field}={file}: {status} {response} calls={calls:?}"
                            ));
                        }
                    }
                }
            }
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    h.stop().await;
}

#[tokio::test]
async fn run_only_requests_use_the_project_of_the_run() {
    let h = Harness::start("run-only").await;
    let restricted = h.phone("mobile:standard", Some(json!(["proj-a"]))).await;
    let phone = h.phone("mobile:standard", None).await;
    for (caller, run) in [
        (&restricted, RUN_ID),
        (&phone, RUN_ID),
        (&phone, OTHER_RUN_ID),
        (&phone, UNKNOWN_RUN_ID),
    ] {
        for op in [
            "publish",
            "pause",
            "resume",
            "unhold",
            "approve",
            "decide",
            "merge",
            "retro",
            "reconcile",
        ] {
            let mut body = json!({ "run": run });
            let mut args = vec![op, "--run", run];
            if op == "merge" {
                body["expect"] = json!(PR_HEAD);
                args.extend(["--expect", PR_HEAD]);
            }
            let (status, response) = h.af(caller, op, body).await;
            assert_eq!(status, StatusCode::OK, "{op} {run}: {response}");
            assert_eq!(
                h.calls().last(),
                Some(&h.call(true, &h.data_dir, &args)),
                "{op} {run}"
            );
        }
    }
    h.stop().await;
}

#[tokio::test]
async fn unrestricted_phones_keep_folder_targets() {
    let h = Harness::start("folder-targets").await;
    let phone = h.phone("mobile:standard", None).await;
    for (op, body, cwd, args) in [
        (
            "merge",
            json!({ "project": h.repo_b, "run": OTHER_RUN_ID, "expect": PR_HEAD }),
            &h.repo_b,
            vec!["merge", "--run", OTHER_RUN_ID, "--expect", PR_HEAD],
        ),
        (
            "hold",
            json!({ "project": "proj-b", "mode": "pause", "global": true }),
            &h.data_dir,
            vec!["hold", "--global", "--pause"],
        ),
        (
            "reconcile",
            json!({ "all": true }),
            &h.data_dir,
            vec!["reconcile", "--all"],
        ),
        (
            "install",
            json!({ "path": h.repo_b }),
            &h.data_dir,
            vec![
                "install",
                "--root",
                h.repo_b.to_str().expect("utf-8 path"),
                "--remove-v1-registrations",
            ],
        ),
    ] {
        let (status, response) = h.af(&phone, op, body).await;
        assert_eq!(status, StatusCode::OK, "{op}: {response}");
        assert_eq!(h.calls().last(), Some(&h.call(true, cwd, &args)), "{op}");
    }
    h.stop().await;
}

#[tokio::test]
async fn phones_answer_approvals_in_allowed_projects() {
    for name in ["owner", "phone", "restricted phone"] {
        let h = Harness::start("act").await;
        let caller = match name {
            "owner" => owner(),
            "phone" => h.phone("mobile:standard", None).await,
            _ => h.phone("mobile:standard", Some(json!(["proj-a"]))).await,
        };
        let body = h.approval(&caller, "proj-a").await;
        let (status, response) = h.af(&caller, "act", body).await;
        assert_eq!(status, StatusCode::OK, "{name}: {response}");
        assert_eq!(
            h.calls(),
            vec![h.call(
                true,
                &h.repo_a,
                &["continue", "--run", APPROVAL_RUN_ID, "--approve", "tok"]
            )],
            "{name}"
        );
        h.stop().await;
    }

    let h = Harness::start("act-refused").await;
    let allowed = h.approval(&owner(), "proj-a").await;
    let other = h.approval(&owner(), "proj-b").await;
    let restricted = h.phone("mobile:standard", Some(json!(["proj-a"]))).await;
    let mut other_run = allowed.clone();
    other_run["run"] = json!(OTHER_APPROVAL_RUN_ID);
    let mut alias = other.clone();
    alias["project"] = json!(h.alias_b);
    let mut path = other.clone();
    path["project"] = json!(h.repo_b);
    let mut unnamed = other.clone();
    unnamed["project"] = Value::Null;
    for body in [other, other_run, alias, path, unnamed] {
        let response = h.af(&restricted, "act", body.clone()).await;
        assert_refused(
            &body.to_string(),
            &response,
            StatusCode::FORBIDDEN,
            "project_forbidden",
        );
    }
    let readonly = h.phone("mobile:readonly", None).await;
    let (status, response) = h.af(&readonly, "act", allowed.clone()).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{response}");
    let mut stale = allowed;
    stale["action_key"] = json!("stale");
    let response = h.af(&restricted, "act", stale).await;
    assert_refused(
        "stale",
        &response,
        StatusCode::CONFLICT,
        "action_unavailable",
    );
    assert_eq!(h.calls(), Vec::<String>::new());
    h.stop().await;
}

#[tokio::test]
async fn phones_cannot_run_owner_only_or_newly_added_af_ops() {
    let h = Harness::start("owner-only").await;
    for phone in [
        h.phone("mobile:standard", None).await,
        h.phone("mobile:standard", Some(json!(["proj-a"]))).await,
    ] {
        for (op, body) in owner_only_requests() {
            let response = h.af(&phone, op, body).await;
            assert_refused(
                op,
                &response,
                StatusCode::FORBIDDEN,
                "owner_approval_required",
            );
        }
    }
    let readonly = h.phone("mobile:readonly", None).await;
    for (op, body) in every_request() {
        let (status, response) = h.af(&readonly, op, body).await;
        assert_eq!(status, StatusCode::FORBIDDEN, "readonly {op}: {response}");
    }
    assert_eq!(h.calls(), Vec::<String>::new());
    h.stop().await;
}

#[tokio::test]
async fn owners_keep_every_af_op_a_phone_loses() {
    let h = Harness::start("owner-keeps").await;
    let ssh = h.ssh_owner().await;
    for (name, caller) in [("desktop", owner()), ("ssh", ssh)] {
        for (op, body) in every_request() {
            let response = h.af(&caller, op, body).await;
            assert_ne!(
                response.1["error"]["code"], "owner_approval_required",
                "{name} {op}: {}",
                response.1
            );
            if op == "future-op" {
                assert_refused(op, &response, StatusCode::BAD_REQUEST, "unknown_af_op");
            }
        }
        let before = h.calls().len();
        for (op, body, args) in [
            (
                "merge",
                json!({ "project": "proj-a", "run": RUN_ID, "expect": PR_HEAD }),
                vec!["merge", "--run", RUN_ID, "--expect", PR_HEAD],
            ),
            (
                "abort-run",
                json!({ "project": "proj-a", "run": RUN_ID }),
                vec!["abort", "--run", RUN_ID],
            ),
            (
                "abort",
                json!({ "project": "proj-a", "request_id": REQUEST_ID }),
                vec!["abort", "--request", REQUEST_ID],
            ),
        ] {
            let (status, response) = h.af(&caller, op, body).await;
            assert_eq!(status, StatusCode::OK, "{name} {op}: {response}");
            assert_eq!(
                h.calls().last(),
                Some(&h.call(true, &h.repo_a, &args)),
                "{name} {op}"
            );
        }
        assert_eq!(h.calls().len(), before + 3, "{name}");
    }
    h.stop().await;
}

#[tokio::test]
async fn owner_project_targets_use_fixed_fields() {
    let h = Harness::start("fixed-fields").await;
    let nested = h.repo_a.join("nested");
    for (op, body, human, cwd, args) in [
        (
            "doctor",
            json!({ "project": "proj-a" }),
            false,
            &h.data_dir,
            vec!["doctor", "--project", "proj-a"],
        ),
        ("doctor", json!({}), false, &h.data_dir, vec!["doctor"]),
        (
            "doctor",
            json!({ "project": "proj-a", "argv": null }),
            false,
            &h.data_dir,
            vec!["doctor", "--project", "proj-a"],
        ),
        (
            "doctor",
            json!({ "project": "proj-a", "argv": [] }),
            false,
            &h.data_dir,
            vec!["doctor", "--project", "proj-a"],
        ),
        (
            "reconcile",
            json!({ "project": h.repo_a, "all": true }),
            true,
            &h.repo_a,
            vec!["reconcile", "--project", "proj-a", "--all"],
        ),
        (
            "reconcile",
            json!({ "project": nested, "all": true }),
            true,
            &h.repo_a,
            vec!["reconcile", "--project", "proj-a", "--all"],
        ),
        (
            "reconcile",
            json!({ "all": true }),
            true,
            &h.data_dir,
            vec!["reconcile", "--all"],
        ),
    ] {
        let label = format!("{op} {body}");
        let (status, response) = h.af(&owner(), op, body).await;
        assert_eq!(status, StatusCode::OK, "{label}: {response}");
        assert_eq!(
            h.calls().last(),
            Some(&h.call(human, cwd, &args)),
            "{label}"
        );
    }
    let before = h.calls();
    for project in [h.repo_a.join("link-to-b/missing"), h.root.join("home")] {
        let response = h
            .af(
                &owner(),
                "reconcile",
                json!({ "project": project, "all": true }),
            )
            .await;
        assert_refused(
            "reconcile outside",
            &response,
            StatusCode::NOT_FOUND,
            "project_not_found",
        );
    }
    assert_eq!(h.calls(), before);
    h.stop().await;
}

#[tokio::test]
async fn body_argv_never_reaches_af() {
    let h = Harness::start("phone-argv").await;
    let phone = h.phone("mobile:standard", None).await;
    let restricted = h.phone("mobile:standard", Some(json!(["proj-a"]))).await;
    let readonly = h.phone("mobile:readonly", None).await;
    let mut requests = every_request();
    requests.retain(|(op, _)| *op != "future-op");
    requests.extend([
        ("board", json!({ "project": "proj-a" })),
        ("cost", json!({ "project": "proj-a", "run": RUN_ID })),
        ("doctor", json!({ "project": "proj-a" })),
        ("project-add", json!({ "path": h.repo_b })),
    ]);
    assert_eq!(requests.len(), 24);
    for (op, body) in requests {
        for argv in [
            json!(["--timeout", "5", "--end-workers", "--rearm"]),
            json!([]),
            Value::Null,
        ] {
            let mut body = body.clone();
            body["argv"] = argv;
            let response = h.af(&phone, op, body.clone()).await;
            assert_refused(op, &response, StatusCode::BAD_REQUEST, "invalid_request");
            let (status, response) = h.af(&restricted, op, body.clone()).await;
            let expected = if matches!(op, "hold-global" | "project-add") {
                StatusCode::FORBIDDEN
            } else {
                StatusCode::BAD_REQUEST
            };
            assert_eq!(status, expected, "restricted {op}: {response}");
            let (status, response) = h.af(&readonly, op, body).await;
            assert_eq!(status, StatusCode::FORBIDDEN, "readonly {op}: {response}");
        }
    }
    assert_eq!(h.calls(), Vec::<String>::new());
    h.stop().await;
}

#[tokio::test]
async fn owner_argv_reaches_af_as_before() {
    let h = Harness::start("owner-argv").await;
    let ssh = h.ssh_owner().await;
    let extra = json!(["--extra", "x"]);
    for caller in [owner(), ssh] {
        for (body, args) in [
            (
                json!({
                    "project": "proj-a",
                    "run": RUN_ID,
                    "argv": ["--timeout", "5", "--end-workers", "--rearm"],
                }),
                vec![
                    "reconcile",
                    "--project",
                    "proj-a",
                    "--run",
                    RUN_ID,
                    "--timeout",
                    "5",
                    "--end-workers",
                    "--rearm",
                ],
            ),
            (
                json!({ "argv": ["--project=proj-a", "--all", "--timeout=7"] }),
                vec![
                    "reconcile",
                    "--project",
                    "proj-a",
                    "--all",
                    "--timeout",
                    "7",
                ],
            ),
        ] {
            let (status, response) = h.af(&caller, "reconcile", body).await;
            assert_eq!(status, StatusCode::OK, "{response}");
            assert_eq!(h.calls().last(), Some(&h.call(true, &h.repo_a, &args)));
        }
        let before = h.calls();
        for argv in [
            json!(["--timeout", "5", "--timeout=6"]),
            json!(["--timeout", "soon"]),
            json!(["--timeout"]),
            json!(["--rearm", "--rearm"]),
            json!(["--end-workers", "--end-workers"]),
            json!(["--project", "proj-b"]),
            json!(["--unknown"]),
            json!([5]),
            json!("--rearm"),
        ] {
            let body = json!({ "project": "proj-a", "argv": argv });
            let response = h.af(&caller, "reconcile", body.clone()).await;
            assert_refused(
                &body.to_string(),
                &response,
                StatusCode::BAD_REQUEST,
                "invalid_request",
            );
        }
        assert_eq!(h.calls(), before);

        let mut requests = every_request();
        requests.retain(|(op, _)| !matches!(*op, "reconcile" | "act" | "future-op"));
        requests.extend([
            ("board", json!({ "project": "proj-a" })),
            ("cost", json!({ "project": "proj-a", "run": RUN_ID })),
            ("doctor", json!({ "project": "proj-a" })),
        ]);
        for (op, mut body) in requests {
            body["argv"] = extra.clone();
            let before = h.calls().len();
            let (status, response) = h.af(&caller, op, body).await;
            assert_eq!(status, StatusCode::OK, "{op}: {response}");
            let calls = h.calls().split_off(before);
            let ignored = matches!(op, "abort" | "abort-run" | "claim" | "close" | "cost");
            assert_eq!(
                calls.iter().any(|call| call.contains("[--extra][x]")),
                !ignored,
                "{op}: {calls:?}"
            );
        }
        let (status, response) = h
            .af(
                &caller,
                "doctor",
                json!({ "project": "proj-a", "argv": ["--project", "proj-a"] }),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{response}");
        assert_eq!(
            h.calls().last(),
            Some(&h.call(false, &h.data_dir, &["doctor", "--project", "proj-a"]))
        );
        let before = h.calls();
        let response = h
            .af(
                &caller,
                "act",
                json!({ "project": "proj-a", "run": RUN_ID, "op": "approve", "argv": extra }),
            )
            .await;
        assert_eq!(response.0, StatusCode::BAD_REQUEST, "{}", response.1);
        assert_eq!(h.calls(), before);
    }
    h.stop().await;
}

#[tokio::test]
async fn project_add_works_for_an_unrestricted_phone_only() {
    let h = Harness::start("project-add").await;
    let phone = h.phone("mobile:standard", None).await;
    let restricted = h.phone("mobile:standard", Some(json!(["proj-a"]))).await;
    let new_repo = h.root.join("proj-new");
    fs::create_dir_all(new_repo.join(".git")).expect("new repo");

    for path in [&new_repo, &h.repo_a, &h.repo_b] {
        let (status, response) = h
            .af(&restricted, "project-add", json!({ "path": path }))
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{response}");
        assert_eq!(response["error"]["code"], "project_add_restricted");
        assert_eq!(
            response["error"]["message"],
            "이 휴대폰은 정해진 프로젝트만 쓸 수 있어 새 프로젝트를 추가할 수 없어요. Mac에서 추가해 주세요."
        );
    }
    assert_eq!(h.calls(), Vec::<String>::new());

    let (status, added) = h
        .af(&phone, "project-add", json!({ "path": new_repo }))
        .await;
    assert_eq!(status, StatusCode::OK, "{added}");
    assert_eq!(added["code"], 0, "{added}");
    let new_repo = new_repo.display().to_string();
    assert_eq!(
        h.calls(),
        vec![h.call(true, &h.data_dir, &["project", "add", &new_repo])]
    );
    assert_eq!(added["registration"]["project"]["id"], "proj-new");
    let registered = af_desk_db::DeskDb::open(&h.data_dir.join("agentflow.db"), None)
        .expect("db")
        .get_project("proj-new")
        .expect("registered project");
    assert_eq!(registered.path, new_repo);
    h.stop().await;
}

#[tokio::test]
async fn phone_reads_stay_inside_registered_and_allowed_projects() {
    let h = Harness::start("reads").await;
    let phone = h.phone("mobile:standard", None).await;
    let restricted = h.phone("mobile:standard", Some(json!(["proj-a"]))).await;
    for (caller, project, repo) in [
        (&phone, "proj-a", &h.repo_a),
        (&phone, "proj-b", &h.repo_b),
        (&restricted, "proj-a", &h.repo_a),
    ] {
        for (path, field, args) in [
            ("board", "project", vec!["status", "--board"]),
            (
                "cost",
                "project",
                vec!["cost", "--run", RUN_ID, "--by", "task"],
            ),
            (
                "diagnostics/compare",
                "projectId",
                vec!["status", "--board"],
            ),
        ] {
            let (status, response) = h.af(caller, path, read_body(path, field, project)).await;
            assert_eq!(status, StatusCode::OK, "{path} {project}: {response}");
            assert_eq!(h.calls().last(), Some(&h.call(false, repo, &args)));
        }
        let (status, response) = h.af(caller, "doctor", json!({ "project": project })).await;
        assert_eq!(status, StatusCode::OK, "doctor {project}: {response}");
        assert_eq!(
            h.calls().last(),
            Some(&h.call(false, &h.data_dir, &["doctor", "--project", project]))
        );
    }

    let before = h.calls();
    let outside = [
        h.repo_a.display().to_string(),
        h.repo_b.display().to_string(),
        format!("{}/../proj-b", h.repo_a.display()),
        h.repo_a.join("link-to-b").display().to_string(),
        h.repo_a.join("nested").display().to_string(),
        "../proj-b".to_string(),
        "..".to_string(),
        " proj-a/../proj-b".to_string(),
        "missing".to_string(),
    ];
    for (path, field) in [
        ("board", "project"),
        ("cost", "project"),
        ("doctor", "project"),
        ("diagnostics/compare", "projectId"),
    ] {
        for project in &outside {
            let (status, response) = h.af(&phone, path, read_body(path, field, project)).await;
            assert!(status.is_client_error(), "{path} {project}: {response}");
            let response = h
                .af(&restricted, path, read_body(path, field, project))
                .await;
            assert_refused(
                &format!("{path} {project}"),
                &response,
                StatusCode::FORBIDDEN,
                "project_forbidden",
            );
        }
        for body in [
            json!({ field: "proj-b" }),
            json!({ field: h.alias_b }),
            json!({ field: Value::Null }),
            json!({ field: ["proj-a"] }),
            json!({}),
        ] {
            let response = h.af(&restricted, path, body.clone()).await;
            assert_refused(
                &format!("{path} {body}"),
                &response,
                StatusCode::FORBIDDEN,
                "project_forbidden",
            );
        }
    }
    for caller in [&phone, &restricted] {
        for (path, field) in [
            ("board", "project"),
            ("cost", "project"),
            ("doctor", "project"),
            ("diagnostics/compare", "projectId"),
        ] {
            let response = h.af(caller, path, read_body(path, field, &h.alias_a)).await;
            assert_refused(
                &format!("{path} alias"),
                &response,
                StatusCode::NOT_FOUND,
                "project_not_found",
            );
        }
    }
    assert_eq!(h.calls(), before);
    h.stop().await;
}

#[tokio::test]
async fn sibling_af_writes_check_the_allowed_project() {
    let h = Harness::start("siblings").await;
    let phone = h.phone("mobile:standard", None).await;
    let restricted = h.phone("mobile:standard", Some(json!(["proj-a"]))).await;
    let writes = |project: &str| {
        let composition = json!({ "project": project, "yaml": "a" });
        vec![
            (
                Method::POST,
                "/api/af/attach/retry".to_string(),
                Some(json!({ "project": project, "card": "c-1" })),
            ),
            (
                Method::PUT,
                "/api/af/review/config".to_string(),
                Some(json!({ "projectId": project })),
            ),
            (
                Method::PUT,
                "/api/af/review/config".to_string(),
                Some(json!({ "project": project })),
            ),
            (
                Method::POST,
                "/api/af/review/floor".to_string(),
                Some(json!({ "projectId": project, "floor": "single", "confirm": true })),
            ),
            (
                Method::POST,
                "/api/af/compositions/check".to_string(),
                Some(composition.clone()),
            ),
            (
                Method::PUT,
                "/api/af/compositions/custom-flow".to_string(),
                Some(composition),
            ),
            (
                Method::DELETE,
                format!("/api/af/compositions/custom-flow?project={project}"),
                None,
            ),
            (
                Method::POST,
                "/api/af/retro/proposals".to_string(),
                Some(json!({ "projectId": project })),
            ),
        ]
    };
    for project in ["proj-b", h.alias_b.as_str()] {
        for (method, path, body) in writes(project) {
            let label = format!("{method} {path}");
            let response = h.send(&restricted, method, &path, body).await;
            assert_refused(
                &label,
                &response,
                StatusCode::FORBIDDEN,
                "project_forbidden",
            );
        }
    }
    assert_eq!(h.calls(), Vec::<String>::new());
    for (caller, project) in [
        (&restricted, "proj-a"),
        (&restricted, h.alias_a.as_str()),
        (&phone, "proj-b"),
    ] {
        for (method, path, body) in writes(project) {
            let label = format!("{method} {path} {project}");
            let (status, response) = h.send(caller, method, &path, body).await;
            assert_ne!(status, StatusCode::FORBIDDEN, "{label}: {response}");
        }
    }

    let reused_name = h
        .phone("mobile:standard", Some(json!(["renamed-folder"])))
        .await;
    for (method, path, body) in writes("renamed-folder") {
        let label = format!("{method} {path} reused name");
        let response = h.send(&reused_name, method, &path, body).await;
        assert_refused(
            &label,
            &response,
            StatusCode::FORBIDDEN,
            "project_forbidden",
        );
    }

    let before = h.calls();
    let shared = [
        ("diagnostics/toggle", json!({ "enabled": true })),
        ("diagnostics/render", json!({ "line": "x" })),
        ("compositions/resolve-models", json!({})),
        ("incidents/report", json!({ "summary": "s", "title": "t" })),
        ("incidents/tracking", json!({})),
        ("retro/incident-cohort", json!({})),
    ];
    for (path, body) in shared {
        let response = h.af(&restricted, path, body.clone()).await;
        assert_refused(path, &response, StatusCode::FORBIDDEN, "project_forbidden");
        let (status, response) = h.af(&phone, path, body).await;
        assert_ne!(status, StatusCode::FORBIDDEN, "{path}: {response}");
    }
    for path in [
        "incidents/approve",
        "incidents/publish",
        "incidents/publish-config",
        "incidents/future-action",
        "review/future-write",
        "future/group",
    ] {
        for caller in [&phone, &restricted] {
            let response = h.af(caller, path, json!({})).await;
            assert_refused(
                path,
                &response,
                StatusCode::FORBIDDEN,
                "owner_approval_required",
            );
        }
    }
    assert_eq!(h.calls(), before);
    h.stop().await;
}

#[tokio::test]
async fn bot_and_session_tokens_cannot_reach_af_ops() {
    let h = Harness::start("mcp").await;
    let db = af_desk_db::DeskDb::open(&h.data_dir.join("agentflow.db"), None).expect("db");
    for (token, role) in [
        ("af-op-bot-token", "bot"),
        ("af-op-session-token", "session"),
        ("af-op-admin-token", "admin"),
        ("af-op-host-token", "host"),
    ] {
        db.issue_mcp_token(token, role, "subject", None)
            .expect("issue mcp token");
        let caller = Caller::Bearer(token.to_string());
        for (op, body) in every_request() {
            let (status, response) = h.af(&caller, op, body).await;
            assert_eq!(status, StatusCode::UNAUTHORIZED, "{role} {op}: {response}");
        }
    }
    let anonymous = Caller::Bearer(String::new());
    let (status, response) = h
        .af(
            &anonymous,
            "merge",
            json!({ "project": "proj-a", "run": RUN_ID }),
        )
        .await;
    assert_eq!(status, StatusCode::UNAUTHORIZED, "{response}");
    assert_eq!(h.calls(), Vec::<String>::new());
    h.stop().await;
}

#[tokio::test]
async fn merge_passes_the_commit_confirmed_on_screen() {
    let h = Harness::start("merge-expect").await;
    let phone = h.phone("mobile:standard", Some(json!(["proj-a"]))).await;
    let screen_body = json!({ "project": "proj-a", "run": RUN_ID, "expect": PR_HEAD });
    for caller in [
        owner(),
        h.ssh_owner().await,
        h.phone("mobile:standard", None).await,
        phone.clone(),
    ] {
        let before = h.calls().len();
        let (status, response) = h.af(&caller, "merge", screen_body.clone()).await;
        assert_eq!(status, StatusCode::OK, "{response}");
        assert_eq!(response["code"], 0, "{response}");
        assert_eq!(
            h.calls()[before..],
            [h.call(
                true,
                &h.repo_a,
                &["merge", "--run", RUN_ID, "--expect", PR_HEAD]
            )]
        );
    }
    let before = h.calls().len();
    let other = json!({ "project": "proj-b", "run": OTHER_RUN_ID, "expect": PR_HEAD });
    let response = h.af(&phone, "merge", other).await;
    assert_refused(
        "other project",
        &response,
        StatusCode::FORBIDDEN,
        "project_forbidden",
    );
    let readonly = h.phone("mobile:readonly", None).await;
    let (status, response) = h.af(&readonly, "merge", screen_body).await;
    assert_eq!(status, StatusCode::FORBIDDEN, "{response}");
    assert_eq!(h.calls().len(), before);
    h.stop().await;
}

#[tokio::test]
async fn merge_without_a_confirmed_commit_never_reaches_af() {
    let h = Harness::start("merge-unconfirmed").await;
    let phone = h.phone("mobile:standard", None).await;
    let base = json!({ "project": "proj-a", "run": RUN_ID });
    let mut bodies = vec![base.clone()];
    for expect in [
        Value::Null,
        json!(""),
        json!("  "),
        json!("deadbeef"),
        json!("main"),
        json!("--observed"),
        json!(format!("{PR_HEAD}0")),
        json!(format!("g{}", &PR_HEAD[1..])),
        json!(7),
        json!([PR_HEAD]),
    ] {
        let mut body = base.clone();
        body["expect"] = expect;
        bodies.push(body);
    }
    for field in ["reason", "card", "decision", "run"] {
        let mut body = base.clone();
        body[field] = json!("--observed");
        bodies.push(body);
    }
    for caller in [owner(), phone] {
        for body in &bodies {
            let response = h.af(&caller, "merge", body.clone()).await;
            assert_refused(
                &body.to_string(),
                &response,
                StatusCode::BAD_REQUEST,
                "invalid_request",
            );
        }
    }
    for argv in [
        json!(["--expect"]),
        json!(["--expect", "deadbeef"]),
        json!(["--expect", PR_HEAD, "--expect", NEW_PR_HEAD]),
        json!(["--observed", "--expect", PR_HEAD]),
        json!(["--observed", "--expect=deadbeef"]),
        json!([format!("--expect={PR_HEAD}")]),
        json!(["--expect", format!(" {PR_HEAD} ")]),
        json!(["--", "--observed"]),
        json!(["--", "--expect", PR_HEAD]),
        json!(["--extra", "--observed"]),
        json!(["--observed", "--observed"]),
        json!(["--run", "--observed", "--observed"]),
        json!(["--run", RUN_ID, "--extra", "--observed"]),
    ] {
        let mut body = base.clone();
        body["argv"] = argv;
        let response = h.af(&owner(), "merge", body.clone()).await;
        assert_refused(
            &body.to_string(),
            &response,
            StatusCode::BAD_REQUEST,
            "invalid_request",
        );
    }
    for argv in [
        json!(["--expect", NEW_PR_HEAD]),
        json!(["--expect=deadbeef"]),
        json!(["--observed"]),
    ] {
        let mut twice = base.clone();
        twice["expect"] = json!(PR_HEAD);
        twice["argv"] = argv;
        let response = h.af(&owner(), "merge", twice.clone()).await;
        assert_refused(
            &twice.to_string(),
            &response,
            StatusCode::BAD_REQUEST,
            "invalid_request",
        );
    }
    assert_eq!(h.calls(), Vec::<String>::new());
    h.stop().await;
}

#[tokio::test]
async fn owner_merge_argv_keeps_a_confirmed_commit_and_observed() {
    let h = Harness::start("merge-argv").await;
    for argv in [vec!["--expect", PR_HEAD], vec!["--observed"]] {
        let before = h.calls().len();
        let body = json!({ "project": "proj-a", "run": RUN_ID, "argv": argv });
        let (status, response) = h.af(&owner(), "merge", body).await;
        assert_eq!(status, StatusCode::OK, "{response}");
        let mut expected = vec!["merge", "--run", RUN_ID];
        expected.extend(argv);
        assert_eq!(h.calls()[before..], [h.call(true, &h.repo_a, &expected)]);
    }
    for argv in [
        ["--run", RUN_ID, "--observed"].as_slice(),
        &["--observed", "--run", RUN_ID],
        &["--run", RUN_ID, "--expect", PR_HEAD],
    ] {
        let before = h.calls().len();
        let body = json!({ "project": "proj-a", "argv": argv });
        let (status, response) = h.af(&owner(), "merge", body).await;
        assert_eq!(status, StatusCode::OK, "{response}");
        let expected = [["merge"].as_slice(), argv].concat();
        assert_eq!(h.calls()[before..], [h.call(true, &h.repo_a, &expected)]);
    }
    h.stop().await;
}

#[tokio::test]
async fn a_new_commit_or_an_unconfirmed_result_is_not_a_merge() {
    let h = Harness::start("merge-moved").await;
    let phone = h.phone("mobile:standard", Some(json!(["proj-a"]))).await;
    let body = json!({ "project": "proj-a", "run": RUN_ID, "expect": PR_HEAD });
    for (head, state, code, reason) in [
        (NEW_PR_HEAD, "OPEN", 2, "sha_mismatch"),
        (PR_HEAD, "OPEN", 4, "merge_unconfirmed"),
        (PR_HEAD, "MERGED", 0, ""),
    ] {
        fs::write(h.root.join("github-head"), head).expect("github head");
        fs::write(h.root.join("github-state"), state).expect("github state");
        for caller in [owner(), phone.clone()] {
            let _ = fs::remove_file(h.root.join("gh.log"));
            let (status, response) = h.af(&caller, "merge", body.clone()).await;
            assert_eq!(status, StatusCode::OK, "{response}");
            assert_eq!(response["code"], code, "{response}");
            let stderr = response["stderr"].as_str().expect("stderr");
            assert!(stderr.contains(reason), "{response}");
            let gh = fs::read_to_string(h.root.join("gh.log")).expect("gh log");
            assert_eq!(
                gh.lines().next(),
                Some(format!("pr merge 1 --match-head-commit {PR_HEAD}").as_str())
            );
        }
    }
    h.stop().await;
}
