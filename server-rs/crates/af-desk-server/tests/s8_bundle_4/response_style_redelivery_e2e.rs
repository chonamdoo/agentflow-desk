#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_server::agent_instructions::RESPONSE_STYLE_SECTION_HEADER;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server};
use af_desk_server::session_runner::prepare_session_turn_context;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "response-style-redelivery-token-0123456789";
const DEFAULT_STYLE_HEADER: &str = "## 기본 응답 말투 (쉬운 설명 · 간결체)";
const CONCISE_STYLE_HEADER: &str = "## 응답 말투 (실용 · 핵심형)";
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
            "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n{next_call}printf '%s\\n' \"$@\" > \"$call\"\n\
             echo '{{\"type\":\"result\",\"subtype\":\"success\",\"session_id\":\"cl-1\",\"result\":\"done\"}}'\n"
        ),
        "codex" => format!(
            "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n{next_call}printf '%s\\n' \"$@\" > \"$call\"\n\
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

async fn http_req_token(
    port: u16,
    token: Option<&str>,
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
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("content-type", "application/json");
    if let Some(tok) = token {
        builder = builder.header("authorization", format!("Bearer {tok}"));
    }
    let req = builder
        .body(Full::new(bytes::Bytes::from(bytes)))
        .expect("request");
    let resp = sender.send_request(req).await.expect("send");
    let status = resp.status();
    let raw = resp.into_body().collect().await.expect("body").to_bytes();
    (status, serde_json::from_slice(&raw).unwrap_or(Value::Null))
}

async fn spawn_style_server(
    lock_dir: &Path,
    data_dir: &Path,
    instance_id: &str,
    fake_cli: PathBuf,
) -> RunningServer {
    let cfg = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: TEST_TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home: lock_dir.to_path_buf(),
        data_dir: Some(data_dir.to_path_buf()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.2.0-test".to_string(),
        instance_id: instance_id.to_string(),
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    };
    let srv = spawn_server(cfg, None).await.expect("spawn server");
    srv.set_test_provider_bin(Some(fake_cli));
    srv
}

async fn patch_style(port: u16, style: Value) {
    let (st, resp) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "responseStyle": style })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "patch responseStyle: {resp}");
}

fn call_count(calls_dir: &Path) -> usize {
    fs::read_dir(calls_dir)
        .map(|rd| rd.filter_map(Result::ok).count())
        .unwrap_or(0)
}

#[tokio::test]
async fn compaction_and_restart_never_resurrect_pre_compaction_tone_across_providers() {
    for provider in ["claude", "codex", "agy"] {
        let root = unique_temp_dir(&format!("c57-compact-restart-{provider}"));
        let lock_dir = root.join("lock");
        let data_dir = root.join("data");
        let repo_dir = root.join("repo");
        let calls_dir = root.join("calls");
        for dir in [&lock_dir, &data_dir, &repo_dir, &calls_dir] {
            fs::create_dir_all(dir).expect("dir");
        }
        let fake_cli = root.join(format!("fake-{provider}"));
        write_executable(&fake_cli, &fake_cli_script(provider, &calls_dir));

        let srv = spawn_style_server(
            &lock_dir,
            &data_dir,
            &format!("c57-compact-1-{provider}"),
            fake_cli.clone(),
        )
        .await;
        let port = srv.port();

        patch_style(port, json!({ "preset": "friendly" })).await;
        let (st, created) = http_req(
            port,
            Method::POST,
            "/api/sessions",
            Some(json!({
                "provider": provider,
                "text": "압축 전 친근 턴",
                "cwd": repo_dir.display().to_string()
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{provider}: {created}");
        let sid = created["sessionId"].as_str().expect("sid").to_string();
        wait_for_session_idle(port, &sid, 1).await;

        patch_style(port, json!({ "preset": "none" })).await;
        let (st, sent) = http_req(
            port,
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "말투 해제 턴" })),
        )
        .await;
        assert!(st.is_success(), "{provider}: {st} {sent}");
        wait_for_session_idle(port, &sid, 2).await;

        let (st, sent_compact) = http_req(
            port,
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "/compact 대화 압축 후 계속" })),
        )
        .await;
        assert!(st.is_success(), "{provider}: {st} {sent_compact}");
        wait_for_session_idle(port, &sid, 3).await;
        let t3 = provider_turn_text(provider, &calls_dir.join("call-3.txt"));
        assert!(
            !t3.contains(FRIENDLY_STYLE_HEADER),
            "{provider}: compacted none turn must not resurrect friendly style: {t3}"
        );
        assert_eq!(
            t3.contains(CLEARED_LINE),
            provider != "claude",
            "{provider}: compacted none turn must emit clear directive on prompt-channel providers: {t3}"
        );

        let (st, compact_resp) = http_req(
            port,
            Method::POST,
            &format!("/api/sessions/{sid}/compact"),
            Some(json!({})),
        )
        .await;
        assert!(
            st.is_success(),
            "{provider}: compact endpoint {st} {compact_resp}"
        );

        patch_style(port, json!({ "preset": "default" })).await;
        let (st, sent_default) = http_req(
            port,
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "기본 복귀 턴" })),
        )
        .await;
        assert!(st.is_success(), "{provider}: {st} {sent_default}");
        wait_for_session_idle(port, &sid, 4).await;
        let t4 = provider_turn_text(provider, &calls_dir.join("call-4.txt"));
        assert!(
            t4.contains(DEFAULT_STYLE_HEADER) && !t4.contains(FRIENDLY_STYLE_HEADER),
            "{provider}: return to default after compact must send default only: {t4}"
        );

        patch_style(port, json!({ "preset": "concise" })).await;
        srv.shutdown().await;

        let srv2 = spawn_style_server(
            &lock_dir,
            &data_dir,
            &format!("c57-compact-2-{provider}"),
            fake_cli,
        )
        .await;
        let port2 = srv2.port();
        let (st, persisted) = http_req(port2, Method::GET, "/api/settings", None).await;
        assert_eq!(st, StatusCode::OK, "{persisted}");
        assert_eq!(persisted["responseStyle"]["preset"], "concise");

        let (st, sent_after_restart) = http_req(
            port2,
            Method::POST,
            &format!("/api/sessions/{sid}/messages"),
            Some(json!({ "text": "재시작 뒤 질문" })),
        )
        .await;
        assert!(st.is_success(), "{provider}: {st} {sent_after_restart}");
        wait_for_session_idle(port2, &sid, 5).await;
        let t5 = provider_turn_text(provider, &calls_dir.join("call-5.txt"));
        assert!(
            t5.contains(CONCISE_STYLE_HEADER)
                && !t5.contains(DEFAULT_STYLE_HEADER)
                && !t5.contains(FRIENDLY_STYLE_HEADER),
            "{provider}: post-restart resumed turn must carry persisted concise style only: {t5}"
        );
        assert_eq!(
            t5.contains(SUPERSEDES_LINE),
            provider != "claude",
            "{provider}: post-restart prompt-channel turn marks replacement: {t5}"
        );

        srv2.shutdown().await;
        let _ = fs::remove_dir_all(&root);
    }
}

async fn pair_mobile_token(port: u16, scope: &str, device_name: &str) -> String {
    let (st, issued) = http_req(
        port,
        Method::POST,
        "/api/network/mobile-pair",
        Some(json!({ "allowLoopback": true, "scope": scope })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "issue pair ({scope}): {issued}");
    let code = issued["code"].as_str().expect("pair code").to_string();
    let env_id = issued["environmentId"]
        .as_str()
        .expect("environmentId")
        .to_string();
    let (st, exchanged) = http_req_token(
        port,
        None,
        Method::POST,
        "/api/auth/pair/exchange",
        Some(json!({
            "code": code,
            "deviceName": device_name,
            "platform": "android",
            "env": env_id,
            "scope": scope
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "exchange pair ({scope}): {exchanged}");
    exchanged["sessionToken"]
        .as_str()
        .expect("sessionToken")
        .to_string()
}

#[tokio::test]
async fn readonly_non_owner_revoked_and_invalid_tone_mutations_produce_zero_side_effects() {
    let root = unique_temp_dir("c57-guardrails");
    let lock_dir = root.join("lock");
    let data_dir = root.join("data");
    let calls_dir = root.join("calls");
    for dir in [&lock_dir, &data_dir, &calls_dir] {
        fs::create_dir_all(dir).expect("dir");
    }
    let fake_cli = root.join("fake-claude");
    write_executable(&fake_cli, &fake_cli_script("claude", &calls_dir));
    let srv = spawn_style_server(&lock_dir, &data_dir, "c57-guardrails", fake_cli).await;
    let port = srv.port();

    let (st, created) = http_req(
        port,
        Method::POST,
        "/api/bots",
        Some(json!({
            "botId": "bot-guard",
            "slug": "bot-guard",
            "displayName": "Guard Bot",
            "role": "assistant"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let (st, saved) = http_req(
        port,
        Method::PUT,
        "/api/bots/bot-guard/tone",
        Some(json!({
            "fileName": "owner-tone.md",
            "content": "소유자 원본 말투"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{saved}");

    let ro_token = pair_mobile_token(port, "mobile:readonly", "Phone-RO").await;
    let std_token = pair_mobile_token(port, "mobile:standard", "Phone-Std").await;

    let (st, denied_settings) = http_req_token(
        port,
        Some(&ro_token),
        Method::PATCH,
        "/api/settings",
        Some(json!({ "responseStyle": { "preset": "friendly" } })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{denied_settings}");

    for tok in [&ro_token, &std_token] {
        let (st, denied_put) = http_req_token(
            port,
            Some(tok),
            Method::PUT,
            "/api/bots/bot-guard/tone",
            Some(json!({ "fileName": "hijack.md", "content": "비소유자 변경" })),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{denied_put}");

        let (st, denied_del) = http_req_token(
            port,
            Some(tok),
            Method::DELETE,
            "/api/bots/bot-guard/tone",
            None,
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{denied_del}");
    }

    let (st, revoked_dev) = http_req_token(
        port,
        Some(&std_token),
        Method::DELETE,
        "/api/mobile/devices/current",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{revoked_dev}");

    let (st, revoked_settings) = http_req_token(
        port,
        Some(&std_token),
        Method::PATCH,
        "/api/settings",
        Some(json!({ "responseStyle": { "preset": "concise" } })),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED, "{revoked_settings}");

    let (st, revoked_tone) = http_req_token(
        port,
        Some(&std_token),
        Method::PUT,
        "/api/bots/bot-guard/tone",
        Some(json!({ "fileName": "revoked.md", "content": "철회 토큰 시도" })),
    )
    .await;
    assert_eq!(st, StatusCode::UNAUTHORIZED, "{revoked_tone}");

    let (st, invalid_preset) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "responseStyle": { "preset": "pirate" } })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{invalid_preset}");

    let too_long = "가".repeat(4001);
    let (st, invalid_len) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "responseStyle": { "preset": "custom", "customText": too_long } })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST, "{invalid_len}");

    let (st, settings_after) = http_req(port, Method::GET, "/api/settings", None).await;
    assert_eq!(st, StatusCode::OK, "{settings_after}");
    assert_eq!(settings_after["responseStyle"]["preset"], "default");
    assert_eq!(settings_after["responseStyle"]["customText"], "");

    let (st, tone_after) = http_req(port, Method::GET, "/api/bots/bot-guard/tone", None).await;
    assert_eq!(st, StatusCode::OK, "{tone_after}");
    assert_eq!(tone_after["tone"]["fileName"], "owner-tone.md");
    assert_eq!(tone_after["tone"]["content"], "소유자 원본 말투");
    assert_eq!(call_count(&calls_dir), 0);

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

fn style_prefix(effective_prompt: &str) -> Option<&str> {
    let (header, _) = effective_prompt.split_once("\n\n[User Message]\n")?;
    let start = if header.starts_with(RESPONSE_STYLE_SECTION_HEADER) {
        0
    } else {
        header.find(&format!("\n\n{RESPONSE_STYLE_SECTION_HEADER}"))? + 2
    };
    let rest = &header[start..];
    let end = ["\n\n[", "\n\nProduct skill catalog"]
        .into_iter()
        .filter_map(|next| rest.find(next))
        .min();
    Some(end.map_or(rest, |end| &rest[..end]))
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
            .create_session(
                &json!({
                    "provider": provider,
                    "role": "worker",
                    "cwd": repo_dir.display().to_string(),
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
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
        if af_desk_server::providers::SupportedProvider::from_id(provider)
            .unwrap()
            .descriptor()
            .instructions
            .reports_compaction
            == af_desk_server::providers::CompactionReporting::Native
        {
            assert_eq!(style_prefix(&unchanged.effective_prompt), None);
            continue;
        }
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
            .create_session(
                &json!({
                    "provider": provider,
                    "role": "worker",
                    "cwd": self.cwd,
                }),
                af_desk_db::UsageInitiatorKind::Unknown,
            )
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

async fn wait_for_bot_done(port: u16, bot_id: &str, expected_count: usize) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let (st, payload) = http_req(
            port,
            Method::GET,
            &format!("/api/bots/{bot_id}/messages"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{payload}");
        let completed = payload["messages"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|m| m["role"] == "assistant" && m["isFinal"] == true && m["phase"] == "done")
            .count();
        if completed >= expected_count {
            return payload;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for bot {bot_id} count={expected_count}: {payload}"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

#[tokio::test]
async fn stale_resume_reseed_recovers_current_response_style_without_old_tone_or_duplication() {
    let root = unique_temp_dir("c57-codex-reseed");
    let lock_dir = root.join("lock");
    let data_dir = root.join("data");
    let repo_dir = root.join("repo");
    let calls_dir = root.join("calls");
    for dir in [&lock_dir, &data_dir, &repo_dir, &calls_dir] {
        fs::create_dir_all(dir).expect("dir");
    }
    let fake_cli = root.join("fake-codex-reseed");
    let dir = calls_dir.display();
    let script = format!(
        "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
         n=$(ls \"{dir}\" | wc -l | tr -d ' ')\n\
         n=$((n+1))\n\
         call=\"{dir}/call-$n.txt\"\n\
         printf '%s\\n' \"$@\" > \"$call\"\n\
         if [ \"$n\" = \"2\" ] || [ \"$n\" = \"4\" ]; then\n\
           echo 'no rollout found for thread id' >&2\n\
           exit 1\n\
         fi\n\
         echo '{{\"type\":\"thread.started\",\"thread_id\":\"cx-'\"$n\"'\"}}'\n\
         echo '{{\"type\":\"item.completed\",\"item\":{{\"id\":\"m1\",\"type\":\"agent_message\",\"text\":\"done\"}}}}'\n"
    );
    write_executable(&fake_cli, &script);
    let srv = spawn_style_server(&lock_dir, &data_dir, "c57-codex-reseed", fake_cli).await;
    let port = srv.port();

    patch_style(port, json!({ "preset": "friendly" })).await;
    let (st, created) = http_req(
        port,
        Method::POST,
        "/api/sessions",
        Some(json!({
            "provider": "codex",
            "text": "첫 질문",
            "cwd": repo_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"].as_str().expect("sid").to_string();
    wait_for_session_idle(port, &sid, 1).await;

    patch_style(port, json!({ "preset": "concise" })).await;
    let (st, sent2) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "만료 토큰 재시도 질문" })),
    )
    .await;
    assert!(st.is_success(), "{st} {sent2}");
    wait_for_session_idle(port, &sid, 2).await;

    let reseed_concise = provider_turn_text("codex", &calls_dir.join("call-3.txt"));
    assert!(
        reseed_concise.contains("[Role & Workspace Context]")
            && reseed_concise.contains(CONCISE_STYLE_HEADER),
        "reseed must restore fresh Role & Workspace Context with concise style: {reseed_concise}"
    );
    assert_eq!(
        reseed_concise.matches(CONCISE_STYLE_HEADER).count(),
        1,
        "reseed must not duplicate response style: {reseed_concise}"
    );
    assert!(
        !reseed_concise.contains(FRIENDLY_STYLE_HEADER)
            && !reseed_concise.contains(SUPERSEDES_LINE)
            && !reseed_concise.contains(CLEARED_LINE),
        "fresh reseed must not carry stale style or resumed-only banner: {reseed_concise}"
    );

    patch_style(port, json!({ "preset": "none" })).await;
    let (st, sent3) = http_req(
        port,
        Method::POST,
        &format!("/api/sessions/{sid}/messages"),
        Some(json!({ "text": "만료 토큰 해제 질문" })),
    )
    .await;
    assert!(st.is_success(), "{st} {sent3}");
    wait_for_session_idle(port, &sid, 3).await;

    let reseed_none = provider_turn_text("codex", &calls_dir.join("call-5.txt"));
    assert!(
        !reseed_none.contains(RESPONSE_STYLE_SECTION_HEADER)
            && !reseed_none.contains(CONCISE_STYLE_HEADER)
            && !reseed_none.contains(FRIENDLY_STYLE_HEADER)
            && !reseed_none.contains(CLEARED_LINE),
        "fresh reseed under preset=none must omit response style and clear banner: {reseed_none}"
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

fn fake_deep_drill_claude_script(calls_dir: &Path) -> String {
    let dir = calls_dir.display();
    format!(
        "#!/bin/sh\nafm=; case \" $* \" in *\" exec \"*\" - \") afm=exec ;; \" -p \"*) afm=p; if [ \"$#\" -gt 1 ]; then case \"$2\" in --*) ;; *) afm= ;; esac; fi; for afa in \"$@\"; do case \"$afa\" in --|--input-format) afm= ;; esac; done ;; esac; if [ -n \"$afm\" ]; then afi=$(/bin/cat); if [ -z \"$afi\" ]; then echo 'fake cli: empty input' >&2; exit 97; fi; if [ \"$afm\" = p ]; then shift; set -- -p \"$afi\" \"$@\"; else afn=$#; for afa in \"$@\"; do shift; afn=$((afn - 1)); [ \"$afn\" -eq 0 ] || set -- \"$@\" \"$afa\"; done; set -- \"$@\" \"$afi\"; fi; fi\n\
         n=$(ls \"{dir}\" | wc -l | tr -d ' ')\n\
         n=$((n+1))\n\
         call=\"{dir}/call-$n.txt\"\n\
         printf '%s\\n' \"$@\" > \"$call\"\n\
         if grep -q '<rewritten_prompt>' \"$call\"; then\n\
           echo '{{\"type\":\"result\",\"subtype\":\"success\",\"session_id\":\"cl-dd-1\",\"result\":\"<rewritten_prompt>REWRITTEN_DEEP_TASK_MARKER</rewritten_prompt>\"}}'\n\
         else\n\
           echo '{{\"type\":\"result\",\"subtype\":\"success\",\"session_id\":\"cl-dd-2\",\"result\":\"DEEP_DRILL_FINAL_RESULT\"}}'\n\
         fi\n"
    )
}

async fn wait_for_room_completed(port: u16, room_id: &str) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        let (st, room) = http_req(port, Method::GET, &format!("/api/rooms/{room_id}"), None).await;
        assert_eq!(st, StatusCode::OK, "{room}");
        if room["state"].as_str() == Some("COMPLETED") {
            return room;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for room {room_id} COMPLETED: {room}"
        );
        tokio::time::sleep(Duration::from_millis(30)).await;
    }
}

#[tokio::test]
async fn deep_drill_pass2_preserves_per_bot_tone_without_rewrite_guidance_across_direct_delegated_and_room_paths()
 {
    let root = unique_temp_dir("c57-deep-drill-tone-3paths");
    let lock_dir = root.join("lock");
    let data_dir = root.join("data");
    let calls_dir = root.join("calls");
    for dir in [&lock_dir, &data_dir, &calls_dir] {
        fs::create_dir_all(dir).expect("dir");
    }
    let fake_cli = root.join("fake-claude-dd");
    write_executable(&fake_cli, &fake_deep_drill_claude_script(&calls_dir));

    let srv = spawn_style_server(&lock_dir, &data_dir, "c57-dd-3paths", fake_cli).await;
    let port = srv.port();

    patch_style(port, json!({ "preset": "concise" })).await;

    let rewrite_only_marker = "REWRITE_ONLY_GUIDANCE_TOKEN_C57";
    let tone_file_name = "drill-tone.md";
    let tone_header = "[Bot Tone (drill-tone.md)]";
    let tone_body = "DRILL_BOT_ONLY_TONE_C57";

    let (st, created_drill) = http_req(
        port,
        Method::POST,
        "/api/bots",
        Some(json!({
            "botId": "bot-drill-dd",
            "slug": "drill-dd",
            "displayName": "딥드릴 톤 봇",
            "role": "analyst",
            "instructionsMd": format!("{rewrite_only_marker}\nEmit <rewritten_prompt>...</rewritten_prompt>."),
            "executionMode": "rewrite_and_execute",
            "writeMode": "read_only",
            "agentHarness": "claude"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created_drill}");

    let (st, put_tone) = http_req(
        port,
        Method::PUT,
        "/api/bots/bot-drill-dd/tone",
        Some(json!({
            "fileName": tone_file_name,
            "content": tone_body
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{put_tone}");

    let (st, created_host) = http_req(
        port,
        Method::POST,
        "/api/bots",
        Some(json!({
            "botId": "bot-host-dd",
            "slug": "host-dd",
            "displayName": "협업 진행 봇",
            "role": "assistant",
            "instructionsMd": "HOST_ONLY_INSTRUCTIONS_C57",
            "executionMode": "single_pass",
            "writeMode": "read_only",
            "agentHarness": "claude"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created_host}");

    let (st, sent_direct) = http_req(
        port,
        Method::POST,
        "/api/bots/bot-drill-dd/messages",
        Some(json!({
            "content": "직접 심화 분석 요청",
            "clientMessageId": "c57-dd-direct-1"
        })),
    )
    .await;
    assert!(
        matches!(st, StatusCode::CREATED | StatusCode::ACCEPTED),
        "direct send: {st} {sent_direct}"
    );
    wait_for_bot_done(port, "bot-drill-dd", 1).await;
    assert_eq!(call_count(&calls_dir), 2);

    let direct_pass1 = provider_turn_text("claude", &calls_dir.join("call-1.txt"));
    let direct_pass2 = provider_turn_text("claude", &calls_dir.join("call-2.txt"));
    assert_eq!(
        direct_pass1.matches(tone_header).count(),
        1,
        "{direct_pass1}"
    );
    assert_eq!(direct_pass1.matches(tone_body).count(), 1, "{direct_pass1}");
    assert_eq!(
        direct_pass1.matches(rewrite_only_marker).count(),
        1,
        "{direct_pass1}"
    );
    assert!(
        !direct_pass1.contains(RESPONSE_STYLE_SECTION_HEADER)
            && !direct_pass1.contains(CONCISE_STYLE_HEADER),
        "direct pass1 must suppress global style: {direct_pass1}"
    );
    assert_eq!(
        direct_pass2.matches(tone_header).count(),
        1,
        "{direct_pass2}"
    );
    assert_eq!(direct_pass2.matches(tone_body).count(), 1, "{direct_pass2}");
    assert_eq!(
        direct_pass2.matches(rewrite_only_marker).count(),
        0,
        "direct pass2 must exclude rewrite guidance: {direct_pass2}"
    );
    assert!(
        !direct_pass2.contains(RESPONSE_STYLE_SECTION_HEADER)
            && !direct_pass2.contains(CONCISE_STYLE_HEADER),
        "direct pass2 must suppress global style: {direct_pass2}"
    );
    let direct_tone_pos = direct_pass2
        .find(tone_header)
        .expect("direct pass2 tone header");
    let direct_boundary_pos = direct_pass2
        .find("Execution boundary:")
        .expect("direct pass2 execution boundary");
    assert!(
        direct_tone_pos < direct_boundary_pos,
        "direct pass2 tone must appear before execution boundary: {direct_pass2}"
    );

    let (st, sent_deleg) = http_req(
        port,
        Method::POST,
        "/api/bots/bot-host-dd/messages",
        Some(json!({
            "content": "@{bot-drill-dd} 위임 심화 분석 요청",
            "clientMessageId": "c57-dd-deleg-1"
        })),
    )
    .await;
    assert!(
        matches!(st, StatusCode::CREATED | StatusCode::ACCEPTED),
        "delegated send: {st} {sent_deleg}"
    );
    wait_for_bot_done(port, "bot-host-dd", 1).await;
    assert_eq!(call_count(&calls_dir), 5);

    let deleg_pass1 = provider_turn_text("claude", &calls_dir.join("call-3.txt"));
    let deleg_pass2 = provider_turn_text("claude", &calls_dir.join("call-4.txt"));
    let deleg_host = provider_turn_text("claude", &calls_dir.join("call-5.txt"));
    assert_eq!(deleg_pass1.matches(tone_header).count(), 1, "{deleg_pass1}");
    assert_eq!(deleg_pass1.matches(tone_body).count(), 1, "{deleg_pass1}");
    assert_eq!(
        deleg_pass1.matches(rewrite_only_marker).count(),
        1,
        "{deleg_pass1}"
    );
    assert!(
        !deleg_pass1.contains(RESPONSE_STYLE_SECTION_HEADER)
            && !deleg_pass1.contains(CONCISE_STYLE_HEADER),
        "delegated pass1 must suppress global style: {deleg_pass1}"
    );
    assert_eq!(deleg_pass2.matches(tone_header).count(), 1, "{deleg_pass2}");
    assert_eq!(deleg_pass2.matches(tone_body).count(), 1, "{deleg_pass2}");
    assert_eq!(
        deleg_pass2.matches(rewrite_only_marker).count(),
        0,
        "delegated pass2 must exclude rewrite guidance: {deleg_pass2}"
    );
    assert!(
        !deleg_pass2.contains(RESPONSE_STYLE_SECTION_HEADER)
            && !deleg_pass2.contains(CONCISE_STYLE_HEADER),
        "delegated pass2 must suppress global style: {deleg_pass2}"
    );
    let deleg_tone_pos = deleg_pass2
        .find(tone_header)
        .expect("delegated pass2 tone header");
    let deleg_boundary_pos = deleg_pass2
        .find("Execution boundary:")
        .expect("delegated pass2 execution boundary");
    assert!(
        deleg_tone_pos < deleg_boundary_pos,
        "delegated pass2 tone must appear before execution boundary: {deleg_pass2}"
    );
    assert_eq!(deleg_host.matches(tone_header).count(), 0, "{deleg_host}");
    assert_eq!(deleg_host.matches(tone_body).count(), 0, "{deleg_host}");
    assert_eq!(
        deleg_host.matches(rewrite_only_marker).count(),
        0,
        "{deleg_host}"
    );
    assert!(
        deleg_host.contains(RESPONSE_STYLE_SECTION_HEADER)
            && deleg_host.contains(CONCISE_STYLE_HEADER),
        "host bot without tone must keep global style: {deleg_host}"
    );

    let (st, created_room) = http_req(
        port,
        Method::POST,
        "/api/rooms",
        Some(json!({
            "roomId": "room-c57-dd",
            "name": "C57 Deep Drill Room",
            "mode": "pipeline",
            "memberBotIds": ["bot-drill-dd", "bot-host-dd"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created_room}");

    let (st, sent_room) = http_req(
        port,
        Method::POST,
        "/api/rooms/room-c57-dd/messages",
        Some(json!({
            "content": "그룹 심화 분석 요청",
            "replyTarget": { "mode": "all" }
        })),
    )
    .await;
    assert!(
        matches!(
            st,
            StatusCode::OK | StatusCode::CREATED | StatusCode::ACCEPTED
        ),
        "room send: {st} {sent_room}"
    );
    wait_for_room_completed(port, "room-c57-dd").await;
    assert_eq!(call_count(&calls_dir), 8);

    let room_pass1 = provider_turn_text("claude", &calls_dir.join("call-6.txt"));
    let room_pass2 = provider_turn_text("claude", &calls_dir.join("call-7.txt"));
    let room_next_bot = provider_turn_text("claude", &calls_dir.join("call-8.txt"));
    assert_eq!(room_pass1.matches(tone_header).count(), 1, "{room_pass1}");
    assert_eq!(room_pass1.matches(tone_body).count(), 1, "{room_pass1}");
    assert_eq!(
        room_pass1.matches(rewrite_only_marker).count(),
        1,
        "{room_pass1}"
    );
    assert!(
        !room_pass1.contains(RESPONSE_STYLE_SECTION_HEADER)
            && !room_pass1.contains(CONCISE_STYLE_HEADER),
        "room pass1 must suppress global style: {room_pass1}"
    );
    assert_eq!(room_pass2.matches(tone_header).count(), 1, "{room_pass2}");
    assert_eq!(room_pass2.matches(tone_body).count(), 1, "{room_pass2}");
    assert_eq!(
        room_pass2.matches(rewrite_only_marker).count(),
        0,
        "room pass2 must exclude rewrite guidance: {room_pass2}"
    );
    assert!(
        !room_pass2.contains(RESPONSE_STYLE_SECTION_HEADER)
            && !room_pass2.contains(CONCISE_STYLE_HEADER),
        "room pass2 must suppress global style: {room_pass2}"
    );
    assert!(
        room_pass2.contains("[Group Room Context]"),
        "room pass2 must keep group room prompt: {room_pass2}"
    );
    assert_eq!(
        room_next_bot.matches(tone_header).count(),
        0,
        "next room bot must not inherit prior bot tone: {room_next_bot}"
    );
    assert_eq!(
        room_next_bot.matches(tone_body).count(),
        0,
        "next room bot must not inherit prior bot tone body: {room_next_bot}"
    );
    assert_eq!(
        room_next_bot.matches(rewrite_only_marker).count(),
        0,
        "next room bot must not inherit prior bot rewrite guidance: {room_next_bot}"
    );
    assert!(
        room_next_bot.contains(RESPONSE_STYLE_SECTION_HEADER)
            && room_next_bot.contains(CONCISE_STYLE_HEADER),
        "next room bot without tone must inherit global style: {room_next_bot}"
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
