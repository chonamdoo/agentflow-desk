#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::Duration;

use af_desk_db::DeskDb;
use af_desk_server::providers::SupportedProvider;
use bytes::Bytes;
use futures_util::StreamExt;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const TEST_TOKEN: &str = "c53-swarm-e2e-token-0123456789abcdef";
const TIMEOUT: Duration = Duration::from_secs(25);

const RECORDING_PROVIDER: &str = r#"#!__PY__
import json, os, sys, urllib.request
log = "__LOG__"
argv = sys.argv[1:]
servers = {}
for i, arg in enumerate(argv):
    if arg == "--mcp-config" and i + 1 < len(argv):
        try:
            cfg = json.load(open(argv[i + 1]))
        except Exception:
            continue
        servers.update(cfg.get("mcpServers", {}))
for arg in argv:
    if arg.startswith("mcp_servers.") and "=" in arg:
        key, value = arg.split("=", 1)
        _, name, prop = key.split(".", 2)
        if prop == "url":
            servers.setdefault(name, {})["url"] = json.loads(value)
        if prop == "bearer_token_env_var":
            servers.setdefault(name, {})["headers"] = {"Authorization": "Bearer " + os.environ[json.loads(value)]}

scenario_file = os.path.join(log, "scenario")
scenario = open(scenario_file).read().strip() if os.path.exists(scenario_file) else ""
ctx_file = os.path.join(log, "ctx.json")
ctx = json.load(open(ctx_file)) if os.path.exists(ctx_file) else {}
record = {"argv": argv, "servers": sorted(servers), "pm": None, "scenario": scenario}

def rpc(name, method, params=None, rid=1):
    srv = servers[name]
    body = json.dumps({"jsonrpc": "2.0", "id": rid, "method": method, "params": params or {}}).encode()
    headers = dict(srv.get("headers", {}))
    headers["Content-Type"] = "application/json"
    req = urllib.request.Request(srv["url"], data=body, method="POST", headers=headers)
    try:
        return json.loads(urllib.request.urlopen(req, timeout=20).read().decode())
    except Exception as exc:
        return {"transport_error": str(exc)}

def pm_tool(tool, args):
    return rpc("afdesk_pm", "tools/call", {"name": tool, "arguments": args})

pm = []
if "afdesk_pm" in servers:
    plan_file = os.path.join(log, "plan_slices.json")
    if scenario == "custom_plan" and os.path.exists(plan_file):
        payload = json.load(open(plan_file))
        pm.append(["plan", pm_tool("plan_slices", payload)])
    record["pm"] = pm

with open(os.path.join(log, "call-%d.json" % os.getpid()), "w") as f:
    json.dump(record, f)

if "exec" in argv:
    print(json.dumps({"type": "thread.started", "thread_id": "codex-pm"}))
    print(json.dumps({"type": "item.completed", "item": {"type": "agent_message", "text": "ok"}}))
    print(json.dumps({"type": "turn.completed", "usage": {"input_tokens": 1, "output_tokens": 1}}))
    sys.exit(0)

sid = "claude-pm-%d" % os.getpid()
print(json.dumps({"type": "system", "subtype": "init", "session_id": sid}))
print(json.dumps({"type": "assistant", "message": {"id": "m" + sid, "content": [{"type": "text", "text": "ok"}]}}))
print(json.dumps({"type": "result", "subtype": "success", "session_id": sid, "result": "ok"}))
"#;

fn fake_af_script(root: &Path) -> String {
    let root = root.display();
    format!(
        r#"#!/bin/sh
set -eu
cmd="${{1:-}}"
case "$cmd" in
  host)
    printf '%s\n' '0190a1b2-c3d4-7e5f-8a9b-00000000f00d'
    exit 0
    ;;
  state-root)
    printf '{{"resolved":"{root}/state-root","source":"env"}}\n'
    exit 0
    ;;
  start)
    if [ "$2" != "--request-id" ] || [ "${{#3}}" != 36 ] || ! printf '%s' "$3" | grep -Eq '^[[:xdigit:]]{{8}}(-[[:xdigit:]]{{4}}){{3}}-[[:xdigit:]]{{12}}$'; then
      printf '%s\n' 'invalid_request_id' >&2
      exit 2
    fi
    for task do :; done
    printf '%s\n' "$task" >> "{root}/af-tasks.log"
    printf '%s\n' "$*" >> "{root}/af-start.log"
    n=$(wc -l < "{root}/af-start.log" | tr -d ' ')
    if [ -f "{root}/fail-start-$n" ]; then
      printf '%s\n' 'simulated_disconnect_on_start' >&2
      exit 1
    fi
    printf '{{"run":"af-run-pm-%s","branch":"af/pm-%s","worktree":"{root}/wt-%s"}}\n' "$n" "$n" "$n"
    exit 0
    ;;
  status)
    if [ -f "{root}/board-offline" ]; then
      printf '%s\n' 'board offline' >&2
      exit 1
    fi
    if [ "${{2:-}}" = "--all" ] && [ -f "{root}/board-all.json" ]; then
      cat "{root}/board-all.json"
      exit 0
    fi
    printf '%s\n' '{{"schema":"af-board/1","runs":[],"requests":[],"prs":[]}}'
    exit 0
    ;;
  *)
    exit 0
    ;;
esac
"#
    )
}

fn write_exec(path: &Path, body: &str) {
    fs::write(path, body).expect("write executable");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod executable");
}

fn python3_path() -> String {
    let out = Command::new("python3")
        .args(["-c", "import sys; print(sys.executable)"])
        .output()
        .expect("python3");
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

fn git(dir: &Path, args: &[&str]) -> String {
    let out = af_desk_server::git_env::git_std_command()
        .args([
            "-c",
            "user.name=c53-e2e",
            "-c",
            "user.email=c53-e2e@example.com",
        ])
        .args(args)
        .current_dir(dir)
        .output()
        .expect("git");
    assert!(
        out.status.success(),
        "git {args:?}: {}",
        String::from_utf8_lossy(&out.stderr)
    );
    String::from_utf8_lossy(&out.stdout).trim().to_string()
}

struct Fx {
    child: Child,
    port: u16,
    root: PathBuf,
}

impl Drop for Fx {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.root);
    }
}

struct Seeded {
    project_id: String,
    other_project_id: String,
    pm_session: String,
    repo_dir: PathBuf,
    head: String,
}

fn make_repo_at(dir: PathBuf) -> PathBuf {
    fs::create_dir_all(dir.join("src")).expect("repo dir");
    git(&dir, &["init", "-q", "-b", "main"]);
    for file in ["a.rs", "b.rs", "c.rs", "d.rs"] {
        fs::write(
            dir.join("src").join(file),
            format!("pub fn f_{}() {{}}\n", &file[..1]),
        )
        .expect("seed file");
    }
    fs::write(dir.join("Cargo.lock"), "# lock\n").expect("seed lock");
    fs::create_dir_all(dir.join(".agent-flow")).expect("team dir");
    fs::write(
        dir.join(".agent-flow/team.yaml"),
        "schema: 1\ncomposition:\n  id: core-stage1\n  version: 1\n",
    )
    .expect("default workflow");
    git(&dir, &["add", "-A"]);
    git(&dir, &["commit", "-q", "-m", "seed"]);
    dir
}

impl Fx {
    fn sub(&self, name: &str) -> PathBuf {
        self.root.join(name)
    }

    fn db(&self) -> DeskDb {
        DeskDb::open(&self.sub("data").join("agentflow.db"), None).expect("db")
    }

    async fn spawn_child_at(root: &Path) -> (Child, u16) {
        Self::spawn_child_at_args(root, &[]).await
    }

    async fn spawn_child_at_args(root: &Path, extra_args: &[&str]) -> (Child, u16) {
        let token_path = root.join("token.txt");
        if !token_path.exists() {
            fs::write(&token_path, format!("{TEST_TOKEN}\n")).expect("token");
            fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod");
        }
        let stderr = fs::File::create(root.join("server.stderr")).expect("stderr");
        let mut cmd = af_desk_server::git_env::command_std_without_git_env(env!(
            "CARGO_BIN_EXE_af-desk-server"
        ));
        cmd.env(
            "AFDESK_MIGRATIONS_DIR",
            af_desk_db::test_support::migrations_dir(),
        )
        .env("HOME", root.join("home"))
        .env(
            "PATH",
            format!("{}:/usr/bin:/bin", root.join("bin").display()),
        )
        .env_remove("AFDESK_TEST_PROVIDER_BIN")
        .env_remove("AFDESK_B_OFF");
        let mut child = cmd
            .args(["--host", "127.0.0.1", "--port", "0"])
            .args(["--token-file", token_path.to_str().unwrap()])
            .args(["--lock-home", root.join("lock").to_str().unwrap()])
            .args(["--data-dir", root.join("data").to_str().unwrap()])
            .args(extra_args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::from(stderr))
            .spawn()
            .expect("spawn");
        let mut reader = BufReader::new(child.stdout.take().expect("stdout"));
        let mut line = String::new();
        let read = reader.read_line(&mut line).expect("ready");
        assert!(
            read > 0,
            "server exited before ready; stderr={}",
            fs::read_to_string(root.join("server.stderr")).unwrap_or_default()
        );
        let v: Value = serde_json::from_str(line.trim()).unwrap();
        let port = v["port"].as_u64().unwrap() as u16;
        std::thread::spawn(move || {
            let _ = std::io::Read::read_to_end(&mut reader, &mut Vec::new());
        });
        (child, port)
    }

    async fn wait_healthy(&self) {
        let deadline = tokio::time::Instant::now() + TIMEOUT;
        while tokio::time::Instant::now() < deadline {
            if self
                .try_api(Method::GET, "/api/health", None)
                .await
                .is_some_and(|(s, _)| s == StatusCode::OK)
            {
                return;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        panic!("server did not become healthy");
    }

    async fn start(tag: &str) -> Self {
        let root = std::env::temp_dir().join(format!("af-c53-{tag}-{}", uuid::Uuid::new_v4()));
        for d in ["bin", "home", "lock", "data", "logs"] {
            fs::create_dir_all(root.join(d)).expect("mkdir");
        }
        let (child, port) = Self::spawn_child_at(&root).await;
        let fx = Self { child, port, root };
        fx.wait_healthy().await;
        fx
    }

    async fn restart(&mut self) {
        self.restart_with_args(&[]).await;
    }

    async fn restart_with_args(&mut self, extra_args: &[&str]) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let (child, port) = Self::spawn_child_at_args(&self.root, extra_args).await;
        self.child = child;
        self.port = port;
        self.wait_healthy().await;
    }

    async fn try_api(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Option<(StatusCode, Value)> {
        self.api_with_token(method, path, body, TEST_TOKEN).await
    }

    async fn api_with_token(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        token: &str,
    ) -> Option<(StatusCode, Value)> {
        let stream = TcpStream::connect(("127.0.0.1", self.port)).await.ok()?;
        let (mut tx, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
            .await
            .ok()?;
        tokio::spawn(async move {
            let _ = conn.await;
        });
        let bytes = body
            .map(|v| serde_json::to_vec(&v).unwrap())
            .unwrap_or_default();
        let mut req = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{}", self.port))
            .header("authorization", format!("Bearer {token}"));
        if !bytes.is_empty() {
            req = req.header("content-type", "application/json");
        }
        let resp = tx
            .send_request(req.body(Full::new(Bytes::from(bytes))).unwrap())
            .await
            .ok()?;
        let st = resp.status();
        let raw = resp.into_body().collect().await.ok()?.to_bytes();
        Some((st, serde_json::from_slice(&raw).unwrap_or(Value::Null)))
    }

    async fn api(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        self.try_api(method, path, body).await.expect("http")
    }

    async fn phone(&self, scope: &str, projects: &[&str]) -> String {
        let (st, pair) = self
            .api(
                Method::POST,
                "/api/network/mobile-pair",
                Some(json!({
                    "allowLoopback": true,
                    "scope": scope,
                    "projectIds": projects
                })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{pair}");
        let (st, device) = self
            .api_with_token(
                Method::POST,
                "/api/auth/pair/exchange",
                Some(json!({
                    "code": pair["code"],
                    "deviceName": "Plan Phone",
                    "scope": scope
                })),
                "",
            )
            .await
            .unwrap();
        assert_eq!(st, StatusCode::OK, "{device}");
        device["sessionToken"].as_str().unwrap().to_string()
    }

    fn install_fakes(&self) {
        let logs = self.sub("logs");
        write_exec(
            &self.sub("bin").join("claude"),
            &RECORDING_PROVIDER
                .replace("__PY__", &python3_path())
                .replace("__LOG__", &logs.display().to_string()),
        );
        fs::copy(
            self.sub("bin").join("claude"),
            self.sub("bin").join("codex"),
        )
        .unwrap();
        let af_bin = self.sub("fake-af.sh");
        write_exec(&af_bin, &fake_af_script(&self.root));
        fs::write(
            self.sub("data").join("tools.lock.json"),
            json!({ "schema": 1, "af": { "path": af_bin.display().to_string() } }).to_string(),
        )
        .expect("tools lock");
    }

    fn add_worktree(&self, repo_dir: &Path, name: &str, base_oid: &str) -> PathBuf {
        let wt = self.sub(name);
        git(
            repo_dir,
            &[
                "worktree",
                "add",
                "-q",
                "-b",
                name,
                wt.to_str().unwrap(),
                base_oid,
            ],
        );
        wt
    }

    fn write_board(&self, board: Value) {
        fs::write(self.sub("board-all.json"), board.to_string()).expect("board");
    }

    async fn seed(&self) -> Seeded {
        self.install_fakes();
        let alpha_path = self.sub("alpha");
        let beta_path = self.sub("beta");
        let (repo_dir, beta_dir) = std::thread::scope(|scope| {
            let alpha = scope.spawn(|| make_repo_at(alpha_path));
            let beta = scope.spawn(|| make_repo_at(beta_path));
            (
                alpha.join().expect("alpha repo"),
                beta.join().expect("beta repo"),
            )
        });
        let (st, out) = self
            .api(
                Method::POST,
                "/api/projects",
                Some(json!({ "name": "Alpha", "path": repo_dir.display().to_string() })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{out}");
        let project_id = out["project"]["id"].as_str().unwrap().to_string();
        let (st, out_b) = self
            .api(
                Method::POST,
                "/api/projects",
                Some(json!({ "name": "Beta", "path": beta_dir.display().to_string() })),
            )
            .await;
        assert_eq!(st, StatusCode::CREATED, "{out_b}");
        let other_project_id = out_b["project"]["id"].as_str().unwrap().to_string();
        let head = git(&repo_dir, &["rev-parse", "HEAD"]);
        self.write_board(json!({
            "schema": "af-board/1",
            "projects": [{
                "id": project_id,
                "path": repo_dir.display().to_string(),
                "cards": [],
                "runs": [],
                "requests": []
            }],
            "global": {}
        }));
        let (st, role) = self
            .api(
                Method::POST,
                &format!("/api/orchestration/projects/{project_id}/pm"),
                Some(json!({ "provider": "claude" })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{role}");
        let (st, resp) = self
            .api(
                Method::POST,
                "/api/orchestration/home/project-request",
                Some(json!({
                    "content": "bootstrap pm",
                    "targetProjectId": project_id,
                    "homeMessageId": "hm-boot",
                    "requestId": "rq-boot",
                })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{resp}");
        let pm_session = resp["sessionId"].as_str().unwrap().to_string();
        self.wait_idle(&pm_session, 1).await;
        self.clear_records();
        Seeded {
            project_id,
            other_project_id,
            pm_session,
            repo_dir,
            head,
        }
    }

    fn clear_records(&self) {
        for entry in fs::read_dir(self.sub("logs")).expect("logs").flatten() {
            if entry.file_name().to_string_lossy().starts_with("call-") {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    async fn wait_idle(&self, sid: &str, min_turns: usize) -> Value {
        tokio::time::timeout(TIMEOUT, async {
            loop {
                let (st, detail) = self
                    .api(Method::GET, &format!("/api/sessions/{sid}"), None)
                    .await;
                assert_eq!(st, StatusCode::OK, "{detail}");
                let turns = detail["turns"].as_array().map_or(0, Vec::len);
                if turns >= min_turns && detail["session"]["status"] != "running" {
                    return detail;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("session idle")
    }

    fn records(&self) -> Vec<Value> {
        let mut out = Vec::new();
        for entry in fs::read_dir(self.sub("logs")).expect("logs").flatten() {
            if entry.file_name().to_string_lossy().starts_with("call-")
                && let Ok(raw) = fs::read_to_string(entry.path())
                && let Ok(value) = serde_json::from_str::<Value>(&raw)
            {
                out.push(value);
            }
        }
        out
    }

    async fn run_plan_slices(&self, seeded: &Seeded, slices: Value) -> Value {
        self.run_plan_slices_args(seeded, json!({ "baseOid": seeded.head, "slices": slices }))
            .await
    }

    async fn run_plan_slices_args(&self, seeded: &Seeded, args: Value) -> Value {
        fs::write(self.sub("logs").join("plan_slices.json"), args.to_string()).expect("write plan");
        fs::write(self.sub("logs").join("scenario"), "custom_plan").expect("scenario");
        self.clear_records();
        let prev = self
            .api(
                Method::GET,
                &format!("/api/sessions/{}", seeded.pm_session),
                None,
            )
            .await
            .1["turns"]
            .as_array()
            .map_or(0, Vec::len);
        let (st, out) = self
            .api(
                Method::POST,
                &format!("/api/sessions/{}/messages", seeded.pm_session),
                Some(json!({ "text": "propose slices" })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{out}");
        let record = tokio::time::timeout(TIMEOUT, async {
            loop {
                if let Some(found) = self.records().into_iter().find(|r| !r["pm"].is_null()) {
                    return found;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("plan record");
        self.wait_idle(&seeded.pm_session, prev + 1).await;
        record["pm"]
            .as_array()
            .and_then(|rows| rows.iter().find(|r| r[0] == "plan"))
            .map(|r| r[1].clone())
            .expect("plan entry")
    }

    fn af_start_lines(&self) -> Vec<String> {
        fs::read_to_string(self.sub("af-start.log"))
            .map(|s| s.lines().map(str::to_string).collect())
            .unwrap_or_default()
    }
}

fn slice_spec(slice_ref: &str, path: &str, provider: &str, model: &str, task: &str) -> Value {
    json!({
        "ref": slice_ref,
        "task": task,
        "ownedPaths": [path],
        "acceptanceCommand": "cargo test",
        "provider": provider,
        "model": model,
    })
}

fn ok_plan_data(resp: &Value) -> Value {
    assert_eq!(resp["result"]["isError"], false, "{resp}");
    let env = &resp["result"]["structuredContent"];
    assert_eq!(env["ok"], true, "{resp}");
    env["data"].clone()
}

fn err_code(resp: &Value) -> Option<String> {
    (resp["result"]["isError"] == true).then(|| {
        resp["result"]["structuredContent"]["error"]["code"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    })
}

#[tokio::test]
async fn c53_plan_zero_one_two_slices_concurrent_approve_and_board_record_parity() {
    let fx = Fx::start("zero-one-two").await;
    let seeded = fx.seed().await;

    let zero = ok_plan_data(
        &fx.run_plan_slices(
            &seeded,
            json!([
                slice_spec(
                    "f1",
                    "Cargo.lock",
                    "claude",
                    "claude-sonnet-4-5",
                    "Touch lock"
                ),
                slice_spec("p1", ".git/config", "codex", "gpt-5-codex", "Touch git"),
            ]),
        )
        .await,
    );
    assert!(zero["plan_id"].is_null(), "{zero}");
    assert_eq!(zero["accepted"].as_array().unwrap().len(), 0);
    assert_eq!(zero["rejected"].as_array().unwrap().len(), 2);
    assert!(
        fx.db()
            .list_pm_swarm_slices(&seeded.project_id)
            .unwrap()
            .is_empty()
    );

    let one = ok_plan_data(
        &fx.run_plan_slices(
            &seeded,
            json!([
                slice_spec(
                    "ok1",
                    "src/one.rs",
                    "claude",
                    "claude-sonnet-4-5",
                    "Edit one"
                ),
                slice_spec("bad1", "Cargo.lock", "codex", "gpt-5-codex", "Touch lock"),
            ]),
        )
        .await,
    );
    assert_eq!(one["accepted"].as_array().unwrap().len(), 1, "{one}");
    assert_eq!(one["rejected"].as_array().unwrap().len(), 1, "{one}");
    let (st, listed) = fx
        .api(
            Method::GET,
            &format!("/api/projects/{}/swarm/batches", seeded.project_id),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(listed["batches"].as_array().unwrap().len(), 1, "{listed}");
    let one_plan_id = one["plan_id"].as_str().unwrap();
    let one_plan_sha = one["plan_sha"].as_str().unwrap();
    let multi = ok_plan_data(
        &fx.run_plan_slices(
            &seeded,
            json!([
                slice_spec(
                    "a",
                    "src/a.rs",
                    "claude",
                    "claude-sonnet-4-5",
                    "Investigate module a"
                ),
                slice_spec(
                    "b",
                    "src/b.rs",
                    "codex",
                    "gpt-5-codex",
                    "Investigate module b"
                ),
                slice_spec(
                    "c",
                    "src/c.rs",
                    "claude",
                    "claude-opus-4-6",
                    "Keep owner on module c"
                ),
            ]),
        )
        .await,
    );
    assert_eq!(multi["accepted"].as_array().unwrap().len(), 3, "{multi}");
    let plan_id = multi["plan_id"].as_str().unwrap();
    let plan_sha = multi["plan_sha"].as_str().unwrap();
    let approve_path = format!(
        "/api/projects/{}/swarm/batches/{plan_id}/approve",
        seeded.project_id
    );
    let (r1, r2) = tokio::join!(
        fx.api(
            Method::POST,
            &approve_path,
            Some(json!({ "planSha": plan_sha }))
        ),
        fx.api(
            Method::POST,
            &approve_path,
            Some(json!({ "planSha": plan_sha }))
        ),
    );
    let mut statuses = [r1.0, r2.0];
    statuses.sort();
    assert_eq!(
        statuses,
        [StatusCode::OK, StatusCode::CONFLICT],
        "{r1:?} {r2:?}"
    );
    let starts = fx.af_start_lines();
    assert_eq!(starts.len(), 3, "{starts:?}");

    let stored = fx
        .db()
        .list_pm_plan_slices(&seeded.project_id, plan_id)
        .unwrap();
    assert_eq!(stored.len(), 3);
    let wt_a = fx.add_worktree(&seeded.repo_dir, "wt-a", &seeded.head);
    let wt_b = fx.add_worktree(&seeded.repo_dir, "wt-b", &seeded.head);
    let wt_c = fx.add_worktree(&seeded.repo_dir, "wt-c", &seeded.head);
    fs::write(wt_a.join("src/a.rs"), "pub fn f_a() { let _ = 1; }\n").unwrap();
    fs::write(wt_b.join("src/b.rs"), "pub fn f_b() { let _ = 2; }\n").unwrap();
    fs::write(wt_c.join("src/c.rs"), "pub fn f_c() { let _ = 3; }\n").unwrap();

    fx.write_board(json!({
        "schema": "af-board/1",
        "projects": [{
            "id": seeded.project_id,
            "path": seeded.repo_dir.display().to_string(),
            "cards": [
                {"key": format!("card:{}", stored[0].slice_id), "origin": format!("card:{}", stored[0].slice_id), "card_state": "DONE", "run": stored[0].af_run_id, "provider": "claude"},
                {"key": format!("card:{}", stored[1].slice_id), "origin": format!("card:{}", stored[1].slice_id), "card_state": "DONE", "run": stored[1].af_run_id, "provider": "codex"},
                {"key": format!("card:{}", stored[2].slice_id), "origin": format!("card:{}", stored[2].slice_id), "card_state": "DONE", "run": stored[2].af_run_id, "provider": "claude"},
            ],
            "runs": [
                {"run": stored[0].af_run_id, "origin": format!("card:{}", stored[0].slice_id), "desired": "done", "card_state": "DONE", "provider": "claude", "model_observed": "claude-sonnet-4-5", "completed_at": "2026-12-13T10:01:00Z", "worktree": wt_a.display().to_string()},
                {"run": stored[1].af_run_id, "origin": format!("card:{}", stored[1].slice_id), "desired": "done", "card_state": "DONE", "provider": "codex", "model_observed": "gpt-5-codex", "completed_at": "2026-12-13T10:02:00Z", "worktree": wt_b.display().to_string()},
                {"run": stored[2].af_run_id, "origin": format!("card:{}", stored[2].slice_id), "desired": "done", "card_state": "DONE", "provider": "claude", "model_observed": "claude-opus-4-6", "completed_at": "2026-12-13T10:03:00Z", "worktree": wt_c.display().to_string()},
            ],
            "requests": []
        }],
        "global": {}
    }));

    let (st, detail) = fx
        .api(
            Method::GET,
            &format!(
                "/api/projects/{}/swarm/batches/{plan_id}",
                seeded.project_id
            ),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{detail}");
    assert_eq!(detail["state"], "completed", "{detail}");
    assert_eq!(detail["integration"]["ready"], true, "{detail}");
    let view_slices = detail["slices"].as_array().unwrap();
    assert_eq!(view_slices.len(), 3);
    assert_eq!(view_slices[0]["provider"], "claude");
    assert_eq!(view_slices[0]["observedModel"], "claude-sonnet-4-5");
    assert_eq!(view_slices[0]["modelObservationStatus"], "match");
    assert_eq!(view_slices[0]["completedAt"], "2026-12-13T10:01:00Z");
    assert_eq!(view_slices[0]["scopeMatchesApproved"], true);
    assert_eq!(view_slices[1]["provider"], "codex");
    assert_eq!(view_slices[1]["observedModel"], "gpt-5-codex");
    assert_eq!(view_slices[1]["modelObservationStatus"], "match");
    assert_eq!(view_slices[1]["completedAt"], "2026-12-13T10:02:00Z");
    assert_eq!(view_slices[2]["provider"], "claude");
    assert_eq!(view_slices[2]["observedModel"], "claude-opus-4-6");
    assert_eq!(view_slices[2]["completedAt"], "2026-12-13T10:03:00Z");

    let (st, started_one) = fx
        .api(
            Method::POST,
            &format!(
                "/api/projects/{}/swarm/batches/{one_plan_id}/approve",
                seeded.project_id
            ),
            Some(json!({ "planSha": one_plan_sha })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{started_one}");
    assert_eq!(fx.af_start_lines().len(), 4, "{started_one}");
}

#[tokio::test]
async fn c53_second_submit_disconnect_preserves_id_holds_unknown_lease_and_reconciles() {
    let fx = Fx::start("disconnect").await;
    let seeded = fx.seed().await;
    let multi = ok_plan_data(
        &fx.run_plan_slices(
            &seeded,
            json!([
                slice_spec("a", "src/a.rs", "claude", "claude-sonnet-4-5", "Task a"),
                slice_spec("b", "src/b.rs", "codex", "gpt-5-codex", "Task b"),
                slice_spec("c", "src/c.rs", "claude", "claude-sonnet-4-5", "Task c"),
            ]),
        )
        .await,
    );
    let plan_id = multi["plan_id"].as_str().unwrap();
    let plan_sha = multi["plan_sha"].as_str().unwrap();
    fs::write(fx.sub("fail-start-2"), "").unwrap();

    let (st, approved) = fx
        .api(
            Method::POST,
            &format!(
                "/api/projects/{}/swarm/batches/{plan_id}/approve",
                seeded.project_id
            ),
            Some(json!({ "planSha": plan_sha })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{approved}");
    assert_eq!(approved["dispatchError"]["code"], "af_start_declined");
    let outcome_slices = approved["slices"].as_array().unwrap();
    assert_eq!(outcome_slices[0]["state"], "submitted");
    assert_eq!(outcome_slices[0]["afRunId"], "af-run-pm-1");
    assert_eq!(outcome_slices[1]["state"], "unknown");
    assert!(outcome_slices[1]["afRunId"].is_null());
    assert_eq!(outcome_slices[2]["state"], "withdrawn");
    assert!(outcome_slices[2]["afRunId"].is_null());
    assert_eq!(fx.af_start_lines().len(), 2);

    let slice_a_id = outcome_slices[0]["sliceId"].as_str().unwrap();
    let slice_b_id = outcome_slices[1]["sliceId"].as_str().unwrap();

    let overlap_probe = ok_plan_data(
        &fx.run_plan_slices(
            &seeded,
            json!([slice_spec(
                "dup-b",
                "src/b.rs",
                "codex",
                "gpt-5-codex",
                "Overlap unknown"
            )]),
        )
        .await,
    );
    assert!(overlap_probe["plan_id"].is_null(), "{overlap_probe}");
    assert_eq!(
        overlap_probe["rejected"][0]["reasons"][0],
        "overlaps_active_lease"
    );

    let wt_a = fx.add_worktree(&seeded.repo_dir, "wt-a-disc", &seeded.head);
    fx.write_board(json!({
        "schema": "af-board/1",
        "projects": [{
            "id": seeded.project_id,
            "path": seeded.repo_dir.display().to_string(),
            "cards": [
                {"key": format!("card:{slice_a_id}"), "origin": format!("card:{slice_a_id}"), "card_state": "WORKING", "run": "af-run-pm-1", "provider": "claude"},
            ],
            "runs": [
                {"run": "af-run-pm-1", "origin": format!("card:{slice_a_id}"), "desired": "live", "card_state": "WORKING", "provider": "claude", "worktree": wt_a.display().to_string()},
            ],
            "requests": [
                {"request_id": slice_b_id, "origin": format!("card:{slice_b_id}"), "state": "queued", "run": null, "refused": null},
            ]
        }],
        "global": {}
    }));

    let (st, detail) = fx
        .api(
            Method::GET,
            &format!(
                "/api/projects/{}/swarm/batches/{plan_id}",
                seeded.project_id
            ),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{detail}");
    assert_eq!(detail["state"], "partial_failure");
    assert_eq!(
        detail["integration"]["unknownSliceIds"],
        json!([slice_b_id])
    );

    let (st, blocked_b) = fx
        .api(
            Method::POST,
            &format!(
                "/api/projects/{}/swarm/batches/{plan_id}/retry",
                seeded.project_id
            ),
            Some(json!({ "planSha": plan_sha, "sliceRefs": ["b"] })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{blocked_b}");
    assert_eq!(blocked_b["error"]["code"], "slice_status_unknown");
    assert_eq!(fx.af_start_lines().len(), 2);

    let (st, retry_c) = fx
        .api(
            Method::POST,
            &format!(
                "/api/projects/{}/swarm/batches/{plan_id}/retry",
                seeded.project_id
            ),
            Some(json!({ "planSha": plan_sha })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{retry_c}");
    assert_eq!(retry_c["retried"].as_array().unwrap().len(), 1, "{retry_c}");
    assert_eq!(
        retry_c["preserved"].as_array().unwrap().len(),
        1,
        "{retry_c}"
    );
    assert_eq!(retry_c["unknown"].as_array().unwrap().len(), 1, "{retry_c}");
    assert_eq!(retry_c["preserved"][0]["afRunId"], "af-run-pm-1");
    assert_eq!(retry_c["unknown"][0]["sliceId"], slice_b_id);
    assert_eq!(retry_c["retried"][0]["afRunId"], "af-run-pm-3");
    assert_eq!(fx.af_start_lines().len(), 3);

    fx.write_board(json!({
        "schema": "af-board/1",
        "projects": [{
            "id": seeded.project_id,
            "path": seeded.repo_dir.display().to_string(),
            "cards": [
                {"key": format!("card:{slice_a_id}"), "origin": format!("card:{slice_a_id}"), "card_state": "DONE", "run": "af-run-pm-1", "provider": "claude"},
                {"key": format!("card:{slice_b_id}"), "origin": format!("card:{slice_b_id}"), "card_state": "WORKING", "run": "af-run-late-b", "provider": "codex"},
            ],
            "runs": [
                {"run": "af-run-pm-1", "origin": format!("card:{slice_a_id}"), "desired": "done", "card_state": "DONE", "provider": "claude", "worktree": wt_a.display().to_string()},
                {"run": "af-run-late-b", "origin": format!("card:{slice_b_id}"), "desired": "live", "card_state": "WORKING", "provider": "codex"},
            ],
            "requests": []
        }],
        "global": {}
    }));

    let (st, reconciled) = fx
        .api(
            Method::GET,
            &format!(
                "/api/projects/{}/swarm/batches/{plan_id}",
                seeded.project_id
            ),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{reconciled}");
    assert_eq!(reconciled["slices"][1]["afRunId"], "af-run-late-b");
    assert_eq!(reconciled["slices"][1]["state"], "submitted");
    assert_eq!(
        fx.db()
            .get_pm_swarm_slice(slice_b_id)
            .unwrap()
            .unwrap()
            .af_run_id
            .as_deref(),
        Some("af-run-late-b")
    );
    let (st, noop) = fx
        .api(
            Method::POST,
            &format!(
                "/api/projects/{}/swarm/batches/{plan_id}/retry",
                seeded.project_id
            ),
            Some(json!({ "planSha": plan_sha })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{noop}");
    assert_eq!(noop["error"]["code"], "nothing_to_retry");
    assert_eq!(fx.af_start_lines().len(), 3);
}

#[tokio::test]
async fn c53_abort_one_sibling_reconnect_after_restart_and_selective_retry_failed_only() {
    let mut fx = Fx::start("abort-retry").await;
    let seeded = fx.seed().await;
    let multi = ok_plan_data(
        &fx.run_plan_slices(
            &seeded,
            json!([
                slice_spec("a", "src/a.rs", "claude", "claude-sonnet-4-5", "Work on a"),
                slice_spec("b", "src/b.rs", "codex", "gpt-5-codex", "Work on b"),
                slice_spec("c", "src/c.rs", "claude", "claude-opus-4-6", "Work on c"),
            ]),
        )
        .await,
    );
    let plan_id = multi["plan_id"].as_str().unwrap().to_string();
    let plan_sha = multi["plan_sha"].as_str().unwrap().to_string();
    let (st, _) = fx
        .api(
            Method::POST,
            &format!(
                "/api/projects/{}/swarm/batches/{plan_id}/approve",
                seeded.project_id
            ),
            Some(json!({ "planSha": plan_sha })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(fx.af_start_lines().len(), 3);

    let stored = fx
        .db()
        .list_pm_plan_slices(&seeded.project_id, &plan_id)
        .unwrap();
    let wt_a = fx.add_worktree(&seeded.repo_dir, "wt-1", &seeded.head);
    let wt_b = fx.add_worktree(&seeded.repo_dir, "wt-2", &seeded.head);
    let wt_c = fx.add_worktree(&seeded.repo_dir, "wt-3", &seeded.head);
    fs::write(wt_a.join("src/a.rs"), "pub fn f_a() { let _ = 10; }\n").unwrap();
    fs::write(wt_b.join("src/a.rs"), "pub fn f_a() { let _ = 999; }\n").unwrap();
    fs::write(wt_b.join("src/b.rs"), "pub fn f_b() { let _ = 999; }\n").unwrap();
    fs::write(wt_c.join("src/c.rs"), "pub fn f_c() { let _ = 0; }\n").unwrap();

    fx.write_board(json!({
        "schema": "af-board/1",
        "projects": [{
            "id": seeded.project_id,
            "path": seeded.repo_dir.display().to_string(),
            "cards": [
                {"key": format!("card:{}", stored[0].slice_id), "origin": format!("card:{}", stored[0].slice_id), "card_state": "DONE", "run": stored[0].af_run_id, "provider": "claude"},
                {"key": format!("card:{}", stored[1].slice_id), "origin": format!("card:{}", stored[1].slice_id), "card_state": "CANCELLED", "run": stored[1].af_run_id, "provider": "codex"},
                {"key": format!("card:{}", stored[2].slice_id), "origin": format!("card:{}", stored[2].slice_id), "card_state": "FAILED", "run": stored[2].af_run_id, "provider": "claude"},
            ],
            "runs": [
                {"run": stored[0].af_run_id, "origin": format!("card:{}", stored[0].slice_id), "desired": "done", "card_state": "DONE", "provider": "claude", "model_observed": "claude-sonnet-4-5", "completed_at": "2026-12-13T11:00:00Z", "worktree": wt_a.display().to_string()},
                {"run": stored[1].af_run_id, "origin": format!("card:{}", stored[1].slice_id), "desired": "aborted", "card_state": "CANCELLED", "provider": "codex", "worktree": wt_b.display().to_string()},
                {"run": stored[2].af_run_id, "origin": format!("card:{}", stored[2].slice_id), "desired": "live", "card_state": "FAILED", "provider": "claude", "worktree": wt_c.display().to_string()},
            ],
            "requests": []
        }],
        "global": {}
    }));

    fx.restart().await;

    let (st, detail) = fx
        .api(
            Method::GET,
            &format!(
                "/api/projects/{}/swarm/batches/{plan_id}",
                seeded.project_id
            ),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{detail}");
    assert_eq!(detail["scope"]["completionWithheld"], false, "{detail}");
    assert!(detail["scope"]["conflicts"].as_array().unwrap().is_empty());
    assert_eq!(detail["slices"][0]["status"], "done");
    assert_eq!(detail["slices"][0]["includedInIntegration"], true);
    assert_eq!(
        detail["slices"][0]["actualChangedPaths"],
        json!(["src/a.rs"])
    );
    assert_eq!(detail["slices"][1]["status"], "cancelled");
    assert_eq!(detail["slices"][1]["includedInIntegration"], false);
    assert_eq!(
        detail["integration"]["excludedCancelledSliceIds"],
        json!([stored[1].slice_id])
    );
    assert_eq!(detail["slices"][2]["status"], "failed");
    assert_eq!(detail["slices"][2]["retryable"], true);

    let retry_path = format!(
        "/api/projects/{}/swarm/batches/{plan_id}/retry",
        seeded.project_id
    );
    let (st, refused_a) = fx
        .api(
            Method::POST,
            &retry_path,
            Some(json!({ "planSha": plan_sha, "sliceRefs": ["a"] })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{refused_a}");
    assert_eq!(refused_a["error"]["code"], "slice_already_succeeded");
    assert_eq!(fx.af_start_lines().len(), 3);

    let (r1, r2) = tokio::join!(
        fx.api(
            Method::POST,
            &retry_path,
            Some(json!({ "planSha": plan_sha }))
        ),
        fx.api(
            Method::POST,
            &retry_path,
            Some(json!({ "planSha": plan_sha }))
        ),
    );
    let mut statuses = [r1.0, r2.0];
    statuses.sort();
    assert_eq!(
        statuses,
        [StatusCode::OK, StatusCode::CONFLICT],
        "{r1:?} {r2:?}"
    );
    let winner = if r1.0 == StatusCode::OK { &r1.1 } else { &r2.1 };
    assert_eq!(winner["retried"].as_array().unwrap().len(), 1, "{winner}");
    assert_eq!(winner["preserved"].as_array().unwrap().len(), 1, "{winner}");
    assert_eq!(
        winner["excludedCancelled"].as_array().unwrap().len(),
        1,
        "{winner}"
    );
    assert_eq!(winner["preserved"][0]["afRunId"], "af-run-pm-1");
    assert_eq!(winner["excludedCancelled"][0]["afRunId"], "af-run-pm-2");
    assert_eq!(winner["retried"][0]["afRunId"], "af-run-pm-4");
    assert_eq!(winner["retried"][0]["pinnedProvider"], "claude");
    assert_eq!(winner["retried"][0]["pinnedModel"], "claude-opus-4-6");
    let starts = fx.af_start_lines();
    assert_eq!(starts.len(), 4, "{starts:?}");
    assert!(starts[3].contains("--provider claude"), "{}", starts[3]);

    let retry_c_slice_id = winner["retried"][0]["sliceId"].as_str().unwrap();
    let wt_c_retry = fx.add_worktree(&seeded.repo_dir, "wt-4", &seeded.head);
    fs::write(
        wt_c_retry.join("src/c.rs"),
        "pub fn f_c() { let _ = 42; }\n",
    )
    .unwrap();
    fx.write_board(json!({
        "schema": "af-board/1",
        "projects": [{
            "id": seeded.project_id,
            "path": seeded.repo_dir.display().to_string(),
            "cards": [
                {"key": format!("card:{}", stored[0].slice_id), "origin": format!("card:{}", stored[0].slice_id), "card_state": "DONE", "run": "af-run-pm-1", "provider": "claude"},
                {"key": format!("card:{}", stored[1].slice_id), "origin": format!("card:{}", stored[1].slice_id), "card_state": "CANCELLED", "run": "af-run-pm-2", "provider": "codex"},
                {"key": format!("card:{}", stored[2].slice_id), "origin": format!("card:{}", stored[2].slice_id), "card_state": "FAILED", "run": "af-run-pm-3", "provider": "claude"},
                {"key": format!("card:{retry_c_slice_id}"), "origin": format!("card:{retry_c_slice_id}"), "card_state": "DONE", "run": "af-run-pm-4", "provider": "claude"},
            ],
            "runs": [
                {"run": "af-run-pm-1", "origin": format!("card:{}", stored[0].slice_id), "desired": "done", "card_state": "DONE", "provider": "claude", "completed_at": "2026-12-13T11:00:00Z", "worktree": wt_a.display().to_string()},
                {"run": "af-run-pm-2", "origin": format!("card:{}", stored[1].slice_id), "desired": "aborted", "card_state": "CANCELLED", "provider": "codex", "worktree": wt_b.display().to_string()},
                {"run": "af-run-pm-3", "origin": format!("card:{}", stored[2].slice_id), "desired": "live", "card_state": "FAILED", "provider": "claude", "worktree": wt_c.display().to_string()},
                {"run": "af-run-pm-4", "origin": format!("card:{retry_c_slice_id}"), "desired": "done", "card_state": "DONE", "provider": "claude", "completed_at": "2026-12-13T11:05:00Z", "worktree": wt_c_retry.display().to_string()},
            ],
            "requests": []
        }],
        "global": {}
    }));

    let (st, final_detail) = fx
        .api(
            Method::GET,
            &format!(
                "/api/projects/{}/swarm/batches/{plan_id}",
                seeded.project_id
            ),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{final_detail}");
    assert_eq!(final_detail["state"], "completed", "{final_detail}");
    assert_eq!(final_detail["integration"]["ready"], true, "{final_detail}");
    assert_eq!(
        final_detail["integration"]["includedSliceIds"],
        json!([stored[0].slice_id, retry_c_slice_id])
    );
    assert_eq!(
        final_detail["integration"]["excludedCancelledSliceIds"],
        json!([stored[1].slice_id])
    );
    assert_eq!(final_detail["slices"][2]["attemptCount"], 2);
}

#[tokio::test]
async fn c53_conflict_detection_scope_drift_and_live_dirty_blocks_conflicting_retry() {
    let fx = Fx::start("conflict-drift").await;
    let seeded = fx.seed().await;
    let multi = ok_plan_data(
        &fx.run_plan_slices(
            &seeded,
            json!([
                slice_spec(
                    "a",
                    "src/a.rs",
                    "claude",
                    "claude-sonnet-4-5",
                    "Edit a only"
                ),
                slice_spec("b", "src/b.rs", "codex", "gpt-5-codex", "Edit b only"),
            ]),
        )
        .await,
    );
    let plan_id = multi["plan_id"].as_str().unwrap();
    let plan_sha = multi["plan_sha"].as_str().unwrap();
    let (st, _) = fx
        .api(
            Method::POST,
            &format!(
                "/api/projects/{}/swarm/batches/{plan_id}/approve",
                seeded.project_id
            ),
            Some(json!({ "planSha": plan_sha })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let stored = fx
        .db()
        .list_pm_plan_slices(&seeded.project_id, plan_id)
        .unwrap();
    let wt_a = fx.add_worktree(&seeded.repo_dir, "wt-a", &seeded.head);
    let wt_b = fx.add_worktree(&seeded.repo_dir, "wt-b", &seeded.head);
    fs::write(wt_a.join("src/a.rs"), "pub fn f_a() { let _ = 1; }\n").unwrap();
    fs::write(wt_a.join("src/b.rs"), "pub fn f_b() { let _ = 99; }\n").unwrap();
    fs::write(wt_b.join("src/b.rs"), "pub fn f_b() { let _ = 2; }\n").unwrap();

    fx.write_board(json!({
        "schema": "af-board/1",
        "projects": [{
            "id": seeded.project_id,
            "path": seeded.repo_dir.display().to_string(),
            "cards": [
                {"key": format!("card:{}", stored[0].slice_id), "origin": format!("card:{}", stored[0].slice_id), "card_state": "DONE", "run": "af-run-pm-1", "provider": "claude"},
                {"key": format!("card:{}", stored[1].slice_id), "origin": format!("card:{}", stored[1].slice_id), "card_state": "DONE", "run": "af-run-pm-2", "provider": "codex"},
            ],
            "runs": [
                {"run": "af-run-pm-1", "origin": format!("card:{}", stored[0].slice_id), "desired": "done", "card_state": "DONE", "provider": "claude", "worktree": wt_a.display().to_string()},
                {"run": "af-run-pm-2", "origin": format!("card:{}", stored[1].slice_id), "desired": "done", "card_state": "DONE", "provider": "codex", "worktree": wt_b.display().to_string()},
            ],
            "requests": []
        }],
        "global": {}
    }));

    let (st, conflict_view) = fx
        .api(
            Method::GET,
            &format!(
                "/api/projects/{}/swarm/batches/{plan_id}",
                seeded.project_id
            ),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{conflict_view}");
    assert_eq!(conflict_view["state"], "conflict", "{conflict_view}");
    assert_eq!(conflict_view["scope"]["completionWithheld"], true);
    assert_eq!(conflict_view["integration"]["ready"], false);
    assert_eq!(conflict_view["slices"][0]["scopeMatchesApproved"], false);
    assert_eq!(conflict_view["slices"][0]["includedInIntegration"], false);
    assert_eq!(
        conflict_view["scope"]["conflicts"][0]["overlapping_paths"],
        json!(["src/b.rs"])
    );

    fx.write_board(json!({
        "schema": "af-board/1",
        "projects": [{
            "id": seeded.project_id,
            "path": seeded.repo_dir.display().to_string(),
            "cards": [
                {"key": format!("card:{}", stored[0].slice_id), "origin": format!("card:{}", stored[0].slice_id), "card_state": "WORKING", "run": "af-run-pm-1", "provider": "claude"},
                {"key": format!("card:{}", stored[1].slice_id), "origin": format!("card:{}", stored[1].slice_id), "card_state": "FAILED", "run": "af-run-pm-2", "provider": "codex"},
            ],
            "runs": [
                {"run": "af-run-pm-1", "origin": format!("card:{}", stored[0].slice_id), "desired": "live", "card_state": "WORKING", "provider": "claude", "worktree": wt_a.display().to_string()},
                {"run": "af-run-pm-2", "origin": format!("card:{}", stored[1].slice_id), "desired": "live", "card_state": "FAILED", "provider": "codex", "worktree": wt_b.display().to_string()},
            ],
            "requests": []
        }],
        "global": {}
    }));

    let (st, blocked_retry) = fx
        .api(
            Method::POST,
            &format!(
                "/api/projects/{}/swarm/batches/{plan_id}/retry",
                seeded.project_id
            ),
            Some(json!({ "planSha": plan_sha })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{blocked_retry}");
    assert_eq!(blocked_retry["error"]["code"], "scope_rejected");
    assert_eq!(fx.af_start_lines().len(), 2);
}

#[tokio::test]
async fn c53_retry_guards_offline_auth_estop_rejected_and_agy_refusal_zero_side_effects() {
    let fx = Fx::start("guards").await;
    let seeded = fx.seed().await;

    let agy_plan = fx
        .run_plan_slices(
            &seeded,
            json!([
                slice_spec(
                    "a",
                    "src/a.rs",
                    "agy",
                    "gemini-2.5-pro",
                    "Unsupported worker"
                ),
                slice_spec(
                    "b",
                    "src/b.rs",
                    "claude",
                    "claude-sonnet-4-5",
                    "Valid worker"
                ),
            ]),
        )
        .await;
    assert_eq!(
        err_code(&agy_plan).as_deref(),
        Some("unsupported_af_coding_provider")
    );
    assert!(fx.af_start_lines().is_empty());

    let rejected_plan = ok_plan_data(
        &fx.run_plan_slices(
            &seeded,
            json!([
                slice_spec("r1", "src/a.rs", "claude", "claude-sonnet-4-5", "Reject a"),
                slice_spec("r2", "src/b.rs", "codex", "gpt-5-codex", "Reject b"),
            ]),
        )
        .await,
    );
    let rej_id = rejected_plan["plan_id"].as_str().unwrap();
    let rej_sha = rejected_plan["plan_sha"].as_str().unwrap();
    let (st, _) = fx
        .api(
            Method::POST,
            &format!(
                "/api/projects/{}/swarm/batches/{rej_id}/reject",
                seeded.project_id
            ),
            Some(json!({ "planSha": rej_sha })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let (st, rej_retry) = fx
        .api(
            Method::POST,
            &format!(
                "/api/projects/{}/swarm/batches/{rej_id}/retry",
                seeded.project_id
            ),
            Some(json!({ "planSha": rej_sha })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{rej_retry}");
    assert_eq!(rej_retry["error"]["code"], "batch_rejected");
    assert!(fx.af_start_lines().is_empty());

    let multi = ok_plan_data(
        &fx.run_plan_slices(
            &seeded,
            json!([
                slice_spec("a", "src/a.rs", "claude", "claude-sonnet-4-5", "Guard a"),
                slice_spec("b", "src/b.rs", "codex", "gpt-5-codex", "Guard b"),
            ]),
        )
        .await,
    );
    let plan_id = multi["plan_id"].as_str().unwrap();
    let plan_sha = multi["plan_sha"].as_str().unwrap();
    fs::write(fx.sub("fail-start-2"), "").unwrap();
    let (st, _) = fx
        .api(
            Method::POST,
            &format!(
                "/api/projects/{}/swarm/batches/{plan_id}/approve",
                seeded.project_id
            ),
            Some(json!({ "planSha": plan_sha })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(fx.af_start_lines().len(), 2);

    let retry_path = format!(
        "/api/projects/{}/swarm/batches/{plan_id}/retry",
        seeded.project_id
    );
    let (st, pair) = fx
        .api(
            Method::POST,
            "/api/network/mobile-pair",
            Some(json!({
                "allowLoopback": true,
                "scope": "mobile:standard",
                "projectIds": [seeded.other_project_id]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let (st, device) = fx
        .api(
            Method::POST,
            "/api/auth/pair/exchange",
            Some(json!({
                "code": pair["code"],
                "env": pair["environmentId"],
                "deviceId": "c53-mobile",
                "deviceName": "C53 Mobile",
                "platform": "ios"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let (st, mobile_denied) = fx
        .api_with_token(
            Method::POST,
            &retry_path,
            Some(json!({ "planSha": plan_sha })),
            device["sessionToken"].as_str().unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(st, StatusCode::NOT_FOUND, "{mobile_denied}");
    assert_eq!(mobile_denied["error"]["code"], "project_not_found");

    let (st, _) = fx
        .api_with_token(
            Method::POST,
            &retry_path,
            Some(json!({ "planSha": plan_sha })),
            "revoked-invalid-token",
        )
        .await
        .unwrap();
    assert_eq!(st, StatusCode::UNAUTHORIZED);

    let (st, cross_proj) = fx
        .api(
            Method::POST,
            &format!(
                "/api/projects/{}/swarm/batches/{plan_id}/retry",
                seeded.other_project_id
            ),
            Some(json!({ "planSha": plan_sha })),
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{cross_proj}");

    fs::write(fx.sub("board-offline"), "1").unwrap();
    let (st, offline) = fx
        .api(
            Method::POST,
            &retry_path,
            Some(json!({ "planSha": plan_sha })),
        )
        .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{offline}");
    assert_eq!(offline["error"]["code"], "af_board_unavailable");
    fs::remove_file(fx.sub("board-offline")).unwrap();

    fx.db().set_estop(true).unwrap();
    let (st, estop_on) = fx
        .api(
            Method::POST,
            &retry_path,
            Some(json!({ "planSha": plan_sha })),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{estop_on}");
    assert_eq!(estop_on["error"]["code"], "estop_active");

    let (st, estop_off) = fx
        .api(
            Method::POST,
            "/api/bots/estop",
            Some(json!({ "active": false })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{estop_off}");
    let (st, epoch_changed) = fx
        .api(
            Method::POST,
            &retry_path,
            Some(json!({ "planSha": plan_sha })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{epoch_changed}");
    assert_eq!(epoch_changed["error"]["code"], "estop_epoch_changed");
    assert_eq!(fx.af_start_lines().len(), 2);
}

#[tokio::test]
async fn c53_retry_suffix_original_ref_stays_isolated_and_keeps_lease() {
    let fx = Fx::start("retry-suffix-collision").await;
    let seeded = fx.seed().await;
    let multi = ok_plan_data(
        &fx.run_plan_slices(
            &seeded,
            json!([
                slice_spec("a", "src/a.rs", "claude", "claude-sonnet-4-5", "Edit a"),
                slice_spec(
                    "a:retry-1",
                    "src/b.rs",
                    "codex",
                    "gpt-5-codex",
                    "Edit b with literal retry suffix ref"
                ),
            ]),
        )
        .await,
    );
    let plan_id = multi["plan_id"].as_str().unwrap();
    let plan_sha = multi["plan_sha"].as_str().unwrap();
    let (st, approved) = fx
        .api(
            Method::POST,
            &format!(
                "/api/projects/{}/swarm/batches/{plan_id}/approve",
                seeded.project_id
            ),
            Some(json!({ "planSha": plan_sha })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{approved}");
    let stored = fx
        .db()
        .list_pm_plan_slices(&seeded.project_id, plan_id)
        .unwrap();
    assert_eq!(stored.len(), 2);
    let wt_a = fx.add_worktree(&seeded.repo_dir, "wt-a-fail", &seeded.head);
    let wt_b = fx.add_worktree(&seeded.repo_dir, "wt-b-live", &seeded.head);
    fs::write(wt_b.join("src/b.rs"), "pub fn f_b() { let _ = 7; }\n").unwrap();

    fx.write_board(json!({
        "schema": "af-board/1",
        "projects": [{
            "id": seeded.project_id,
            "path": seeded.repo_dir.display().to_string(),
            "cards": [
                {"key": format!("card:{}", stored[0].slice_id), "origin": format!("card:{}", stored[0].slice_id), "card_state": "FAILED", "run": stored[0].af_run_id, "provider": "claude"},
                {"key": format!("card:{}", stored[1].slice_id), "origin": format!("card:{}", stored[1].slice_id), "card_state": "WORKING", "run": stored[1].af_run_id, "provider": "codex"},
            ],
            "runs": [
                {"run": stored[0].af_run_id, "origin": format!("card:{}", stored[0].slice_id), "desired": "live", "card_state": "FAILED", "provider": "claude", "worktree": wt_a.display().to_string()},
                {"run": stored[1].af_run_id, "origin": format!("card:{}", stored[1].slice_id), "desired": "live", "card_state": "WORKING", "provider": "codex", "worktree": wt_b.display().to_string()},
            ],
            "requests": []
        }],
        "global": {}
    }));

    let (st, retried) = fx
        .api(
            Method::POST,
            &format!(
                "/api/projects/{}/swarm/batches/{plan_id}/retry",
                seeded.project_id
            ),
            Some(json!({ "planSha": plan_sha, "sliceRefs": ["a"] })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{retried}");
    let retried_slice_id = retried["retried"][0]["sliceId"].as_str().unwrap();
    let retried_run_id = retried["retried"][0]["afRunId"].as_str().unwrap();
    let wt_a2 = fx.add_worktree(&seeded.repo_dir, "wt-a-retry", &seeded.head);
    fs::write(wt_a2.join("src/a.rs"), "pub fn f_a() { let _ = 8; }\n").unwrap();

    fx.write_board(json!({
        "schema": "af-board/1",
        "projects": [{
            "id": seeded.project_id,
            "path": seeded.repo_dir.display().to_string(),
            "cards": [
                {"key": format!("card:{}", stored[0].slice_id), "origin": format!("card:{}", stored[0].slice_id), "card_state": "FAILED", "run": stored[0].af_run_id, "provider": "claude"},
                {"key": format!("card:{}", stored[1].slice_id), "origin": format!("card:{}", stored[1].slice_id), "card_state": "WORKING", "run": stored[1].af_run_id, "provider": "codex"},
                {"key": format!("card:{retried_slice_id}"), "origin": format!("card:{retried_slice_id}"), "card_state": "DONE", "run": retried_run_id, "provider": "claude"},
            ],
            "runs": [
                {"run": stored[0].af_run_id, "origin": format!("card:{}", stored[0].slice_id), "desired": "live", "card_state": "FAILED", "provider": "claude", "worktree": wt_a.display().to_string()},
                {"run": stored[1].af_run_id, "origin": format!("card:{}", stored[1].slice_id), "desired": "live", "card_state": "WORKING", "provider": "codex", "worktree": wt_b.display().to_string()},
                {"run": retried_run_id, "origin": format!("card:{retried_slice_id}"), "desired": "done", "card_state": "DONE", "provider": "claude", "worktree": wt_a2.display().to_string()},
            ],
            "requests": []
        }],
        "global": {}
    }));

    let (st, detail) = fx
        .api(
            Method::GET,
            &format!(
                "/api/projects/{}/swarm/batches/{plan_id}",
                seeded.project_id
            ),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{detail}");
    let slices = detail["slices"].as_array().unwrap();
    assert_eq!(slices.len(), 2, "{detail}");
    assert_eq!(slices[0]["ref"], "a");
    assert_eq!(slices[0]["sliceId"], retried_slice_id);
    assert_eq!(slices[0]["attemptCount"], 2);
    assert_eq!(slices[0]["status"], "done");
    assert_eq!(slices[1]["ref"], "a:retry-1");
    assert_eq!(slices[1]["sliceId"], stored[1].slice_id);
    assert_eq!(slices[1]["attemptCount"], 1);
    assert_eq!(slices[1]["status"], "running");

    let overlap_probe = ok_plan_data(
        &fx.run_plan_slices(
            &seeded,
            json!([
                slice_spec(
                    "clash",
                    "src/b.rs",
                    "codex",
                    "gpt-5-codex",
                    "Try stealing b lease"
                ),
                slice_spec("free", "src/c.rs", "claude", "claude-sonnet-4-5", "Edit c"),
            ]),
        )
        .await,
    );
    assert_eq!(
        overlap_probe["accepted"].as_array().unwrap().len(),
        1,
        "{overlap_probe}"
    );
    assert_eq!(
        overlap_probe["rejected"].as_array().unwrap().len(),
        1,
        "{overlap_probe}"
    );
    assert_eq!(overlap_probe["rejected"][0]["ref"], "clash");
}

#[tokio::test]
async fn c53_cancelled_request_without_run_not_withdrawn_or_auto_retried() {
    let fx = Fx::start("cancelled-no-run").await;
    let seeded = fx.seed().await;
    let multi = ok_plan_data(
        &fx.run_plan_slices(
            &seeded,
            json!([
                slice_spec("a", "src/a.rs", "claude", "claude-sonnet-4-5", "Edit a"),
                slice_spec("b", "src/b.rs", "codex", "gpt-5-codex", "Edit b"),
            ]),
        )
        .await,
    );
    let plan_id = multi["plan_id"].as_str().unwrap();
    let plan_sha = multi["plan_sha"].as_str().unwrap();
    fs::write(fx.sub("fail-start-2"), "1").unwrap();
    let (st, approved) = fx
        .api(
            Method::POST,
            &format!(
                "/api/projects/{}/swarm/batches/{plan_id}/approve",
                seeded.project_id
            ),
            Some(json!({ "planSha": plan_sha })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{approved}");
    fs::remove_file(fx.sub("fail-start-2")).unwrap();

    let stored = fx
        .db()
        .list_pm_plan_slices(&seeded.project_id, plan_id)
        .unwrap();
    let slice_a = &stored[0];
    let slice_b = &stored[1];
    assert_eq!(slice_b.state.as_str(), "unknown");

    let wt_a = fx.add_worktree(&seeded.repo_dir, "wt-a-ok", &seeded.head);
    fs::write(wt_a.join("src/a.rs"), "pub fn f_a() { let _ = 1; }\n").unwrap();
    fx.write_board(json!({
        "schema": "af-board/1",
        "projects": [{
            "id": seeded.project_id,
            "path": seeded.repo_dir.display().to_string(),
            "cards": [
                {"key": format!("card:{}", slice_a.slice_id), "origin": format!("card:{}", slice_a.slice_id), "card_state": "DONE", "run": slice_a.af_run_id, "provider": "claude"},
            ],
            "runs": [
                {"run": slice_a.af_run_id, "origin": format!("card:{}", slice_a.slice_id), "desired": "done", "card_state": "DONE", "provider": "claude", "worktree": wt_a.display().to_string()},
            ],
            "requests": [
                {"request_id": slice_b.slice_id, "origin": format!("card:{}", slice_b.slice_id), "state": "cancelled", "run": null, "refused": null},
            ]
        }],
        "global": {}
    }));

    let (st, detail) = fx
        .api(
            Method::GET,
            &format!(
                "/api/projects/{}/swarm/batches/{plan_id}",
                seeded.project_id
            ),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{detail}");
    assert_eq!(detail["slices"][1]["status"], "cancelled", "{detail}");
    assert_eq!(
        detail["integration"]["excludedCancelledSliceIds"],
        json!([slice_b.slice_id])
    );

    let retry_path = format!(
        "/api/projects/{}/swarm/batches/{plan_id}/retry",
        seeded.project_id
    );
    let (st, no_auto_retry) = fx
        .api(
            Method::POST,
            &retry_path,
            Some(json!({ "planSha": plan_sha })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{no_auto_retry}");
    assert_eq!(no_auto_retry["error"]["code"], "nothing_to_retry");
    let after_check = fx
        .db()
        .get_pm_swarm_slice(&slice_b.slice_id)
        .unwrap()
        .unwrap();
    assert_eq!(after_check.state.as_str(), "unknown");
    assert_eq!(fx.af_start_lines().len(), 2);

    let (st, explicit_retry) = fx
        .api(
            Method::POST,
            &retry_path,
            Some(json!({ "planSha": plan_sha, "sliceRefs": ["b"] })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{explicit_retry}");
    assert_eq!(explicit_retry["retried"].as_array().unwrap().len(), 1);
    assert_eq!(fx.af_start_lines().len(), 3);
}

#[tokio::test]
async fn c53_degraded_scope_and_non_pairwise_drift_withhold_integration_and_fail_closed() {
    let fx = Fx::start("degraded-and-drift").await;
    let seeded = fx.seed().await;
    let multi = ok_plan_data(
        &fx.run_plan_slices(
            &seeded,
            json!([
                slice_spec("a", "src/a.rs", "claude", "claude-sonnet-4-5", "Edit a"),
                slice_spec("b", "src/b.rs", "codex", "gpt-5-codex", "Edit b"),
            ]),
        )
        .await,
    );
    let plan_id = multi["plan_id"].as_str().unwrap();
    let plan_sha = multi["plan_sha"].as_str().unwrap();
    let (st, _) = fx
        .api(
            Method::POST,
            &format!(
                "/api/projects/{}/swarm/batches/{plan_id}/approve",
                seeded.project_id
            ),
            Some(json!({ "planSha": plan_sha })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let stored = fx
        .db()
        .list_pm_plan_slices(&seeded.project_id, plan_id)
        .unwrap();

    fx.write_board(json!({
        "schema": "af-board/1",
        "projects": [{
            "id": seeded.project_id,
            "path": seeded.repo_dir.display().to_string(),
            "cards": [
                {"key": format!("card:{}", stored[0].slice_id), "origin": format!("card:{}", stored[0].slice_id), "card_state": "DONE", "run": stored[0].af_run_id, "provider": "claude"},
                {"key": format!("card:{}", stored[1].slice_id), "origin": format!("card:{}", stored[1].slice_id), "card_state": "DONE", "run": stored[1].af_run_id, "provider": "codex"},
            ],
            "runs": [
                {"run": stored[0].af_run_id, "origin": format!("card:{}", stored[0].slice_id), "desired": "done", "card_state": "DONE", "provider": "claude", "worktree": ""},
                {"run": stored[1].af_run_id, "origin": format!("card:{}", stored[1].slice_id), "desired": "done", "card_state": "DONE", "provider": "codex", "worktree": ""},
            ],
            "requests": []
        }],
        "global": {}
    }));

    let (st, degraded_view) = fx
        .api(
            Method::GET,
            &format!(
                "/api/projects/{}/swarm/batches/{plan_id}",
                seeded.project_id
            ),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{degraded_view}");
    assert!(
        degraded_view["scope"]["degraded"].as_str().is_some(),
        "{degraded_view}"
    );
    assert_eq!(
        degraded_view["scope"]["completionWithheld"], true,
        "{degraded_view}"
    );
    assert_eq!(
        degraded_view["integration"]["ready"], false,
        "{degraded_view}"
    );
    assert!(
        degraded_view["integration"]["includedSliceIds"]
            .as_array()
            .unwrap()
            .is_empty()
    );
    assert_eq!(degraded_view["slices"][0]["scopeMatchesApproved"], false);
    assert_eq!(degraded_view["slices"][0]["includedInIntegration"], false);
    assert_eq!(degraded_view["state"], "conflict", "{degraded_view}");

    let second = ok_plan_data(
        &fx.run_plan_slices(
            &seeded,
            json!([
                slice_spec("c", "src/c.rs", "claude", "claude-sonnet-4-5", "Edit c"),
                slice_spec("d", "src/d.rs", "codex", "gpt-5-codex", "Edit d"),
            ]),
        )
        .await,
    );
    let second_plan_id = second["plan_id"].as_str().unwrap();
    let second_plan_sha = second["plan_sha"].as_str().unwrap();
    let (st, degraded_approve) = fx
        .api(
            Method::POST,
            &format!(
                "/api/projects/{}/swarm/batches/{second_plan_id}/approve",
                seeded.project_id
            ),
            Some(json!({ "planSha": second_plan_sha })),
        )
        .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{degraded_approve}");
    assert_eq!(
        degraded_approve["error"]["code"],
        "scope_measurement_degraded"
    );

    fx.write_board(json!({
        "schema": "af-board/1",
        "projects": [{
            "id": seeded.project_id,
            "path": seeded.repo_dir.display().to_string(),
            "cards": [
                {"key": format!("card:{}", stored[0].slice_id), "origin": format!("card:{}", stored[0].slice_id), "card_state": "WORKING", "run": stored[0].af_run_id, "provider": "claude"},
                {"key": format!("card:{}", stored[1].slice_id), "origin": format!("card:{}", stored[1].slice_id), "card_state": "FAILED", "run": stored[1].af_run_id, "provider": "codex"},
            ],
            "runs": [
                {"run": stored[0].af_run_id, "origin": format!("card:{}", stored[0].slice_id), "desired": "live", "card_state": "WORKING", "provider": "claude", "worktree": ""},
                {"run": stored[1].af_run_id, "origin": format!("card:{}", stored[1].slice_id), "desired": "live", "card_state": "FAILED", "provider": "codex", "worktree": ""},
            ],
            "requests": []
        }],
        "global": {}
    }));
    let (st, degraded_retry) = fx
        .api(
            Method::POST,
            &format!(
                "/api/projects/{}/swarm/batches/{plan_id}/retry",
                seeded.project_id
            ),
            Some(json!({ "planSha": plan_sha })),
        )
        .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{degraded_retry}");
    assert_eq!(
        degraded_retry["error"]["code"],
        "scope_measurement_degraded"
    );

    let wt_a = fx.add_worktree(&seeded.repo_dir, "wt-a-drift", &seeded.head);
    let wt_b = fx.add_worktree(&seeded.repo_dir, "wt-b-clean", &seeded.head);
    fs::write(wt_a.join("src/a.rs"), "pub fn f_a() { let _ = 1; }\n").unwrap();
    fs::write(wt_a.join("src/c.rs"), "pub fn f_c() { let _ = 999; }\n").unwrap();
    fs::write(wt_b.join("src/b.rs"), "pub fn f_b() { let _ = 2; }\n").unwrap();

    fx.write_board(json!({
        "schema": "af-board/1",
        "projects": [{
            "id": seeded.project_id,
            "path": seeded.repo_dir.display().to_string(),
            "cards": [
                {"key": format!("card:{}", stored[0].slice_id), "origin": format!("card:{}", stored[0].slice_id), "card_state": "DONE", "run": stored[0].af_run_id, "provider": "claude"},
                {"key": format!("card:{}", stored[1].slice_id), "origin": format!("card:{}", stored[1].slice_id), "card_state": "DONE", "run": stored[1].af_run_id, "provider": "codex"},
            ],
            "runs": [
                {"run": stored[0].af_run_id, "origin": format!("card:{}", stored[0].slice_id), "desired": "done", "card_state": "DONE", "provider": "claude", "worktree": wt_a.display().to_string()},
                {"run": stored[1].af_run_id, "origin": format!("card:{}", stored[1].slice_id), "desired": "done", "card_state": "DONE", "provider": "codex", "worktree": wt_b.display().to_string()},
            ],
            "requests": []
        }],
        "global": {}
    }));

    let (st, drift_view) = fx
        .api(
            Method::GET,
            &format!(
                "/api/projects/{}/swarm/batches/{plan_id}",
                seeded.project_id
            ),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{drift_view}");
    assert!(
        drift_view["scope"]["conflicts"]
            .as_array()
            .unwrap()
            .is_empty(),
        "{drift_view}"
    );
    assert!(
        !drift_view["scope"]["scopeDrift"]
            .as_array()
            .unwrap()
            .is_empty(),
        "{drift_view}"
    );
    assert_eq!(drift_view["scope"]["degraded"], Value::Null, "{drift_view}");
    assert_eq!(
        drift_view["scope"]["completionWithheld"], true,
        "{drift_view}"
    );
    assert_eq!(drift_view["integration"]["ready"], false, "{drift_view}");
    assert!(
        drift_view["integration"]["includedSliceIds"]
            .as_array()
            .unwrap()
            .is_empty(),
        "{drift_view}"
    );
    assert_eq!(
        drift_view["slices"][0]["scopeMatchesApproved"], false,
        "{drift_view}"
    );
    assert_eq!(
        drift_view["slices"][0]["includedInIntegration"], false,
        "{drift_view}"
    );
    assert_eq!(drift_view["state"], "conflict", "{drift_view}");
}

async fn next_swarm_batch_frame(
    ws: &mut tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>,
    want_action: &str,
    want_batch_id: &str,
) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    while tokio::time::Instant::now() < deadline {
        let remaining = deadline.saturating_duration_since(tokio::time::Instant::now());
        let Ok(Some(Ok(msg))) = tokio::time::timeout(remaining, ws.next()).await else {
            break;
        };
        if let Message::Text(text) = msg
            && let Ok(frame) = serde_json::from_str::<Value>(&text)
            && frame["type"] == "swarm_batch"
            && frame["action"] == want_action
            && frame["batchId"] == want_batch_id
        {
            return frame;
        }
    }
    panic!("timed out waiting for swarm_batch frame action={want_action} batchId={want_batch_id}");
}

#[tokio::test]
async fn c21_c53_batch_list_state_all_revise_stale_sha_and_realtime_frames_e2e() {
    let fx = Fx::start("a1-a2-a3-gaps").await;
    let seeded = fx.seed().await;

    let mut ws_req = format!("ws://127.0.0.1:{}/ws", fx.port)
        .into_client_request()
        .expect("ws req");
    ws_req.headers_mut().insert(
        "authorization",
        format!("Bearer {TEST_TOKEN}").parse().expect("auth header"),
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(ws_req)
        .await
        .expect("ws connect");

    let (st, bad_filter) = fx
        .api(
            Method::GET,
            &format!(
                "/api/projects/{}/swarm/batches?state=invalid_state",
                seeded.project_id
            ),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{bad_filter}");
    assert_eq!(bad_filter["error"]["code"], "invalid_request");

    let proposed = ok_plan_data(
        &fx.run_plan_slices(
            &seeded,
            json!([
                slice_spec(
                    "a",
                    "src/a.rs",
                    "claude",
                    "claude-sonnet-4-5",
                    "Original task a"
                ),
                slice_spec("b", "src/b.rs", "codex", "gpt-5-codex", "Original task b"),
            ]),
        )
        .await,
    );
    let plan_id = proposed["plan_id"].as_str().unwrap().to_string();
    let sha_v1 = proposed["plan_sha"].as_str().unwrap().to_string();
    let proposed_frame = next_swarm_batch_frame(&mut ws, "proposed", &plan_id).await;
    assert_eq!(proposed_frame["projectId"], seeded.project_id);
    assert_eq!(proposed_frame["planSha"], sha_v1);
    assert_eq!(proposed_frame["state"], "proposed");

    let (st, pair_resp) = fx
        .api(
            Method::POST,
            "/api/network/mobile-pair",
            Some(json!({
                "scope": "mobile:standard",
                "allowLoopback": true,
                "projectIds": [seeded.other_project_id]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{pair_resp}");
    let pair_code = pair_resp["code"].as_str().unwrap();
    let (st, device) = fx
        .api_with_token(
            Method::POST,
            "/api/auth/pair/exchange",
            Some(json!({
                "code": pair_code,
                "deviceName": "MobileReviseTest",
                "scope": "mobile:standard"
            })),
            "",
        )
        .await
        .unwrap();
    assert_eq!(st, StatusCode::OK, "{device}");
    let mobile_token = device["sessionToken"].as_str().unwrap().to_string();

    let revise_path = format!(
        "/api/projects/{}/swarm/batches/{plan_id}",
        seeded.project_id
    );
    let (st, mobile_revise_denied) = fx
        .api_with_token(
            Method::PATCH,
            &revise_path,
            Some(json!({
                "planSha": sha_v1,
                "slices": [
                    slice_spec("a", "src/a.rs", "claude", "claude-sonnet-4-5", "Mobile edit a"),
                    slice_spec("c", "src/c.rs", "codex", "gpt-5-codex", "Mobile edit c"),
                ]
            })),
            &mobile_token,
        )
        .await
        .unwrap();
    assert_eq!(st, StatusCode::NOT_FOUND, "{mobile_revise_denied}");
    assert_eq!(mobile_revise_denied["error"]["code"], "project_not_found");

    let (st, empty_revise) = fx
        .api(
            Method::PATCH,
            &revise_path,
            Some(json!({
                "planSha": sha_v1,
                "slices": []
            })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{empty_revise}");
    assert_eq!(empty_revise["error"]["code"], "invalid_request");

    let (st, agy_revise) = fx
        .api(
            Method::PATCH,
            &revise_path,
            Some(json!({
                "planSha": sha_v1,
                "slices": [
                    slice_spec("a", "src/a.rs", "agy", "gemini-2.5-pro", "Forbidden agy"),
                    slice_spec("c", "src/c.rs", "codex", "gpt-5-codex", "Valid c"),
                ]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{agy_revise}");
    assert_eq!(
        agy_revise["error"]["code"],
        "unsupported_af_coding_provider"
    );

    let (st, frozen_revise) = fx
        .api(
            Method::PATCH,
            &revise_path,
            Some(json!({
                "planSha": sha_v1,
                "slices": [
                    slice_spec("a", "Cargo.lock", "claude", "claude-sonnet-4-5", "Frozen path"),
                    slice_spec("c", "src/c.rs", "codex", "gpt-5-codex", "Valid c"),
                ]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{frozen_revise}");
    assert_eq!(frozen_revise["error"]["code"], "scope_rejected");

    let (st, revised_http) = fx
        .api(
            Method::PATCH,
            &revise_path,
            Some(json!({
                "planSha": sha_v1,
                "slices": [
                    slice_spec("a", "src/a.rs", "claude", "claude-sonnet-4-5", "Revised HTTP task a"),
                    slice_spec("c", "src/c.rs", "codex", "gpt-5-codex", "Revised HTTP task c"),
                ]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{revised_http}");
    assert_eq!(revised_http["batchId"], plan_id);
    assert_eq!(revised_http["previousPlanSha"], sha_v1);
    let sha_v2 = revised_http["planSha"].as_str().unwrap().to_string();
    assert_ne!(sha_v2, sha_v1);
    let revised_frame = next_swarm_batch_frame(&mut ws, "revised", &plan_id).await;
    assert_eq!(revised_frame["planSha"], sha_v2);
    assert_eq!(revised_frame["state"], "proposed");

    let mcp_revised = ok_plan_data(
        &fx.run_plan_slices_args(
            &seeded,
            json!({
                "baseOid": seeded.head,
                "planId": plan_id,
                "expectedPlanSha": sha_v2,
                "slices": [
                    slice_spec("a", "src/a.rs", "claude", "claude-sonnet-4-5", "Revised MCP task a"),
                    slice_spec("c", "src/c.rs", "codex", "gpt-5-codex", "Revised MCP task c"),
                ]
            }),
        )
        .await,
    );
    assert_eq!(mcp_revised["plan_id"], plan_id);
    let sha_v3 = mcp_revised["plan_sha"].as_str().unwrap().to_string();
    assert_ne!(sha_v3, sha_v2);
    let mcp_revised_frame = next_swarm_batch_frame(&mut ws, "revised", &plan_id).await;
    assert_eq!(mcp_revised_frame["planSha"], sha_v3);

    let approve_path = format!(
        "/api/projects/{}/swarm/batches/{plan_id}/approve",
        seeded.project_id
    );
    let (st, stale_approve_v1) = fx
        .api(
            Method::POST,
            &approve_path,
            Some(json!({ "planSha": sha_v1 })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{stale_approve_v1}");
    assert_eq!(stale_approve_v1["error"]["code"], "plan_sha_mismatch");
    assert!(fx.af_start_lines().is_empty());

    let (st, pre_approval_retry) = fx
        .api(
            Method::POST,
            &format!(
                "/api/projects/{}/swarm/batches/{plan_id}/retry",
                seeded.project_id
            ),
            Some(json!({ "planSha": sha_v3 })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{pre_approval_retry}");
    assert_eq!(pre_approval_retry["error"]["code"], "batch_not_consumed");
    assert!(fx.af_start_lines().is_empty());
    let unapproved_plan = fx.db().get_pm_plan(&plan_id).unwrap().unwrap();
    assert!(unapproved_plan.approved_at.is_none());
    assert!(unapproved_plan.consumed_at.is_none());

    let (st, unsupported_provider_patch) = fx
        .api(
            Method::PATCH,
            &revise_path,
            Some(json!({
                "planSha": sha_v3,
                "slices": [
                    slice_spec("a", "src/a.rs", "agy", "gemini-2.5-pro", "Unsupported agy a"),
                    slice_spec("c", "src/c.rs", "codex", "gpt-5-codex", "Valid c"),
                ]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{unsupported_provider_patch}");
    assert_eq!(
        unsupported_provider_patch["error"]["code"],
        "unsupported_af_coding_provider"
    );
    assert!(fx.af_start_lines().is_empty());

    let (st, stale_revise_v1) = fx
        .api(
            Method::PATCH,
            &revise_path,
            Some(json!({
                "planSha": sha_v1,
                "slices": [
                    slice_spec("a", "src/a.rs", "claude", "claude-sonnet-4-5", "Stale patch a"),
                    slice_spec("c", "src/c.rs", "codex", "gpt-5-codex", "Stale patch c"),
                ]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{stale_revise_v1}");
    assert_eq!(stale_revise_v1["error"]["code"], "plan_sha_mismatch");

    fs::write(fx.sub("fail-start-2"), "1").unwrap();
    let (r1, r2) = tokio::join!(
        fx.api(
            Method::POST,
            &approve_path,
            Some(json!({ "planSha": sha_v3 }))
        ),
        fx.api(
            Method::POST,
            &approve_path,
            Some(json!({ "planSha": sha_v3 }))
        ),
    );
    fs::remove_file(fx.sub("fail-start-2")).unwrap();
    let mut statuses = [r1.0, r2.0];
    statuses.sort();
    assert_eq!(
        statuses,
        [StatusCode::OK, StatusCode::CONFLICT],
        "{r1:?} {r2:?}"
    );
    let committed_plan = fx.db().get_pm_plan(&plan_id).unwrap().unwrap();
    assert!(committed_plan.approved_at.is_some());
    assert!(committed_plan.consumed_at.is_some());
    assert_eq!(committed_plan.plan_sha, sha_v3);
    let approved_frame = next_swarm_batch_frame(&mut ws, "approved", &plan_id).await;
    assert_eq!(approved_frame["planSha"], sha_v3);
    assert_eq!(approved_frame["state"], "partial_failure");

    let (st, revise_consumed) = fx
        .api(
            Method::PATCH,
            &revise_path,
            Some(json!({
                "planSha": sha_v3,
                "slices": [
                    slice_spec("a", "src/a.rs", "claude", "claude-sonnet-4-5", "Post-approve"),
                    slice_spec("c", "src/c.rs", "codex", "gpt-5-codex", "Post-approve c"),
                ]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{revise_consumed}");
    assert_eq!(revise_consumed["error"]["code"], "plan_already_consumed");

    let stored = fx
        .db()
        .list_pm_plan_slices(&seeded.project_id, &plan_id)
        .unwrap();
    assert_eq!(stored.len(), 2);
    let wt_a = fx.add_worktree(&seeded.repo_dir, "wt-a-rev", &seeded.head);
    fx.write_board(json!({
        "schema": "af-board/1",
        "projects": [{
            "id": seeded.project_id,
            "path": seeded.repo_dir.display().to_string(),
            "cards": [
                {"key": format!("card:{}", stored[0].slice_id), "origin": format!("card:{}", stored[0].slice_id), "card_state": "DONE", "run": stored[0].af_run_id, "provider": "claude"},
            ],
            "runs": [
                {"run": stored[0].af_run_id, "origin": format!("card:{}", stored[0].slice_id), "desired": "done", "card_state": "DONE", "provider": "claude", "worktree": wt_a.display().to_string()},
            ],
            "requests": []
        }],
        "global": {}
    }));

    let (st, default_proposed) = fx
        .api(
            Method::GET,
            &format!("/api/projects/{}/swarm/batches", seeded.project_id),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{default_proposed}");
    assert!(
        default_proposed["batches"].as_array().unwrap().is_empty(),
        "default proposed list must remain backward compatible: {default_proposed}"
    );

    let (st, all_batches) = fx
        .api(
            Method::GET,
            &format!(
                "/api/projects/{}/swarm/batches?state=all",
                seeded.project_id
            ),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{all_batches}");
    let listed = all_batches["batches"].as_array().unwrap();
    assert_eq!(listed.len(), 1, "{all_batches}");
    assert_eq!(listed[0]["batchId"], plan_id);
    assert_eq!(listed[0]["planSha"], sha_v3);
    assert_eq!(listed[0]["state"], "partial_failure");
    assert_eq!(listed[0]["slices"][0]["task"], "Revised MCP task a");
    assert_eq!(listed[0]["slices"][1]["task"], "Revised MCP task c");

    let (st, retry_resp) = fx
        .api(
            Method::POST,
            &format!(
                "/api/projects/{}/swarm/batches/{plan_id}/retry",
                seeded.project_id
            ),
            Some(json!({ "planSha": sha_v3 })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{retry_resp}");
    let retried_frame = next_swarm_batch_frame(&mut ws, "retried", &plan_id).await;
    assert_eq!(retried_frame["planSha"], sha_v3);
    assert_eq!(retried_frame["state"], "active");

    let rej_plan = ok_plan_data(
        &fx.run_plan_slices(
            &seeded,
            json!([
                slice_spec("b", "src/b.rs", "claude", "claude-sonnet-4-5", "Reject b"),
                slice_spec("d", "src/d.rs", "codex", "gpt-5-codex", "Reject d"),
            ]),
        )
        .await,
    );
    let rej_id = rej_plan["plan_id"].as_str().unwrap().to_string();
    let rej_sha = rej_plan["plan_sha"].as_str().unwrap().to_string();
    let _ = next_swarm_batch_frame(&mut ws, "proposed", &rej_id).await;
    let (st, rejected) = fx
        .api(
            Method::POST,
            &format!(
                "/api/projects/{}/swarm/batches/{rej_id}/reject",
                seeded.project_id
            ),
            Some(json!({ "planSha": rej_sha })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{rejected}");
    let rejected_frame = next_swarm_batch_frame(&mut ws, "rejected", &rej_id).await;
    assert_eq!(rejected_frame["planSha"], rej_sha);
    assert_eq!(rejected_frame["state"], "rejected");

    let (st, only_rejected) = fx
        .api(
            Method::GET,
            &format!(
                "/api/projects/{}/swarm/batches?state=rejected",
                seeded.project_id
            ),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{only_rejected}");
    let rej_list = only_rejected["batches"].as_array().unwrap();
    assert_eq!(rej_list.len(), 1, "{only_rejected}");
    assert_eq!(rej_list[0]["batchId"], rej_id);
    assert_eq!(rej_list[0]["state"], "rejected");
}

fn plan_error_code(resp: &Value) -> Option<String> {
    (resp["result"]["isError"] == true).then(|| {
        resp["result"]["structuredContent"]["error"]["code"]
            .as_str()
            .unwrap_or_default()
            .to_string()
    })
}

#[tokio::test]
async fn c21_c53_r2_hardening_trim_unknown_scope_limit_e2e() {
    let fx = Fx::start("r2-hardening").await;
    let seeded = fx.seed().await;

    let mut ws_req = format!("ws://127.0.0.1:{}/ws", fx.port)
        .into_client_request()
        .expect("ws req");
    ws_req.headers_mut().insert(
        "authorization",
        format!("Bearer {TEST_TOKEN}").parse().expect("auth header"),
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(ws_req)
        .await
        .expect("ws connect");

    let rej_plan = ok_plan_data(
        &fx.run_plan_slices(
            &seeded,
            json!([
                slice_spec("ra", "src/a.rs", "claude", "claude-sonnet-4-5", "Rej a"),
                slice_spec("rb", "src/b.rs", "codex", "gpt-5-codex", "Rej b"),
            ]),
        )
        .await,
    );
    let rej_id = rej_plan["plan_id"].as_str().unwrap().to_string();
    let rej_sha = rej_plan["plan_sha"].as_str().unwrap().to_string();
    let _ = next_swarm_batch_frame(&mut ws, "proposed", &rej_id).await;
    let (st, rej_resp) = fx
        .api(
            Method::POST,
            &format!(
                "/api/projects/{}/swarm/batches/{rej_id}/reject",
                seeded.project_id
            ),
            Some(json!({ "planSha": rej_sha })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{rej_resp}");
    let _ = next_swarm_batch_frame(&mut ws, "rejected", &rej_id).await;

    let initial = ok_plan_data(
        &fx.run_plan_slices(
            &seeded,
            json!([
                slice_spec("a", "src/a.rs", "claude", "claude-sonnet-4-5", "Init a"),
                slice_spec("b", "src/b.rs", "codex", "gpt-5-codex", "Init b"),
            ]),
        )
        .await,
    );
    let plan_id = initial["plan_id"].as_str().unwrap().to_string();
    let sha_v1 = initial["plan_sha"].as_str().unwrap().to_string();
    let _ = next_swarm_batch_frame(&mut ws, "proposed", &plan_id).await;

    let prop_2 = ok_plan_data(
        &fx.run_plan_slices(
            &seeded,
            json!([
                slice_spec("p2a", "src/c.rs", "claude", "claude-sonnet-4-5", "Prop 2 a"),
                slice_spec("p2b", "src/d.rs", "codex", "gpt-5-codex", "Prop 2 b"),
            ]),
        )
        .await,
    );
    let prop_2_id = prop_2["plan_id"].as_str().unwrap().to_string();
    let _ = next_swarm_batch_frame(&mut ws, "proposed", &prop_2_id).await;

    let (st, filtered_rejected) = fx
        .api(
            Method::GET,
            &format!(
                "/api/projects/{}/swarm/batches?state=rejected&limit=1",
                seeded.project_id
            ),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{filtered_rejected}");
    let rejected_items = filtered_rejected["batches"].as_array().unwrap();
    assert_eq!(rejected_items.len(), 1, "{filtered_rejected}");
    assert_eq!(rejected_items[0]["batchId"], rej_id);

    let (st, limited_default_proposed) = fx
        .api(
            Method::GET,
            &format!("/api/projects/{}/swarm/batches?limit=1", seeded.project_id),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{limited_default_proposed}");
    assert_eq!(
        limited_default_proposed["batches"]
            .as_array()
            .unwrap()
            .len(),
        1,
        "{limited_default_proposed}"
    );

    let (st, limited_explicit_proposed) = fx
        .api(
            Method::GET,
            &format!(
                "/api/projects/{}/swarm/batches?state=proposed&limit=1",
                seeded.project_id
            ),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{limited_explicit_proposed}");
    assert_eq!(
        limited_explicit_proposed["batches"]
            .as_array()
            .unwrap()
            .len(),
        1,
        "{limited_explicit_proposed}"
    );

    let revise_path = format!(
        "/api/projects/{}/swarm/batches/{plan_id}",
        seeded.project_id
    );

    let (st, flag_inject) = fx
        .api(
            Method::PATCH,
            &revise_path,
            Some(json!({
                "planSha": sha_v1,
                "slices": [
                    slice_spec("a", "src/a.rs", "claude", "claude-sonnet-4-5", "  --exec-arg=injected"),
                    slice_spec("b", "src/b.rs", "codex", "gpt-5-codex", "Valid b"),
                ]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{flag_inject}");
    assert_eq!(flag_inject["error"]["code"], "invalid_request");

    let (st, unknown_slice_key) = fx
        .api(
            Method::PATCH,
            &revise_path,
            Some(json!({
                "planSha": sha_v1,
                "slices": [
                    {
                        "ref": "a",
                        "task": "Task a",
                        "ownedPaths": ["src/a.rs"],
                        "acceptanceCommand": "cargo test",
                        "provider": "claude",
                        "model": "claude-sonnet-4-5",
                        "unexpectedKey": true
                    },
                    slice_spec("b", "src/b.rs", "codex", "gpt-5-codex", "Task b"),
                ]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{unknown_slice_key}");
    assert_eq!(unknown_slice_key["error"]["code"], "invalid_request");

    let (st, trimmed_patch) = fx
        .api(
            Method::PATCH,
            &revise_path,
            Some(json!({
                "planSha": sha_v1,
                "slices": [
                    {
                        "ref": "  a  ",
                        "task": "  Trimmed task a  ",
                        "ownedPaths": ["  src/a.rs  "],
                        "acceptanceCommand": "  cargo test -p a  ",
                        "provider": " claude ",
                        "model": "  claude-sonnet-4-5  ",
                        "effort": "  high  "
                    },
                    slice_spec("  b  ", "src/b.rs", "codex", "gpt-5-codex", "  Trimmed task b  "),
                ]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{trimmed_patch}");
    let sha_v2 = trimmed_patch["planSha"].as_str().unwrap().to_string();
    assert_eq!(trimmed_patch["slices"][0]["ref"], "a");
    assert_eq!(trimmed_patch["slices"][0]["task"], "Trimmed task a");
    assert_eq!(
        trimmed_patch["slices"][0]["ownedPaths"],
        json!(["src/a.rs"])
    );
    assert_eq!(
        trimmed_patch["slices"][0]["acceptanceCommand"],
        "cargo test -p a"
    );
    assert_eq!(trimmed_patch["slices"][0]["model"], "claude-sonnet-4-5");
    assert_eq!(trimmed_patch["slices"][0]["effort"], "high");
    assert_eq!(trimmed_patch["slices"][1]["ref"], "b");
    assert_eq!(trimmed_patch["slices"][1]["task"], "Trimmed task b");
    let _ = next_swarm_batch_frame(&mut ws, "revised", &plan_id).await;

    let (st, cross_project_patch) = fx
        .api(
            Method::PATCH,
            &format!(
                "/api/projects/{}/swarm/batches/{plan_id}",
                seeded.other_project_id
            ),
            Some(json!({
                "planSha": sha_v2,
                "slices": [
                    slice_spec("a", "src/a.rs", "claude", "claude-sonnet-4-5", "Cross a"),
                    slice_spec("b", "src/b.rs", "codex", "gpt-5-codex", "Cross b"),
                ]
            })),
        )
        .await;
    assert_eq!(st, StatusCode::NOT_FOUND, "{cross_project_patch}");
    assert_eq!(cross_project_patch["error"]["code"], "plan_not_found");

    let other_plan_id = "cross-proj-plan-1";
    let other_body = json!({
        "baseOid": seeded.head,
        "slices": [
            slice_spec("a", "src/a.rs", "claude", "claude-sonnet-4-5", "Other a"),
            slice_spec("b", "src/b.rs", "codex", "gpt-5-codex", "Other b"),
        ]
    })
    .to_string();
    fx.db()
        .create_pm_plan(
            &seeded.other_project_id,
            other_plan_id,
            "other-sha-1",
            &other_body,
        )
        .expect("seed other plan");

    let mcp_no_plan_id = fx
        .run_plan_slices_args(
            &seeded,
            json!({
                "baseOid": seeded.head,
                "expectedPlanSha": sha_v2,
                "slices": [
                    slice_spec("a", "src/a.rs", "claude", "claude-sonnet-4-5", "Missing planId"),
                    slice_spec("b", "src/b.rs", "codex", "gpt-5-codex", "Missing planId b"),
                ]
            }),
        )
        .await;
    assert_eq!(
        plan_error_code(&mcp_no_plan_id).as_deref(),
        Some("invalid_params"),
        "{mcp_no_plan_id}"
    );

    let mcp_cross_project = fx
        .run_plan_slices_args(
            &seeded,
            json!({
                "baseOid": seeded.head,
                "planId": other_plan_id,
                "expectedPlanSha": "other-sha-1",
                "slices": [
                    slice_spec("a", "src/a.rs", "claude", "claude-sonnet-4-5", "Hijack a"),
                    slice_spec("b", "src/b.rs", "codex", "gpt-5-codex", "Hijack b"),
                ]
            }),
        )
        .await;
    assert_eq!(
        plan_error_code(&mcp_cross_project).as_deref(),
        Some("plan_not_found"),
        "{mcp_cross_project}"
    );
    assert_eq!(
        fx.db()
            .get_pm_plan(other_plan_id)
            .unwrap()
            .unwrap()
            .plan_sha,
        "other-sha-1"
    );

    let mcp_empty_accepted_stale_sha = fx
        .run_plan_slices_args(
            &seeded,
            json!({
                "baseOid": seeded.head,
                "planId": plan_id,
                "expectedPlanSha": sha_v1,
                "slices": [
                    slice_spec("a", "Cargo.lock", "claude", "claude-sonnet-4-5", "Frozen a"),
                    slice_spec("b", "Cargo.lock", "codex", "gpt-5-codex", "Frozen b"),
                ]
            }),
        )
        .await;
    assert_eq!(
        plan_error_code(&mcp_empty_accepted_stale_sha).as_deref(),
        Some("plan_sha_mismatch"),
        "{mcp_empty_accepted_stale_sha}"
    );

    let mcp_empty_accepted_valid_sha = fx
        .run_plan_slices_args(
            &seeded,
            json!({
                "baseOid": seeded.head,
                "planId": plan_id,
                "expectedPlanSha": sha_v2,
                "slices": [
                    slice_spec("a", "Cargo.lock", "claude", "claude-sonnet-4-5", "Frozen a"),
                    slice_spec("b", "Cargo.lock", "codex", "gpt-5-codex", "Frozen b"),
                ]
            }),
        )
        .await;
    assert_eq!(
        plan_error_code(&mcp_empty_accepted_valid_sha).as_deref(),
        Some("batch_not_proposed"),
        "{mcp_empty_accepted_valid_sha}"
    );

    fs::write(fx.sub("fail-start-2"), "1").unwrap();
    let (st, approved_unknown) = fx
        .api(
            Method::POST,
            &format!(
                "/api/projects/{}/swarm/batches/{plan_id}/approve",
                seeded.project_id
            ),
            Some(json!({ "planSha": sha_v2 })),
        )
        .await;
    fs::remove_file(fx.sub("fail-start-2")).unwrap();
    assert_eq!(st, StatusCode::OK, "{approved_unknown}");
    let _ = next_swarm_batch_frame(&mut ws, "approved", &plan_id).await;
    let stored = fx
        .db()
        .list_pm_plan_slices(&seeded.project_id, &plan_id)
        .unwrap();
    assert_eq!(stored.len(), 2);
    assert_eq!(stored[1].state.as_str(), "unknown");
    assert!(stored[1].af_run_id.is_none());

    let wt_a = fx.add_worktree(&seeded.repo_dir, "wt-r2-a", &seeded.head);
    let wt_b = fx.add_worktree(&seeded.repo_dir, "wt-r2-b-drift", &seeded.head);
    fs::write(wt_a.join("src/a.rs"), "pub fn f_a() { let _ = 1; }\n").unwrap();
    fs::write(wt_b.join("src/b.rs"), "pub fn f_b() { let _ = 2; }\n").unwrap();
    fs::write(wt_b.join("src/d.rs"), "pub fn f_d() { let _ = 999; }\n").unwrap();
    fx.write_board(json!({
        "schema": "af-board/1",
        "projects": [{
            "id": seeded.project_id,
            "path": seeded.repo_dir.display().to_string(),
            "cards": [
                {"key": format!("card:{}", stored[0].slice_id), "origin": format!("card:{}", stored[0].slice_id), "card_state": "DONE", "run": stored[0].af_run_id, "provider": "claude"},
                {"key": format!("card:{}", stored[1].slice_id), "origin": format!("card:{}", stored[1].slice_id), "card_state": "DONE", "run": "af-run-recovered-b", "provider": "codex"},
            ],
            "runs": [
                {"run": stored[0].af_run_id, "origin": format!("card:{}", stored[0].slice_id), "desired": "done", "card_state": "DONE", "provider": "claude", "worktree": wt_a.display().to_string()},
                {"run": "af-run-recovered-b", "origin": format!("card:{}", stored[1].slice_id), "desired": "done", "card_state": "DONE", "provider": "codex", "worktree": wt_b.display().to_string()},
            ],
            "requests": []
        }],
        "global": {}
    }));

    let (st, listed_before_inspect) = fx
        .api(
            Method::GET,
            &format!(
                "/api/projects/{}/swarm/batches?state=all",
                seeded.project_id
            ),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{listed_before_inspect}");
    let listed_batch = listed_before_inspect["batches"]
        .as_array()
        .unwrap()
        .iter()
        .find(|b| b["batchId"] == plan_id)
        .expect("listed batch");
    assert_eq!(listed_batch["state"], "conflict", "{listed_batch}");
    assert_eq!(
        listed_batch["slices"][1]["scopeMatchesApproved"], false,
        "{listed_batch}"
    );
    assert!(
        !listed_batch["scope"]["scopeDrift"]
            .as_array()
            .unwrap()
            .is_empty(),
        "{listed_batch}"
    );

    let (st, inspected) = fx
        .api(
            Method::GET,
            &format!(
                "/api/projects/{}/swarm/batches/{plan_id}",
                seeded.project_id
            ),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{inspected}");
    assert_eq!(listed_batch["state"], inspected["state"]);
    assert_eq!(
        listed_batch["slices"][1]["scopeMatchesApproved"],
        inspected["slices"][1]["scopeMatchesApproved"]
    );
}

#[tokio::test]
async fn c21_c53_partial_retry_ws_frame_matches_authoritative_state_e2e() {
    let fx = Fx::start("r2-partial-retry-ws").await;
    let seeded = fx.seed().await;

    let mut ws_req = format!("ws://127.0.0.1:{}/ws", fx.port)
        .into_client_request()
        .expect("ws req");
    ws_req.headers_mut().insert(
        "authorization",
        format!("Bearer {TEST_TOKEN}").parse().expect("auth header"),
    );
    let (mut ws, _) = tokio_tungstenite::connect_async(ws_req)
        .await
        .expect("ws connect");

    let partial_plan = ok_plan_data(
        &fx.run_plan_slices(
            &seeded,
            json!([
                slice_spec("pa", "src/a.rs", "claude", "claude-sonnet-4-5", "Partial a"),
                slice_spec("pb", "src/b.rs", "codex", "gpt-5-codex", "Partial b"),
                slice_spec("pc", "src/c.rs", "claude", "claude-sonnet-4-5", "Partial c"),
            ]),
        )
        .await,
    );
    let partial_id = partial_plan["plan_id"].as_str().unwrap().to_string();
    let partial_sha = partial_plan["plan_sha"].as_str().unwrap().to_string();
    let _ = next_swarm_batch_frame(&mut ws, "proposed", &partial_id).await;
    let (st, approved_partial) = fx
        .api(
            Method::POST,
            &format!(
                "/api/projects/{}/swarm/batches/{partial_id}/approve",
                seeded.project_id
            ),
            Some(json!({ "planSha": partial_sha })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{approved_partial}");
    let _ = next_swarm_batch_frame(&mut ws, "approved", &partial_id).await;

    let partial_stored = fx
        .db()
        .list_pm_plan_slices(&seeded.project_id, &partial_id)
        .unwrap();
    assert_eq!(partial_stored.len(), 3);
    let wt_pa = fx.add_worktree(&seeded.repo_dir, "wt-r2-pa", &seeded.head);
    let wt_pb = fx.add_worktree(&seeded.repo_dir, "wt-r2-pb", &seeded.head);
    let wt_pc = fx.add_worktree(&seeded.repo_dir, "wt-r2-pc", &seeded.head);
    fx.write_board(json!({
        "schema": "af-board/1",
        "projects": [{
            "id": seeded.project_id,
            "path": seeded.repo_dir.display().to_string(),
            "cards": [
                {"key": format!("card:{}", partial_stored[0].slice_id), "origin": format!("card:{}", partial_stored[0].slice_id), "card_state": "DONE", "run": partial_stored[0].af_run_id, "provider": "claude"},
                {"key": format!("card:{}", partial_stored[1].slice_id), "origin": format!("card:{}", partial_stored[1].slice_id), "card_state": "FAILED", "run": partial_stored[1].af_run_id, "provider": "codex"},
                {"key": format!("card:{}", partial_stored[2].slice_id), "origin": format!("card:{}", partial_stored[2].slice_id), "card_state": "FAILED", "run": partial_stored[2].af_run_id, "provider": "claude"},
            ],
            "runs": [
                {"run": partial_stored[0].af_run_id, "origin": format!("card:{}", partial_stored[0].slice_id), "desired": "done", "card_state": "DONE", "provider": "claude", "worktree": wt_pa.display().to_string()},
                {"run": partial_stored[1].af_run_id, "origin": format!("card:{}", partial_stored[1].slice_id), "desired": "live", "card_state": "FAILED", "provider": "codex", "worktree": wt_pb.display().to_string()},
                {"run": partial_stored[2].af_run_id, "origin": format!("card:{}", partial_stored[2].slice_id), "desired": "live", "card_state": "FAILED", "provider": "claude", "worktree": wt_pc.display().to_string()},
            ],
            "requests": []
        }],
        "global": {}
    }));

    let (st, partial_retry_resp) = fx
        .api(
            Method::POST,
            &format!(
                "/api/projects/{}/swarm/batches/{partial_id}/retry",
                seeded.project_id
            ),
            Some(json!({ "planSha": partial_sha, "sliceRefs": ["pb"] })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{partial_retry_resp}");
    let retried_pb = &partial_retry_resp["retried"][0];
    let retried_pb_slice_id = retried_pb["sliceId"].as_str().unwrap();
    let retried_pb_run_id = retried_pb["afRunId"].as_str().unwrap();
    let partial_retried_frame = next_swarm_batch_frame(&mut ws, "retried", &partial_id).await;
    assert_eq!(partial_retried_frame["planSha"], partial_sha);
    assert_eq!(
        partial_retried_frame["state"], "partial_failure",
        "{partial_retried_frame}"
    );

    let wt_pb_retry = fx.add_worktree(&seeded.repo_dir, "wt-r2-pb-retry", &seeded.head);
    fx.write_board(json!({
        "schema": "af-board/1",
        "projects": [{
            "id": seeded.project_id,
            "path": seeded.repo_dir.display().to_string(),
            "cards": [
                {"key": format!("card:{}", partial_stored[0].slice_id), "origin": format!("card:{}", partial_stored[0].slice_id), "card_state": "DONE", "run": partial_stored[0].af_run_id, "provider": "claude"},
                {"key": format!("card:{retried_pb_slice_id}"), "origin": format!("card:{retried_pb_slice_id}"), "card_state": "WORKING", "run": retried_pb_run_id, "provider": "codex"},
                {"key": format!("card:{}", partial_stored[2].slice_id), "origin": format!("card:{}", partial_stored[2].slice_id), "card_state": "FAILED", "run": partial_stored[2].af_run_id, "provider": "claude"},
            ],
            "runs": [
                {"run": partial_stored[0].af_run_id, "origin": format!("card:{}", partial_stored[0].slice_id), "desired": "done", "card_state": "DONE", "provider": "claude", "worktree": wt_pa.display().to_string()},
                {"run": retried_pb_run_id, "origin": format!("card:{retried_pb_slice_id}"), "desired": "live", "card_state": "WORKING", "provider": "codex", "worktree": wt_pb_retry.display().to_string()},
                {"run": partial_stored[2].af_run_id, "origin": format!("card:{}", partial_stored[2].slice_id), "desired": "live", "card_state": "FAILED", "provider": "claude", "worktree": wt_pc.display().to_string()},
            ],
            "requests": []
        }],
        "global": {}
    }));

    let (st, partial_detail_after) = fx
        .api(
            Method::GET,
            &format!(
                "/api/projects/{}/swarm/batches/{partial_id}",
                seeded.project_id
            ),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{partial_detail_after}");
    assert_eq!(partial_detail_after["state"], "partial_failure");
}

#[tokio::test]
async fn c53_boot_hold_blocks_approve_retry_revise_allows_reject() {
    let mut fx = Fx::start("boot-hold").await;
    let seeded = fx.seed().await;
    let proposed = ok_plan_data(
        &fx.run_plan_slices(
            &seeded,
            json!([
                slice_spec(
                    "a",
                    "src/a.rs",
                    "claude",
                    "claude-sonnet-4-5",
                    "Boot hold a"
                ),
                slice_spec("b", "src/b.rs", "codex", "gpt-5-codex", "Boot hold b"),
            ]),
        )
        .await,
    );
    let plan_id = proposed["plan_id"].as_str().unwrap();
    let plan_sha = proposed["plan_sha"].as_str().unwrap();
    let batch_path = format!(
        "/api/projects/{}/swarm/batches/{plan_id}",
        seeded.project_id
    );

    let mode_file = fx.root.join("host-mode");
    fs::write(&mode_file, "boot-hold\n").expect("write host mode file");
    let mode_file_arg = mode_file.to_str().unwrap().to_string();
    fx.restart_with_args(&[
        "--headless-host",
        "--host-mode",
        "boot-hold",
        "--host-mode-file",
        &mode_file_arg,
    ])
    .await;

    let (st, detail) = fx.api(Method::GET, &batch_path, None).await;
    assert_eq!(st, StatusCode::OK, "{detail}");

    let (st, approve_err) = fx
        .api(
            Method::POST,
            &format!("{batch_path}/approve"),
            Some(json!({ "planSha": plan_sha })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{approve_err}");
    assert_eq!(
        approve_err["error"]["code"], "host_boot_hold",
        "{approve_err}"
    );

    let (st, retry_err) = fx
        .api(
            Method::POST,
            &format!("{batch_path}/retry"),
            Some(json!({ "planSha": plan_sha })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{retry_err}");
    assert_eq!(retry_err["error"]["code"], "host_boot_hold", "{retry_err}");

    let (st, revise_err) = fx
        .api(
            Method::PATCH,
            &batch_path,
            Some(json!({
                "planSha": plan_sha,
                "slices": [
                    slice_spec("a", "src/a.rs", "claude", "claude-sonnet-4-5", "Revised a"),
                    slice_spec("b", "src/b.rs", "codex", "gpt-5-codex", "Revised b"),
                ],
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{revise_err}");
    assert_eq!(
        revise_err["error"]["code"], "host_boot_hold",
        "{revise_err}"
    );

    assert!(fx.af_start_lines().is_empty());

    let (st, rejected) = fx
        .api(
            Method::POST,
            &format!("{batch_path}/reject"),
            Some(json!({ "planSha": plan_sha })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{rejected}");
    assert!(
        rejected["slices"]
            .as_array()
            .unwrap()
            .iter()
            .all(|s| s["state"] == "withdrawn" && s["startAttempted"] == false),
        "{rejected}"
    );
    let plan = fx.db().get_pm_plan(plan_id).unwrap().unwrap();
    assert!(plan.consumed_at.is_some());
    assert!(plan.approved_at.is_none());
    assert!(fx.af_start_lines().is_empty());
}

#[tokio::test]
async fn a_standard_phone_decides_plans_only_in_the_projects_it_may_use() {
    let fx = Fx::start("phone-plan").await;
    let seeded = fx.seed().await;
    let batches = format!("/api/projects/{}/swarm/batches", seeded.project_id);
    let slices = |note: &str| {
        json!([
            slice_spec("a", "src/a.rs", "claude", "claude-sonnet-4-5", note),
            slice_spec("b", "src/b.rs", "codex", "gpt-5-codex", note),
        ])
    };
    let anywhere = fx.phone("mobile:standard", &[]).await;
    let here = fx.phone("mobile:standard", &[&seeded.project_id]).await;
    let elsewhere = fx
        .phone("mobile:standard", &[&seeded.other_project_id])
        .await;
    let viewer = fx.phone("mobile:readonly", &[&seeded.project_id]).await;

    let dropped = ok_plan_data(&fx.run_plan_slices(&seeded, slices("Drop me")).await);
    let dropped_id = dropped["plan_id"].as_str().unwrap();
    let (st, rejected) = fx
        .api_with_token(
            Method::POST,
            &format!("{batches}/{dropped_id}/reject"),
            Some(json!({ "planSha": dropped["plan_sha"] })),
            &anywhere,
        )
        .await
        .unwrap();
    assert_eq!(st, StatusCode::OK, "{rejected}");

    let plan = ok_plan_data(&fx.run_plan_slices(&seeded, slices("First wording")).await);
    let plan_id = plan["plan_id"].as_str().unwrap();
    let first_sha = plan["plan_sha"].as_str().unwrap();
    let batch = format!("{batches}/{plan_id}");
    let revision = json!({ "planSha": first_sha, "slices": slices("Edited on the phone") });
    for (token, status, code) in [
        (&elsewhere, StatusCode::NOT_FOUND, "project_not_found"),
        (&viewer, StatusCode::FORBIDDEN, "forbidden"),
    ] {
        for (method, path, body) in [
            (Method::PATCH, batch.clone(), revision.clone()),
            (
                Method::POST,
                format!("{batch}/approve"),
                json!({ "planSha": first_sha }),
            ),
            (
                Method::POST,
                format!("{batch}/reject"),
                json!({ "planSha": first_sha }),
            ),
            (
                Method::POST,
                format!("{batch}/retry"),
                json!({ "planSha": first_sha }),
            ),
        ] {
            let (st, refused) = fx
                .api_with_token(method.clone(), &path, Some(body), token)
                .await
                .unwrap();
            assert_eq!(st, status, "{method} {path}: {refused}");
            assert_eq!(refused["error"]["code"], code, "{method} {path}: {refused}");
        }
    }
    let untouched = fx.db().get_pm_plan(plan_id).unwrap().unwrap();
    assert_eq!(untouched.plan_sha, first_sha);
    assert!(untouched.approved_at.is_none());
    assert!(untouched.consumed_at.is_none());
    assert!(fx.af_start_lines().is_empty());

    let (st, revised) = fx
        .api_with_token(Method::PATCH, &batch, Some(revision), &here)
        .await
        .unwrap();
    assert_eq!(st, StatusCode::OK, "{revised}");
    let sha = revised["planSha"].as_str().unwrap();
    assert_ne!(sha, first_sha);
    let approve = format!("{batch}/approve");
    let (st, stale) = fx
        .api_with_token(
            Method::POST,
            &approve,
            Some(json!({ "planSha": first_sha })),
            &here,
        )
        .await
        .unwrap();
    assert_eq!(st, StatusCode::CONFLICT, "{stale}");
    assert_eq!(stale["error"]["code"], "plan_sha_mismatch");
    assert!(fx.af_start_lines().is_empty());
    let (st, approved) = fx
        .api_with_token(
            Method::POST,
            &approve,
            Some(json!({ "planSha": sha })),
            &here,
        )
        .await
        .unwrap();
    assert_eq!(st, StatusCode::OK, "{approved}");
    assert_eq!(fx.af_start_lines().len(), 2);
    let (st, second) = fx
        .api_with_token(
            Method::POST,
            &approve,
            Some(json!({ "planSha": sha })),
            &anywhere,
        )
        .await
        .unwrap();
    assert_eq!(st, StatusCode::CONFLICT, "{second}");
    assert_eq!(second["error"]["code"], "plan_already_consumed");
    assert_eq!(fx.af_start_lines().len(), 2);

    let stored = fx
        .db()
        .list_pm_plan_slices(&seeded.project_id, plan_id)
        .unwrap();
    let states = ["DONE", "FAILED"];
    let rows = |shape: &dyn Fn(usize) -> Value| (0..2).map(shape).collect::<Vec<_>>();
    let worktrees = [
        fx.add_worktree(&seeded.repo_dir, "wt-phone-a", &seeded.head),
        fx.add_worktree(&seeded.repo_dir, "wt-phone-b", &seeded.head),
    ];
    fx.write_board(json!({
        "schema": "af-board/1",
        "projects": [{
            "id": seeded.project_id,
            "path": seeded.repo_dir.display().to_string(),
            "cards": rows(&|i| {
                let origin = format!("card:{}", stored[i].slice_id);
                json!({"key": origin, "origin": origin, "card_state": states[i], "run": stored[i].af_run_id})
            }),
            "runs": rows(&|i| {
                let origin = format!("card:{}", stored[i].slice_id);
                let desired = if states[i] == "DONE" { "done" } else { "live" };
                json!({"run": stored[i].af_run_id, "origin": origin, "desired": desired, "card_state": states[i], "worktree": worktrees[i].display().to_string()})
            }),
            "requests": []
        }],
        "global": {}
    }));
    let (st, retried) = fx
        .api_with_token(
            Method::POST,
            &format!("{batch}/retry"),
            Some(json!({ "planSha": sha, "sliceRefs": ["b"] })),
            &here,
        )
        .await
        .unwrap();
    assert_eq!(st, StatusCode::OK, "{retried}");
    assert_eq!(retried["retried"].as_array().unwrap().len(), 1, "{retried}");
    assert_eq!(fx.af_start_lines().len(), 3);
}

#[tokio::test]
async fn a_phone_gets_the_owners_answer_for_every_provider_in_a_plan() {
    let fx = Fx::start("plan-providers").await;
    let seeded = fx.seed().await;
    let phone = fx.phone("mobile:standard", &[&seeded.project_id]).await;
    let slices = |provider: &str| {
        json!([
            slice_spec("a", "src/a.rs", provider, "sample-model", "First"),
            slice_spec("b", "src/b.rs", provider, "sample-model", "Second"),
        ])
    };
    let providers: Vec<(&str, &str, bool, bool)> = SupportedProvider::ALL
        .iter()
        .map(|provider| {
            let descriptor = provider.descriptor();
            (
                provider.id(),
                descriptor.display_name,
                descriptor.capabilities.af_coding_delegation,
                true,
            )
        })
        .chain([("first-seen-model", "first-seen-model", false, false)])
        .collect();
    assert!(providers.iter().any(|(_, _, delegates, _)| *delegates));
    let first = json!([
        slice_spec("a", "src/a.rs", "claude", "claude-sonnet-4-5", "First"),
        slice_spec("b", "src/b.rs", "codex", "gpt-5-codex", "Second"),
    ]);
    let plan = ok_plan_data(&fx.run_plan_slices(&seeded, first).await);
    let plan_id = plan["plan_id"].as_str().unwrap();
    let path = format!(
        "/api/projects/{}/swarm/batches/{plan_id}",
        seeded.project_id
    );
    let mut sha = plan["plan_sha"].clone();
    for (provider, display_name, delegates, registered) in &providers {
        for token in [TEST_TOKEN, phone.as_str()] {
            let body = json!({ "planSha": sha, "slices": slices(provider) });
            let (st, reply) = fx
                .api_with_token(Method::PATCH, &path, Some(body), token)
                .await
                .unwrap();
            if *delegates {
                assert_eq!(st, StatusCode::OK, "{provider}: {reply}");
                assert_eq!(reply["slices"][0]["provider"], *provider, "{reply}");
                sha = reply["planSha"].clone();
            } else if *registered {
                assert_eq!(st, StatusCode::BAD_REQUEST, "{provider}: {reply}");
                assert_eq!(
                    reply["error"]["code"], "unsupported_af_coding_provider",
                    "{provider}"
                );
                assert_eq!(reply["error"]["missing"], "attached", "{provider}");
                assert!(
                    reply["error"]["message"]
                        .as_str()
                        .is_some_and(|msg| msg.contains(display_name)),
                    "{provider}: {reply}"
                );
            } else {
                assert_eq!(st, StatusCode::BAD_REQUEST, "{provider}: {reply}");
                assert_eq!(reply["error"]["code"], "unknown_provider", "{provider}");
                assert!(
                    reply["error"]["message"]
                        .as_str()
                        .is_some_and(|msg| msg.contains(provider)),
                    "{provider}: {reply}"
                );
            }
            let stored = fx.db().get_pm_plan(plan_id).unwrap().unwrap();
            assert_eq!(json!(stored.plan_sha), sha, "{provider}");
        }
    }
    let first_coding = SupportedProvider::ALL
        .iter()
        .find(|p| p.descriptor().capabilities.af_coding_delegation)
        .expect("coding provider");
    let (st, patched) = fx
        .api(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": { "disabled": [first_coding.id()] } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{patched}");
    for token in [TEST_TOKEN, phone.as_str()] {
        let body = json!({ "planSha": sha, "slices": slices(first_coding.id()) });
        let (st, reply) = fx
            .api_with_token(Method::PATCH, &path, Some(body), token)
            .await
            .unwrap();
        assert_eq!(st, StatusCode::CONFLICT, "{reply}");
        assert_eq!(reply["error"]["code"], "provider_disabled", "{reply}");
        assert!(
            reply["error"]["message"]
                .as_str()
                .is_some_and(|msg| msg.contains(first_coding.descriptor().display_name)),
            "{reply}"
        );
        let stored = fx.db().get_pm_plan(plan_id).unwrap().unwrap();
        assert_eq!(json!(stored.plan_sha), sha);
    }
    let (st, restored) = fx
        .api(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": { "disabled": [] } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{restored}");
    let (st, rejected) = fx
        .api_with_token(
            Method::POST,
            &format!("{path}/reject"),
            Some(json!({ "planSha": sha })),
            &phone,
        )
        .await
        .unwrap();
    assert_eq!(st, StatusCode::OK, "{rejected}");
    assert!(fx.af_start_lines().is_empty());
}

#[tokio::test]
async fn a_revision_keeps_the_effort_the_caller_did_not_send() {
    let fx = Fx::start("revise-effort").await;
    let seeded = fx.seed().await;
    let phone = fx.phone("mobile:standard", &[&seeded.project_id]).await;
    let slice_with_task = |task: &str, slice_ref: &str, model: &str, effort: Option<Value>| {
        let path = format!("src/{slice_ref}.rs");
        let mut slice = slice_spec(slice_ref, &path, "claude", model, task);
        if let Some(effort) = effort {
            slice["effort"] = effort;
        }
        slice
    };
    let slice = |slice_ref: &str, model: &str, effort: Option<Value>| {
        slice_with_task("Edited", slice_ref, model, effort)
    };
    let model = "claude-sonnet-4-5";
    let mut on_another_provider = slice("a", model, None);
    on_another_provider["provider"] = json!("codex");
    let plan = ok_plan_data(
        &fx.run_plan_slices(
            &seeded,
            json!([
                slice_with_task("Original", "a", model, Some(json!("high"))),
                slice_with_task("Original", "b", model, Some(json!("low"))),
            ]),
        )
        .await,
    );
    let path = format!(
        "/api/projects/{}/swarm/batches/{}",
        seeded.project_id,
        plan["plan_id"].as_str().unwrap()
    );
    let mut sha = plan["plan_sha"].clone();
    for (a, b, expected) in [
        (
            slice("a", model, None),
            slice("b", model, None),
            json!(["high", "low"]),
        ),
        (
            slice("a", model, None),
            slice("b", model, Some(json!("medium"))),
            json!(["high", "medium"]),
        ),
        (
            slice("a", model, Some(Value::Null)),
            slice("b", "claude-opus-4-8", None),
            json!([null, null]),
        ),
        (
            slice("a", model, Some(json!("high"))),
            slice("b", model, Some(json!("low"))),
            json!(["high", "low"]),
        ),
        (
            on_another_provider,
            slice("c", model, None),
            json!([null, null]),
        ),
    ] {
        let (st, revised) = fx
            .api_with_token(
                Method::PATCH,
                &path,
                Some(json!({ "planSha": sha, "slices": [a, b] })),
                &phone,
            )
            .await
            .unwrap();
        assert_eq!(st, StatusCode::OK, "{revised}");
        let efforts: Vec<Value> = revised["slices"]
            .as_array()
            .unwrap()
            .iter()
            .map(|slice| slice["effort"].clone())
            .collect();
        assert_eq!(json!(efforts), expected, "{revised}");
        sha = revised["planSha"].clone();
    }
    assert!(fx.af_start_lines().is_empty());
}

async fn approved_slice_starts(tag: &str, caps: Option<Value>) -> Vec<String> {
    let fx = Fx::start(tag).await;
    let seeded = fx.seed().await;
    let (st, patched) = fx
        .api(
            Method::PATCH,
            &format!("/api/projects/{}", seeded.project_id),
            Some(json!({ "autonomy": "full" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{patched}");
    let plan = ok_plan_data(
        &fx.run_plan_slices(
            &seeded,
            json!([
                slice_spec("a", "src/a.rs", "claude", "claude-sonnet-4-5", "Edit a"),
                slice_spec("b", "src/b.rs", "codex", "gpt-5-codex", "Edit b"),
            ]),
        )
        .await,
    );
    if let Some(caps) = caps {
        let (st, patched) = fx
            .api(
                Method::PATCH,
                "/api/settings",
                Some(json!({ "autonomy": caps })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{patched}");
    }
    let (st, approved) = fx
        .api(
            Method::POST,
            &format!(
                "/api/projects/{}/swarm/batches/{}/approve",
                seeded.project_id,
                plan["plan_id"].as_str().unwrap()
            ),
            Some(json!({ "planSha": plan["plan_sha"] })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{approved}");
    let mut starts = fx.af_start_lines();
    assert_eq!(starts.len(), 2, "{starts:?}");
    starts.sort_by_key(|line| line.contains("--provider codex"));
    starts
}

#[tokio::test]
async fn both_caps_narrow_the_workers_a_pm_starts() {
    const FULL: [&str; 2] = [
        " --exec-arg --dangerously-skip-permissions ",
        " --exec-arg --dangerously-bypass-approvals-and-sandbox ",
    ];
    const AUTO: [&str; 2] = [
        " --exec-arg --permission-mode --exec-arg auto ",
        " --exec-arg -c --exec-arg sandbox_mode=\"workspace-write\" --exec-arg -c --exec-arg approval_policy=\"never\" ",
    ];
    let (untouched, unattended_auto, unattended_supervised, owner_supervised) = tokio::join!(
        approved_slice_starts("cap-untouched", None),
        approved_slice_starts("cap-auto", Some(json!({ "unattendedCap": "auto" }))),
        approved_slice_starts("cap-sup", Some(json!({ "unattendedCap": "supervised" }))),
        approved_slice_starts("cap-owner", Some(json!({ "ownerCap": "supervised" }))),
    );
    for (starts, expected) in [
        (&untouched, Some(FULL)),
        (&unattended_auto, Some(AUTO)),
        (&unattended_supervised, None),
        (&owner_supervised, None),
    ] {
        for (index, line) in starts.iter().enumerate() {
            for permission in [FULL[index], AUTO[index]] {
                assert_eq!(
                    line.contains(permission),
                    expected.is_some_and(|expected| expected[index] == permission),
                    "{permission}: {line}"
                );
            }
        }
    }
}

#[tokio::test]
async fn c53_universal_coding_provider_plan_journey_and_refusals_e2e() {
    let fx = Fx::start("universal-providers").await;
    let seeded = fx.seed().await;

    let coding_providers: Vec<SupportedProvider> = SupportedProvider::ALL
        .into_iter()
        .filter(|provider| provider.descriptor().capabilities.af_coding_delegation)
        .collect();
    let non_coding_providers: Vec<SupportedProvider> = SupportedProvider::ALL
        .into_iter()
        .filter(|provider| !provider.descriptor().capabilities.af_coding_delegation)
        .collect();
    assert!(!coding_providers.is_empty());

    let allowlist: Vec<Value> = coding_providers
        .iter()
        .flat_map(|provider| {
            [
                json!({ "provider": provider.id(), "model": "sample-model", "account": "default" }),
                json!({ "provider": provider.id(), "model": "default", "account": "default" }),
            ]
        })
        .collect();
    let (st, allowed) = fx
        .api(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": { "allowlist": allowlist } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{allowed}");

    let unregistered = fx
        .run_plan_slices(
            &seeded,
            json!([
                slice_spec(
                    "u1",
                    "src/a.rs",
                    "synthetic-coder",
                    "sample-model",
                    "Unregistered worker"
                ),
                slice_spec("u2", "src/b.rs", "claude", "sample-model", "Control worker"),
            ]),
        )
        .await;
    assert_eq!(err_code(&unregistered).as_deref(), Some("unknown_provider"));
    assert!(
        unregistered["result"]["structuredContent"]["error"]["message"]
            .as_str()
            .is_some_and(|msg| msg.contains("synthetic-coder")),
        "{unregistered}"
    );
    assert!(fx.af_start_lines().is_empty());

    for provider in &non_coding_providers {
        let refused = fx
            .run_plan_slices(
                &seeded,
                json!([
                    slice_spec(
                        "nc1",
                        "src/a.rs",
                        provider.id(),
                        "sample-model",
                        "No delegation"
                    ),
                    slice_spec("nc2", "src/b.rs", "claude", "sample-model", "Control"),
                ]),
            )
            .await;
        assert_eq!(
            err_code(&refused).as_deref(),
            Some("unsupported_af_coding_provider"),
            "{}",
            provider.id()
        );
        assert!(
            refused["result"]["structuredContent"]["error"]["message"]
                .as_str()
                .is_some_and(|msg| msg.contains(provider.descriptor().display_name)),
            "{refused}"
        );
    }
    assert!(fx.af_start_lines().is_empty());

    for idx in 0..coding_providers.len() {
        for suffix in ["a", "b"] {
            let rel = format!("src/p{idx}_{suffix}.rs");
            fs::write(
                seeded.repo_dir.join(&rel),
                format!("pub fn f_p{idx}_{suffix}() {{}}\n"),
            )
            .unwrap();
        }
    }
    git(&seeded.repo_dir, &["add", "-A"]);
    git(&seeded.repo_dir, &["commit", "-q", "-m", "provider slices"]);
    let base_oid = git(&seeded.repo_dir, &["rev-parse", "HEAD"]);

    let mut total_starts = 0usize;
    let mut completed_cards = Vec::new();
    let mut completed_runs = Vec::new();

    for (idx, provider) in coding_providers.iter().enumerate() {
        let pid = provider.id();
        let ref_a = format!("p{idx}a");
        let ref_b = format!("p{idx}b");
        let path_a = format!("src/p{idx}_a.rs");
        let path_b = format!("src/p{idx}_b.rs");
        let plan = ok_plan_data(
            &fx.run_plan_slices_args(
                &seeded,
                json!({
                    "baseOid": base_oid,
                    "slices": [
                        slice_spec(&ref_a, &path_a, pid, "sample-model", "First slice"),
                        slice_spec(&ref_b, &path_b, pid, "sample-model", "Second slice"),
                    ],
                }),
            )
            .await,
        );
        assert_eq!(plan["rejected"], json!([]), "{pid}: {plan}");
        let plan_id = plan["plan_id"].as_str().unwrap();
        let plan_sha = plan["plan_sha"].as_str().unwrap();
        let batch_path = format!(
            "/api/projects/{}/swarm/batches/{plan_id}",
            seeded.project_id
        );
        let approve_path = format!("{batch_path}/approve");

        let (st, patched) = fx
            .api(
                Method::PATCH,
                "/api/settings",
                Some(json!({ "providers": { "disabled": [pid] } })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{patched}");

        if pid != "claude" {
            let refused_plan = fx
                .run_plan_slices(
                    &seeded,
                    json!([
                        slice_spec("d1", "src/c.rs", pid, "sample-model", "Disabled slice 1"),
                        slice_spec("d2", "src/d.rs", pid, "sample-model", "Disabled slice 2"),
                    ]),
                )
                .await;
            assert_eq!(
                err_code(&refused_plan).as_deref(),
                Some("provider_disabled"),
                "{pid}"
            );
            assert!(
                refused_plan["result"]["structuredContent"]["error"]["message"]
                    .as_str()
                    .is_some_and(|msg| msg.contains(provider.descriptor().display_name)),
                "{refused_plan}"
            );
        }

        let (st, revised_blocked) = fx
            .api(
                Method::PATCH,
                &batch_path,
                Some(json!({
                    "planSha": plan_sha,
                    "slices": [
                        slice_spec(&ref_a, &path_a, pid, "sample-model", "First slice"),
                        slice_spec(&ref_b, &path_b, pid, "sample-model", "Second slice"),
                    ]
                })),
            )
            .await;
        assert_eq!(st, StatusCode::CONFLICT, "{pid}: {revised_blocked}");
        assert_eq!(
            revised_blocked["error"]["code"], "provider_disabled",
            "{revised_blocked}"
        );
        assert!(
            revised_blocked["error"]["message"]
                .as_str()
                .is_some_and(|msg| msg.contains(provider.descriptor().display_name)),
            "{revised_blocked}"
        );

        let (st, blocked) = fx
            .api(
                Method::POST,
                &approve_path,
                Some(json!({ "planSha": plan_sha })),
            )
            .await;
        assert_eq!(st, StatusCode::CONFLICT, "{pid}: {blocked}");
        assert_eq!(blocked["error"]["code"], "provider_disabled", "{blocked}");
        assert_eq!(fx.af_start_lines().len(), total_starts, "{pid}");

        let (st, restored) = fx
            .api(
                Method::PATCH,
                "/api/settings",
                Some(json!({ "providers": { "disabled": [] } })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{restored}");

        let (st, approved) = fx
            .api(
                Method::POST,
                &approve_path,
                Some(json!({ "planSha": plan_sha })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{pid}: {approved}");
        assert!(approved.get("dispatchError").is_none(), "{pid}: {approved}");
        let starts = fx.af_start_lines();
        assert_eq!(starts.len(), total_starts + 2, "{pid}: {starts:?}");
        for line in &starts[total_starts..] {
            assert!(
                line.contains(&format!("--provider {pid} ")),
                "{pid}: {line}"
            );
        }
        total_starts += 2;

        let stored = fx
            .db()
            .list_pm_plan_slices(&seeded.project_id, plan_id)
            .unwrap();
        assert_eq!(stored.len(), 2);
        let mut active_cards = completed_cards.clone();
        let mut active_runs = completed_runs.clone();
        let mut worktrees = Vec::new();
        for (slice_idx, slice) in stored.iter().enumerate() {
            let wt = fx.add_worktree(
                &seeded.repo_dir,
                &format!("wt-u-{idx}-{slice_idx}"),
                &base_oid,
            );
            let run_id = slice.af_run_id.clone().expect("run id");
            let card_key = format!("card:{}", slice.slice_id);
            active_cards.push(json!({
                "key": card_key,
                "origin": card_key,
                "card_state": "RUNNING",
                "run": run_id,
                "provider": pid,
            }));
            active_runs.push(json!({
                "run": run_id,
                "origin": card_key,
                "desired": "run",
                "card_state": "RUNNING",
                "provider": pid,
                "model_observed": "sample-model",
                "worktree": wt.display().to_string(),
            }));
            worktrees.push((slice.clone(), wt, run_id, card_key));
        }

        fx.write_board(json!({
            "schema": "af-board/1",
            "projects": [{
                "id": seeded.project_id,
                "path": seeded.repo_dir.display().to_string(),
                "cards": active_cards,
                "runs": active_runs,
                "requests": []
            }],
            "global": {}
        }));

        let (st, status) = fx.api(Method::GET, &batch_path, None).await;
        assert_eq!(st, StatusCode::OK, "{pid}: {status}");
        assert_eq!(status["state"], "active", "{pid}: {status}");
        assert_eq!(status["slices"].as_array().unwrap().len(), 2);
        for slice in status["slices"].as_array().unwrap() {
            assert_eq!(slice["provider"], pid, "{status}");
            assert_eq!(slice["state"], "submitted", "{status}");
            assert_eq!(slice["status"], "running", "{status}");
        }

        let (st, stop_on) = fx
            .api(
                Method::POST,
                "/api/bots/estop",
                Some(json!({ "active": true })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{pid}: {stop_on}");
        let (st, stop_off) = fx
            .api(
                Method::POST,
                "/api/bots/estop",
                Some(json!({ "active": false })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "{pid}: {stop_off}");

        for (slice_idx, (_slice, wt, run_id, card_key)) in worktrees.into_iter().enumerate() {
            let file_name = if slice_idx == 0 {
                path_a.as_str()
            } else {
                path_b.as_str()
            };
            fs::write(
                wt.join(file_name),
                format!(
                    "pub fn f_p{idx}_{}() {{ let _ = {idx}; }}\n",
                    if slice_idx == 0 { "a" } else { "b" }
                ),
            )
            .unwrap();
            git(&wt, &["add", "-A"]);
            git(&wt, &["commit", "-q", "-m", "done"]);
            completed_cards.push(json!({
                "key": card_key,
                "origin": card_key,
                "card_state": "DONE",
                "run": run_id,
                "provider": pid,
            }));
            completed_runs.push(json!({
                "run": run_id,
                "origin": card_key,
                "desired": "done",
                "card_state": "DONE",
                "provider": pid,
                "model_observed": "sample-model",
                "completed_at": "2026-12-27T10:00:00Z",
                "worktree": wt.display().to_string(),
            }));
        }

        fx.write_board(json!({
            "schema": "af-board/1",
            "projects": [{
                "id": seeded.project_id,
                "path": seeded.repo_dir.display().to_string(),
                "cards": completed_cards,
                "runs": completed_runs,
                "requests": []
            }],
            "global": {}
        }));

        let (st, done) = fx.api(Method::GET, &batch_path, None).await;
        assert_eq!(st, StatusCode::OK, "{pid}: {done}");
        assert_eq!(done["state"], "completed", "{pid}: {done}");
        assert!(
            done["slices"]
                .as_array()
                .unwrap()
                .iter()
                .all(|s| s["provider"] == pid),
            "{done}"
        );
    }

    let retry_provider = coding_providers
        .iter()
        .find(|p| p.id() != "claude")
        .unwrap_or(&coding_providers[0]);
    let rpid = retry_provider.id();
    let retry_path_a = "src/c.rs";
    let retry_path_b = "src/d.rs";
    let retry_plan = ok_plan_data(
        &fx.run_plan_slices_args(
            &seeded,
            json!({
                "baseOid": base_oid,
                "slices": [
                    slice_spec("ra", retry_path_a, rpid, "sample-model", "Retry slice a"),
                    slice_spec("rb", retry_path_b, rpid, "sample-model", "Retry slice b"),
                ],
            }),
        )
        .await,
    );
    let rplan_id = retry_plan["plan_id"].as_str().unwrap();
    let rplan_sha = retry_plan["plan_sha"].as_str().unwrap();
    let rbatch_path = format!(
        "/api/projects/{}/swarm/batches/{rplan_id}",
        seeded.project_id
    );
    if let Some(non_coding) = non_coding_providers.first() {
        let (st, revise_missing) = fx
            .api(
                Method::PATCH,
                &rbatch_path,
                Some(json!({
                    "planSha": rplan_sha,
                    "slices": [
                        slice_spec("ra", retry_path_a, non_coding.id(), "sample-model", "Missing cap"),
                        slice_spec("rb", retry_path_b, rpid, "sample-model", "Valid sibling"),
                    ],
                })),
            )
            .await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{revise_missing}");
        assert_eq!(
            revise_missing["error"]["code"], "unsupported_af_coding_provider",
            "{revise_missing}"
        );
        assert_eq!(
            revise_missing["error"]["missing"], "attached",
            "{revise_missing}"
        );
    }
    let fail_n = total_starts + 2;
    fs::write(fx.sub(&format!("fail-start-{fail_n}")), "").unwrap();
    let (st, _) = fx
        .api(
            Method::POST,
            &format!("{rbatch_path}/approve"),
            Some(json!({ "planSha": rplan_sha })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    let starts_after_fail = fx.af_start_lines().len();
    let rstored = fx
        .db()
        .list_pm_plan_slices(&seeded.project_id, rplan_id)
        .unwrap();
    let rwt_a = fx.add_worktree(&seeded.repo_dir, "wt-retry-a", &base_oid);
    let run_a = rstored[0].af_run_id.clone().expect("run a");
    let card_a = format!("card:{}", rstored[0].slice_id);
    completed_cards.push(json!({
        "key": card_a,
        "origin": card_a,
        "card_state": "DONE",
        "run": run_a,
        "provider": rpid,
    }));
    completed_runs.push(json!({
        "run": run_a,
        "origin": card_a,
        "desired": "done",
        "card_state": "DONE",
        "provider": rpid,
        "model_observed": "sample-model",
        "completed_at": "2026-12-27T10:05:00Z",
        "worktree": rwt_a.display().to_string(),
    }));
    let card_b = format!("card:{}", rstored[1].slice_id);
    completed_cards.push(json!({
        "key": card_b,
        "origin": card_b,
        "card_state": "FAILED",
        "run": Value::Null,
        "provider": rpid,
    }));
    fx.write_board(json!({
        "schema": "af-board/1",
        "projects": [{
            "id": seeded.project_id,
            "path": seeded.repo_dir.display().to_string(),
            "cards": completed_cards,
            "runs": completed_runs,
            "requests": []
        }],
        "global": {}
    }));
    let (st, patched) = fx
        .api(
            Method::PATCH,
            "/api/settings",
            Some(json!({ "providers": { "disabled": [rpid] } })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{patched}");
    let (st, retry_refused) = fx
        .api(
            Method::POST,
            &format!("{rbatch_path}/retry"),
            Some(json!({ "planSha": rplan_sha, "sliceRefs": ["rb"] })),
        )
        .await;
    assert_eq!(st, StatusCode::CONFLICT, "{retry_refused}");
    assert_eq!(
        retry_refused["error"]["code"], "provider_disabled",
        "{retry_refused}"
    );
    assert!(
        retry_refused["error"]["message"]
            .as_str()
            .is_some_and(|msg| msg.contains(retry_provider.descriptor().display_name)),
        "{retry_refused}"
    );
    assert_eq!(fx.af_start_lines().len(), starts_after_fail);
}
