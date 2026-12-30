#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_server::providers::SupportedProvider;
use af_desk_server::session_runner::{CliInvocation, resolve_workflow_step_invocation};
use bytes::Bytes;
use futures_util::StreamExt;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;

const TEST_TOKEN: &str = "w7c-tier1-e2e-token-0123456789abcdef0123456789abcdef";
const TIMEOUT: Duration = Duration::from_secs(12);
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

struct TempDirGuard(PathBuf);

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn unique_temp_dir(label: &str) -> TempDirGuard {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-w7c-t1-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    TempDirGuard(dir)
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn write_executable(path: &Path, body: &str) {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("create parent dirs");
    }
    fs::write(path, body).expect("write executable");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod executable");
}

fn link_posix_tools(bin_dir: &Path) {
    for name in [
        "sh", "cat", "sed", "sleep", "env", "mkdir", "rmdir", "rm", "dirname", "basename",
        "printf", "touch", "tr",
    ] {
        for base in ["/bin", "/usr/bin"] {
            let candidate = Path::new(base).join(name);
            if candidate.is_file() {
                let target = bin_dir.join(name);
                if !target.exists() {
                    let _ = std::os::unix::fs::symlink(&candidate, &target);
                }
                break;
            }
        }
    }
}

fn init_fake_git_repo(repo: &Path, kit_version: &str, capabilities: &[&str]) {
    fs::create_dir_all(repo.join(".git/agent-flow/kit")).expect("mkdir kit");
    fs::write(repo.join("README.md"), "# W7C Repo\n").expect("write readme");
    let manifest = json!({
        "schema": 1,
        "version": kit_version,
        "capabilities": capabilities,
    });
    fs::write(
        repo.join(".git/agent-flow/kit/manifest.json"),
        serde_json::to_string_pretty(&manifest).expect("manifest json"),
    )
    .expect("write manifest");
}

async fn http_req_with_bearer(
    port: u16,
    method: Method,
    path: &str,
    bearer: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let payload = body
        .map(|v| serde_json::to_vec(&v).expect("encode body"))
        .unwrap_or_default();
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("content-type", "application/json");
    if let Some(token) = bearer {
        builder = builder.header("authorization", format!("Bearer {token}"));
    }
    let req = builder
        .body(Full::new(Bytes::from(payload)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let parsed = if bytes.is_empty() {
        Value::Null
    } else {
        serde_json::from_slice(&bytes).unwrap_or(Value::Null)
    };
    (status, parsed)
}

async fn http_req(
    port: u16,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    http_req_with_bearer(port, method, path, Some(TEST_TOKEN), body).await
}

type WsConn = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>;

async fn connect_ws(port: u16) -> WsConn {
    let mut req = format!("ws://127.0.0.1:{port}/ws")
        .into_client_request()
        .expect("ws req");
    req.headers_mut().insert(
        "authorization",
        format!("Bearer {TEST_TOKEN}").parse().expect("auth header"),
    );
    let (ws, _) = tokio_tungstenite::connect_async(req)
        .await
        .expect("ws connect");
    ws
}

async fn wait_for_ws_event(
    ws: &mut WsConn,
    events: &mut Vec<Value>,
    pred: impl Fn(&[Value]) -> bool,
) {
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    loop {
        if pred(events) {
            return;
        }
        let now = tokio::time::Instant::now();
        assert!(
            now < deadline,
            "timed out waiting for ws event; got={events:?}"
        );
        let remaining = deadline - now;
        match tokio::time::timeout(remaining, ws.next()).await {
            Ok(Some(Ok(Message::Text(txt)))) => {
                if let Ok(val) = serde_json::from_str::<Value>(&txt) {
                    if val.get("type").and_then(Value::as_str) == Some("events")
                        && let Some(arr) = val.get("events").and_then(Value::as_array)
                    {
                        events.extend(arr.iter().cloned());
                    } else {
                        events.push(val);
                    }
                }
            }
            Ok(Some(Ok(_))) => {}
            Ok(Some(Err(err))) => panic!("ws error: {err}"),
            Ok(None) => panic!("ws closed unexpectedly; events={events:?}"),
            Err(_) => panic!("ws timeout; events={events:?}"),
        }
    }
}

async fn wait_for_session_turns_idle(port: u16, sid: &str, expected_turns: usize) -> Value {
    let deadline = tokio::time::Instant::now() + TIMEOUT;
    loop {
        let (st, snap) = http_req(
            port,
            Method::GET,
            &format!("/api/sessions/{sid}/snapshot"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{snap}");
        let turns = snap["turns"].as_array().cloned().unwrap_or_default();
        if snap["session"]["status"] == "idle"
            && turns.len() >= expected_turns
            && turns.iter().all(|t| {
                matches!(
                    t["status"].as_str(),
                    Some("completed" | "failed" | "interrupted")
                )
            })
        {
            return snap;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "session {sid} did not reach {expected_turns} settled turns: {snap}"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

struct ChildServerFixture {
    _root_guard: TempDirGuard,
    root: PathBuf,
    bin_dir: PathBuf,
    home_dir: PathBuf,
    data_dir: PathBuf,
    lock_home: PathBuf,
    token_path: PathBuf,
    class_b_off: bool,
    discovery_bins: Option<Vec<(SupportedProvider, PathBuf)>>,
    child: Option<Child>,
    port: u16,
}

impl Drop for ChildServerFixture {
    fn drop(&mut self) {
        self.stop();
    }
}

impl ChildServerFixture {
    fn new_unstarted(label: &str, class_b_off: bool) -> Self {
        let guard = unique_temp_dir(label);
        let root = guard.0.clone();
        let bin_dir = root.join("bin");
        let home_dir = root.join("home");
        let data_dir = root.join("data");
        let lock_home = root.join("lock");
        for dir in [&bin_dir, &home_dir, &data_dir, &lock_home] {
            fs::create_dir_all(dir).expect("mkdir");
        }
        link_posix_tools(&bin_dir);
        let token_path = root.join("token.txt");
        fs::write(&token_path, format!("{TEST_TOKEN}\n")).expect("write token");
        fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod token");
        Self {
            _root_guard: guard,
            root,
            bin_dir,
            home_dir,
            data_dir,
            lock_home,
            token_path,
            class_b_off,
            discovery_bins: None,
            child: None,
            port: 0,
        }
    }

    fn start(label: &str, class_b_off: bool) -> Self {
        let mut fx = Self::new_unstarted(label, class_b_off);
        fx.spawn();
        fx
    }

    fn write_tools_lock(&self, af: Option<&Path>, providers: &[(&str, &Path)]) {
        let mut prov_map = serde_json::Map::new();
        for (name, path) in providers {
            prov_map.insert(
                (*name).to_string(),
                json!({ "path": path.display().to_string() }),
            );
        }
        let mut lock_doc = serde_json::Map::new();
        lock_doc.insert("schema".to_string(), json!(1));
        if let Some(af_bin) = af {
            lock_doc.insert(
                "af".to_string(),
                json!({ "path": af_bin.display().to_string() }),
            );
        }
        lock_doc.insert("providers".to_string(), Value::Object(prov_map));
        fs::write(
            self.data_dir.join("tools.lock.json"),
            Value::Object(lock_doc).to_string(),
        )
        .expect("write tools.lock.json");
    }

    fn isolate_mock_discovery(&mut self, providers: &[(SupportedProvider, &Path)]) {
        self.discovery_bins = Some(
            providers
                .iter()
                .map(|(provider, path)| (*provider, (*path).to_path_buf()))
                .collect(),
        );
    }

    fn spawn(&mut self) {
        let stderr_file = fs::File::create(self.root.join("server.stderr")).expect("stderr log");
        let mut cmd = af_desk_server::git_env::command_std_without_git_env(env!(
            "CARGO_BIN_EXE_af-desk-server"
        ));
        cmd.env("AFDESK_MIGRATIONS_DIR", migrations_dir())
            .env("HOME", &self.home_dir)
            .env("PATH", self.bin_dir.display().to_string())
            .env("AFDESK_NO_PATH_REFRESH", "1")
            .env_remove("AF_BIN")
            .env_remove("AGENT_FLOW_STATE_ROOT")
            .env_remove("AFDESK_TEST_PROVIDER_BIN")
            .env_remove("AGY_HOME")
            .args([
                "--host",
                "127.0.0.1",
                "--port",
                "0",
                "--token-file",
                self.token_path.to_str().expect("token path"),
                "--lock-home",
                self.lock_home.to_str().expect("lock path"),
                "--data-dir",
                self.data_dir.to_str().expect("data path"),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::from(stderr_file));
        if self.class_b_off {
            cmd.env("AFDESK_B_OFF", "1");
        } else {
            cmd.env_remove("AFDESK_B_OFF");
        }
        if let Some(allowed) = &self.discovery_bins {
            let disabled_bin = self.root.join("disabled-discovery-bin");
            cmd.env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "0")
                .env_remove("CLAUDE_CONFIG_DIR")
                .env_remove("CODEX_HOME")
                .env_remove("GROK_HOME")
                .env_remove("XDG_CONFIG_HOME")
                .env_remove("XDG_CACHE_HOME")
                .env_remove("XDG_DATA_HOME");
            for provider in SupportedProvider::ALL {
                let key = format!(
                    "AFDESK_TEST_DISCOVERY_BIN_{}",
                    provider.id().to_ascii_uppercase()
                );
                let value = allowed
                    .iter()
                    .find(|(p, _)| *p == provider)
                    .map(|(_, path)| path.as_path())
                    .unwrap_or(disabled_bin.as_path());
                cmd.env(key, value);
            }
        }
        let mut child = cmd.spawn().expect("spawn af-desk-server");
        let stdout = child.stdout.take().expect("stdout pipe");
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        let read = reader.read_line(&mut line).expect("read ready line");
        assert!(read > 0, "af-desk-server exited before ready line");
        let ready: Value = serde_json::from_str(line.trim()).expect("parse ready line");
        self.port = ready["port"].as_u64().expect("ready port") as u16;
        std::thread::spawn(move || {
            let mut sink = Vec::new();
            let _ = std::io::Read::read_to_end(&mut reader, &mut sink);
        });
        self.child = Some(child);
    }

    fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }

    fn restart(&mut self) {
        self.stop();
        self.spawn();
    }
}

fn write_fake_claude_script(bin_dir: &Path, log_path: &Path, body_extra: &str) -> PathBuf {
    let path = bin_dir.join("claude");
    let script = format!(
        "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\nset -eu\nprintf 'claude|%s\\n' \"$*\" >> \"{}\"\n{}\n",
        log_path.display(),
        body_extra
    );
    write_executable(&path, &script);
    path
}

fn write_fake_codex_script(bin_dir: &Path, log_path: &Path, body_extra: &str) -> PathBuf {
    let path = bin_dir.join("codex");
    let script = format!(
        r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
printf 'codex|%s\n' "$*" >> "{log}"
if [ "${{1:-}}" = "app-server" ]; then
  while IFS= read -r line; do
    case "$line" in
      *'"method":"initialize"'*)
        printf '{{"jsonrpc":"2.0","id":1,"result":{{"userAgent":"codex-mock"}}}}\n'
        ;;
      *'"id":2'*)
        printf '{{"jsonrpc":"2.0","id":2,"result":{{"data":[{{"model":"gpt-5.4","displayName":"GPT-5.4","supportedReasoningEfforts":[{{"reasoningEffort":"low"}},{{"reasoningEffort":"medium"}},{{"reasoningEffort":"high"}}],"defaultReasoningEffort":"high","isDefault":true}}],"nextCursor":null}}}}\n'
        exit 0
        ;;
    esac
  done
  exit 0
fi
{body}
"#,
        log = log_path.display(),
        body = body_extra
    );
    write_executable(&path, &script);
    path
}

fn write_fake_agy_acp_script(bin_dir: &Path, log_path: &Path, reply_text: &str) -> PathBuf {
    let path = bin_dir.join("agy");
    let script = format!(
        r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
printf 'agy|%s\n' "$*" >> "{log}"
if [ "${{1:-}}" = "acp" ]; then
  while IFS= read -r line; do
    id=$(printf '%s' "$line" | sed -n 's/^{{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
    case "$line" in
      *'"method":"initialize"'*)
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1}}}}\n' "$id"
        ;;
      *'"method":"session/new"'*)
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"acp-w7c-1","modes":{{"availableModes":[{{"id":"code","name":"Code"}},{{"id":"plan","name":"Plan"}}]}},"configOptions":[{{"id":"mode","type":"select","options":[{{"value":"code"}},{{"value":"plan"}}]}}]}}}}\n' "$id"
        ;;
      *'"method":"session/set_mode"'*|*'"method":"session/set_model"'*|*'"method":"session/set_config_option"'*)
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}\n' "$id"
        ;;
      *'"method":"session/prompt"'*)
        printf 'agy_prompt|%s\n' "$line" >> "{log}"
        printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"acp-w7c-1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"{reply}"}}}}}}}}\n'
        printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}\n' "$id"
        ;;
    esac
  done
  exit 0
fi
if [ "${{1:-}}" = "models" ]; then
  printf '{{"models":[{{"id":"gemini-4-neon-high","label":"Gemini 4 Neon High"}}]}}\n'
  exit 0
fi
exit 0
"#,
        log = log_path.display(),
        reply = reply_text
    );
    write_executable(&path, &script);
    path
}

fn write_fake_af_workflow_script(bin_dir: &Path, state_dir: &Path, repo_dir: &Path) -> PathBuf {
    let path = bin_dir.join("af");
    let script = format!(
        r#"#!/bin/sh
set -eu
STATE_DIR="{state}"
REPO_DIR="{repo}"
mkdir -p "$STATE_DIR"
printf '%s\n' "$*" >> "$STATE_DIR/af-calls.log"
cmd="${{1:-}}"
if [ "$cmd" = "host" ] && [ "${{2:-}}" = "id" ]; then
  printf '0190a1b2-c3d4-7e5f-8a9b-00000000007c\n'
  exit 0
fi
if [ "$cmd" = "--version" ]; then
  printf 'af 2.5.0\n'
  exit 0
fi
if [ "$cmd" = "capabilities" ] && [ "${{2:-}}" = "--json" ]; then
  printf '{{"schema":1,"version":"2.5.0","capabilities":{{"stage_models":{{"supported":true,"syntax":"stage_model_flag"}}}}}}\n'
  exit 0
fi
if [ "$cmd" = "state-root" ]; then
  printf '{{"resolved":"{state}"}}\n'
  exit 0
fi
if [ "$cmd" = "decl" ] && [ "${{2:-}}" = "check" ] && [ "${{3:-}}" = "composition" ]; then
  printf '{{"ok":true,"expanded":{{"nodes":[{{"name":"plan","kind":"plan"}},{{"name":"work","kind":"agent_step"}},{{"name":"review","kind":"review"}},{{"name":"spec_check","kind":"spec_check"}},{{"name":"done","kind":"done","params":{{"disposition":"pr"}}}}],"edges":[]}},"errors":[],"warnings":[]}}\n'
  exit 0
fi
if [ "$cmd" = "start" ]; then
  printf '1\n' > "$STATE_DIR/run-started"
  printf '{{"ok":true,"run":"run-w7c-1a","requestId":"req-w7c-1a","status":"started"}}\n'
  exit 0
fi
if [ "$cmd" = "status" ]; then
  if [ -f "$STATE_DIR/run-done" ]; then
    card_state="DONE"
    desired="done"
    done_marker='"done":true,'
  elif [ -f "$STATE_DIR/run-started" ]; then
    card_state="WORKING"
    desired="live"
    done_marker=''
  else
    card_state="IDLE"
    desired="live"
    done_marker=''
  fi
  printf '{{"schema":"af-board/1","state_root":"{state}","global":{{"hold":null}},"projects":[{{"id":"proj-w7c-1a","path":"{repo}","kit":{{"version":"0.2.0","digest":"sha-w7c","capabilities":["run","afdesk/5"],"differs_from_machine":false}},"board":{{"cards":[{{"key":"card:w7c-1a","origin":"card:w7c-1a","title":"W7C multi-provider flow","provider":"claude","host":"0190a1b2-c3d4-7e5f-8a9b-00000000007c","request_id":"req-w7c-1a","run":"run-w7c-1a","card_state":"%s"}}],"runs":[{{"run":"run-w7c-1a","desired":"%s",%s"intent_pending":false,"origin":"card:w7c-1a","request_id":"req-w7c-1a","attempt":{{"task":"plan","n":1}},"waiting_on":"none","scope":{{"frozen":false,"leaves":[]}},"cleanup":{{"pending":[],"recovery":[]}},"lock":{{"held":false}},"card_state":"%s"}}],"scope":{{"grade":"A","root":"{repo}"}},"control":{{"hold":null}}}}}}]}}\n' "$card_state" "$desired" "$done_marker" "$card_state"
  exit 0
fi
printf '{{"ok":true}}\n'
"#,
        state = state_dir.display(),
        repo = repo_dir.display()
    );
    write_executable(&path, &script);
    path
}

fn cli_args(inv: &CliInvocation) -> &[String] {
    &inv.args
}

#[tokio::test]
async fn w7c_1a_multi_provider_custom_workflow_claude_agy_codex_e2e() {
    let mut fx = ChildServerFixture::new_unstarted("1a-workflow", false);
    let repo_dir = fx.root.join("repo");
    let af_state_dir = fx.root.join("af-state");
    fs::create_dir_all(&repo_dir).expect("mkdir repo");
    fs::create_dir_all(&af_state_dir).expect("mkdir af-state");
    init_fake_git_repo(&repo_dir, "0.2.0", &["run", "afdesk/5"]);

    let provider_log = fx.root.join("providers.log");
    let af_bin = write_fake_af_workflow_script(&fx.bin_dir, &af_state_dir, &repo_dir);
    let claude_bin = write_fake_claude_script(
        &fx.bin_dir,
        &provider_log,
        r#"case "${1:-}" in
  auth) printf '{"loggedIn":true,"authMethod":"claude.ai","subscriptionType":"pro"}\n' ;;
  -p) printf '{"type":"result","subtype":"success","session_id":"cl-w7c-plan","result":"CLAUDE_PLAN_OK"}\n' ;;
  *)
    read -r line
    printf '{"type":"control_response","response":{"subtype":"success","request_id":"req_1","response":{"models":[{"value":"claude-sonnet-5-5","displayName":"Sonnet","supportedEffortLevels":["low","medium","high"]}]}}}\n'
    ;;
esac"#,
    );
    let agy_bin = write_fake_agy_acp_script(&fx.bin_dir, &provider_log, "AGY_WORK_OK");
    let codex_bin = write_fake_codex_script(
        &fx.bin_dir,
        &provider_log,
        r#"printf '{"type":"thread.started","thread_id":"cdx-w7c-rev"}\n{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"CODEX_REVIEW_OK"}}\n{"type":"turn.completed","usage":{"input_tokens":8,"output_tokens":4}}\n'"#,
    );

    fx.write_tools_lock(
        Some(&af_bin),
        &[
            ("claude", &claude_bin),
            ("agy", &agy_bin),
            ("codex", &codex_bin),
        ],
    );
    fs::copy(
        fx.data_dir.join("tools.lock.json"),
        af_state_dir.join("tools.lock.json"),
    )
    .expect("copy tools.lock.json");
    fx.isolate_mock_discovery(&[
        (SupportedProvider::Claude, &claude_bin),
        (SupportedProvider::Agy, &agy_bin),
        (SupportedProvider::Codex, &codex_bin),
    ]);
    fx.spawn();

    let port = fx.port;
    let mut ws = connect_ws(port).await;
    let mut ws_events = Vec::new();

    let (proj_st, proj_body) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "id": "proj-w7c-1a",
            "name": "W7C Multi-Provider",
            "path": repo_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(proj_st, StatusCode::CREATED, "{proj_body}");

    let custom_yaml = concat!(
        "id: w7c-multi-flow\n",
        "version: 2\n",
        "kind: graph\n",
        "entry: plan\n",
        "nodes:\n",
        "  plan:       {kind: plan}\n",
        "  work:       {kind: agent_step}\n",
        "  review:     {kind: review}\n",
        "  spec_check: {kind: spec_check}\n",
        "  done:       {kind: done, disposition: pr}\n",
        "routes:\n",
        "  plan:       {validated: work}\n",
        "  work:       {exited: review}\n",
        "  review:     {approve: spec_check, request-changes: work}\n",
        "  spec_check: {met: done, unmet: plan}\n",
    );
    let (chk_st, chk_body) = http_req(
        port,
        Method::POST,
        "/api/af/compositions/check",
        Some(json!({ "project": "proj-w7c-1a", "yaml": custom_yaml })),
    )
    .await;
    assert_eq!(chk_st, StatusCode::OK, "{chk_body}");
    assert_eq!(chk_body["ok"], true, "{chk_body}");

    let (put_st, put_body) = http_req(
        port,
        Method::PUT,
        "/api/af/compositions/w7c-multi-flow",
        Some(json!({ "project": "proj-w7c-1a", "yaml": custom_yaml })),
    )
    .await;
    assert_eq!(put_st, StatusCode::OK, "{put_body}");
    assert_eq!(put_body["id"], "w7c-multi-flow");

    wait_for_ws_event(&mut ws, &mut ws_events, |evs| {
        evs.iter().any(|ev| {
            ev["type"] == "af.compositions.updated"
                && ev["payload"]["compositionId"] == "w7c-multi-flow"
        })
    })
    .await;

    let (set_st, settings_body) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "af": {
                "workflowDefaults": {
                    "w7c-multi-flow": {
                        "provider": "claude",
                        "model": "claude-sonnet-5-5",
                        "effort": "low",
                        "steps": {
                            "plan": {
                                "provider": "claude",
                                "model": "claude-sonnet-5-5",
                                "effort": "low"
                            },
                            "work": {
                                "provider": "agy",
                                "model": "gemini-4-neon",
                                "effort": "medium"
                            },
                            "review": {
                                "provider": "codex",
                                "model": "gpt-5.4",
                                "effort": "high"
                            }
                        }
                    }
                }
            }
        })),
    )
    .await;
    assert_eq!(set_st, StatusCode::OK, "{settings_body}");

    let (res_st, resolved) = http_req(
        port,
        Method::POST,
        "/api/af/compositions/resolve-models",
        Some(json!({
            "flowKey": ".agent-flow/compositions/w7c-multi-flow.yaml",
            "stepIds": ["plan", "work", "review", "spec_check"],
            "fallbackProvider": "claude"
        })),
    )
    .await;
    assert_eq!(res_st, StatusCode::OK, "{resolved}");
    assert_eq!(resolved["steps"]["plan"]["provider"], "claude");
    assert_eq!(resolved["steps"]["work"]["provider"], "agy");
    assert_eq!(resolved["steps"]["review"]["provider"], "codex");
    assert_eq!(resolved["steps"]["spec_check"]["provider"], "claude");
    assert_eq!(resolved["steps"]["spec_check"]["inherited"], true);

    let (refresh_st, refreshed) = http_req(
        port,
        Method::POST,
        "/api/providers/claude/refresh-models",
        Some(json!({})),
    )
    .await;
    assert_eq!(refresh_st, StatusCode::OK, "{refreshed}");
    assert_eq!(refreshed["status"], "live", "{refreshed}");

    let (refused_st, refused) = http_req(
        port,
        Method::POST,
        "/api/af/start",
        Some(json!({
            "project": repo_dir.display().to_string(),
            "title": "W7C multi-provider run",
            "composition": ".agent-flow/compositions/w7c-multi-flow.yaml"
        })),
    )
    .await;
    assert_eq!(refused_st, StatusCode::BAD_REQUEST, "{refused}");
    assert_eq!(
        refused["error"]["message"],
        "Stage 'work' provider 'agy' does not support af coding delegation"
    );
    assert!(!af_state_dir.join("run-started").exists());

    let (start_st, start_body) = http_req(
        port,
        Method::POST,
        "/api/af/start",
        Some(json!({
            "project": repo_dir.display().to_string(),
            "title": "W7C multi-provider run",
            "composition": ".agent-flow/compositions/w7c-multi-flow.yaml",
            "stageModels": {
                "plan": { "provider": "claude", "model": "claude-sonnet-5-5", "effort": "low" }
            }
        })),
    )
    .await;
    assert_eq!(
        start_st,
        StatusCode::OK,
        "{start_body} af_calls={:?} stderr={:?}",
        fs::read_to_string(af_state_dir.join("af-calls.log")),
        fs::read_to_string(fx.root.join("server.stderr"))
    );
    let af_calls = fs::read_to_string(af_state_dir.join("af-calls.log")).expect("af calls log");
    let starts: Vec<&str> = af_calls
        .lines()
        .filter(|line| line.starts_with("start "))
        .collect();
    assert_eq!(starts.len(), 1, "{af_calls}");
    for expected in [
        "--composition .agent-flow/compositions/w7c-multi-flow.yaml",
        "--stage-model plan=claude:claude-sonnet-5-5",
        "--stage-effort plan=low",
    ] {
        assert!(starts[0].contains(expected), "{expected}: {af_calls}");
    }

    let step_expectations = [
        (
            "plan",
            "claude",
            "claude-sonnet-5-5",
            "low",
            "CLAUDE_PLAN_OK",
        ),
        ("work", "agy", "gemini-4-neon", "medium", "AGY_WORK_OK"),
        ("review", "codex", "gpt-5.4", "high", "CODEX_REVIEW_OK"),
    ];
    for (step_id, expected_prov, expected_model, expected_effort, expected_reply) in
        step_expectations
    {
        let (step_model, inv) = resolve_workflow_step_invocation(
            &settings_body,
            "w7c-multi-flow",
            step_id,
            Some("claude"),
            &format!("execute {step_id}"),
            None,
            None,
        );
        assert_eq!(step_model.provider, expected_prov);
        assert_eq!(step_model.model.as_deref(), Some(expected_model));
        assert_eq!(step_model.effort.as_deref(), Some(expected_effort));
        match step_id {
            "work" => {
                assert!(inv.acp_turn.is_some());
                assert!(cli_args(&inv).iter().any(|a| a == "acp"));
            }
            "plan" => {
                assert!(
                    cli_args(&inv)
                        .windows(2)
                        .any(|w| w == ["--model", expected_model])
                );
            }
            "review" => {
                assert!(
                    cli_args(&inv)
                        .windows(2)
                        .any(|w| w == ["-m", expected_model])
                );
            }
            _ => unreachable!(),
        }

        let (sess_st, sess_body) = http_req(
            port,
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": "proj-w7c-1a",
                "role": "worker",
                "autonomy": "standard",
                "provider": step_model.provider,
                "model": step_model.model,
                "effort": step_model.effort,
                "cwd": repo_dir.display().to_string(),
                "purpose": format!("workflow step {step_id}"),
                "input": { "text": format!("run step {step_id}") }
            })),
        )
        .await;
        assert_eq!(sess_st, StatusCode::CREATED, "{sess_body}");
        let sid = sess_body["sessionId"].as_str().expect("sid");
        let snap = wait_for_session_turns_idle(port, sid, 1).await;
        assert_eq!(snap["turns"][0]["status"], "completed", "{snap}");
        let assistant_text = snap["items"]
            .as_array()
            .expect("items")
            .iter()
            .filter(|r| r["item"]["kind"] == "assistant_message")
            .map(|r| r["item"]["text"].as_str().unwrap_or_default())
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            assistant_text.contains(expected_reply),
            "step={step_id} reply={assistant_text}"
        );
    }

    let log_text = fs::read_to_string(&provider_log).expect("read provider log");
    let lines: Vec<&str> = log_text.lines().collect();
    let claude_pos = lines
        .iter()
        .position(|l| l.starts_with("claude|-p "))
        .expect("claude step plan invoked");
    let agy_pos = lines
        .iter()
        .position(|l| l.starts_with("agy_prompt|") && l.contains("run step work"))
        .expect("agy acp prompt invoked");
    let codex_pos = lines
        .iter()
        .position(|l| l.starts_with("codex|exec"))
        .expect("codex step review invoked");
    assert!(
        claude_pos < agy_pos && agy_pos < codex_pos,
        "expected claude -> agy -> codex sequence, got:\n{log_text}"
    );

    fs::write(af_state_dir.join("run-done"), "1\n").expect("mark run.done");
    let (board_st, board_resp) =
        http_req(port, Method::POST, "/api/af/board", Some(json!({}))).await;
    assert_eq!(board_st, StatusCode::OK, "{board_resp}");
    let board: Value = serde_json::from_str(board_resp["stdout"].as_str().expect("board stdout"))
        .expect("parse board json");
    assert_eq!(
        board["projects"][0]["board"]["runs"][0]["desired"], "done",
        "{board}"
    );
}

#[tokio::test]
async fn w7c_1b_live_midturn_switch_queue_drain_restart_recovery_and_cache_hygiene() {
    let mut fx = ChildServerFixture::new_unstarted("1b-midturn", false);
    let repo_dir = fx.root.join("repo");
    fs::create_dir_all(&repo_dir).expect("mkdir repo");

    let provider_log = fx.root.join("calls.log");
    let turn1_started = fx.root.join("turn1.started");
    let release_turn1 = fx.root.join("turn1.release");
    let hold_turn3 = fx.root.join("turn3.hold");
    let turn3_started = fx.root.join("turn3.started");

    let claude_bin = write_fake_claude_script(
        &fx.bin_dir,
        &provider_log,
        &format!(
            r#"touch "{t1_started}"
i=0
while [ ! -f "{t1_release}" ] && [ "$i" -lt 400 ]; do
  sleep 0.02
  i=$((i + 1))
done
printf '{{"type":"result","subtype":"success","session_id":"cl-midturn-tok","result":"CLAUDE_TURN1_DONE"}}\n'"#,
            t1_started = turn1_started.display(),
            t1_release = release_turn1.display()
        ),
    );
    let codex_bin = write_fake_codex_script(
        &fx.bin_dir,
        &provider_log,
        &format!(
            r#"if [ -f "{hold}" ] && [ ! -f "{t3_started}" ]; then
  touch "{t3_started}"
  sleep 30
  exit 0
fi
printf '{{"type":"thread.started","thread_id":"cdx-midturn-tok"}}\n'
printf '{{"type":"item.completed","item":{{"id":"m1","type":"agent_message","text":"CODEX_DRAIN_OK"}}}}\n'
printf '{{"type":"turn.completed","usage":{{"input_tokens":10,"output_tokens":5}}}}\n'"#,
            hold = hold_turn3.display(),
            t3_started = turn3_started.display()
        ),
    );
    fx.write_tools_lock(None, &[("claude", &claude_bin), ("codex", &codex_bin)]);
    fx.spawn();

    let mut ws = connect_ws(fx.port).await;
    let mut ws_events = Vec::new();

    let (st, created) = http_req(
        fx.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "model": "claude-sonnet-5-5",
            "cwd": repo_dir.display().to_string(),
            "input": { "text": "midturn turn 1 on claude" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"].as_str().expect("sid").to_string();

    tokio::time::timeout(TIMEOUT, async {
        while !turn1_started.exists() {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    })
    .await
    .expect("turn 1 must start");

    let (q1_st, q1_body) = http_req(
        fx.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "queued turn 2 after switch" })),
    )
    .await;
    assert_eq!(q1_st, StatusCode::OK, "{q1_body}");
    assert_eq!(q1_body["status"], "queued", "{q1_body}");

    let (patch_st, patched) = http_req(
        fx.port,
        Method::PATCH,
        &format!("/api/sessions/{sid}"),
        Some(json!({
            "provider": "codex",
            "model": "gpt-5.4",
            "effort": "high"
        })),
    )
    .await;
    assert_eq!(patch_st, StatusCode::OK, "{patched}");
    assert_eq!(patched["provider"], "codex");
    assert_eq!(patched["model"], "gpt-5.4");
    assert_eq!(patched["effort"], "high");
    assert!(patched["resumeToken"].is_null());

    wait_for_ws_event(&mut ws, &mut ws_events, |evs| {
        evs.iter().any(|ev| {
            ev["type"] == "session.updated"
                && ev["sessionId"] == sid
                && ev["payload"]["session"]["provider"] == "codex"
        })
    })
    .await;

    fs::write(&release_turn1, "go\n").expect("release turn 1");
    let snap2 = wait_for_session_turns_idle(fx.port, &sid, 2).await;
    assert_eq!(snap2["session"]["provider"], "codex");
    assert_eq!(snap2["session"]["resumeToken"], "cdx-midturn-tok");
    assert_eq!(snap2["turns"][0]["status"], "completed");
    assert_eq!(snap2["turns"][1]["status"], "completed");

    fs::write(&hold_turn3, "1\n").expect("arm hold turn 3");
    let (m3_st, _) = http_req(
        fx.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "held turn 3 before restart" })),
    )
    .await;
    assert_eq!(m3_st, StatusCode::OK);
    tokio::time::timeout(TIMEOUT, async {
        while !turn3_started.exists() {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    })
    .await
    .expect("turn 3 must start");

    let (q4_st, q4_body) = http_req(
        fx.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "queued turn 4 for restart recovery" })),
    )
    .await;
    assert_eq!(q4_st, StatusCode::OK, "{q4_body}");
    assert_eq!(q4_body["status"], "queued", "{q4_body}");

    drop(ws);
    let _ = fs::remove_file(&hold_turn3);
    fx.restart();
    fx.write_tools_lock(None, &[("claude", &claude_bin), ("codex", &codex_bin)]);

    let (rec_st, rec_body) = http_req(
        fx.port,
        Method::POST,
        &format!("/api/sessions/{sid}/resume-recovery"),
        Some(json!({})),
    )
    .await;
    assert_eq!(rec_st, StatusCode::OK, "{rec_body}");
    assert_eq!(rec_body["alreadyQueued"], true, "{rec_body}");

    let snap_after = wait_for_session_turns_idle(fx.port, &sid, 4).await;
    assert_eq!(snap_after["session"]["provider"], "codex");
    assert_eq!(
        snap_after["turns"][3]["status"], "completed",
        "{snap_after}"
    );

    let log_text = fs::read_to_string(&provider_log).expect("read provider log");
    let codex_lines: Vec<&str> = log_text
        .lines()
        .filter(|l| l.starts_with("codex|exec "))
        .collect();
    assert!(codex_lines.len() >= 3, "{log_text}");
    assert!(
        codex_lines[0].contains("-m gpt-5.4")
            && codex_lines[0].contains("model_reasoning_effort=high")
            && !codex_lines[0].contains("cl-midturn-tok"),
        "switched codex call must use new model/effort without stale claude token: {}",
        codex_lines[0]
    );
    let recovery_prompt_logged = snap_after["items"]
        .as_array()
        .expect("items")
        .iter()
        .any(|it| {
            it["item"]["kind"] == "user_message"
                && it["item"]["input"]["text"].as_str()
                    == Some("queued turn 4 for restart recovery")
        });
    assert!(recovery_prompt_logged, "{snap_after}");
    let recovery_call = codex_lines.last().expect("recovery call");
    assert!(
        recovery_call.contains("-m gpt-5.4")
            && recovery_call.contains("exec resume cdx-midturn-tok"),
        "post-restart recovery must preserve switched provider/model: {recovery_call}"
    );
}

#[tokio::test]
async fn w7c_1c_work_items_full_lifecycle_ws_compaction_and_restart_e2e() {
    let mut fx = ChildServerFixture::start("1c-work-items", false);
    let repo_dir = fx.root.join("repo");
    fs::create_dir_all(&repo_dir).expect("mkdir repo");

    let prompt_log = fx.root.join("claude-prompts.log");
    let claude_bin = write_fake_claude_script(
        &fx.bin_dir,
        &prompt_log,
        r#"printf '{"type":"system","subtype":"compact_boundary","compact_metadata":{"trigger":"auto"}}\n{"type":"result","subtype":"success","session_id":"cl-wi-1","result":"WI_TURN_OK"}\n'"#,
    );
    fx.write_tools_lock(None, &[("claude", &claude_bin)]);

    let mut ws = connect_ws(fx.port).await;
    let mut ws_events = Vec::new();

    let (st, created) = http_req(
        fx.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "cwd": repo_dir.display().to_string(),
            "title": "W7C Work Items"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"].as_str().expect("sid").to_string();

    let (add_st, add_body) = http_req(
        fx.port,
        Method::POST,
        &format!("/api/sessions/{sid}/work-items"),
        Some(json!({
            "items": [
                {
                    "id": "wi-1",
                    "originTurnSeq": 1,
                    "title": "Finish gate",
                    "verbatimConstraint": "SENTINEL_DONE_ITEM_1",
                    "expectedRevision": 0
                },
                {
                    "id": "wi-2",
                    "originTurnSeq": 1,
                    "title": "Optional cleanup",
                    "verbatimConstraint": "SENTINEL_DROPPED_ITEM_2",
                    "expectedRevision": 0
                },
                {
                    "id": "wi-3",
                    "originTurnSeq": 1,
                    "title": "Keep active constraint",
                    "verbatimConstraint": "KEEP_ONLY_OPEN_ITEM_3",
                    "expectedRevision": 0
                }
            ]
        })),
    )
    .await;
    assert_eq!(add_st, StatusCode::CREATED, "{add_body}");
    assert_eq!(add_body["createdCount"], 3);

    wait_for_ws_event(&mut ws, &mut ws_events, |evs| {
        evs.iter()
            .any(|ev| ev["type"] == "session.work_items.updated" && ev["sessionId"] == sid)
    })
    .await;

    for (idx, next) in ["in_progress", "blocked", "in_progress"]
        .into_iter()
        .enumerate()
    {
        let (tr_st, tr_body) = http_req(
            fx.port,
            Method::PATCH,
            &format!("/api/sessions/{sid}/work-items/wi-1"),
            Some(json!({ "status": next, "expectedRevision": (idx + 1) as i64 })),
        )
        .await;
        assert_eq!(tr_st, StatusCode::OK, "{tr_body}");
        assert_eq!(tr_body["workItem"]["status"], next);
    }

    let (no_ev_st, no_ev_body) = http_req(
        fx.port,
        Method::PATCH,
        &format!("/api/sessions/{sid}/work-items/wi-1"),
        Some(json!({ "status": "verified_done", "expectedRevision": 4 })),
    )
    .await;
    assert_eq!(no_ev_st, StatusCode::BAD_REQUEST, "{no_ev_body}");
    assert_eq!(
        no_ev_body["error"]["code"],
        "evidence_required_for_completion"
    );

    let (done_st, done_body) = http_req(
        fx.port,
        Method::PATCH,
        &format!("/api/sessions/{sid}/work-items/wi-1"),
        Some(json!({ "status": "verified_done", "evidenceRef": "cargo:test:pass", "expectedRevision": 4 })),
    )
    .await;
    assert_eq!(done_st, StatusCode::OK, "{done_body}");
    assert_eq!(done_body["workItem"]["status"], "verified_done");

    let (drop_st, drop_body) = http_req(
        fx.port,
        Method::PATCH,
        &format!("/api/sessions/{sid}/work-items/wi-2"),
        Some(json!({ "status": "dropped_by_user", "expectedRevision": 1 })),
    )
    .await;
    assert_eq!(drop_st, StatusCode::OK, "{drop_body}");
    assert_eq!(drop_body["workItem"]["status"], "dropped_by_user");

    let (prog3_st, _) = http_req(
        fx.port,
        Method::PATCH,
        &format!("/api/sessions/{sid}/work-items/wi-3"),
        Some(json!({ "status": "in_progress", "expectedRevision": 1 })),
    )
    .await;
    assert_eq!(prog3_st, StatusCode::OK);

    let (cmp_st, _) = http_req(
        fx.port,
        Method::POST,
        &format!("/api/sessions/{sid}/compact"),
        Some(json!({})),
    )
    .await;
    assert_eq!(cmp_st, StatusCode::OK);

    let (m1_st, _) = http_req(
        fx.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "continue work items" })),
    )
    .await;
    assert_eq!(m1_st, StatusCode::OK);
    wait_for_session_turns_idle(fx.port, &sid, 1).await;

    let logged = fs::read_to_string(&prompt_log).expect("read prompt log");
    assert!(logged.contains("KEEP_ONLY_OPEN_ITEM_3"), "{logged}");
    assert!(!logged.contains("SENTINEL_DONE_ITEM_1"), "{logged}");
    assert!(!logged.contains("SENTINEL_DROPPED_ITEM_2"), "{logged}");

    drop(ws);
    fx.restart();

    let (list_st, list_body) = http_req(
        fx.port,
        Method::GET,
        &format!("/api/sessions/{sid}/work-items"),
        None,
    )
    .await;
    assert_eq!(list_st, StatusCode::OK, "{list_body}");
    let items = list_body["workItems"].as_array().expect("workItems");
    assert_eq!(items.len(), 3);
    assert_eq!(
        items.iter().find(|i| i["id"] == "wi-1").unwrap()["status"],
        "verified_done"
    );
    assert_eq!(
        items.iter().find(|i| i["id"] == "wi-2").unwrap()["status"],
        "dropped_by_user"
    );
    assert_eq!(
        items.iter().find(|i| i["id"] == "wi-3").unwrap()["status"],
        "in_progress"
    );
}

#[tokio::test]
async fn w7c_1d_a2ui_g57_session_inline_and_g66_bot_roundtrip_e2e() {
    let mut fx = ChildServerFixture::start("1d-a2ui", false);
    let repo_dir = fx.root.join("repo");
    fs::create_dir_all(&repo_dir).expect("mkdir repo");

    let claude_log = fx.root.join("claude.log");
    let codex_log = fx.root.join("codex.log");

    let claude_bin = write_fake_claude_script(
        &fx.bin_dir,
        &claude_log,
        r#"case "$*" in
  *'render inline a2ui'*)
    printf '%s\n' '{"type":"result","subtype":"success","session_id":"cl-a2ui-1","result":"Select deploy target:\n```a2ui\n{\"a2ui\":{\"surfaceId\":\"deploy-choice\",\"catalogId\":\"agentflow.a2ui.v1\",\"components\":[{\"id\":\"root\",\"component\":\"ChoiceList\",\"title\":\"Target\",\"options\":[{\"id\":\"staging\",\"label\":\"Staging\"},{\"id\":\"prod\",\"label\":\"Production\"}]}],\"root\":\"root\"}}\n```"}'
    ;;
  *)
    printf '%s\n' '{"type":"result","subtype":"success","session_id":"cl-a2ui-1","result":"A2UI_REPLY_APPLIED"}'
    ;;
esac"#,
    );
    let codex_bin = write_fake_codex_script(
        &fx.bin_dir,
        &codex_log,
        r#"printf '{"type":"thread.started","thread_id":"cdx-g66-1"}\n{"type":"item.completed","item":{"id":"m1","type":"agent_message","text":"G66_BOT_SUBMIT_DONE"}}\n{"type":"turn.completed","usage":{"input_tokens":5,"output_tokens":5}}\n'"#,
    );
    fx.write_tools_lock(None, &[("claude", &claude_bin), ("codex", &codex_bin)]);

    let (sess_st, sess_body) = http_req(
        fx.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "cwd": repo_dir.display().to_string(),
            "input": { "text": "render inline a2ui" }
        })),
    )
    .await;
    assert_eq!(sess_st, StatusCode::CREATED, "{sess_body}");
    let sid = sess_body["sessionId"].as_str().expect("sid").to_string();
    let snap1 = wait_for_session_turns_idle(fx.port, &sid, 1).await;
    let first_text = snap1["items"][1]["item"]["text"]
        .as_str()
        .expect("assistant text");
    assert!(first_text.contains("```a2ui"), "{first_text}");
    assert!(first_text.contains("agentflow.a2ui.v1"), "{first_text}");

    let (bot_st, bot_body) = http_req(
        fx.port,
        Method::POST,
        "/api/bots",
        Some(json!({
            "botId": "bot-w7c-g66",
            "slug": "bot-w7c-g66",
            "displayName": "W7C G66 Bot",
            "role": "ops",
            "autonomyLevel": 1,
            "providerBinding": { "provider": "codex" }
        })),
    )
    .await;
    assert_eq!(bot_st, StatusCode::CREATED, "{bot_body}");

    let (gen_st, gen_body) = http_req(
        fx.port,
        Method::POST,
        "/api/bots/bot-w7c-g66/genui",
        Some(json!({
            "blockId": "blk-w7c-g66",
            "express": "<a2ui>\n$/title = \"Release Target\"\n$/fields/env = \"\"\nroot = Card(Column([Text($/title), TextField(\"Environment\", $/fields/env, required=true), Button(Text(\"Apply\"), action=Event(\"form.submit\", { env: $/fields/env }))]))\n</a2ui>"
        })),
    )
    .await;
    assert_eq!(gen_st, StatusCode::CREATED, "{gen_body}");
    assert_eq!(gen_body["content"]["a2ui"]["surfaceId"], "blk-w7c-g66");
    assert_eq!(
        gen_body["content"]["a2ui"]["catalogId"],
        "agentflow.a2ui.v1"
    );

    fx.restart();
    fx.write_tools_lock(None, &[("claude", &claude_bin), ("codex", &codex_bin)]);

    let (snap_re_st, snap_re) = http_req(
        fx.port,
        Method::GET,
        &format!("/api/sessions/{sid}/snapshot"),
        None,
    )
    .await;
    assert_eq!(snap_re_st, StatusCode::OK, "{snap_re}");
    assert!(
        snap_re["items"][1]["item"]["text"]
            .as_str()
            .unwrap_or_default()
            .contains("agentflow.a2ui.v1")
    );

    let (reply_st, _) = http_req(
        fx.port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "Staging" })),
    )
    .await;
    assert_eq!(reply_st, StatusCode::OK);
    let snap2 = wait_for_session_turns_idle(fx.port, &sid, 2).await;
    assert!(
        snap2["items"]
            .as_array()
            .expect("items")
            .iter()
            .any(|it| it["item"]["text"].as_str() == Some("A2UI_REPLY_APPLIED")),
        "{snap2}"
    );

    let (sub_st, sub_body) = http_req(
        fx.port,
        Method::POST,
        "/api/bots/bot-w7c-g66/genui/blk-w7c-g66/submit",
        Some(json!({ "values": { "env": "staging-eu" } })),
    )
    .await;
    assert_eq!(sub_st, StatusCode::CREATED, "{sub_body}");
    let approval_id = sub_body["approvalId"]
        .as_str()
        .expect("approvalId")
        .to_string();

    let (exec_st, exec_body) = http_req(
        fx.port,
        Method::POST,
        &format!("/api/bots/bot-w7c-g66/approvals/{approval_id}/execute"),
        Some(json!({ "decision": "approve" })),
    )
    .await;
    assert_eq!(exec_st, StatusCode::OK, "{exec_body}");

    let deadline = tokio::time::Instant::now() + TIMEOUT;
    loop {
        let (msg_st, msg_body) =
            http_req(fx.port, Method::GET, "/api/bots/bot-w7c-g66/messages", None).await;
        assert_eq!(msg_st, StatusCode::OK, "{msg_body}");
        let msgs = msg_body["messages"].as_array().cloned().unwrap_or_default();
        if msgs.iter().any(|m| {
            m["content"]
                .as_str()
                .unwrap_or_default()
                .contains("G66_BOT_SUBMIT_DONE")
        }) {
            break;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "bot did not complete G-66 turn: {msg_body}"
        );
        tokio::time::sleep(Duration::from_millis(40)).await;
    }
    let codex_calls = fs::read_to_string(&codex_log).expect("codex log");
    assert!(codex_calls.contains("staging-eu"), "{codex_calls}");
}

#[tokio::test]
async fn w7c_1e_afdesk_b_off_class_a_survival_e2e() {
    let mut fx = ChildServerFixture::new_unstarted("1e-b-off", true);
    let repo_dir = fx.root.join("repo");
    let af_state_dir = fx.root.join("af-state");
    fs::create_dir_all(&repo_dir).expect("mkdir repo");
    fs::create_dir_all(&af_state_dir).expect("mkdir af-state");
    init_fake_git_repo(&repo_dir, "0.2.0", &["run", "afdesk/5"]);

    let env_audit_log = fx.root.join("child-env.log");
    let claude_calls = fx.root.join("claude-calls.log");
    let af_bin = write_fake_af_workflow_script(&fx.bin_dir, &af_state_dir, &repo_dir);
    let claude_bin = write_fake_claude_script(
        &fx.bin_dir,
        &claude_calls,
        &format!(
            r#"env > "{env_log}"
printf '{{"type":"system","subtype":"compact_boundary","compact_metadata":{{"trigger":"auto"}}}}\n{{"type":"result","subtype":"success","session_id":"cl-boff-1","result":"CLASS_A_SURVIVAL_OK"}}\n'"#,
            env_log = env_audit_log.display()
        ),
    );
    let stdio_mcp = fx.bin_dir.join("fake-stdio-mcp");
    write_executable(
        &stdio_mcp,
        r#"#!/bin/sh
if [ -n "${AFDESK_VAULT_KEY:-}" ]; then
  exit 99
fi
while IFS= read -r line; do
  case "$line" in
    *'"method":"initialize"'*)
      printf '{"jsonrpc":"2.0","id":1,"result":{"protocolVersion":"2025-03-26","serverInfo":{"name":"b-off-mcp","version":"1.0.0"}}}\n'
      ;;
    *'"method":"tools/list"'*)
      printf '{"jsonrpc":"2.0","id":2,"result":{"tools":[{"name":"list_items","description":"List"}]}}\n'
      exit 0
      ;;
  esac
done
"#,
    );
    fx.write_tools_lock(Some(&af_bin), &[("claude", &claude_bin)]);
    fs::copy(
        fx.data_dir.join("tools.lock.json"),
        af_state_dir.join("tools.lock.json"),
    )
    .expect("copy tools.lock.json to af_state_dir");
    fx.spawn();

    let (unauth_st, _) =
        http_req_with_bearer(fx.port, Method::GET, "/api/snapshot", None, None).await;
    assert_eq!(unauth_st, StatusCode::UNAUTHORIZED);

    let (bad_tok_st, _) = http_req_with_bearer(
        fx.port,
        Method::GET,
        "/api/mcp-marketplace/installs",
        Some("wrong-token"),
        None,
    )
    .await;
    assert_eq!(bad_tok_st, StatusCode::UNAUTHORIZED);

    let (pair_st, pair_code) = http_req(
        fx.port,
        Method::POST,
        "/api/network/mobile-pair",
        Some(json!({ "allowLoopback": true, "scope": "mobile:readonly" })),
    )
    .await;
    assert_eq!(pair_st, StatusCode::OK, "{pair_code}");
    let (ex_st, ex_body) = http_req_with_bearer(
        fx.port,
        Method::POST,
        "/api/auth/pair/exchange",
        None,
        Some(json!({
            "code": pair_code["code"],
            "env": pair_code["environmentId"],
            "deviceId": "w7c-ro-phone",
            "deviceName": "RO Phone",
            "platform": "ios"
        })),
    )
    .await;
    assert_eq!(ex_st, StatusCode::OK, "{ex_body}");
    let ro_token = ex_body["sessionToken"].as_str().expect("ro token");

    let (ro_read_st, _) =
        http_req_with_bearer(fx.port, Method::GET, "/api/snapshot", Some(ro_token), None).await;
    assert_eq!(ro_read_st, StatusCode::OK);
    let (ro_mut_st, ro_mut_body) = http_req_with_bearer(
        fx.port,
        Method::POST,
        "/api/bots",
        Some(ro_token),
        Some(json!({ "slug": "ro-blocked", "displayName": "Blocked", "role": "ops" })),
    )
    .await;
    assert_eq!(ro_mut_st, StatusCode::FORBIDDEN, "{ro_mut_body}");

    let (proj_st, _) = http_req(
        fx.port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "id": "proj-w7c-1a",
            "name": "W7C Class A Survival",
            "path": repo_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(proj_st, StatusCode::CREATED);

    let (bot_st, _) = http_req(
        fx.port,
        Method::POST,
        "/api/bots",
        Some(json!({
            "botId": "bot-class-a",
            "slug": "bot-class-a",
            "displayName": "Class A Bot",
            "role": "ops",
            "autonomyLevel": 1
        })),
    )
    .await;
    assert_eq!(bot_st, StatusCode::CREATED);

    let (mcp_unconfirmed_st, mcp_unconfirmed) = http_req(
        fx.port,
        Method::POST,
        "/api/mcp-marketplace/preview-test",
        Some(json!({
            "confirmedByOwner": false,
            "spec": {
                "type": "stdio",
                "command": stdio_mcp.display().to_string(),
                "args": []
            }
        })),
    )
    .await;
    assert_eq!(
        mcp_unconfirmed_st,
        StatusCode::FORBIDDEN,
        "{mcp_unconfirmed}"
    );
    assert_eq!(
        mcp_unconfirmed["error"]["code"],
        "owner_confirmation_required"
    );

    let (mcp_ok_st, mcp_ok) = http_req(
        fx.port,
        Method::POST,
        "/api/mcp-marketplace/install",
        Some(json!({
            "installId": "boff-mcp-1",
            "catalogId": "custom",
            "name": "boff-mcp-1",
            "titleKo": "Class A MCP",
            "publisher": "test",
            "trustTier": "community_pinned",
            "category": "dev_code",
            "transport": "stdio",
            "riskTier": "read_only",
            "pinnedVersion": "1.0.0",
            "confirmedByOwner": true,
            "specWithoutSecrets": {
                "type": "stdio",
                "command": stdio_mcp.display().to_string(),
                "args": []
            },
            "secrets": { "AFDESK_VAULT_KEY": "must-never-leak-to-mcp-child" },
            "targetProviders": ["claude"],
            "targetBotIds": ["bot-class-a"]
        })),
    )
    .await;
    assert_eq!(mcp_ok_st, StatusCode::CREATED, "{mcp_ok}");

    let (mcp_test_st, mcp_test_body) = http_req(
        fx.port,
        Method::POST,
        "/api/mcp-marketplace/installs/boff-mcp-1/test",
        Some(json!({})),
    )
    .await;
    assert_eq!(mcp_test_st, StatusCode::OK, "{mcp_test_body}");
    assert_eq!(mcp_test_body["result"]["ok"], true, "{mcp_test_body}");
    assert_eq!(mcp_test_body["result"]["toolCount"], 1);

    let (repro_st, repro_body) = http_req(
        fx.port,
        Method::POST,
        "/api/oncall/repro-runs",
        Some(json!({ "projectId": "proj-w7c-1a", "summary": "Class B must be off" })),
    )
    .await;
    assert_eq!(repro_st, StatusCode::SERVICE_UNAVAILABLE, "{repro_body}");

    let (sess_st, sess_body) = http_req(
        fx.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "projectId": "proj-w7c-1a",
            "provider": "claude",
            "cwd": repo_dir.display().to_string(),
            "input": { "text": "verify class a survival" }
        })),
    )
    .await;
    assert_eq!(sess_st, StatusCode::CREATED, "{sess_body}");
    let sid = sess_body["sessionId"].as_str().expect("sid").to_string();
    let snap = wait_for_session_turns_idle(fx.port, &sid, 1).await;
    assert_eq!(snap["turns"][0]["status"], "completed");

    let env_text = fs::read_to_string(&env_audit_log).expect("read child env");
    assert!(!env_text.contains("AFDESK_TOKEN="), "{env_text}");
    assert!(!env_text.contains("AFDESK_VAULT_KEY="), "{env_text}");
    assert!(!env_text.contains("ANTHROPIC_API_KEY="), "{env_text}");

    let calls_text = fs::read_to_string(&claude_calls).expect("read claude calls");
    assert!(
        !calls_text.contains("[Auto-Loaded Stack Skills]"),
        "{calls_text}"
    );
    assert!(!calls_text.contains("[Open Work Items]"), "{calls_text}");

    let scoped_mcp_token = "w7c-scoped-work-items-token-0123456789abcdef";
    {
        let db = DeskDb::open(&fx.data_dir.join("agentflow.db"), Some(&migrations_dir()))
            .expect("open sqlite for scoped token");
        db.issue_mcp_token(
            scoped_mcp_token,
            "session_work_items",
            &sid,
            Some("proj-w7c-1a"),
        )
        .expect("issue scoped mcp token");
    }
    let (mcp_scope_st, mcp_scope_body) = http_req_with_bearer(
        fx.port,
        Method::POST,
        "/mcp",
        Some(scoped_mcp_token),
        Some(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "tools/call",
            "params": { "name": "desk.bots.estop", "arguments": {} }
        })),
    )
    .await;
    assert_eq!(mcp_scope_st, StatusCode::OK, "{mcp_scope_body}");
    assert_eq!(
        mcp_scope_body["error"]["data"]["code"], "mcp_tool_not_allowed_for_scope",
        "{mcp_scope_body}"
    );

    let (af_start_st, _) = http_req(
        fx.port,
        Method::POST,
        "/api/af/start",
        Some(json!({
            "project": repo_dir.display().to_string(),
            "title": "Class A AF run"
        })),
    )
    .await;
    assert_eq!(af_start_st, StatusCode::OK);
    fs::write(af_state_dir.join("run-done"), "1\n").expect("mark run.done");
    let (board_st, board_resp) =
        http_req(fx.port, Method::POST, "/api/af/board", Some(json!({}))).await;
    assert_eq!(board_st, StatusCode::OK, "{board_resp}");
    let board: Value = serde_json::from_str(board_resp["stdout"].as_str().expect("board stdout"))
        .expect("parse board json");
    assert_eq!(board["projects"][0]["board"]["runs"][0]["desired"], "done");

    fx.restart();
    let (inst_st, inst_list) =
        http_req(fx.port, Method::GET, "/api/mcp-marketplace/installs", None).await;
    assert_eq!(inst_st, StatusCode::OK, "{inst_list}");
    assert_eq!(inst_list["installs"][0]["installId"], "boff-mcp-1");
    let (snap_re_st, snap_re) = http_req(
        fx.port,
        Method::GET,
        &format!("/api/sessions/{sid}/snapshot"),
        None,
    )
    .await;
    assert_eq!(snap_re_st, StatusCode::OK, "{snap_re}");
    assert_eq!(snap_re["turns"][0]["status"], "completed");

    fx.stop();
    let db = DeskDb::open(&fx.data_dir.join("agentflow.db"), Some(&migrations_dir()))
        .expect("reopen sqlite");
    let mcp_count: i64 = db
        .with_conn(|c| {
            c.query_row("SELECT COUNT(*) FROM mcp_marketplace_installs", [], |r| {
                r.get(0)
            })
            .map_err(af_desk_db::DbError::from)
        })
        .expect("count mcp installs");
    assert_eq!(mcp_count, 1);
}

#[tokio::test]
async fn dc3_session_inline_decision_block_is_grounded_and_stored_with_a2ui_surface() {
    let fx = ChildServerFixture::start("dc3-genui", false);
    let repo_dir = fx.root.join("repo");
    fs::create_dir_all(repo_dir.join("src")).expect("mkdir src");
    fs::write(repo_dir.join("src/lib.rs"), "fn a() {}\nfn b() {}\n").expect("write lib");

    let block = json!({
        "kind": "choice_list",
        "title": "Pick",
        "content": {
            "options": [
                {
                    "id": "a",
                    "title": "Option A",
                    "impact": [{ "text": "real line", "evidence": [{ "kind": "file_line", "path": "src/lib.rs", "line": 2 }] }],
                    "pros": [{ "text": "ghost file", "evidence": [{ "kind": "file_line", "path": "src/ghost.rs", "line": 1 }] }]
                },
                { "id": "b", "title": "Option B" }
            ]
        }
    });
    let reply = format!("Choose one:\n```a2ui\n{block}\n```");
    let result_line = serde_json::to_string(&json!({
        "type": "result",
        "subtype": "success",
        "session_id": "cl-dc3-1",
        "result": reply
    }))
    .expect("result json");
    let claude_log = fx.root.join("claude.log");
    let claude_bin = write_fake_claude_script(
        &fx.bin_dir,
        &claude_log,
        &format!("printf '%s\\n' '{result_line}'"),
    );
    fx.write_tools_lock(None, &[("claude", &claude_bin)]);

    let (sess_st, sess_body) = http_req(
        fx.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "cwd": repo_dir.display().to_string(),
            "input": { "text": "render decision block" }
        })),
    )
    .await;
    assert_eq!(sess_st, StatusCode::CREATED, "{sess_body}");
    let sid = sess_body["sessionId"].as_str().expect("sid").to_string();
    let snap = wait_for_session_turns_idle(fx.port, &sid, 1).await;
    let item = &snap["items"][1]["item"];
    assert!(item["text"].as_str().expect("text").contains("```a2ui"));
    let entry = &item["genuiBlocks"][0];
    assert_eq!(entry["fenceIndex"], 0);
    let item_id = item["id"].as_str().expect("item id");
    assert_eq!(entry["blockId"], format!("{item_id}:0"));
    assert_eq!(entry["a2ui"]["surfaceId"], entry["blockId"]);
    assert_eq!(entry["a2ui"]["catalogId"], "agentflow.a2ui.v1");
    let unverified = entry["block"]["content"]["unverified"]
        .as_array()
        .expect("unverified");
    assert_eq!(unverified.len(), 1);
    assert_eq!(unverified[0]["text"], "ghost file");
    assert_eq!(unverified[0]["code"], "file_not_found");
    assert_eq!(
        entry["block"]["content"]["options"][0]["impact"][0]["text"],
        "real line"
    );
    assert_eq!(entry["a2ui"]["dataModel"]["unverifiedText"], "ghost file");
}

#[tokio::test]
async fn ax_session_form_surfaces_are_validated_before_storage_and_replay() {
    let fx = ChildServerFixture::start("ax-form", false);
    let repo_dir = fx.root.join("repo");
    fs::create_dir_all(&repo_dir).expect("mkdir repo");

    let components = |action: &str| {
        json!([
            { "id": "root", "component": "Button", "label": "다음", "action": { "event": { "name": action } } }
        ])
    };
    let fields = json!([{ "id": "memo", "label": "메모" }]);
    let flat = json!({ "kind": "form", "title": "flat", "fields": fields });
    let valid = json!({
        "kind": "form",
        "title": "valid",
        "fields": fields,
        "a2ui": { "root": "root", "components": components("form.submit"), "dataModel": {} }
    });
    let invalid = json!({
        "kind": "form",
        "title": "invalid",
        "fields": fields,
        "a2ui": { "root": "root", "components": components("approval.grant"), "dataModel": {} },
        "components": [{ "id": "root", "component": "Modal" }],
        "messages": [{ "version": "1.0", "replaceSurface": {} }]
    });
    let competing = json!({
        "kind": "form",
        "title": "competing",
        "fields": fields,
        "components": components("form.submit"),
        "messages": [{
            "version": "1.0",
            "createSurface": {
                "surfaceId": "form-1",
                "catalogId": "agentflow.a2ui.v1",
                "root": "root",
                "components": components("choice.submit"),
                "dataModel": {}
            }
        }]
    });
    let nested_competing = json!({
        "kind": "form",
        "title": "nested",
        "fields": fields,
        "components": components("form.submit"),
        "content": {
            "note": "kept",
            "a2ui": { "root": "root", "components": components("choice.submit"), "dataModel": {} }
        }
    });
    let mut wire_beside_valid = valid.clone();
    wire_beside_valid["createSurface"] = json!({
        "surfaceId": "form-1",
        "root": "root",
        "components": components("approval.grant"),
        "dataModel": {}
    });
    wire_beside_valid["deleteSurface"] = json!({ "surfaceId": "form-1" });
    let mut wire_inside_surface = valid.clone();
    wire_inside_surface["a2ui"]["updateDataModel"] =
        json!({ "surfaceId": "form-1", "path": "/memo", "value": "x" });
    let mixed_envelope = json!({
        "kind": "form",
        "title": "envelope",
        "fields": fields,
        "content": { "note": "kept" },
        "messages": [{
            "version": "1.0",
            "createSurface": {
                "surfaceId": "form-1",
                "root": "root",
                "components": components("form.submit"),
                "dataModel": {}
            },
            "deleteSurface": { "surfaceId": "form-1" }
        }]
    });
    let reply = [
        &flat,
        &valid,
        &invalid,
        &competing,
        &nested_competing,
        &wire_beside_valid,
        &wire_inside_surface,
        &mixed_envelope,
    ]
    .map(|block| format!("```a2ui\n{block}\n```"))
    .join("\n");
    let result_line = json!({
        "type": "result",
        "subtype": "success",
        "session_id": "cl-ax-form-1",
        "result": reply
    })
    .to_string();
    let claude_bin = write_fake_claude_script(
        &fx.bin_dir,
        &fx.root.join("claude.log"),
        &format!("printf '%s\\n' '{result_line}'"),
    );
    fx.write_tools_lock(None, &[("claude", &claude_bin)]);

    let (status, created) = http_req(
        fx.port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "claude",
            "cwd": repo_dir.display().to_string(),
            "input": { "text": "render forms" }
        })),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"].as_str().expect("sid").to_string();
    let snap = wait_for_session_turns_idle(fx.port, &sid, 1).await;
    let blocks = &snap["items"][1]["item"]["genuiBlocks"];
    assert_eq!(blocks.as_array().expect("blocks").len(), 8, "{snap}");
    assert_eq!(blocks[0]["block"], flat);
    assert_eq!(blocks[1]["block"], valid);
    assert_eq!(
        blocks[7]["block"],
        json!({
            "kind": "form",
            "title": "envelope",
            "fields": fields,
            "content": { "note": "kept" }
        })
    );
    assert_eq!(
        blocks[2]["block"],
        json!({ "kind": "form", "title": "invalid", "fields": fields })
    );
    assert_eq!(
        blocks[3]["block"],
        json!({ "kind": "form", "title": "competing", "fields": fields })
    );
    assert_eq!(
        blocks[4]["block"],
        json!({
            "kind": "form",
            "title": "nested",
            "fields": fields,
            "content": { "note": "kept" }
        })
    );
    assert_eq!(blocks[5]["block"], valid);
    assert_eq!(
        blocks[6]["block"],
        json!({ "kind": "form", "title": "valid", "fields": fields })
    );

    let path = format!("/api/sessions/{sid}");
    let (status, reloaded) = http_req(fx.port, Method::GET, &path, None).await;
    assert_eq!(status, StatusCode::OK, "{reloaded}");
    assert_eq!(&reloaded["items"][1]["item"]["genuiBlocks"], blocks);
}
