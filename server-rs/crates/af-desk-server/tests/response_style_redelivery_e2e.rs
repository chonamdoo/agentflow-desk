#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server};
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
