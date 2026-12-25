#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::time::Duration;

use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "bot-subagents-e2e-token-0123456789abcdef";
const TIMEOUT: Duration = Duration::from_secs(12);

struct ChildServerFixture {
    child: Child,
    port: u16,
    root: PathBuf,
    bin_dir: PathBuf,
    extra_env: Vec<(String, String)>,
}

impl Drop for ChildServerFixture {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn write_executable(path: &Path, content: &str) {
    fs::write(path, content).expect("write executable script");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod executable");
}

impl ChildServerFixture {
    async fn start(tag: &str) -> Self {
        Self::start_with_env(tag, &[]).await
    }

    async fn start_with_env(tag: &str, extra_env: &[(&str, &str)]) -> Self {
        let root =
            std::env::temp_dir().join(format!("bot-subagents-{tag}-{}", uuid::Uuid::new_v4()));
        let bin_dir = root.join("bin");
        let home_dir = root.join("home");
        let lock_home = root.join("lock");
        let data_dir = root.join("data");
        fs::create_dir_all(&bin_dir).expect("bin dir");
        fs::create_dir_all(&home_dir).expect("home dir");
        fs::create_dir_all(&lock_home).expect("lock dir");
        fs::create_dir_all(&data_dir).expect("data dir");
        fs::write(
            data_dir.join("settings.json"),
            r#"{"models":{"custom":{"codex":["gpt-6.2"],"cursor":["cursor-fast"]}}}"#,
        )
        .expect("write custom models fixture");

        let token_path = root.join("token.txt");
        fs::write(&token_path, format!("{TEST_TOKEN}\n")).expect("write token");
        fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod token");

        let (child, port) = Self::spawn_server(&root, extra_env);
        let fixture = Self {
            child,
            port,
            root,
            bin_dir,
            extra_env: extra_env
                .iter()
                .map(|(k, v)| (k.to_string(), v.to_string()))
                .collect(),
        };
        fixture.wait_healthy().await;
        fixture
    }

    fn spawn_server(root: &Path, extra_env: &[(&str, &str)]) -> (Child, u16) {
        let bin_dir = root.join("bin");
        let home_dir = root.join("home");
        let lock_home = root.join("lock");
        let data_dir = root.join("data");
        let token_path = root.join("token.txt");
        let stderr_file = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(root.join("server.stderr"))
            .expect("stderr log");
        let mut cmd = af_desk_server::git_env::command_std_without_git_env(env!(
            "CARGO_BIN_EXE_af-desk-server"
        ));
        cmd.env("AFDESK_MIGRATIONS_DIR", migrations_dir())
            .env("HOME", &home_dir)
            .env("PATH", format!("{}:/usr/bin:/bin", bin_dir.display()))
            .env_remove("AFDESK_TEST_PROVIDER_BIN");
        for (k, v) in extra_env {
            cmd.env(k, v);
        }
        let mut child = cmd
            .args([
                "--host",
                "127.0.0.1",
                "--port",
                "0",
                "--token-file",
                token_path.to_str().expect("token path"),
                "--lock-home",
                lock_home.to_str().expect("lock path"),
                "--data-dir",
                data_dir.to_str().expect("data path"),
            ])
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::from(stderr_file))
            .spawn()
            .expect("spawn af-desk-server");

        let stdout = child.stdout.take().expect("stdout pipe");
        let mut reader = BufReader::new(stdout);
        let mut line = String::new();
        let n = reader.read_line(&mut line).expect("read ready line");
        assert!(n > 0, "af-desk-server exited before ready line");
        let ready: Value = serde_json::from_str(line.trim()).expect("parse ready line");
        let port = ready["port"].as_u64().expect("ready port") as u16;
        std::thread::spawn(move || {
            let mut sink = Vec::new();
            let _ = std::io::Read::read_to_end(&mut reader, &mut sink);
        });
        (child, port)
    }

    async fn wait_healthy(&self) {
        let deadline = tokio::time::Instant::now() + TIMEOUT;
        loop {
            if let Ok((StatusCode::OK, _)) = self.request(Method::GET, "/api/health", None).await {
                break;
            }
            assert!(
                tokio::time::Instant::now() < deadline,
                "timed out waiting for health on port {}",
                self.port
            );
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    }

    async fn restart_process(&mut self) -> u32 {
        let old_pid = self.child.id();
        self.child.kill().expect("kill af-desk-server process");
        self.child.wait().expect("reap af-desk-server process");
        let env: Vec<(&str, &str)> = self
            .extra_env
            .iter()
            .map(|(k, v)| (k.as_str(), v.as_str()))
            .collect();
        let (child, port) = Self::spawn_server(&self.root, &env);
        self.child = child;
        self.port = port;
        self.wait_healthy().await;
        assert_ne!(
            self.child.id(),
            old_pid,
            "restart must create a new OS process"
        );
        self.child.id()
    }

    async fn request(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<(StatusCode, Value), String> {
        let (status, raw) = self.request_text(method, path, body).await?;
        let val = serde_json::from_str(&raw).unwrap_or(Value::String(raw));
        Ok((status, val))
    }

    async fn request_text(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
    ) -> Result<(StatusCode, String), String> {
        let socket = TcpStream::connect(("127.0.0.1", self.port))
            .await
            .map_err(|e| e.to_string())?;
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(socket))
            .await
            .map_err(|e| e.to_string())?;
        tokio::spawn(conn);
        let bytes = body
            .map(|v| serde_json::to_vec(&v).expect("serialize body"))
            .unwrap_or_default();
        let mut builder = Request::builder()
            .method(method)
            .uri(path)
            .header("host", format!("127.0.0.1:{}", self.port))
            .header("authorization", format!("Bearer {TEST_TOKEN}"));
        if !bytes.is_empty() {
            builder = builder.header("content-type", "application/json");
        }
        let req = builder
            .body(Full::new(Bytes::from(bytes)))
            .expect("build request");
        let resp = sender.send_request(req).await.map_err(|e| e.to_string())?;
        let status = resp.status();
        let raw = resp
            .into_body()
            .collect()
            .await
            .map_err(|e| e.to_string())?
            .to_bytes();
        Ok((status, String::from_utf8_lossy(&raw).into_owned()))
    }

    async fn api(&self, method: Method, path: &str, body: Option<Value>) -> (StatusCode, Value) {
        self.request(method, path, body)
            .await
            .expect("HTTP request failed")
    }

    async fn wait_bot_messages_terminal(
        &self,
        bot_id: &str,
        expected_content_substr: Option<&str>,
    ) -> Value {
        tokio::time::timeout(TIMEOUT, async {
            loop {
                let (st, chat) = self
                    .api(Method::GET, &format!("/api/bots/{bot_id}/messages"), None)
                    .await;
                assert_eq!(st, StatusCode::OK);
                if let Some(msgs) = chat["messages"].as_array()
                    && let Some(last) = msgs.iter().rev().find(|m| m["role"] == "assistant")
                {
                    let content = last["content"].as_str().unwrap_or("");
                    let still_pending = content == "생각 중…"
                        || content.contains("실행 중…")
                        || content == "1단계 심화 프롬프트 재작성 중…";
                    let matched =
                        expected_content_substr.is_none_or(|needle| content.contains(needle));
                    if !still_pending && (matched || content.starts_with("실행 실패")) {
                        return chat;
                    }
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .expect("timed out waiting for bot message")
    }

    async fn wait_session_idle(&self, session_id: &str, min_turns: usize) -> Value {
        tokio::time::timeout(TIMEOUT, async {
            loop {
                let (st, snap) = self
                    .api(
                        Method::GET,
                        &format!("/api/sessions/{session_id}/snapshot"),
                        None,
                    )
                    .await;
                assert_eq!(st, StatusCode::OK);
                let done_turns = snap["turns"]
                    .as_array()
                    .map(|arr| {
                        arr.iter()
                            .filter(|t| {
                                !matches!(
                                    t["status"].as_str(),
                                    Some("running" | "starting" | "queued")
                                )
                            })
                            .count()
                    })
                    .unwrap_or(0);
                if snap["session"]["status"] == "idle" && done_turns >= min_turns {
                    return snap;
                }
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
        })
        .await
        .expect("timed out waiting for session idle")
    }

    fn finish(mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[tokio::test]
async fn single_subscription_auto_runs_single_pass_without_extra_overhead() {
    let fx = ChildServerFixture::start("single-auto").await;
    let call_log = fx.root.join("codex-calls.log");
    let prompt_log = fx.root.join("codex-prompt.log");
    write_executable(
        &fx.bin_dir.join("codex"),
        &format!(
            "#!/bin/sh\n\
             afm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
             set -eu\n\
             printf 'call\\n' >> \"{}\"\n\
             for arg do last=$arg; done\n\
             printf '%s' \"$last\" > \"{}\"\n\
             printf '%s\\n' '{{\"type\":\"thread.started\",\"thread_id\":\"single-auto-1\"}}'\n\
             printf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"m1\",\"type\":\"agent_message\",\"text\":\"단일 구독 즉시 응답\"}}}}'\n",
            call_log.display(),
            prompt_log.display()
        ),
    );

    let (st, acc) = fx
        .api(
            Method::POST,
            "/api/provider-accounts",
            Some(json!({
                "id": "acc-codex-only",
                "providerKind": "codex",
                "label": "Codex Primary",
                "authMode": "subscription_cli",
                "defaultModel": "gpt-6.2"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{acc}");

    let (st, bot) = fx
        .api(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "single-auto-bot",
                "slug": "single-auto-bot",
                "displayName": "Single Auto Bot",
                "agentHarness": "codex",
                "subagentConfig": {
                    "mode": "auto",
                    "maxConcurrency": 2,
                    "failoverOnLimit": true,
                    "subAgents": []
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot}");
    assert_eq!(bot["bot"]["subagentConfig"]["mode"], "auto");

    let (st, sent) = fx
        .api(
            Method::POST,
            "/api/bots/single-auto-bot/messages",
            Some(json!({ "content": "간단한 요약 요청" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sent}");

    let chat = fx
        .wait_bot_messages_terminal("single-auto-bot", Some("단일 구독 즉시 응답"))
        .await;
    let assistant = &chat["messages"][1];
    assert_eq!(assistant["content"], "단일 구독 즉시 응답");
    assert_eq!(assistant["toolEvents"], json!([]));

    let calls = fs::read_to_string(&call_log).expect("call log");
    assert_eq!(calls.lines().count(), 1);
    let captured_prompt = fs::read_to_string(&prompt_log).expect("prompt log");
    assert!(
        captured_prompt.contains("간단한 요약 요청"),
        "{captured_prompt}"
    );
    assert!(
        !captured_prompt.contains("Available Sub-Agents"),
        "single subscription must not inject subagent roster: {captured_prompt}"
    );
    assert!(
        !captured_prompt.contains("<subagent_plan>"),
        "single subscription must not inject subagent_plan tag: {captured_prompt}"
    );

    fx.finish();
}

#[tokio::test]
async fn manual_subagents_run_in_parallel_persist_tool_events_and_attribute_parent_usage() {
    let fx = ChildServerFixture::start("manual-parallel").await;
    let active_dir = fx.root.join("active");
    let peak_file = fx.root.join("peak.txt");
    let sub_prompts_dir = fx.root.join("sub_prompts");
    let argv_log = fx.root.join("argv.log");
    fs::create_dir_all(&active_dir).expect("active dir");
    fs::create_dir_all(&sub_prompts_dir).expect("sub prompts dir");

    let barrier_done = fx.root.join("barrier.done");
    let barrier_block = |tag: &str| {
        format!(
            "slot=\"{}/{tag}-$$\"\n\
             touch \"$slot\"\n\
             i=0\n\
             cnt=1\n\
             while [ \"$i\" -lt 80 ]; do\n\
               cnt=$(ls -1 \"{}\" | wc -l | tr -d ' ')\n\
               if [ \"$cnt\" -ge 2 ]; then\n\
                 touch \"{}\"\n\
                 break\n\
               fi\n\
               if [ -f \"{}\" ]; then\n\
                 break\n\
               fi\n\
               /bin/sleep 0.05\n\
               i=$((i + 1))\n\
             done\n\
             cnt=$(ls -1 \"{}\" | wc -l | tr -d ' ')\n\
             printf '%s\\n' \"$cnt\" >> \"{}\"\n\
             /bin/sleep 0.10\n\
             rm -f \"$slot\"",
            active_dir.display(),
            active_dir.display(),
            barrier_done.display(),
            barrier_done.display(),
            active_dir.display(),
            peak_file.display()
        )
    };

    write_executable(
        &fx.bin_dir.join("codex"),
        &format!(
            "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
             set -eu\n\
             printf 'codex:%s\\n' \"$*\" >> \"{}\"\n\
             for arg do last=$arg; done\n\
             case \"$last\" in\n\
               *\"[하위 에이전트 분석 결과]\"*)\n\
                 printf '%s\\n' '{{\"type\":\"thread.started\",\"thread_id\":\"synth-1\"}}'\n\
                 printf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"ms\",\"type\":\"agent_message\",\"text\":\"최종 종합 보고: 조사와 검증을 마쳤으며 삭제 작업은 사용자 확인이 필요합니다.<subagent_plan>ignored</subagent_plan>\"}}}}'\n\
                 printf '%s\\n' '{{\"type\":\"turn.completed\",\"usage\":{{\"input_tokens\":120,\"output_tokens\":40}}}}'\n\
                 ;;\n\
               *\"max_depth=1\"*)\n\
                 printf '%s' \"$last\" > \"{}/codex-$$.txt\"\n\
                 {}\n\
                 printf '%s\\n' '{{\"type\":\"thread.started\",\"thread_id\":\"sub-codex-1\"}}'\n\
                 printf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"sc\",\"type\":\"agent_message\",\"text\":\"<subagent_handback>{{\\\"reason\\\":\\\"캐시 삭제 승인 필요\\\",\\\"proposedAction\\\":\\\"rm cache\\\"}}</subagent_handback>\"}}}}'\n\
                 printf '%s\\n' '{{\"type\":\"turn.completed\",\"usage\":{{\"input_tokens\":50,\"output_tokens\":20}}}}'\n\
                 ;;\n\
               *)\n\
                 printf '%s\\n' '{{\"type\":\"thread.started\",\"thread_id\":\"plan-1\"}}'\n\
                 printf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"mp\",\"type\":\"agent_message\",\"text\":\"<subagent_plan>{{\\\"tasks\\\":[{{\\\"slot\\\":0,\\\"task\\\":\\\"로그 조사\\\"}},{{\\\"harness\\\":\\\"agy\\\",\\\"role\\\":\\\"교차 검증\\\",\\\"task\\\":\\\"수치 검증\\\"}},{{\\\"slot\\\":2,\\\"task\\\":\\\"정리 점검\\\"}}]}}</subagent_plan>\"}}}}'\n\
                 printf '%s\\n' '{{\"type\":\"turn.completed\",\"usage\":{{\"input_tokens\":80,\"output_tokens\":30}}}}'\n\
                 ;;\n\
             esac\n",
            argv_log.display(),
            sub_prompts_dir.display(),
            barrier_block("codex")
        ),
    );

    write_executable(
        &fx.bin_dir.join("claude"),
        &format!(
            "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
             set -eu\n\
             printf 'claude:%s\\n' \"$*\" >> \"{}\"\n\
             printf '%s' \"$*\" > \"{}/claude-$$.txt\"\n\
             {}\n\
             printf '%s\\n' '{{\"type\":\"result\",\"result\":\"Claude 보조 조사 완료\",\"usage\":{{\"input_tokens\":210,\"output_tokens\":65}}}}'\n",
            argv_log.display(),
            sub_prompts_dir.display(),
            barrier_block("claude")
        ),
    );

    let agy_rpc_log = fx.root.join("agy-rpc.log");
    write_executable(
        &fx.bin_dir.join("agy"),
        &format!(
            r#"#!/bin/sh
afm=; case " $* " in *" exec "*" - ") afm=exec ;; " -p "*) afm=p; if [ "$#" -gt 1 ]; then case "$2" in --*) ;; *) afm= ;; esac; fi; for afa in "$@"; do case "$afa" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n "$afm" ]; then afi=$(/bin/cat); if [ -z "$afi" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ "$afm" = p ]; then shift; set -- -p "$afi" "$@"; else afn=$#; for afa in "$@"; do shift; afn=$((afn - 1)); [ "$afn" -eq 0 ] || set -- "$@" "$afa"; done; set -- "$@" "$afi"; fi; fi
set -eu
printf 'agy:%s
' "$*" >> "{argv_log}"
if [ "$1" != "acp" ]; then
  echo "unexpected agy args: $*" >&2
  exit 64
fi
{barrier}
while IFS= read -r line; do
  printf '%s
' "$line" >> "{rpc_log}"
  id=$(printf '%s' "$line" | sed -n 's/^{{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1}}}}
' "$id" ;;
    *'"method":"session/new"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"agy-sub-1","modes":{{"availableModes":[{{"id":"default"}},{{"id":"plan"}}]}},"configOptions":[{{"id":"model","options":[{{"value":"gemini-4-neon"}}]}},{{"id":"thought_level","options":[{{"value":"medium"}},{{"value":"high"}}]}}]}}}}\n' "$id" ;;
    *'"method":"session/set_mode"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"modeId":"plan"}}}}
' "$id" ;;
    *'"method":"session/set_config_option"'*)
      case "$line" in
        *'"configId":"mode"'*) printf '{{"jsonrpc":"2.0","id":%s,"result":{{"configOptions":[{{"id":"mode","currentValue":"plan"}}]}}}}
' "$id" ;;
        *) printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}
' "$id" ;;
      esac ;;
    *'"method":"session/prompt"'*)
      printf '%s' "$line" > "{sub_prompts}/agy-$$.txt"
      printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"agy-sub-1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"AGY 교차 검증 완료"}}}}}}}}
'
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn","usage":{{"inputTokens":140,"outputTokens":45}}}}}}
' "$id" ;;
    *'"method":"session/close"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}
' "$id"
      exit 0 ;;
  esac
done
"#,
            argv_log = argv_log.display(),
            rpc_log = agy_rpc_log.display(),
            sub_prompts = sub_prompts_dir.display(),
            barrier = barrier_block("agy")
        ),
    );

    let repo_dir = fx.root.join("project-repo");
    fs::create_dir_all(&repo_dir).expect("repo dir");
    let (st, project) = fx
        .api(
            Method::POST,
            "/api/projects",
            Some(json!({
                "name": "Subagent Project",
                "path": repo_dir
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{project}");
    let project_id = project["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (st, bot) = fx
        .api(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "manual-orch",
                "slug": "manual-orch",
                "displayName": "병렬 총괄",
                "agentHarness": "codex",
                "model": "gpt-6.2",
                "subagentConfig": {
                    "mode": "manual",
                    "maxConcurrency": 2,
                    "failoverOnLimit": true,
                    "subAgents": [
                        {
                            "harness": "claude",
                            "model": "claude-sonnet-5-5",
                            "role": "보조 조사",
                            "effort": "high"
                        },
                        {
                            "harness": "agy",
                            "model": "gemini-4-neon",
                            "role": "교차 검증",
                            "effort": "medium"
                        },
                        {
                            "harness": "codex",
                            "model": "gpt-6.2-sol",
                            "role": "정리 점검",
                            "effort": "low"
                        }
                    ]
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot}");
    assert_eq!(bot["bot"]["subagentConfig"]["mode"], "manual");
    assert_eq!(bot["bot"]["subagentConfig"]["maxConcurrency"], 2);

    let (st, list_resp) = fx.api(Method::GET, "/api/bots", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        list_resp["bots"][0]["subagentConfig"]["subAgents"]
            .as_array()
            .map(Vec::len),
        Some(3)
    );

    let (st, detail_resp) = fx.api(Method::GET, "/api/bots/manual-orch", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        detail_resp["subagentConfig"]["subAgents"][0]["effort"],
        "high"
    );

    let (st, sess) = fx
        .api(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "projectId": project_id,
                "provider": "codex",
                "cwd": repo_dir
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sess}");
    let session_id = sess["sessionId"].as_str().expect("sessionId").to_string();

    let (st, sent) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{session_id}/messages"),
            Some(json!({ "text": "@manual-orch 전체 로그와 지표를 병렬 분석해 줘" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{sent}");

    let snap = fx.wait_session_idle(&session_id, 1).await;
    let assistant_text = snap["items"]
        .as_array()
        .expect("items")
        .iter()
        .filter(|rec| rec["item"]["kind"] == "assistant_message")
        .find_map(|rec| rec["item"]["text"].as_str())
        .expect("session assistant reply");
    assert!(
        assistant_text.contains("최종 종합 보고"),
        "{assistant_text}"
    );
    assert!(
        !assistant_text.contains("<subagent_plan>"),
        "{assistant_text}"
    );
    assert!(
        !assistant_text.contains("<subagent_handback>"),
        "{assistant_text}"
    );

    let (st, bot_msgs) = fx
        .api(Method::GET, "/api/bots/manual-orch/messages", None)
        .await;
    assert_eq!(st, StatusCode::OK);
    let bot_reply = &bot_msgs["messages"][1];
    assert!(
        !bot_reply["content"]
            .as_str()
            .unwrap_or("")
            .contains("<subagent_plan>")
    );
    let tool_events = bot_reply["toolEvents"].as_array().expect("toolEvents");
    assert_eq!(tool_events.len(), 3, "{tool_events:?}");

    assert_eq!(tool_events[0]["kind"], "subagent");
    assert_eq!(tool_events[0]["provider"], "claude");
    assert_eq!(tool_events[0]["model"], "claude-sonnet-5-5");
    assert_eq!(tool_events[0]["detail"], "claude · claude-sonnet-5-5");
    assert_eq!(tool_events[0]["status"], "done");

    assert_eq!(tool_events[1]["kind"], "subagent");
    assert_eq!(tool_events[1]["provider"], "agy");
    assert_eq!(tool_events[1]["model"], "gemini-4-neon");
    assert_eq!(tool_events[1]["detail"], "agy · gemini-4-neon");
    assert_eq!(tool_events[1]["status"], "error");
    assert!(
        tool_events[1]["summary"]
            .as_str()
            .unwrap_or("")
            .contains("Antigravity (agy) does not enforce read-only or unattended ACP"),
        "{:?}",
        tool_events[1]
    );

    assert_eq!(tool_events[2]["kind"], "subagent");
    assert_eq!(tool_events[2]["provider"], "codex");
    assert_eq!(tool_events[2]["model"], "gpt-6.2-sol");
    assert_eq!(tool_events[2]["detail"], "codex · gpt-6.2-sol");
    assert_eq!(tool_events[2]["status"], "handed_back");
    assert!(
        tool_events[2]["summary"]
            .as_str()
            .unwrap_or("")
            .contains("캐시 삭제 승인 필요"),
        "{:?}",
        tool_events[2]
    );
    for ev in tool_events {
        assert!(!ev["summary"].as_str().unwrap_or("").contains("0단계"));
    }

    let peaks: Vec<usize> = fs::read_to_string(&peak_file)
        .expect("peak file")
        .lines()
        .filter_map(|l| l.trim().parse::<usize>().ok())
        .collect();
    assert_eq!(
        peaks.len(),
        2,
        "only claude and codex subagents ran: {peaks:?}"
    );
    let max_peak = peaks.into_iter().max().unwrap_or(0);
    assert_eq!(max_peak, 2, "expected parallel concurrency bounded to 2");

    for entry in fs::read_dir(&sub_prompts_dir).expect("read sub prompts") {
        let content = fs::read_to_string(entry.expect("entry").path()).expect("read sub prompt");
        assert!(
            !content.contains("Available Sub-Agents"),
            "depth=1 subagent must not receive subagent roster: {content}"
        );
    }

    let argv_all = fs::read_to_string(&argv_log).expect("argv log");
    assert!(
        argv_all.contains("claude:")
            && argv_all.contains("--model claude-sonnet-5-5")
            && argv_all.contains("--effort high"),
        "{argv_all}"
    );
    assert!(
        !argv_all.contains("agy:"),
        "read-only agy subagent must never spawn ACP: {argv_all}"
    );
    assert!(
        !agy_rpc_log.exists(),
        "read-only agy subagent must produce zero ACP RPC traffic"
    );
    assert!(
        argv_all.contains("codex:")
            && argv_all.contains("-m gpt-6.2-sol")
            && argv_all.contains("model_reasoning_effort=low"),
        "{argv_all}"
    );

    let (st, csv_body) = fx
        .request_text(Method::GET, "/api/usage/export.csv", None)
        .await
        .expect("csv export");
    assert_eq!(st, StatusCode::OK);
    let subagent_rows: Vec<&str> = csv_body
        .lines()
        .filter(|line| line.contains(&session_id) && line.contains("bot:manual-orch:subagent"))
        .collect();
    assert_eq!(
        subagent_rows.len(),
        2,
        "expected 2 subagent ledger rows under parent session {session_id}: {csv_body}"
    );
    assert!(
        subagent_rows
            .iter()
            .any(|r| r.contains(&project_id) && r.contains(",claude,claude-sonnet-5-5,"))
    );
    assert!(!subagent_rows.iter().any(|r| r.contains(",agy,")));
    assert!(
        subagent_rows
            .iter()
            .any(|r| r.contains(&project_id) && r.contains(",codex,gpt-6.2-sol,"))
    );

    let (st, sess_usage) = fx
        .api(
            Method::GET,
            &format!("/api/usage/sessions/{session_id}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        sess_usage["turns"], 4,
        "plan + 2 subagents + synthesis: {sess_usage}"
    );

    fx.finish();
}

#[tokio::test]
async fn failover_on_limit_switches_to_backup_on_claude_limit_and_handles_direct_and_estop() {
    let fx = ChildServerFixture::start("failover-limit").await;
    let backup_log = fx.root.join("backup.log");
    let slow_marker = fx.root.join("slow-subagent");

    write_executable(
        &fx.bin_dir.join("claude"),
        r#"#!/bin/sh
set -eu
printf '%s\n' '{"type":"result","is_error":true,"result":"You'\''ve hit your limit · resets 3am"}'
exit 0
"#,
    );

    write_executable(
        &fx.bin_dir.join("codex"),
        &format!(
            "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
             set -eu\n\
             for arg do last=$arg; done\n\
             if [ -f \"{}\" ]; then\n\
               if printf '%s' \"$last\" | grep -q 'max_depth=1'; then\n\
                 while true; do /bin/sleep 0.05; done\n\
               fi\n\
               printf '%s\\n' '{{\"type\":\"thread.started\",\"thread_id\":\"slow-plan\"}}'\n\
               printf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"sp\",\"type\":\"agent_message\",\"text\":\"<subagent_plan>{{\\\"tasks\\\":[{{\\\"slot\\\":0,\\\"task\\\":\\\"slow task\\\"}}]}}</subagent_plan>\"}}}}'\n\
               exit 0\n\
             fi\n\
             printf '%s\\n' \"$*\" >> \"{}\"\n\
             printf '%s\\n' '{{\"type\":\"thread.started\",\"thread_id\":\"backup-codex-1\"}}'\n\
             printf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"mb\",\"type\":\"agent_message\",\"text\":\"백업 구독으로 정상 응답\"}}}}'\n",
            slow_marker.display(),
            backup_log.display()
        ),
    );

    let agy_failover_marker = fx.root.join("agy-should-not-run");
    write_executable(
        &fx.bin_dir.join("agy"),
        &format!(
            "#!/bin/sh\ntouch '{}'\nexit 64\n",
            agy_failover_marker.display()
        ),
    );

    for acc in [
        json!({
            "id": "acc-claude-main",
            "providerKind": "claude",
            "label": "Claude Main",
            "authMode": "subscription_cli",
            "defaultModel": "claude-sonnet-5-5"
        }),
        json!({
            "id": "acc-codex-backup",
            "providerKind": "codex",
            "label": "Codex Backup",
            "authMode": "subscription_cli",
            "defaultModel": "gpt-6.2"
        }),
    ] {
        let (st, created) = fx
            .api(Method::POST, "/api/provider-accounts", Some(acc))
            .await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
    }

    let (st, bot) = fx
        .api(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "failover-bot",
                "slug": "failover-bot",
                "displayName": "전환 봇",
                "agentHarness": "claude",
                "model": "claude-sonnet-5-5",
                "subagentConfig": {
                    "mode": "auto",
                    "maxConcurrency": 2,
                    "failoverOnLimit": true,
                    "subAgents": []
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot}");

    let (st, _) = fx
        .api(
            Method::POST,
            "/api/bots/failover-bot/messages",
            Some(json!({ "content": "쿼터 초과 시 백업으로 이어서 답해 줘" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);

    let chat = fx.wait_bot_messages_terminal("failover-bot", None).await;
    let assistant = &chat["messages"][1];
    assert_eq!(assistant["phase"], "failed", "{assistant}");
    assert_eq!(
        assistant["reasonCode"], "usage_limit_reached",
        "{assistant}"
    );
    assert!(
        !backup_log.exists(),
        "cross-provider backup codex binary must not be invoked"
    );
    assert!(
        !agy_failover_marker.exists(),
        "agy must never run as auto-failover backup"
    );

    let (st, _) = fx
        .api(
            Method::PATCH,
            "/api/bots/failover-bot",
            Some(json!({
                "agentHarness": "codex",
                "model": "gpt-6.2",
                "subagentConfig": {
                    "mode": "manual",
                    "maxConcurrency": 2,
                    "failoverOnLimit": true,
                    "subAgents": [
                        { "harness": "codex", "model": "gpt-6.2-sol", "role": "느린 작업" }
                    ]
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    fs::write(&slow_marker, "1").expect("enable slow subagent");

    let (st, sent_estop) = fx
        .api(
            Method::POST,
            "/api/bots/failover-bot/messages",
            Some(json!({ "content": "긴 작업 실행" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sent_estop}");
    tokio::time::sleep(Duration::from_millis(120)).await;
    let (st, estop_resp) = fx
        .api(
            Method::POST,
            "/api/bots/estop",
            Some(json!({ "active": true })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{estop_resp}");

    let estop_chat = fx
        .wait_bot_messages_terminal("failover-bot", Some("실행 실패"))
        .await;
    let last_msg = estop_chat["messages"]
        .as_array()
        .expect("messages")
        .last()
        .expect("last message");
    assert!(
        last_msg["content"]
            .as_str()
            .unwrap_or("")
            .contains("실행 실패"),
        "{last_msg}"
    );

    fx.finish();
}

#[tokio::test]
async fn claude_cursor_subagents_preserve_readonly_handback_apikey_env_and_estop_flushes_usage() {
    let fx = ChildServerFixture::start("claude-cur-estop").await;
    let argv_log = fx.root.join("argv.log");
    let env_log = fx.root.join("env.log");
    let planner_prompt_log = fx.root.join("planner-prompt.log");
    let estop_marker = fx.root.join("estop.hang");
    let retired_gemini_marker = fx.root.join("retired-gemini.invoked");

    let data_dir = fx.root.join("data");
    fs::write(
        data_dir.join("secrets.json"),
        r#"{"claude_vault_1":"claude-api-key-test","cur_vault_1":"cur-api-key-test"}"#,
    )
    .expect("write vault secrets");

    for acc in [
        json!({
            "id": "acc-claude-key",
            "providerKind": "claude",
            "label": "Claude Key",
            "authMode": "api_key",
            "vaultSecretRef": "vault:claude_vault_1"
        }),
        json!({
            "id": "acc-cur-key",
            "providerKind": "cursor",
            "label": "Cursor Key",
            "authMode": "api_key",
            "vaultSecretRef": "vault:cur_vault_1"
        }),
    ] {
        let (st, created) = fx
            .api(Method::POST, "/api/provider-accounts", Some(acc))
            .await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
    }

    write_executable(
        &fx.bin_dir.join("codex"),
        &format!(
            "#!/bin/sh\n\
             afm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
             set -eu\n\
             for arg do last=$arg; done\n\
             case \"$last\" in\n\
               *\"[하위 에이전트 분석 결과]\"*)\n\
                 printf '%s\\n' '{{\"type\":\"thread.started\",\"thread_id\":\"synth-go\"}}'\n\
                 printf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"sg\",\"type\":\"agent_message\",\"text\":\"Claude+Cursor 종합 완료\"}}}}'\n\
                 printf '%s\\n' '{{\"type\":\"turn.completed\",\"usage\":{{\"input_tokens\":50,\"output_tokens\":20}}}}'\n\
                 ;;\n\
               *)\n\
                 printf '%s\\n' \"$last\" >> \"{}\"\n\
                 printf '%s\\n' '{{\"type\":\"thread.started\",\"thread_id\":\"plan-go\"}}'\n\
                 printf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"pg\",\"type\":\"agent_message\",\"text\":\"<subagent_plan>{{\\\"tasks\\\":[{{\\\"slot\\\":0,\\\"task\\\":\\\"클로드 조사\\\"}},{{\\\"slot\\\":1,\\\"task\\\":\\\"커서 점검\\\"}}]}}</subagent_plan>\"}}}}'\n\
                 printf '%s\\n' '{{\"type\":\"turn.completed\",\"usage\":{{\"input_tokens\":40,\"output_tokens\":10}}}}'\n\
                 ;;\n\
             esac\n",
            planner_prompt_log.display()
        ),
    );

    write_executable(
        &fx.bin_dir.join("claude"),
        &format!(
            "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
             set -eu\n\
             printf 'claude:%s\\n' \"$*\" >> \"{}\"\n\
             printf 'ANTHROPIC_API_KEY=%s\\n' \"${{ANTHROPIC_API_KEY:-}}\" >> \"{}\"\n\
             if [ -f \"{}\" ]; then\n\
               printf '%s\\n' '{{\"type\":\"result\",\"result\":\"partial claude\",\"usage\":{{\"input_tokens\":300,\"output_tokens\":50,\"thinking_tokens\":10}}}}'\n\
               while true; do /bin/sleep 0.05; done\n\
             fi\n\
             printf '%s\\n' '{{\"type\":\"result\",\"result\":\"<subagent_handback>{{\\\"reason\\\":\\\"쓰기 승인 필요\\\",\\\"proposedAction\\\":\\\"edit config\\\"}}</subagent_handback>\",\"usage\":{{\"input_tokens\":300,\"output_tokens\":50,\"thinking_tokens\":10}}}}'\n",
            argv_log.display(),
            env_log.display(),
            estop_marker.display()
        ),
    );

    write_executable(
        &fx.bin_dir.join("gemini"),
        &format!(
            "#!/bin/sh\n\
             set -eu\n\
             touch \"{}\"\n\
             exit 99\n",
            retired_gemini_marker.display()
        ),
    );

    write_executable(
        &fx.bin_dir.join("cursor"),
        &format!(
            "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
             set -eu\n\
             printf 'cursor:%s\\n' \"$*\" >> \"{}\"\n\
             printf 'CURSOR_API_KEY=%s\\n' \"${{CURSOR_API_KEY:-}}\" >> \"{}\"\n\
             if [ -f \"{}\" ]; then\n\
               printf '%s\\n' '{{\"type\":\"result\",\"result\":\"partial cur\",\"usage\":{{\"input_tokens\":120,\"output_tokens\":30}}}}'\n\
               while true; do /bin/sleep 0.05; done\n\
             fi\n\
             printf '%s\\n' '{{\"conversation_id\":\"cur-s1\",\"result\":\"Cursor 읽기 점검 완료\"}}'\n",
            argv_log.display(),
            env_log.display(),
            estop_marker.display()
        ),
    );

    let (st_rejected, rejected_body) = fx
        .api(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "rejected-oc-bot",
                "slug": "rejected-oc-bot",
                "displayName": "Rejected Bot",
                "agentHarness": "codex",
                "subagentConfig": {
                    "mode": "manual",
                    "maxConcurrency": 1,
                    "failoverOnLimit": false,
                    "subAgents": [
                        { "harness": "opencode", "role": "제거됨" }
                    ]
                }
            })),
        )
        .await;
    assert_eq!(st_rejected, StatusCode::BAD_REQUEST, "{rejected_body}");

    let (st, bot) = fx
        .api(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "go-bot",
                "slug": "go-bot",
                "displayName": "CC Bot",
                "agentHarness": "codex",
                "subagentConfig": {
                    "mode": "manual",
                    "maxConcurrency": 2,
                    "failoverOnLimit": false,
                    "subAgents": [
                        { "harness": "claude", "accountId": "acc-claude-key", "model": "claude-sonnet-5-5", "role": "클로드" },
                        { "harness": "cursor", "accountId": "acc-cur-key", "model": "cursor-fast", "role": "커서" },
                        { "harness": "gemini", "model": "gemini-4-neon", "role": "은퇴 제미니" }
                    ]
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot}");

    let (st, _) = fx
        .api(
            Method::POST,
            "/api/bots/go-bot/messages",
            Some(json!({ "content": "클로드와 커서로 분석해 줘" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);

    let chat = fx
        .wait_bot_messages_terminal("go-bot", Some("Claude+Cursor 종합 완료"))
        .await;
    let tool_events = chat["messages"][1]["toolEvents"]
        .as_array()
        .expect("toolEvents");
    assert_eq!(tool_events.len(), 2, "{tool_events:?}");
    assert_eq!(tool_events[0]["provider"], "claude");
    assert_eq!(tool_events[0]["status"], "handed_back");
    assert_eq!(tool_events[1]["provider"], "cursor");
    assert_eq!(tool_events[1]["status"], "done");
    assert!(!retired_gemini_marker.exists());
    let planner_prompt = fs::read_to_string(&planner_prompt_log).expect("planner prompt log");
    assert!(
        planner_prompt.contains("- slot 0: harness=claude,")
            && planner_prompt.contains("- slot 1: harness=cursor,")
            && !planner_prompt.contains("harness=gemini")
            && !planner_prompt.contains("은퇴 제미니"),
        "{planner_prompt}"
    );

    let argv_text = fs::read_to_string(&argv_log).expect("argv log");
    assert!(
        argv_text.contains("claude:")
            && argv_text.contains(
                "--tools  --permission-mode dontAsk --setting-sources  --no-session-persistence"
            )
            && !argv_text.contains("--dangerously-skip-permissions")
            && argv_text.contains("<subagent_handback>"),
        "{argv_text}"
    );
    assert!(
        argv_text.contains("cursor:")
            && argv_text.contains("--mode plan")
            && argv_text.contains("<subagent_handback>"),
        "{argv_text}"
    );
    let env_text = fs::read_to_string(&env_log).expect("env log");
    assert!(
        env_text.contains("ANTHROPIC_API_KEY=claude-api-key-test"),
        "{env_text}"
    );
    assert!(
        env_text.contains("CURSOR_API_KEY=cur-api-key-test"),
        "{env_text}"
    );

    let (st, sess) = fx
        .api(
            Method::POST,
            "/api/sessions",
            Some(json!({ "provider": "codex", "cwd": fx.root })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sess}");
    let sid = sess["sessionId"].as_str().expect("sid").to_string();

    fs::write(&estop_marker, "1").expect("enable estop hang");
    let (st, _) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "@go-bot 중단 전 사용량 보존 확인" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    tokio::time::timeout(TIMEOUT, async {
        loop {
            let log_now = fs::read_to_string(&argv_log).unwrap_or_default();
            if log_now.matches("claude:").count() >= 2 && log_now.matches("cursor:").count() >= 2 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("subagents started before estop");

    let (st, estop_resp) = fx
        .api(
            Method::POST,
            "/api/bots/estop",
            Some(json!({ "active": true })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{estop_resp}");
    let _ = fx.wait_session_idle(&sid, 1).await;

    let (st, csv_after) = fx
        .request_text(Method::GET, "/api/usage/export.csv", None)
        .await
        .expect("csv");
    assert_eq!(st, StatusCode::OK);
    let sub_rows: Vec<&str> = csv_after
        .lines()
        .filter(|l| l.contains(&sid) && l.contains("bot:go-bot:subagent"))
        .collect();
    assert_eq!(
        sub_rows.len(),
        2,
        "E-Stop must flush already-observed parallel subagent usage to parent session {sid}: {csv_after}"
    );

    fx.finish();
}

#[tokio::test]
async fn subagent_estop_flushes_usage_synchronously_before_idle_without_drop_race() {
    let fx = ChildServerFixture::start("sync-estop-usage").await;
    let claude_emitted = fx.root.join("claude.emitted");
    let cur_emitted = fx.root.join("cur.emitted");

    write_executable(
        &fx.bin_dir.join("codex"),
        "#!/bin/sh\n\
         set -eu\n\
         printf '%s\\n' '{\"type\":\"thread.started\",\"thread_id\":\"plan-sync\"}'\n\
         printf '%s\\n' '{\"type\":\"item.completed\",\"item\":{\"id\":\"ps\",\"type\":\"agent_message\",\"text\":\"<subagent_plan>{\\\"tasks\\\":[{\\\"slot\\\":0,\\\"task\\\":\\\"클로드 측정\\\"},{\\\"slot\\\":1,\\\"task\\\":\\\"커서 측정\\\"}]}</subagent_plan>\"}}'\n\
         printf '%s\\n' '{\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":40,\"output_tokens\":10}}'\n",
    );

    write_executable(
        &fx.bin_dir.join("claude"),
        &format!(
            "#!/bin/sh\n\
             set -eu\n\
             printf '%s\\n' '{{\"type\":\"result\",\"result\":\"partial\",\"usage\":{{\"input_tokens\":300,\"output_tokens\":50,\"thinking_tokens\":10}}}}'\n\
             touch \"{}\"\n\
             while true; do /bin/sleep 0.05; done\n",
            claude_emitted.display()
        ),
    );

    write_executable(
        &fx.bin_dir.join("cursor"),
        &format!(
            "#!/bin/sh\n\
             set -eu\n\
             printf '%s\\n' '{{\"type\":\"result\",\"result\":\"partial cur\",\"usage\":{{\"input_tokens\":120,\"output_tokens\":30}}}}'\n\
             touch \"{}\"\n\
             while true; do /bin/sleep 0.05; done\n",
            cur_emitted.display()
        ),
    );

    let (st, bot) = fx
        .api(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "sync-estop-bot",
                "slug": "sync-estop-bot",
                "displayName": "Sync Estop Bot",
                "agentHarness": "codex",
                "subagentConfig": {
                    "mode": "manual",
                    "maxConcurrency": 2,
                    "failoverOnLimit": false,
                    "subAgents": [
                        { "harness": "claude", "model": "claude-sonnet-5-5", "role": "클로드" },
                        { "harness": "cursor", "model": "cursor-fast", "role": "커서" }
                    ]
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot}");

    let (st, sess) = fx
        .api(
            Method::POST,
            "/api/sessions",
            Some(json!({ "provider": "codex", "cwd": fx.root })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sess}");
    let sid = sess["sessionId"].as_str().expect("sid").to_string();

    let (st, _) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "@sync-estop-bot 동기 사용량 기록 확인" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);

    tokio::time::timeout(TIMEOUT, async {
        while !claude_emitted.exists() || !cur_emitted.exists() {
            tokio::time::sleep(Duration::from_millis(15)).await;
        }
    })
    .await
    .expect("both subagents streamed usage before estop");

    let (st, estop_resp) = fx
        .api(
            Method::POST,
            "/api/bots/estop",
            Some(json!({ "active": true })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{estop_resp}");
    let _ = fx.wait_session_idle(&sid, 1).await;

    let (st, usage) = fx
        .api(Method::GET, &format!("/api/usage/sessions/{sid}"), None)
        .await;
    assert_eq!(st, StatusCode::OK, "{usage}");
    assert_eq!(
        usage["turns"], 3,
        "expected planner + 2 subagents immediately: {usage}"
    );
    assert_eq!(usage["totals"]["inputTokens"], 460, "{usage}");
    assert_eq!(usage["totals"]["outputTokens"], 90, "{usage}");
    assert_eq!(usage["totals"]["reasoningTokens"], 10, "{usage}");

    fx.finish();
}

#[tokio::test]
async fn api_key_without_endpoint_strips_inherited_base_url_env() {
    let fx = ChildServerFixture::start_with_env(
        "strip-base-url",
        &[
            ("ANTHROPIC_BASE_URL", "https://leaked-anthropic.invalid"),
            ("OPENAI_BASE_URL", "https://leaked-openai.invalid"),
            ("OPENAI_API_BASE", "https://leaked-openai-legacy.invalid"),
        ],
    )
    .await;
    let data_dir = fx.root.join("data");
    fs::write(
        data_dir.join("secrets.json"),
        r#"{"claude_key_1":"sk-ant-strip-test","codex_key_1":"sk-openai-strip-test"}"#,
    )
    .expect("write secrets");

    for acc in [
        json!({
            "id": "acc-claude-no-ep",
            "providerKind": "claude",
            "label": "Claude Key No EP",
            "authMode": "api_key",
            "vaultSecretRef": "vault:claude_key_1"
        }),
        json!({
            "id": "acc-codex-no-ep",
            "providerKind": "codex",
            "label": "Codex Key No EP",
            "authMode": "api_key",
            "vaultSecretRef": "vault:codex_key_1"
        }),
    ] {
        let (st, created) = fx
            .api(Method::POST, "/api/provider-accounts", Some(acc))
            .await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
    }

    let env_log = fx.root.join("env.log");
    write_executable(
        &fx.bin_dir.join("claude"),
        &format!(
            "#!/bin/sh\n\
             set -eu\n\
             printf 'claude:KEY=%s|ANTHROPIC_BASE_URL=%s\\n' \"${{ANTHROPIC_API_KEY:-}}\" \"${{ANTHROPIC_BASE_URL:-UNSET}}\" >> \"{}\"\n\
             printf '%s\\n' '{{\"result\":\"claude strip ok\"}}'\n",
            env_log.display()
        ),
    );
    write_executable(
        &fx.bin_dir.join("codex"),
        &format!(
            "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
             set -eu\n\
             for arg do last=$arg; done\n\
             case \"$last\" in\n\
               *\"[하위 에이전트 분석 결과]\"*)\n\
                 printf '%s\\n' '{{\"type\":\"thread.started\",\"thread_id\":\"strip-s\"}}'\n\
                 printf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"ms\",\"type\":\"agent_message\",\"text\":\"strip synthesis ok\"}}}}'\n\
                 ;;\n\
               *\"코덱스 환경 확인\"*)\n\
                 printf 'codex:KEY=%s|OPENAI_BASE_URL=%s|OPENAI_API_BASE=%s\\n' \"${{OPENAI_API_KEY:-}}\" \"${{OPENAI_BASE_URL:-UNSET}}\" \"${{OPENAI_API_BASE:-UNSET}}\" >> \"{}\"\n\
                 printf '%s\\n' '{{\"type\":\"thread.started\",\"thread_id\":\"strip-1\"}}'\n\
                 printf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"m1\",\"type\":\"agent_message\",\"text\":\"codex strip ok\"}}}}'\n\
                 ;;\n\
               *)\n\
                 printf '%s\\n' '{{\"type\":\"thread.started\",\"thread_id\":\"strip-p\"}}'\n\
                 printf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"mp\",\"type\":\"agent_message\",\"text\":\"<subagent_plan>{{\\\"tasks\\\":[{{\\\"slot\\\":0,\\\"task\\\":\\\"클로드 환경 확인\\\"}},{{\\\"slot\\\":1,\\\"task\\\":\\\"코덱스 환경 확인\\\"}}]}}</subagent_plan>\"}}}}'\n\
                 ;;\n\
             esac\n",
            env_log.display()
        ),
    );

    let (st, _) = fx
        .api(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "strip-bot",
                "slug": "strip-bot",
                "displayName": "Strip Bot",
                "agentHarness": "codex",
                "subagentConfig": {
                    "mode": "manual",
                    "maxConcurrency": 2,
                    "failoverOnLimit": false,
                    "subAgents": [
                        { "harness": "claude", "accountId": "acc-claude-no-ep", "role": "클로드" },
                        { "harness": "codex", "accountId": "acc-codex-no-ep", "role": "코덱스" }
                    ]
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, _) = fx
        .api(
            Method::POST,
            "/api/bots/strip-bot/messages",
            Some(json!({ "content": "check api key env strip" })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED);
    let _ = fx
        .wait_bot_messages_terminal("strip-bot", Some("strip synthesis ok"))
        .await;

    let captured = fs::read_to_string(&env_log).expect("env log");
    assert!(
        captured.contains("claude:KEY=sk-ant-strip-test|ANTHROPIC_BASE_URL=UNSET"),
        "{captured}"
    );
    assert!(
        captured
            .contains("codex:KEY=sk-openai-strip-test|OPENAI_BASE_URL=UNSET|OPENAI_API_BASE=UNSET"),
        "{captured}"
    );

    fx.finish();
}

const AGY_ROUTING_FAKE: &str = r#"#!/bin/sh
set -eu
root='@ROOT@'
n=0
if [ -f "$root/agy-count" ]; then read -r n < "$root/agy-count"; fi
n=$((n + 1))
printf '%s\n' "$n" > "$root/agy-count"
url=''
auth=''
mcp() {
  printf 'Authorization: %s\n' "$auth" | curl -q --noproxy '*' -sS -X POST "$url" -H @- -H 'Content-Type: application/json' -H 'Accept: application/json, text/event-stream' -H 'MCP-Protocol-Version: 2025-06-18' --data-binary "$1"
}
while IFS= read -r line; do
  printf '%s\n' "$line" | sed 's/Bearer [0-9a-f]*/Bearer REDACTED/' >> "$root/agy-rpc-$n.log"
  id=$(printf '%s' "$line" | sed -n 's/^{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
  sid="agy-main-$n"
  case "$line" in
    *'"method":"initialize"'*)
      printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"protocolVersion\":1,\"agentCapabilities\":{\"mcpCapabilities\":{\"http\":true}}}}" ;;
    *'"method":"session/new"'*)
      url=$(printf '%s' "$line" | sed -n 's/.*"url":"\([^"]*\)".*/\1/p')
      auth=$(printf '%s' "$line" | sed -n 's/.*"value":"\(Bearer [^"]*\)".*/\1/p')
      printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"sessionId\":\"$sid\",\"modes\":{\"availableModes\":[{\"id\":\"default\"},{\"id\":\"plan\"}]}}}" ;;
    *'"method":"session/set_mode"'*)
      printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"modeId\":\"plan\"}}" ;;
    *'"method":"session/prompt"'*)
      case "$line" in
        *'[하위 에이전트 분석 결과]'*)
          printf '%s\n' "{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{\"sessionId\":\"$sid\",\"update\":{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{\"type\":\"text\",\"text\":\"AGY_SYNTHESIS_DONE\"}}}}" ;;
        *'AGY_TAG_ONLY'*)
          printf '%s\n' "{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{\"sessionId\":\"$sid\",\"update\":{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{\"type\":\"text\",\"text\":\"<subagent_plan>{\\\"tasks\\\":[{\\\"slot\\\":0,\\\"task\\\":\\\"tag delegation\\\"}]}</subagent_plan>AGY_DIRECT_ANSWER\"}}}}" ;;
        *'AGY_DELEGATE'*)
          printf '%s\n' "{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{\"sessionId\":\"$sid\",\"update\":{\"sessionUpdate\":\"tool_call\",\"toolCallId\":\"read-1\",\"title\":\"Read notes.md\",\"kind\":\"read\",\"rawInput\":{\"path\":\"notes.md\"}}}}"
          printf '%s\n' "{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{\"sessionId\":\"$sid\",\"update\":{\"sessionUpdate\":\"tool_call\",\"toolCallId\":\"mcp-call-1\",\"title\":\"Delegate sub-agents\",\"kind\":\"other\",\"_meta\":{\"is_mcp_tool_call\":true,\"mcp\":{\"server\":\"afdesk\",\"tool\":\"delegate_subagents\"}}}}}"
          printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":7001,\"method\":\"session/request_permission\",\"params\":{\"sessionId\":\"$sid\",\"toolCall\":{\"toolCallId\":\"mcp-call-1\",\"title\":\"Delegate sub-agents\",\"kind\":\"other\",\"_meta\":{\"is_mcp_tool_call\":true,\"mcp\":{\"server\":\"afdesk\",\"tool\":\"delegate_subagents\"}}},\"options\":[{\"optionId\":\"allow-once\",\"kind\":\"allow_once\"},{\"optionId\":\"reject-once\",\"kind\":\"reject_once\"}]}}"
          IFS= read -r decision
          printf '%s\n' "$decision" >> "$root/agy-rpc-$n.log"
          case "$decision" in
            *'"optionId":"allow-once"'*)
              listed=$(mcp '{"jsonrpc":"2.0","id":1,"method":"tools/list"}')
              case "$listed" in
                *'"name":"delegate_subagents"'*) ;;
                *) listed='' ;;
              esac
              case "$listed" in
                *'"required":["slot","task"]'*'"required":["tasks"]'*)
                  mcp '{"jsonrpc":"2.0","id":2,"method":"tools/call","params":{"name":"delegate_subagents","arguments":{"tasks":[{"slot":0,"task":"LOG_SCAN_TASK"},{"slot":1,"task":"METRIC_CHECK_TASK"}]}}}' >> "$root/agy-tool-result.log"
                  printf '\n' >> "$root/agy-tool-result.log" ;;
              esac ;;
          esac ;;
      esac
      printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{\"stopReason\":\"end_turn\",\"usage\":{\"inputTokens\":20,\"outputTokens\":5}}}" ;;
    *'"method":"session/close"'*)
      printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{}}"
      exit 0 ;;
    *)
      if [ -n "$id" ]; then printf '%s\n' "{\"jsonrpc\":\"2.0\",\"id\":$id,\"result\":{}}"; fi ;;
  esac
done
"#;

#[tokio::test]
async fn agy_primary_delegates_through_desk_mcp_tool_and_ignores_plan_tags() {
    let fx = ChildServerFixture::start("agy-mcp-routing").await;
    let sub_log = fx.root.join("sub-calls.log");
    write_executable(
        &fx.bin_dir.join("agy"),
        &AGY_ROUTING_FAKE.replace("@ROOT@", &fx.root.display().to_string()),
    );
    write_executable(
        &fx.bin_dir.join("claude"),
        &format!(
            "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
             printf 'claude:%s\\n' \"$*\" >> \"{}\"\n\
             printf '%s\\n' '{{\"type\":\"result\",\"result\":\"CLAUDE_SUB_DONE\",\"usage\":{{\"input_tokens\":30,\"output_tokens\":10}}}}'\n",
            sub_log.display()
        ),
    );
    write_executable(
        &fx.bin_dir.join("codex"),
        &format!(
            "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
             printf 'codex:%s\\n' \"$*\" >> \"{}\"\n\
             printf '%s\\n' '{{\"type\":\"thread.started\",\"thread_id\":\"sub-codex\"}}'\n\
             printf '%s\\n' '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"c1\",\"type\":\"agent_message\",\"text\":\"CODEX_SUB_DONE\"}}}}'\n",
            sub_log.display()
        ),
    );

    let (st, bot) = fx
        .api(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "agy-orch",
                "slug": "agy-orch",
                "displayName": "AGY 총괄",
                "agentHarness": "agy",
                "model": "gemini-4-neon",
                "subagentConfig": {
                    "mode": "manual",
                    "maxConcurrency": 2,
                    "failoverOnLimit": false,
                    "subAgents": [
                        { "harness": "claude", "model": "claude-sonnet-5-5", "role": "로그 조사" },
                        { "harness": "codex", "model": "gpt-6.2-sol", "role": "수치 검증" }
                    ]
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot}");

    let (st, sent) = fx
        .api(
            Method::POST,
            "/api/bots/agy-orch/messages",
            Some(json!({ "content": "AGY_DELEGATE 로그와 지표를 나눠 분석해 줘" })),
        )
        .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{sent}");
    assert_eq!(sent["error"]["code"], "capability_unavailable");
    assert_eq!(sent["error"]["capability"], "providers.agy_read_only");
    assert!(
        !sub_log.exists(),
        "fail-closed agy bot must not spawn subagents"
    );
    assert!(!fx.root.join("agy-rpc-1.log").exists());

    fx.finish();
}

fn process_alive(pid: &str) -> bool {
    let out = std::process::Command::new("/bin/ps")
        .args(["-o", "stat=", "-p", pid])
        .output()
        .expect("run ps");
    let stat = String::from_utf8_lossy(&out.stdout).trim().to_string();
    match out.status.code() {
        Some(0) if !stat.is_empty() => !stat.starts_with('Z'),
        Some(1) if stat.is_empty() && out.stderr.is_empty() => false,
        _ => panic!("ps inspection failed for {pid}: {out:?}"),
    }
}

fn turn_statuses(snap: &Value) -> Vec<(String, String)> {
    snap["turns"]
        .as_array()
        .expect("snapshot turns")
        .iter()
        .map(|t| {
            (
                t["id"].as_str().expect("turn id").to_string(),
                t["status"].as_str().expect("turn status").to_string(),
            )
        })
        .collect()
}

async fn assert_no_relaunch_during(child_pids: &Path, expected: &[String], window: Duration) {
    let deadline = tokio::time::Instant::now() + window;
    while tokio::time::Instant::now() < deadline {
        assert_eq!(
            read_pids(child_pids),
            expected,
            "restart must not relaunch cancelled turn-scoped subagents"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(
        read_pids(child_pids),
        expected,
        "restart must not relaunch cancelled turn-scoped subagents"
    );
}

fn pid_of(entry: &str) -> &str {
    entry.rsplit(':').next().expect("pid entry")
}

fn read_pids(path: &Path) -> Vec<String> {
    fs::read_to_string(path)
        .unwrap_or_default()
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .map(str::to_string)
        .collect()
}

async fn wait_until<F: Fn() -> bool>(what: &str, cond: F) {
    tokio::time::timeout(TIMEOUT, async {
        while !cond() {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .unwrap_or_else(|_| panic!("timed out waiting for {what}"));
}

#[tokio::test]
async fn c56_parent_turn_cancel_stops_turn_scoped_subagents_while_detached_handoff_survives_real_restart()
 {
    let mut fx = ChildServerFixture::start("c56-turn-child-cancel").await;
    let child_pids = fx.root.join("turn-child.pids");
    let detached_pid = fx.root.join("detached.pid");
    let release_detached = fx.root.join("release-detached");

    write_executable(
        &fx.bin_dir.join("codex"),
        "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
         set -eu\n\
         case \"$*\" in\n\
           *c56-spawn-children*) ;;\n\
           *)\n\
             printf '%s\\n' '{\"type\":\"thread.started\",\"thread_id\":\"c56-warm\"}'\n\
             printf '%s\\n' '{\"type\":\"item.completed\",\"item\":{\"id\":\"w\",\"type\":\"agent_message\",\"text\":\"warm ok\"}}'\n\
             printf '%s\\n' '{\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":20,\"output_tokens\":5}}'\n\
             exit 0 ;;\n\
         esac\n\
         printf '%s\\n' '{\"type\":\"thread.started\",\"thread_id\":\"c56-plan\"}'\n\
         printf '%s\\n' '{\"type\":\"item.completed\",\"item\":{\"id\":\"p\",\"type\":\"agent_message\",\"text\":\"<subagent_plan>{\\\"tasks\\\":[{\\\"slot\\\":0,\\\"task\\\":\\\"클로드 하위\\\"},{\\\"slot\\\":1,\\\"task\\\":\\\"커서 하위\\\"}]}</subagent_plan>\"}}'\n\
         printf '%s\\n' '{\"type\":\"turn.completed\",\"usage\":{\"input_tokens\":40,\"output_tokens\":10}}'\n",
    );

    write_executable(
        &fx.bin_dir.join("claude"),
        &format!(
            "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
             set -eu\n\
             prompt=\"$*\"\n\
             case \"$*\" in\n\
               *\"--input-format stream-json\"*) IFS= read -r prompt ;;\n\
             esac\n\
             case \"$prompt\" in\n\
               *\"클로드 하위\"*) ;;\n\
               *\"c56-detached independent work\"*)\n\
                 case \" $* \" in\n\
                   *\"c56-detached independent work\"*)\n\
                     echo argv-prompt >> \"{detached}.rejected\"\n\
                     exit 64 ;;\n\
                   *\" --input-format stream-json \"*) ;;\n\
                   *)\n\
                     echo stdin-mode-missing >> \"{detached}.rejected\"\n\
                     exit 64 ;;\n\
                 esac\n\
                 printf '%s\\n' \"$prompt\" > \"{detached}.prompt\"\n\
                 printf '%s\\n' \"$$\" >> \"{detached}.launches\"\n\
                 printf '%s\\n' \"$$\" > \"{detached}.tmp\"\n\
                 mv \"{detached}.tmp\" \"{detached}\"\n\
                 i=0\n\
                 while [ ! -f \"{release}\" ]; do\n\
                   [ \"$i\" -lt 600 ] || exit 1\n\
                   /bin/sleep 0.05\n\
                   i=$((i + 1))\n\
                 done\n\
                 printf '%s\\n' '{{\"type\":\"result\",\"result\":\"detached done\",\"session_id\":\"c56-detached\",\"usage\":{{\"input_tokens\":77,\"output_tokens\":11}}}}'\n\
                 exit 0 ;;\n\
               *) exit 0 ;;\n\
             esac\n\
             printf 'claude:%s\\n' \"$$\" >> \"{pids}\"\n\
             i=0\n\
             while [ \"$i\" -lt 600 ]; do /bin/sleep 0.05; i=$((i + 1)); done\n",
            detached = detached_pid.display(),
            release = release_detached.display(),
            pids = child_pids.display()
        ),
    );

    write_executable(
        &fx.bin_dir.join("cursor"),
        &format!(
            "#!/bin/sh\n\
             set -eu\n\
             case \"$*\" in\n\
               *\"커서 하위\"*) ;;\n\
               *) exit 0 ;;\n\
             esac\n\
             printf 'cursor:%s\\n' \"$$\" >> \"{pids}\"\n\
             i=0\n\
             while [ \"$i\" -lt 600 ]; do /bin/sleep 0.05; i=$((i + 1)); done\n",
            pids = child_pids.display()
        ),
    );

    let (st, bot) = fx
        .api(
            Method::POST,
            "/api/bots",
            Some(json!({
                "botId": "c56-turn-bot",
                "slug": "c56-turn-bot",
                "displayName": "C56 Turn Bot",
                "agentHarness": "codex",
                "subagentConfig": {
                    "mode": "manual",
                    "maxConcurrency": 2,
                    "failoverOnLimit": false,
                    "subAgents": [
                        { "harness": "claude", "model": "claude-sonnet-5-5", "role": "클로드" },
                        { "harness": "cursor", "model": "cursor-fast", "role": "커서" }
                    ]
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{bot}");

    let repo_dir = fx.root.join("repo");
    fs::create_dir_all(&repo_dir).expect("repo dir");
    fs::write(repo_dir.join("README.md"), "c56\n").expect("seed repo file");
    for args in [
        &["init", "-q", "-b", "main"][..],
        &["add", "README.md"][..],
        &[
            "-c",
            "user.name=c56",
            "-c",
            "user.email=c56@example.invalid",
            "commit",
            "-q",
            "-m",
            "init",
        ][..],
    ] {
        let out = af_desk_server::git_env::command_std_without_git_env("git")
            .args(args)
            .current_dir(&repo_dir)
            .output()
            .expect("run git");
        assert!(out.status.success(), "git {args:?}: {out:?}");
    }

    let (st, sess) = fx
        .api(
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": "codex",
                "role": "agent",
                "autonomy": "supervised",
                "cwd": repo_dir,
                "input": { "text": "c56-warmup parent turn" }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{sess}");
    let parent_sid = sess["sessionId"].as_str().expect("sid").to_string();
    let _ = fx.wait_session_idle(&parent_sid, 1).await;

    let (st, handoff) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{parent_sid}/handoff"),
            Some(json!({ "provider": "claude", "note": "c56-detached independent work" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{handoff}");
    let detached_sid = handoff["sessionId"]
        .as_str()
        .expect("detached sid")
        .to_string();
    let detached_rejected = fx.root.join("detached.pid.rejected");
    wait_until("detached handoff provider start", || {
        detached_pid.exists() || detached_rejected.exists()
    })
    .await;
    assert!(
        !detached_rejected.exists(),
        "supervised handoff must use stream-json stdin without an argv prompt: {:?}",
        fs::read_to_string(&detached_rejected)
    );
    let detached_provider_pid = read_pids(&detached_pid)
        .into_iter()
        .next()
        .expect("detached pid");
    let detached_prompt = fs::read_to_string(fx.root.join("detached.pid.prompt"))
        .expect("detached handoff prompt evidence");
    let detached_frame: Value = serde_json::from_str(detached_prompt.trim())
        .expect("supervised handoff must arrive as one stdin JSON frame");
    assert_eq!(detached_frame["type"], "user", "{detached_frame}");
    assert_eq!(
        detached_frame["message"]["role"], "user",
        "{detached_frame}"
    );
    assert!(
        detached_frame["message"]["content"]
            .as_str()
            .expect("handoff frame content")
            .contains(
                "## What to do next (from the user)\n\nc56-detached independent work\n\nCheck the code's current state"
            ),
        "{detached_frame}"
    );

    let (st, _) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{parent_sid}/messages"),
            Some(json!({ "text": "@c56-turn-bot c56-spawn-children 하위 작업 두 개 시작" })),
        )
        .await;
    assert_eq!(st, StatusCode::OK);
    wait_until("both turn-scoped subagents started", || {
        read_pids(&child_pids).len() >= 2
    })
    .await;
    let turn_children = read_pids(&child_pids);
    let mut slots: Vec<&str> = turn_children
        .iter()
        .map(|e| e.split(':').next().expect("slot tag"))
        .collect();
    slots.sort_unstable();
    assert_eq!(slots, ["claude", "cursor"], "{turn_children:?}");
    for pid in turn_children.iter().map(|e| pid_of(e)) {
        assert!(process_alive(pid), "subagent {pid} must run before cancel");
    }

    let (st, int_resp) = fx
        .api(
            Method::POST,
            &format!("/api/sessions/{parent_sid}/interrupt"),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{int_resp}");
    let parent_after_cancel = fx.wait_session_idle(&parent_sid, 2).await;
    wait_until("turn-scoped subagents stopped after parent cancel", || {
        turn_children.iter().all(|e| !process_alive(pid_of(e)))
    })
    .await;
    let parent_statuses = turn_statuses(&parent_after_cancel);
    assert_eq!(parent_statuses.len(), 2, "{parent_after_cancel}");
    assert_eq!(parent_statuses[0].1, "completed", "{parent_after_cancel}");
    assert!(
        matches!(parent_statuses[1].1.as_str(), "cancelled" | "interrupted"),
        "{parent_after_cancel}"
    );

    assert!(
        process_alive(&detached_provider_pid),
        "detached handoff provider must survive parent cancel"
    );
    let (st, detached_live) = fx
        .api(
            Method::GET,
            &format!("/api/sessions/{detached_sid}/snapshot"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{detached_live}");
    assert_ne!(
        detached_live["session"]["status"]
            .as_str()
            .expect("detached session status"),
        "idle",
        "detached handoff must still be running: {detached_live}"
    );

    fs::write(&release_detached, b"go").expect("release detached");
    let detached_done = fx.wait_session_idle(&detached_sid, 1).await;
    let detached_turns = detached_done["turns"].as_array().expect("detached turns");
    assert_eq!(detached_turns.len(), 1, "{detached_done}");
    assert_eq!(detached_turns[0]["status"], "completed", "{detached_done}");
    let (st, detached_usage) = fx
        .api(
            Method::GET,
            &format!("/api/usage/sessions/{detached_sid}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{detached_usage}");
    assert_eq!(
        detached_usage["totals"]["inputTokens"], 77,
        "{detached_usage}"
    );
    assert_eq!(
        detached_usage["totals"]["outputTokens"], 11,
        "{detached_usage}"
    );

    let (st, parent_usage) = fx
        .api(
            Method::GET,
            &format!("/api/usage/sessions/{parent_sid}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{parent_usage}");
    assert_eq!(parent_usage["totals"]["inputTokens"], 60, "{parent_usage}");
    assert_eq!(parent_usage["totals"]["outputTokens"], 15, "{parent_usage}");

    let server_pid_after = fx.restart_process().await;
    assert!(server_pid_after > 0);

    assert_no_relaunch_during(&child_pids, &turn_children, Duration::from_millis(1500)).await;
    let parent_restored = fx.wait_session_idle(&parent_sid, 2).await;
    assert_eq!(
        turn_statuses(&parent_restored),
        parent_statuses,
        "{parent_restored}"
    );

    let detached_restored = fx.wait_session_idle(&detached_sid, 1).await;
    assert_eq!(
        turn_statuses(&detached_restored),
        turn_statuses(&detached_done),
        "{detached_restored}"
    );
    let (st, detached_usage_restored) = fx
        .api(
            Method::GET,
            &format!("/api/usage/sessions/{detached_sid}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{detached_usage_restored}");
    assert_eq!(detached_usage_restored["totals"], detached_usage["totals"]);
    let (st, parent_usage_restored) = fx
        .api(
            Method::GET,
            &format!("/api/usage/sessions/{parent_sid}"),
            None,
        )
        .await;
    assert_eq!(st, StatusCode::OK, "{parent_usage_restored}");
    assert_eq!(parent_usage_restored["totals"], parent_usage["totals"]);
    assert_no_relaunch_during(&child_pids, &turn_children, Duration::from_millis(300)).await;
    assert_eq!(
        read_pids(&fx.root.join("detached.pid.launches")),
        vec![detached_provider_pid.clone()],
        "restart must not relaunch the completed detached handoff"
    );
    assert!(
        !detached_rejected.exists(),
        "detached handoff must never fall back to an argv prompt"
    );

    fx.finish();
}
