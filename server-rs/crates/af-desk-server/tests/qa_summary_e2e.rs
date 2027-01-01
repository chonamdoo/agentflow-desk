#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use af_desk_db::write::QaArtifactInput;
use af_desk_server::config::{Config, HostMode};
use af_desk_server::routes_batch3::qa_summary_turn::{
    ModelOneShotRequest, ModelOneShotResponse, ProposedQaToolCall, ProviderTextOnlyCapabilities,
    QaSummaryTurnParams, TextOnlyModelExecutor, TextOnlyProviderTarget, execute_qa_summary_turn,
    execute_text_only_one_shot, provider_capabilities_for_harness,
};
use af_desk_server::routes_batch4::runner_hub::{
    RUNNER_WIRE_VERSION, RunnerTurnContext, TurnOpenFrame, build_turn_open_frame,
};
use af_desk_server::server::{RunningServer, spawn_server};
use af_skill_bundle::qa_summary::QA_SUMMARY_NOT_RUN_DONE_FOOTER;
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const QA_RELEASE_TREE_SHA: &str =
    "b02b2b1eecf20b04b84805a13babf4016cca35fd2f1ff21751061c04112dc520";

static NEXT_TMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let seq = NEXT_TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-qa167-{label}-{}-{nanos}-{seq}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("mkdir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

async fn spawn_test_server(host_mode: HostMode) -> (RunningServer, PathBuf, String) {
    let temp = unique_temp_dir("srv");
    let lock_home = temp.join("lock");
    let data_dir = temp.join("data");
    fs::create_dir_all(&lock_home).expect("lock home");
    fs::create_dir_all(&data_dir).expect("data dir");
    let token = "qa167-test-token-0123456789abcdef";
    let config = Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: token.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home,
        data_dir: Some(data_dir.clone()),
        web_dir: None,
        migrations_dir: Some(migrations_dir()),
        version: "0.2.0-test".to_string(),
        instance_id: "qa167-inst".to_string(),
        attach_port: None,
        headless_host: false,
        enable_ssh_attach: false,
        host_mode,
        resume_cmd: None,
    };
    let srv = spawn_server(config, None).await.expect("spawn");
    (srv, data_dir, token.to_string())
}

async fn http_req(
    port: u16,
    token: &str,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let bytes = body
        .map(|v| serde_json::to_vec(&v).expect("serialize"))
        .unwrap_or_default();
    let req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {token}"))
        .header("content-type", "application/json")
        .body(Full::new(bytes::Bytes::from(bytes)))
        .expect("req");
    let resp = sender.send_request(req).await.expect("send");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect")
        .to_bytes();
    let parsed = serde_json::from_slice::<Value>(&raw).unwrap_or(Value::Null);
    (status, parsed)
}

async fn seed_qa_fixtures(port: u16, token: &str, data_dir: &Path) {
    let db =
        DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO projects (id, slug, name, path, kind, created_at, updated_at) VALUES ('proj-a', 'proj-a', 'Proj A', '/tmp/proj-a', 'app', 1, 1)",
            [],
        )?;
        conn.execute(
            "INSERT INTO projects (id, slug, name, path, kind, created_at, updated_at) VALUES ('proj-b', 'proj-b', 'Proj B', '/tmp/proj-b', 'app', 1, 1)",
            [],
        )?;
        Ok(())
    })
    .expect("seed projects");

    let (st, _) = http_req(
        port,
        token,
        Method::POST,
        "/api/bots",
        Some(json!({
            "botId": "bot-qa",
            "slug": "bot-qa",
            "displayName": "QA Bot",
            "kind": "specialist",
            "role": "qa",
            "autonomyLevel": 2
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    let (st, _) = http_req(
        port,
        token,
        Method::POST,
        "/api/bots",
        Some(json!({
            "botId": "bot-other",
            "slug": "bot-other",
            "displayName": "Other Bot",
            "kind": "specialist",
            "role": "ops",
            "autonomyLevel": 2
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);

    db.create_qa_request(&json!({
        "requestId": "req-pass",
        "projectId": "proj-a",
        "commitSha": "1111111",
        "suiteId": "smoke",
        "suiteVersion": "1",
        "requiredPlatforms": ["android", "ios"]
    }))
    .expect("req-pass");
    db.approve_qa_request("req-pass", "owner", None)
        .expect("approve");
    db.update_qa_attempt_state("req-pass", "android", 1, "reported", Some("PASS"))
        .expect("pass android");
    db.update_qa_attempt_state("req-pass", "ios", 1, "reported", Some("PASS"))
        .expect("pass ios");

    db.create_qa_request(&json!({
        "requestId": "req-ios-cancelled",
        "projectId": "proj-a",
        "commitSha": "2222222",
        "suiteId": "smoke",
        "suiteVersion": "1",
        "requiredPlatforms": ["android", "ios"]
    }))
    .expect("req-ios-cancelled");
    db.approve_qa_request("req-ios-cancelled", "owner", None)
        .expect("approve");
    db.update_qa_attempt_state("req-ios-cancelled", "android", 1, "reported", Some("PASS"))
        .expect("pass android");
    db.update_qa_attempt_state("req-ios-cancelled", "ios", 1, "cancelled", None)
        .expect("cancel ios");
    db.record_qa_artifact(QaArtifactInput {
        request_id: "req-ios-cancelled",
        platform: "android",
        attempt: 1,
        artifact_id: "secret-log",
        rel_path: "req-ios-cancelled/android/1/secret-log",
        sha256: &"b".repeat(64),
        bytes: 100,
    })
    .expect("artifact");

    db.create_qa_request(&json!({
        "requestId": "req-b",
        "projectId": "proj-b",
        "commitSha": "3333333",
        "suiteId": "smoke",
        "suiteVersion": "1",
        "requiredPlatforms": ["android"]
    }))
    .expect("req-b");
    db.approve_qa_request("req-b", "owner", None)
        .expect("approve b");
}

#[tokio::test]
async fn http_e2e_routes_enforce_binding_scope_modes_mcp_isolation_and_w2_write_zero() {
    let (srv, data_dir, token) = spawn_test_server(HostMode::Normal).await;
    let base = srv.port();
    seed_qa_fixtures(base, &token, &data_dir).await;

    let (st, unpinned) = http_req(
        base,
        &token,
        Method::POST,
        "/api/bots/bot-qa/messages",
        Some(json!({ "content": "/skill:qa-summary req-pass" })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    assert_eq!(unpinned["error"]["code"], "skill_not_pinned");

    let (st, install_resp) = http_req(
        base,
        &token,
        Method::POST,
        "/api/bots/bot-qa/skills/install-release",
        Some(json!({
            "id": "qa-summary",
            "version": "1.0.0",
            "expectedTreeSha256": QA_RELEASE_TREE_SHA
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(install_resp["ok"], true);

    let (st, mismatch) = http_req(
        base,
        &token,
        Method::POST,
        "/api/bots/bot-qa/messages",
        Some(json!({
            "skillName": "other-skill",
            "content": "/skill:qa-summary req-pass"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(mismatch["error"]["code"], "skill_mismatch");

    for run_payload in [
        json!({ "prompt": "/skill:qa-summary req-pass" }),
        json!({ "prompt": "/skill:qa-summary req-pass", "mode": "chat", "dryRun": true }),
        json!({ "prompt": "/skill:qa-summary req-pass", "mode": "chat", "mediaExecution": true }),
        json!({ "prompt": "/skill:qa-summary req-pass", "mode": "chat", "codingDelegation": true }),
    ] {
        let (st, err) = http_req(
            base,
            &token,
            Method::POST,
            "/api/bots/bot-qa/runs",
            Some(run_payload),
        )
        .await;
        assert_eq!(st, StatusCode::CONFLICT);
        assert_eq!(err["error"]["code"], "skill_requires_chat_mode");
    }

    let (st, runs_after_reject) =
        http_req(base, &token, Method::GET, "/api/bots/bot-qa/runs", None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(runs_after_reject["runs"].as_array().expect("runs").len(), 0);

    let (st, unbound) = http_req(
        base,
        &token,
        Method::POST,
        "/api/bots/bot-qa/messages",
        Some(json!({
            "content": "please inspect",
            "proposedAction": {
                "tool": "get_qa_request",
                "args": { "requestId": "req-pass" }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(unbound["error"]["code"], "tool_requires_skill_binding");

    let (st, _) = http_req(
        base,
        &token,
        Method::PUT,
        "/api/bots/bot-qa/capabilities",
        Some(json!({
            "capability": "qa.read",
            "scope": { "projectIds": ["proj-a"] }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, chat_ok) = http_req(
        base,
        &token,
        Method::POST,
        "/api/bots/bot-qa/messages",
        Some(json!({
            "conversationId": "conv-e2e",
            "clientMessageId": "cm-pass-1",
            "content": "/skill:qa-summary req-pass",
            "proposedAction": {
                "tool": "get_qa_request",
                "args": { "requestId": "req-pass" },
                "actionClass": "write_scoped",
                "reversible": false
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert_eq!(chat_ok["qaSummaryRendered"], true);
    assert_eq!(chat_ok["modelCallsMade"], 0);
    let reply_text = chat_ok["assistantMessage"]["content"]
        .as_str()
        .expect("txt");
    assert!(reply_text.contains("전체: PASS"));
    assert!(reply_text.contains(QA_SUMMARY_NOT_RUN_DONE_FOOTER));
    assert_eq!(
        chat_ok["assistantMessage"]["toolEvents"][0]["skill"],
        "qa-summary@1.0.0"
    );
    assert_eq!(
        chat_ok["assistantMessage"]["toolEvents"][0]["treePrefix"],
        &QA_RELEASE_TREE_SHA[..12]
    );

    let (st, e3_run_chat) = http_req(
        base,
        &token,
        Method::POST,
        "/api/bots/bot-qa/runs",
        Some(json!({
            "mode": "chat",
            "conversationId": "conv-e2e",
            "content": "/skill:qa-summary req-ios-cancelled",
            "proposedAction": {
                "tool": "get_qa_request",
                "args": { "requestId": "req-ios-cancelled" }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert!(
        e3_run_chat["assistantMessage"]["content"]
            .as_str()
            .expect("txt")
            .contains("전체: 미확정 (ios)")
    );

    let (st, denied_cross_proj) = http_req(
        base,
        &token,
        Method::POST,
        "/api/bots/bot-qa/messages",
        Some(json!({
            "conversationId": "conv-e2e",
            "content": "/skill:qa-summary req-b",
            "proposedAction": {
                "tool": "get_qa_request",
                "args": { "requestId": "req-b" }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED);
    assert!(
        denied_cross_proj["assistantMessage"]["content"]
            .as_str()
            .expect("txt")
            .contains("미확정 — QA 요청을 조회할 수 없어요")
    );

    let (st, listed_msgs) = http_req(
        base,
        &token,
        Method::GET,
        "/api/bots/bot-qa/messages?conversationId=conv-e2e",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let msgs = listed_msgs["messages"].as_array().expect("messages");
    assert_eq!(msgs.len(), 6);
    assert_eq!(msgs[1]["content"], reply_text);

    for bad_tool in [
        "read_project_file",
        "list_registered_projects",
        "dispatch_bot",
        "qa_rerun",
    ] {
        let (st, blocked) = http_req(
            base,
            &token,
            Method::POST,
            "/api/bots/bot-qa/messages",
            Some(json!({
                "content": "/skill:qa-summary req-pass",
                "proposedAction": { "tool": bad_tool, "args": {} }
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED);
        let text = blocked["assistantMessage"]["content"]
            .as_str()
            .expect("txt");
        assert!(text.contains("skill_tool_scope_denied"));
    }

    let db = DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) \
             VALUES ('run-park', 'bot-qa', 'custom', 'c1', 'owner', 0, 2, 10, 'WAITING_APPROVAL', 1000, 1, 1)",
            [],
        )?;
        conn.execute(
            "INSERT INTO bot_approvals (approval_id, bot_id, run_id, action_id, action_class, reversible, tainted, payload_sha256, policy_epoch, status, created_at, expires_at) \
             VALUES ('apr-park', 'bot-qa', 'run-park', 'get_qa_request', 'read_local', 1, 0, ?1, 10, 'pending', 1, 9999999999999)",
            [&"c".repeat(64)],
        )?;
        conn.execute(
            "INSERT INTO bot_pending_actions (action_id, approval_id, bot_id, run_id, conversation_id, tool_name, action_class, target_kind, target_value, args_json, payload_sha256, policy_epoch, status, created_at, updated_at) \
             VALUES ('act-park', 'apr-park', 'bot-qa', 'run-park', NULL, 'get_qa_request', 'read_local', 'path', 'req-pass', '{\"requestId\":\"req-pass\"}', ?1, 10, 'waiting', 1, 1)",
            [&"c".repeat(64)],
        )?;
        Ok(())
    })
    .expect("seed parked");

    let (st, wrong_bot_err) = http_req(
        base,
        &token,
        Method::POST,
        "/api/bots/bot-other/approvals/apr-park/execute",
        Some(json!({ "decision": "approve" })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    assert_eq!(wrong_bot_err["error"]["code"], "approval_not_found");

    let (st, parked_err) = http_req(
        base,
        &token,
        Method::POST,
        "/api/bots/bot-qa/approvals/apr-park/execute",
        Some(json!({ "decision": "approve" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(parked_err["error"]["code"], "reserved_tool_not_parkable");

    let (st, create_reserved_apr) = http_req(
        base,
        &token,
        Method::POST,
        "/api/bots/bot-qa/approvals",
        Some(
            json!({ "runId": "run-park", "stepId": "get_qa_request", "actionClass": "read_local" }),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(
        create_reserved_apr["error"]["code"],
        "reserved_tool_not_parkable"
    );

    let custom_bytes = b"---\nname: custom-qa-clone\ndescription: Custom\nlicense: MIT\nmetadata:\n  version: \"1.0.0\"\n---\n\nCustom body\n";
    let custom_sha = af_skill_bundle::tree::sha256_lower_hex(custom_bytes);
    let custom_tree = af_skill_bundle::tree::compute_desk_tree_v1(&[(
        "SKILL.md".to_string(),
        custom_bytes.len() as u64,
        custom_sha,
    )]);
    let custom_dir = data_dir.join("bots/bot-other/skills/custom-qa-clone");
    fs::create_dir_all(&custom_dir).expect("mkdir custom");
    fs::write(custom_dir.join("SKILL.md"), custom_bytes).expect("write custom");
    db.pin_bot_skill(af_desk_db::write_bots::PinBotSkillInput {
        bot_id: "bot-other",
        skill_id: "custom-qa-clone",
        git_commit: &"d".repeat(40),
        tree_sha256: &custom_tree,
        name: "custom-qa-clone",
        description: "Custom",
        triggers: &[],
        allowed_tools: &["get_qa_request".to_string()],
        version: Some("1.0.0"),
        manifest: &json!([]),
        instructions_bytes: 11,
        origin: "imported",
    })
    .expect("pin custom");

    let (st, b9_proposed_denied) = http_req(
        base,
        &token,
        Method::POST,
        "/api/bots/bot-other/messages",
        Some(json!({
            "content": "/skill:custom-qa-clone req-pass",
            "proposedAction": {
                "tool": "get_qa_request",
                "args": { "requestId": "req-pass" }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(
        b9_proposed_denied["error"]["code"],
        "tool_requires_skill_binding"
    );

    let (st, mcp_tools) = http_req(
        base,
        &token,
        Method::POST,
        "/mcp",
        Some(json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let mcp_names: Vec<&str> = mcp_tools["result"]["tools"]
        .as_array()
        .expect("tools")
        .iter()
        .filter_map(|t| t.get("name").and_then(Value::as_str))
        .collect();
    assert!(!mcp_names.contains(&"get_qa_request"));

    let (req_count, att_count): (i64, i64) = db
        .with_conn(|c| {
            let r: i64 = c.query_row("SELECT COUNT(*) FROM qa_requests", [], |row| row.get(0))?;
            let a: i64 = c.query_row("SELECT COUNT(*) FROM qa_attempts", [], |row| row.get(0))?;
            Ok((r, a))
        })
        .expect("qa counts");
    assert_eq!(req_count, 3);
    assert_eq!(att_count, 5);

    srv.shutdown().await;
}

#[tokio::test]
async fn w1_boot_hold_blocks_messages_runs_and_approvals_execute() {
    let (srv, data_dir, token) = spawn_test_server(HostMode::BootHold).await;
    let base = srv.port();

    for path in [
        "/api/bots/bot-1/messages",
        "/api/bots/bot-1/runs",
        "/api/bots/bot-1/approvals/ap-1/execute",
    ] {
        let (st, err) = http_req(base, &token, Method::POST, path, Some(json!({}))).await;
        assert_eq!(st, StatusCode::CONFLICT, "path={path}");
        assert_eq!(err["error"]["code"], "host_boot_hold", "path={path}");
    }

    let _ = data_dir;
    srv.shutdown().await;
}

struct ScriptedExecutor {
    calls: AtomicUsize,
    prose: &'static str,
    emit_tool: bool,
    force_retryable: bool,
}

impl TextOnlyModelExecutor for ScriptedExecutor {
    fn invoke_one_shot(
        &self,
        _target: &TextOnlyProviderTarget,
        request: &ModelOneShotRequest,
    ) -> Result<ModelOneShotResponse, &'static str> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        assert_eq!(request.tool_mode, "none");
        assert!(!request.stream);
        assert!(request.allowed_mcp_tools.is_empty());
        assert_eq!(request.required_capabilities, vec!["textOnlyOneShot"]);
        if self.force_retryable {
            return Err("retryable_error");
        }
        Ok(ModelOneShotResponse {
            prose: self.prose.to_string(),
            tool_call: self.emit_tool.then(|| ProposedQaToolCall {
                tool: "get_qa_request".to_string(),
                args: json!({ "requestId": "req-ios-cancelled" }),
                caller_action_class: None,
                caller_reversible: None,
            }),
        })
    }
}

#[tokio::test]
async fn r1_r2_r5_and_x9_x10_text_only_one_shot_and_deterministic_render() {
    assert!(provider_capabilities_for_harness("claude-code").text_only_one_shot);
    assert!(provider_capabilities_for_harness("codex").text_only_one_shot);
    assert!(!provider_capabilities_for_harness("agy").text_only_one_shot);
    assert!(provider_capabilities_for_harness("grok").text_only_one_shot);

    let req = ModelOneShotRequest {
        instructions_md: "qa".into(),
        user_prompt: "check".into(),
        tool_mode: "none",
        stream: false,
        allowed_mcp_tools: Vec::new(),
        optional_mcp_tools: None,
        required_capabilities: vec!["textOnlyOneShot"],
    };

    let x9_exec = ScriptedExecutor {
        calls: AtomicUsize::new(0),
        prose: "ok",
        emit_tool: false,
        force_retryable: false,
    };
    let x9_err = execute_text_only_one_shot(
        &x9_exec,
        &[TextOnlyProviderTarget {
            provider_id: "codex".into(),
            capabilities: ProviderTextOnlyCapabilities {
                text_only_one_shot: false,
            },
        }],
        &req,
    )
    .unwrap_err();
    assert_eq!(x9_err, "capability_unavailable");
    assert_eq!(x9_exec.calls.load(Ordering::SeqCst), 0);

    let x10_exec = ScriptedExecutor {
        calls: AtomicUsize::new(0),
        prose: "ok",
        emit_tool: false,
        force_retryable: true,
    };
    let x10_err = execute_text_only_one_shot(
        &x10_exec,
        &[
            TextOnlyProviderTarget {
                provider_id: "claude-code".into(),
                capabilities: ProviderTextOnlyCapabilities {
                    text_only_one_shot: true,
                },
            },
            TextOnlyProviderTarget {
                provider_id: "codex".into(),
                capabilities: ProviderTextOnlyCapabilities {
                    text_only_one_shot: false,
                },
            },
        ],
        &req,
    )
    .unwrap_err();
    assert_eq!(x10_err, "capability_unavailable");
    assert_eq!(x10_exec.calls.load(Ordering::SeqCst), 1);

    let frame = build_turn_open_frame(&TurnOpenFrame {
        ctx: &RunnerTurnContext {
            v: RUNNER_WIRE_VERSION,
            bot_id: "bot-1",
            conversation_id: "conv-1",
            turn_id: "turn-1",
            binding_generation: 1,
            policy_epoch: 1,
            toolset_sha256: &"a".repeat(64),
            skillset_sha256: &"b".repeat(64),
        },
        run_id: Some("r1"),
        memory_pack_sha256: None,
        token_budget: None,
        tool_mode: Some("none"),
        required_capabilities: &["textOnlyOneShot"],
        input: &json!({ "text": "/skill:qa-summary req-1" }),
    });
    assert_eq!(frame["toolMode"], "none");
    assert_eq!(frame["requiredCapabilities"], json!(["textOnlyOneShot"]));

    let (srv, data_dir, token) = spawn_test_server(HostMode::Normal).await;
    let base = srv.port();
    seed_qa_fixtures(base, &token, &data_dir).await;
    http_req(
        base,
        &token,
        Method::POST,
        "/api/bots/bot-qa/skills/install-release",
        Some(json!({
            "id": "qa-summary",
            "version": "1.0.0",
            "expectedTreeSha256": QA_RELEASE_TREE_SHA
        })),
    )
    .await;
    http_req(
        base,
        &token,
        Method::PUT,
        "/api/bots/bot-qa/capabilities",
        Some(json!({ "capability": "qa.read", "scope": { "projectIds": ["proj-a"] } })),
    )
    .await;

    let db = Arc::new(
        DeskDb::open(&data_dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db"),
    );
    let bots_root = data_dir.join("bots");
    let resolved = db
        .resolve_pinned_bot_skill_for_turn("bot-qa", &bots_root, "qa-summary")
        .expect("resolved");
    let binding = resolved.release_binding.expect("binding");
    let targets = [TextOnlyProviderTarget {
        provider_id: "claude-code".into(),
        capabilities: ProviderTextOnlyCapabilities {
            text_only_one_shot: true,
        },
    }];

    let r1_exec = ScriptedExecutor {
        calls: AtomicUsize::new(0),
        prose: "FAKE MODEL CLAIM: 전체 PASS!",
        emit_tool: true,
        force_retryable: false,
    };
    let r1 = execute_qa_summary_turn(QaSummaryTurnParams {
        db: &db,
        bots_root: &bots_root,
        bot_id: "bot-qa",
        body: &json!({ "conversationId": "conv-r" }),
        content: "/skill:qa-summary req-ios-cancelled",
        binding: &binding,
        executor: &r1_exec,
        override_targets: Some(&targets),
        uploads: Default::default(),
    })
    .expect("r1");
    let r1_text = r1["assistantMessage"]["content"].as_str().expect("txt");
    assert!(!r1_text.contains("FAKE MODEL CLAIM"));
    assert!(r1_text.contains("전체: 미확정 (ios)"));
    assert_eq!(r1_exec.calls.load(Ordering::SeqCst), 1);

    let r2_exec = ScriptedExecutor {
        calls: AtomicUsize::new(0),
        prose: "FAKE NO TOOL PASS",
        emit_tool: false,
        force_retryable: false,
    };
    let r2 = execute_qa_summary_turn(QaSummaryTurnParams {
        db: &db,
        bots_root: &bots_root,
        bot_id: "bot-qa",
        body: &json!({ "conversationId": "conv-r" }),
        content: "/skill:qa-summary req-pass",
        binding: &binding,
        executor: &r2_exec,
        override_targets: Some(&targets),
        uploads: Default::default(),
    })
    .expect("r2");
    let r2_text = r2["assistantMessage"]["content"].as_str().expect("txt");
    assert!(!r2_text.contains("FAKE NO TOOL PASS"));
    assert!(r2_text.contains("미확정 — QA 조회가 수행되지 않았어요"));
    assert_eq!(r2_exec.calls.load(Ordering::SeqCst), 1);

    srv.shutdown().await;
}
