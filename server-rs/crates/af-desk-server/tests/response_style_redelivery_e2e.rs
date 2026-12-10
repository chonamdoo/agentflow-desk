#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use std::sync::Arc;

use af_desk_db::DeskDb;
use af_desk_server::agent_instructions::RESPONSE_STYLE_SECTION_HEADER;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::spawn_server;
use af_desk_server::session_runner::{
    invalidate_session_turn_context, prepare_session_turn_context,
};
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "response-style-redelivery-token-0123456789";
const DEFAULT_STYLE_HEADER: &str = "## 기본 응답 말투 (쉬운 설명 · 간결체)";
const FRIENDLY_STYLE_HEADER: &str = "## 응답 말투 (친근 · 협업형)";
const SUPERSEDES_LINE: &str = "이 말투 지시가 이전 말투 지시를 대체한다.";
const CLEARED_LINE: &str = "이전 말투 지시는 더 이상 적용하지 않는다.";

static SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-style-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn write_executable(path: &Path, body: &str) {
    fs::write(path, body).expect("write script");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod");
}

fn fake_cli_script(provider: &str, calls_dir: &Path) -> String {
    let dir = calls_dir.display();
    let next_call =
        format!("n=$(ls \"{dir}\" | wc -l | tr -d ' ')\nn=$((n+1))\ncall=\"{dir}/call-$n.txt\"\n");
    match provider {
        "claude" => format!(
            "#!/bin/sh\n{next_call}printf '%s\\n' \"$@\" > \"$call\"\n\
             echo '{{\"type\":\"result\",\"subtype\":\"success\",\"session_id\":\"cl-1\",\"result\":\"done\"}}'\n"
        ),
        "codex" => format!(
            "#!/bin/sh\n{next_call}printf '%s\\n' \"$@\" > \"$call\"\n\
             echo '{{\"type\":\"thread.started\",\"thread_id\":\"cx-1\"}}'\n\
             echo '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"m1\",\"type\":\"agent_message\",\"text\":\"done\"}}}}'\n"
        ),
        "agy" => format!(
            "#!/bin/sh\n{next_call}: > \"$call\"\n\
             while IFS= read -r line; do\n\
               id=$(printf '%s' \"$line\" | sed -n 's/^{{\"jsonrpc\":\"2.0\",\"id\":\\([0-9]*\\),.*/\\1/p')\n\
               case \"$line\" in\n\
                 *'\"method\":\"initialize\"'*)\n\
                   printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{\"protocolVersion\":1,\"agentCapabilities\":{{\"loadSession\":true,\"sessionCapabilities\":{{\"resume\":{{}},\"close\":{{}}}}}}}}}}\\n' \"$id\" ;;\n\
                 *'\"method\":\"session/new\"'*|*'\"method\":\"session/resume\"'*|*'\"method\":\"session/load\"'*)\n\
                   printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{\"sessionId\":\"agy-s1\"}}}}\\n' \"$id\" ;;\n\
                 *'\"method\":\"session/prompt\"'*)\n\
                   printf '%s\\n' \"$line\" >> \"$call\"\n\
                   printf '{{\"jsonrpc\":\"2.0\",\"method\":\"session/update\",\"params\":{{\"sessionId\":\"agy-s1\",\"update\":{{\"sessionUpdate\":\"agent_message_chunk\",\"content\":{{\"type\":\"text\",\"text\":\"done\"}}}}}}}}\\n'\n\
                   printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{\"stopReason\":\"end_turn\"}}}}\\n' \"$id\" ;;\n\
                 *'\"method\":\"session/close\"'*)\n\
                   printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{}}}}\\n' \"$id\"\n\
                   exit 0 ;;\n\
                 *'\"id\":'*)\n\
                   printf '{{\"jsonrpc\":\"2.0\",\"id\":%s,\"result\":{{}}}}\\n' \"$id\" ;;\n\
               esac\n\
             done\n"
        ),
        other => panic!("unknown provider {other}"),
    }
}

async fn http_req(
    port: u16,
    method: Method,
    path: &str,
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
    let bytes = body
        .map(|v| serde_json::to_vec(&v).expect("json"))
        .unwrap_or_default();
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TEST_TOKEN}"))
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(bytes)))
        .expect("request");
    let resp = sender.send_request(req).await.expect("send");
    let status = resp.status();
    let raw = resp.into_body().collect().await.expect("body").to_bytes();
    (status, serde_json::from_slice(&raw).unwrap_or(Value::Null))
}

async fn wait_for_session_idle(port: u16, session_id: &str, min_turns_completed: usize) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let (st, snap) = http_req(
            port,
            Method::GET,
            &format!("/api/sessions/{session_id}/snapshot"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{snap}");
        let done_turns = snap["turns"]
            .as_array()
            .map(|turns| {
                turns
                    .iter()
                    .filter(|t| {
                        !matches!(
                            t["status"].as_str(),
                            Some("running" | "starting" | "queued")
                        )
                    })
                    .count()
            })
            .unwrap_or(0);
        if snap["session"]["status"] == "idle" && done_turns >= min_turns_completed {
            return snap;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for session {session_id}: {snap}"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

fn provider_turn_text(provider: &str, capture: &Path) -> String {
    let raw = fs::read_to_string(capture).expect("turn capture");
    if provider != "agy" {
        return raw;
    }
    raw.lines()
        .map(|line| {
            let msg: Value = serde_json::from_str(line).expect("prompt json");
            msg["params"]["prompt"][0]["text"]
                .as_str()
                .expect("prompt text")
                .to_string()
        })
        .collect::<Vec<_>>()
        .join("\n")
}

async fn run_two_turns_with_style_change(provider: &str) -> (String, String, Value) {
    let root = unique_temp_dir(provider);
    let lock_dir = root.join("lock");
    let data_dir = root.join("data");
    let repo_dir = root.join("repo");
    let calls_dir = root.join("calls");
    for dir in [&lock_dir, &data_dir, &repo_dir, &calls_dir] {
        fs::create_dir_all(dir).expect("dir");
    }
    let fake_cli = root.join(format!("fake-{provider}"));
    write_executable(&fake_cli, &fake_cli_script(provider, &calls_dir));

    let cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: TEST_TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.2.0-test".to_string(),
        instance_id: format!("style-redelivery-{provider}"),
        attach_port: None,
        headless_host: true,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server(cfg, None).await.expect("spawn server");
    srv.set_test_provider_bin(Some(fake_cli));
    let port = srv.port();

    let (st, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": provider,
            "text": "첫 질문",
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{provider}: {created}");
    let sid = created["sessionId"].as_str().expect("sid").to_string();
    let first = wait_for_session_idle(port, &sid, 1).await;
    assert!(
        first["session"]["resumeToken"]
            .as_str()
            .is_some_and(|t| !t.is_empty()),
        "{provider}: turn 1 must leave a resume token: {first}"
    );

    let (st, patched) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "responseStyle": { "preset": "friendly" } })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{provider}: {patched}");
    assert_eq!(patched["responseStyle"]["preset"], "friendly");

    let (st, sent) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "두 번째 질문" })),
    )
    .await;
    assert!(st.is_success(), "{provider}: {st} {sent}");
    let second = wait_for_session_idle(port, &sid, 2).await;

    let turn1 = provider_turn_text(provider, &calls_dir.join("call-1.txt"));
    let turn2 = provider_turn_text(provider, &calls_dir.join("call-2.txt"));
    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
    (turn1, turn2, second)
}

#[tokio::test]
async fn changed_response_style_reaches_the_next_resumed_turn_for_all_three_providers() {
    let mut missing = Vec::new();
    for provider in ["claude", "codex", "agy"] {
        let (turn1, turn2, second) = run_two_turns_with_style_change(provider).await;
        assert!(
            turn1.contains(DEFAULT_STYLE_HEADER),
            "{provider}: turn 1 must carry the default response style: {turn1}"
        );
        assert!(
            second["session"]["resumeToken"]
                .as_str()
                .is_some_and(|t| !t.is_empty()),
            "{provider}: turn 2 must stay resumable: {second}"
        );
        if !turn2.contains(FRIENDLY_STYLE_HEADER) {
            missing.push(provider);
            continue;
        }
        assert_eq!(
            turn2.matches(FRIENDLY_STYLE_HEADER).count(),
            1,
            "{provider}: turn 2 carries the new style exactly once: {turn2}"
        );
        assert!(
            !turn2.contains(DEFAULT_STYLE_HEADER),
            "{provider}: turn 2 must not repeat the replaced style: {turn2}"
        );
        assert_eq!(
            turn2.contains(SUPERSEDES_LINE),
            provider != "claude",
            "{provider}: only resumed prompt delivery marks the replacement: {turn2}"
        );
    }
    assert!(
        missing.is_empty(),
        "providers whose resumed turn 2 lacks the friendly response style block: {missing:?}"
    );
}

fn style_prefix(effective_prompt: &str) -> Option<&str> {
    let (header, _) = effective_prompt.split_once("\n\n[User Message]\n")?;
    let start = if header.starts_with(RESPONSE_STYLE_SECTION_HEADER) {
        0
    } else {
        header.find(&format!("\n\n{RESPONSE_STYLE_SECTION_HEADER}"))? + 2
    };
    let rest = &header[start..];
    Some(rest.find("\n\n[").map_or(rest, |end| &rest[..end]))
}

#[tokio::test]
async fn resumed_turn_without_a_recorded_style_hash_treats_the_style_as_changed() {
    let root = unique_temp_dir("restart");
    let data_dir = root.join("data");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("data");
    fs::create_dir_all(&repo_dir).expect("repo");
    let db = Arc::new(
        DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db"),
    );

    for provider in ["claude", "codex", "agy"] {
        let (mut session, _) = db
            .create_session(&json!({
                "provider": provider,
                "role": "worker",
                "cwd": repo_dir.display().to_string(),
            }))
            .expect("session");
        session.resume_token = Some(format!("{provider}-tok-before-restart"));

        let after_restart =
            prepare_session_turn_context(&db, &data_dir, &session, &session.cwd, "재시작 뒤 질문")
                .await;
        if provider == "claude" {
            assert!(
                after_restart
                    .instructions
                    .as_deref()
                    .is_some_and(|inst| inst.contains(DEFAULT_STYLE_HEADER)),
                "claude keeps the style in its every-turn system prompt"
            );
            assert_eq!(style_prefix(&after_restart.effective_prompt), None);
            continue;
        }
        let block = style_prefix(&after_restart.effective_prompt).unwrap_or_else(|| {
            panic!(
                "{provider}: resumed turn with no recorded style hash must resend the style block: {}",
                after_restart.effective_prompt
            )
        });
        assert!(
            block.contains(SUPERSEDES_LINE) && block.contains(DEFAULT_STYLE_HEADER),
            "{provider}: missing hash counts as a change and carries the supersede line: {block}"
        );
        after_restart.commit_turn_context_delivered(session.resume_token.as_deref());

        let unchanged =
            prepare_session_turn_context(&db, &data_dir, &session, &session.cwd, "다음 질문").await;
        let block = style_prefix(&unchanged.effective_prompt).unwrap_or_else(|| {
            panic!(
                "{provider}: a CLI that does not report compaction gets the style every turn: {}",
                unchanged.effective_prompt
            )
        });
        assert!(
            !block.contains(SUPERSEDES_LINE) && block.contains(DEFAULT_STYLE_HEADER),
            "{provider}: an unchanged recorded style repeats without the supersede line: {block}"
        );
    }
    let _ = fs::remove_dir_all(&root);
}

struct PrepareEnv {
    root: PathBuf,
    data_dir: PathBuf,
    db: Arc<DeskDb>,
    cwd: String,
}

impl PrepareEnv {
    fn new(label: &str) -> Self {
        let root = unique_temp_dir(label);
        let data_dir = root.join("data");
        let repo_dir = root.join("repo");
        fs::create_dir_all(&data_dir).expect("data");
        fs::create_dir_all(&repo_dir).expect("repo");
        let db = Arc::new(
            DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db"),
        );
        let cwd = repo_dir.display().to_string();
        Self {
            root,
            data_dir,
            db,
            cwd,
        }
    }

    fn resumed_session(&self, provider: &str) -> af_desk_db::SessionRecord {
        let (mut session, _) = self
            .db
            .create_session(&json!({
                "provider": provider,
                "role": "worker",
                "cwd": self.cwd,
            }))
            .expect("session");
        session.resume_token = Some(format!("{provider}-tok-live"));
        session
    }

    async fn style_block(
        &self,
        session: &af_desk_db::SessionRecord,
        commit: bool,
    ) -> Option<String> {
        let prepared =
            prepare_session_turn_context(&self.db, &self.data_dir, session, &session.cwd, "질문")
                .await;
        let block = style_prefix(&prepared.effective_prompt).map(str::to_string);
        if commit {
            prepared.commit_turn_context_delivered(session.resume_token.as_deref());
        }
        block
    }
}

impl Drop for PrepareEnv {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[tokio::test]
async fn compaction_invalidation_drops_the_style_record_and_resends_with_the_supersede_line() {
    let env = PrepareEnv::new("compaction");
    for provider in ["codex", "agy"] {
        let session = env.resumed_session(provider);
        env.style_block(&session, true)
            .await
            .expect("first resumed block");
        let repeated = env
            .style_block(&session, false)
            .await
            .expect("repeat block");
        assert!(
            !repeated.contains(SUPERSEDES_LINE),
            "{provider}: {repeated}"
        );

        invalidate_session_turn_context(&session.id);
        let after_compaction = env.style_block(&session, false).await.unwrap_or_default();
        assert!(
            after_compaction.contains(SUPERSEDES_LINE)
                && after_compaction.contains(DEFAULT_STYLE_HEADER),
            "{provider}: a compaction report must drop the delivered style record: {after_compaction}"
        );
    }
}

#[tokio::test]
async fn disabling_the_style_sends_one_clear_line_then_nothing() {
    let env = PrepareEnv::new("disable");
    let sessions: Vec<_> = ["codex", "agy"]
        .into_iter()
        .map(|provider| env.resumed_session(provider))
        .collect();
    for session in &sessions {
        env.style_block(session, true).await.expect("default block");
    }
    fs::write(
        env.data_dir.join("settings.json"),
        json!({ "responseStyle": { "preset": "none" } }).to_string(),
    )
    .expect("write settings");
    for session in &sessions {
        let cleared = env.style_block(session, true).await;
        assert_eq!(
            cleared.as_deref(),
            Some(format!("{RESPONSE_STYLE_SECTION_HEADER}\n{CLEARED_LINE}").as_str()),
            "{}: switching the style off must send one clear line",
            session.provider
        );
        assert_eq!(
            env.style_block(session, false).await,
            None,
            "{}: once the clear line is delivered nothing more is sent",
            session.provider
        );
    }
    let unknown = env.resumed_session("codex");
    assert_eq!(
        env.style_block(&unknown, false).await.as_deref(),
        Some(format!("{RESPONSE_STYLE_SECTION_HEADER}\n{CLEARED_LINE}").as_str()),
        "a resumed turn with no record and no style counts as a change"
    );
}

#[tokio::test]
async fn agy_resume_fallback_starting_with_the_style_section_sends_one_user_message_marker() {
    let root = unique_temp_dir("agy-fallback-style");
    let lock_dir = root.join("lock");
    let data_dir = root.join("data");
    let repo_dir = root.join("repo");
    for dir in [&lock_dir, &data_dir, &repo_dir] {
        fs::create_dir_all(dir).expect("dir");
    }
    let prompts_file = root.join("agy_prompts.jsonl");
    let fake_cli = root.join("fake-agy");
    let script = format!(
        r#"#!/bin/sh
set -eu
while IFS= read -r line; do
  id=$(printf '%s' "$line" | sed -n 's/^{{"jsonrpc":"2.0","id":\([0-9]*\),.*/\1/p')
  case "$line" in
    *'"method":"initialize"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"protocolVersion":1}}}}
' "$id" ;;
    *'"method":"session/new"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"sessionId":"agy-conv-1"}}}}
' "$id" ;;
    *'"method":"session/prompt"'*)
      printf '%s
' "$line" >> "{prompts}"
      printf '{{"jsonrpc":"2.0","method":"session/update","params":{{"sessionId":"agy-conv-1","update":{{"sessionUpdate":"agent_message_chunk","content":{{"type":"text","text":"done"}}}}}}}}
'
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{"stopReason":"end_turn"}}}}
' "$id" ;;
    *'"method":"session/close"'*)
      printf '{{"jsonrpc":"2.0","id":%s,"result":{{}}}}
' "$id"
      exit 0 ;;
  esac
done
"#,
        prompts = prompts_file.display()
    );
    write_executable(&fake_cli, &script);

    let cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: TEST_TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.2.0-test".to_string(),
        instance_id: "style-agy-fallback".to_string(),
        attach_port: None,
        headless_host: true,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server(cfg, None).await.expect("spawn server");
    srv.set_test_provider_bin(Some(fake_cli));
    let port = srv.port();

    let (st, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "agy",
            "role": "worker",
            "text": "첫 질문",
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"].as_str().expect("sid").to_string();
    wait_for_session_idle(port, &sid, 1).await;

    let (st, sent) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "후속 질문" })),
    )
    .await;
    assert!(st.is_success(), "{st} {sent}");
    wait_for_session_idle(port, &sid, 2).await;
    srv.shutdown().await;

    let prompts: Vec<String> = fs::read_to_string(&prompts_file)
        .expect("agy prompts")
        .lines()
        .map(|line| {
            let msg: Value = serde_json::from_str(line).expect("prompt json");
            msg["params"]["prompt"][0]["text"]
                .as_str()
                .expect("prompt text")
                .to_string()
        })
        .collect();
    let _ = fs::remove_dir_all(&root);
    assert_eq!(prompts.len(), 2, "{prompts:?}");
    let fallback = &prompts[1];
    assert!(
        fallback.contains("[Previous Conversation Handoff]"),
        "the second turn must take the resume fallback path: {fallback}"
    );
    let (_, after_handoff) = fallback
        .split_once("[Previous Conversation Handoff]")
        .expect("handoff section");
    assert!(
        after_handoff.contains(&format!("{RESPONSE_STYLE_SECTION_HEADER}\n"))
            && after_handoff.contains(DEFAULT_STYLE_HEADER),
        "the resumed turn prompt after the handoff must carry the style section: {fallback}"
    );
    assert_eq!(
        fallback.matches("[User Message]\n").count(),
        1,
        "a fallback prompt whose turn prompt starts with the style section gets exactly one marker: {fallback}"
    );
    assert!(
        fallback.ends_with("[User Message]\n후속 질문"),
        "{fallback}"
    );
}
