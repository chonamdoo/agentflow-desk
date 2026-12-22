#![forbid(unsafe_code)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_db::completion_checks::{
    AutoTurnGate, COMPLETION_CHECK_MAX_RETURNS, COMPLETION_CHECK_USAGE_ORIGIN,
    CompletionCheckFailureSummary, CreateCompletionCheckChainInput, DETAIL_QUEUED_TURN_MISSING,
    DETAIL_UNATTENDED_WRITE_UNAVAILABLE, EnqueueRetryTurnInput, EnqueueRetryTurnOutcome,
    REASON_APPROVAL_REQUIRED, REASON_INTERRUPTED, REASON_NO_PROGRESS, REASON_RETRY_UNAVAILABLE,
    REASON_STOPPED, STATE_CHECK_PENDING, STATE_REPORTED, STATE_RETRY_QUEUED, STATUS_FAILED,
    STATUS_NOT_RUN, STATUS_PASSED, STOP_APPROVAL_CHANGED, STOP_CANCEL, STOP_ESTOP,
    STOP_FEATURE_DISABLED, STOP_POLICY_DENIED, STOP_PROJECT_PAUSED, STOP_PROVIDER_DISABLED,
    STOP_USAGE_LIMIT, STOP_USER_MESSAGE, StoredCheckProcessIdentity, TryStartAutoTurnOutcome,
    TryStartCheckOutcome, build_completion_check_item_json, compute_commands_hash,
    read_project_completion_checks_setting,
};
use af_desk_db::project_config::ProjectCheckConfig;
use af_desk_db::settings::{SettingsWriter, validate_settings_patch};
use af_desk_db::write_sessions::TurnOrigin;
use af_desk_db::{DbError, DeskDb, UsageInitiatorKind};
use af_desk_server::capability::{Capability, CapabilityState};
use af_desk_server::completion_checks::{
    AutoTurnStartDecision, CHECK_OWNER_ENV_KEY, MAX_FAILURE_LOG_TAIL_BYTES, before_auto_turn_start,
    build_check_command, build_retry_prompt, can_auto_retry_provider, compute_failure_signature,
    is_class_b_off_value, map_policy_deny_reason, parse_autonomy_level_fail_closed,
    parse_elevation_grant_fail_closed, reap_stored_identities, redact_and_tail_8kb,
};
use af_desk_server::config::{Config, HostMode};
use af_desk_server::policy_shadow::TurnProvenance;
use af_desk_server::providers::SupportedProvider;
use af_desk_server::server::{RunningServer, spawn_server};
use af_protocol::policy::{AutonomyLevel, ElevationGrant, PolicyDenyReason};
use af_qa_node::process_identity::{
    OwnedProcessIdentity, OwnedReapOutcome, capture_owned_process_identity, is_process_group_alive,
    reap_owned_process_group_async,
};
use http::{Method, Request, StatusCode, header};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "completion-checks-test-token-0123456789";

static SEQ: AtomicU64 = AtomicU64::new(0);

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-cc-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("temp dir");
    dir
}

fn init_git_repo(dir: &Path) {
    fs::create_dir_all(dir).expect("repo dir");
    let run = |args: &[&str]| {
        let status = Command::new("git")
            .args(args)
            .current_dir(dir)
            .status()
            .expect("git");
        assert!(status.success(), "git {args:?} failed");
    };
    run(&["init"]);
    run(&["config", "user.email", "test@example.com"]);
    run(&["config", "user.name", "Test"]);
    fs::write(dir.join("README.md"), "init\n").expect("readme");
    run(&["add", "."]);
    run(&["commit", "-m", "init"]);
}

fn write_project_checks(repo: &Path, checks: Value) {
    let dir = repo.join(".codeden");
    fs::create_dir_all(&dir).expect("codeden dir");
    fs::write(
        dir.join("project.json"),
        serde_json::to_string_pretty(&json!({ "checks": checks })).expect("json"),
    )
    .expect("project.json");
}

fn write_executable(path: &Path, body: &str) {
    fs::write(path, body).expect("write script");
    fs::set_permissions(path, fs::Permissions::from_mode(0o755)).expect("chmod");
}

fn open_test_db(root: &Path) -> (PathBuf, Arc<DeskDb>) {
    let data_dir = root.join("data");
    fs::create_dir_all(&data_dir).expect("data dir");
    let db = DeskDb::open(
        &data_dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db");
    (data_dir, Arc::new(db))
}

fn seed_project_and_session(
    db: &DeskDb,
    repo: &Path,
    provider: &str,
    autonomy: &str,
) -> (String, String, String, String) {
    let (project, _) = db
        .create_project(&json!({
            "name": "cc-proj",
            "path": repo.display().to_string(),
        }))
        .expect("create project");
    let (session, _) = db
        .create_session(
            &json!({
                "projectId": project.id,
                "role": "agent",
                "provider": provider,
                "purpose": "completion check test",
                "autonomy": autonomy,
                "cwd": repo.display().to_string(),
            }),
            UsageInitiatorKind::Owner,
        )
        .expect("create session");
    let turn = db
        .append_session_turn_message(
            &session.id,
            "messages",
            &json!({ "text": "edit code" }),
            TurnOrigin::Owner,
        )
        .expect("turn");
    let turn_id = turn["turnId"].as_str().expect("turn id").to_string();
    let thread_id = turn["threadId"].as_str().expect("thread id").to_string();
    (project.id, session.id, turn_id, thread_id)
}

fn test_config(data_dir: PathBuf, lock_dir: PathBuf, label: &str) -> Config {
    Config {
        port: 0,
        host: "127.0.0.1".to_string(),
        token: TEST_TOKEN.to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        version: "0.2.0-test".to_string(),
        instance_id: format!("cc-test-{label}"),
        attach_port: None,
        headless_host: true,
        host_mode: HostMode::Normal,
        resume_cmd: None,
    }
}

async fn http_req_full(
    port: u16,
    method: Method,
    path: &str,
    auth: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, Option<String>, Value) {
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
    if let Some(tok) = auth {
        builder = builder.header("authorization", format!("Bearer {tok}"));
    }
    let req = builder
        .body(Full::new(bytes::Bytes::from(bytes)))
        .expect("request");
    let resp = sender.send_request(req).await.expect("send");
    let status = resp.status();
    let cache_control = resp
        .headers()
        .get(header::CACHE_CONTROL)
        .and_then(|v| v.to_str().ok())
        .map(ToString::to_string);
    let raw = resp.into_body().collect().await.expect("body").to_bytes();
    (
        status,
        cache_control,
        serde_json::from_slice(&raw).unwrap_or(Value::Null),
    )
}

async fn start_test_server(root: &Path, label: &str) -> (RunningServer, PathBuf) {
    let lock_dir = root.join("lock");
    let data_dir = root.join("data");
    fs::create_dir_all(&lock_dir).expect("lock dir");
    fs::create_dir_all(&data_dir).expect("data dir");
    let srv = spawn_server(test_config(data_dir.clone(), lock_dir, label), None)
        .await
        .expect("spawn server");
    (srv, data_dir)
}

fn sample_failure(index: usize, exit_code: i32) -> CompletionCheckFailureSummary {
    CompletionCheckFailureSummary {
        index,
        command: "test-cmd".to_string(),
        exit_code: Some(exit_code),
        timed_out: false,
        log_tail_bytes: 12,
    }
}

fn create_pending_chain(
    db: &DeskDb,
    project_id: &str,
    session_id: &str,
    turn_id: &str,
    thread_id: &str,
    hash: &str,
) -> String {
    db.create_completion_check_chain(CreateCompletionCheckChainInput {
        project_id,
        session_id,
        origin_turn_id: turn_id,
        origin_thread_id: thread_id,
        commands_hash: hash,
        code_fingerprint: Some("fp-0"),
        origin_elevation_grant: "owner",
        origin_autonomy: "full",
        initial_close: None,
    })
    .expect("create chain")
    .expect("chain record")
    .id
}

#[test]
fn settings_patch_rejects_completion_checks_including_parent_object_bypass() {
    let root = unique_temp_dir("settings-bypass");
    let (data_dir, db) = open_test_db(&root);
    let repo = root.join("repo");
    fs::create_dir_all(&repo).expect("repo");
    let (pid, _, _, _) = seed_project_and_session(&db, &repo, "claude", "full");

    let direct_patch = json!({
        "projects": {
            &pid: {
                "completionChecks": {
                    "enabled": true,
                    "approvedHash": "a".repeat(64),
                    "approvedAt": "2026-12-22T00:00:00Z"
                }
            }
        }
    });
    assert!(matches!(
        validate_settings_patch(&direct_patch).expect_err("must reject direct patch"),
        DbError::InvalidInput {
            code: "invalid_settings_patch",
            ..
        }
    ));

    let null_field_patch = json!({
        "projects": {
            &pid: {
                "completionChecks": null
            }
        }
    });
    assert!(matches!(
        validate_settings_patch(&null_field_patch).expect_err("must reject null field"),
        DbError::InvalidInput {
            code: "invalid_settings_patch",
            ..
        }
    ));

    let hash = "b".repeat(64);
    db.save_project_completion_checks(&data_dir, &pid, true, Some(&hash))
        .expect("save via dedicated API");

    assert!(matches!(
        db.patch_settings_json(&data_dir, &json!({ "projects": { &pid: null } }))
            .expect_err("must reject parent null delete bypass"),
        DbError::InvalidInput {
            code: "invalid_settings_patch",
            ..
        }
    ));

    let unrelated = db
        .patch_settings_json(
            &data_dir,
            &json!({ "projects": { &pid: { "model": "m1" } } }),
        )
        .expect("unrelated project patch allowed");
    let preserved = read_project_completion_checks_setting(&unrelated, &pid);
    assert!(preserved.enabled);
    assert_eq!(preserved.approved_hash.as_deref(), Some(hash.as_str()));

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn command_hash_depends_on_source_and_effective_timeout() {
    let checks_default = vec![ProjectCheckConfig::Command("echo ok".to_string())];
    let checks_600 = vec![ProjectCheckConfig::Spec(
        af_desk_db::project_config::ProjectCheckSpec {
            command: "echo ok".to_string(),
            timeout_sec: Some(600),
        },
    )];
    let checks_601 = vec![ProjectCheckConfig::Spec(
        af_desk_db::project_config::ProjectCheckSpec {
            command: "echo ok".to_string(),
            timeout_sec: Some(601),
        },
    )];
    let h_codeden = compute_commands_hash(".codeden/project.json", &checks_default);
    assert_eq!(h_codeden.len(), 64);
    assert_eq!(
        h_codeden,
        compute_commands_hash(".codeden/project.json", &checks_600)
    );
    assert_ne!(
        h_codeden,
        compute_commands_hash(".agentflow/project.json", &checks_default)
    );
    assert_ne!(
        h_codeden,
        compute_commands_hash(".codeden/project.json", &checks_601)
    );
}

#[tokio::test]
async fn api_capability_gate_auth_owner_delete_exception_and_approval_lifecycle() {
    let root = unique_temp_dir("api");
    let repo = root.join("repo");
    init_git_repo(&repo);
    write_project_checks(&repo, json!(["echo ok"]));
    let (srv, data_dir) = start_test_server(&root, "api").await;
    let db = srv.state().db.clone().expect("db");
    let port = srv.port();

    let (_, _, snap) =
        http_req_full(port, Method::GET, "/api/snapshot", Some(TEST_TOKEN), None).await;
    let cap_state: CapabilityState = serde_json::from_value(
        snap["capabilities"]["items"][Capability::SessionsCompletionChecks.id()].clone(),
    )
    .expect("capability state");
    assert!(matches!(cap_state, CapabilityState::Unavailable { .. }));

    let (st_proj, _, proj) = http_req_full(
        port,
        Method::POST,
        "/api/projects",
        Some(TEST_TOKEN),
        Some(json!({ "name": "api-proj", "path": repo.display().to_string() })),
    )
    .await;
    assert_eq!(st_proj, StatusCode::CREATED, "{proj}");
    let pid = proj["project"]["id"].as_str().expect("pid").to_string();
    let api_path = format!("/api/projects/{pid}/completion-checks");

    let (st_unauth, _, _) = http_req_full(port, Method::GET, &api_path, None, None).await;
    assert_eq!(st_unauth, StatusCode::UNAUTHORIZED);

    let (st_del_unauth, _, _) = http_req_full(port, Method::DELETE, &api_path, None, None).await;
    assert_eq!(st_del_unauth, StatusCode::UNAUTHORIZED);

    let (st_disabled, cc_hdr, err_disabled) =
        http_req_full(port, Method::GET, &api_path, Some(TEST_TOKEN), None).await;
    assert_eq!(st_disabled, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(cc_hdr.as_deref(), Some("no-store"));
    assert_eq!(err_disabled["error"]["code"], "capability_unavailable");
    assert_eq!(err_disabled["error"]["reason"], "disabled");

    let (st_put_off_disabled, _, _) = http_req_full(
        port,
        Method::PUT,
        &api_path,
        Some(TEST_TOKEN),
        Some(json!({ "enabled": false })),
    )
    .await;
    assert_eq!(st_put_off_disabled, StatusCode::SERVICE_UNAVAILABLE);

    let (st_pair, _, pair) = http_req_full(
        port,
        Method::POST,
        "/api/network/mobile-pair",
        Some(TEST_TOKEN),
        Some(json!({ "scope": "mobile:standard", "allowLoopback": true })),
    )
    .await;
    assert_eq!(st_pair, StatusCode::OK, "{pair}");
    let pair_code = pair["code"].as_str().expect("pair code");
    let (st_ex, _, ex) = http_req_full(
        port,
        Method::POST,
        "/api/auth/pair/exchange",
        None,
        Some(json!({
            "code": pair_code,
            "deviceName": "Test Mobile",
            "host": format!("127.0.0.1:{port}")
        })),
    )
    .await;
    assert_eq!(st_ex, StatusCode::OK, "{ex}");
    let mobile_token = ex["sessionToken"].as_str().expect("mobile token");

    let (st_mob_del, _, mob_del_err) =
        http_req_full(port, Method::DELETE, &api_path, Some(mobile_token), None).await;
    assert_eq!(st_mob_del, StatusCode::FORBIDDEN, "{mob_del_err}");
    assert_eq!(mob_del_err["error"]["code"], "owner_required");

    let saved_hash = "1".repeat(64);
    db.save_project_completion_checks(&data_dir, &pid, true, Some(&saved_hash))
        .expect("seed saved approval");
    let (sess, _) = db
        .create_session(
            &json!({ "projectId": pid, "role": "agent", "provider": "claude", "purpose": "del", "autonomy": "full", "cwd": repo.display().to_string() }),
            UsageInitiatorKind::Owner,
        )
        .expect("session");
    let turn = db
        .append_session_turn_message(
            &sess.id,
            "messages",
            &json!({ "text": "x" }),
            TurnOrigin::Owner,
        )
        .expect("turn");
    let chain_while_disabled = create_pending_chain(
        &db,
        &pid,
        &sess.id,
        turn["turnId"].as_str().expect("tid"),
        turn["threadId"].as_str().expect("thid"),
        &saved_hash,
    );
    let (st_del_ok, cc_del, del_body) =
        http_req_full(port, Method::DELETE, &api_path, Some(TEST_TOKEN), None).await;
    assert_eq!(st_del_ok, StatusCode::OK, "{del_body}");
    assert_eq!(cc_del.as_deref(), Some("no-store"));
    assert_eq!(del_body["enabled"], false);
    assert_eq!(del_body["approval"]["state"], "not_approved");
    let revoked_chain = db
        .get_completion_check_chain(&chain_while_disabled)
        .expect("get")
        .expect("chain");
    assert_eq!(revoked_chain.state, STATE_REPORTED);
    assert_eq!(
        revoked_chain.stopped_by.as_deref(),
        Some(STOP_APPROVAL_CHANGED)
    );

    srv.set_test_completion_checks_enabled(true);

    let (st_mob_get, _, mob_get_err) =
        http_req_full(port, Method::GET, &api_path, Some(mobile_token), None).await;
    assert_eq!(st_mob_get, StatusCode::FORBIDDEN, "{mob_get_err}");
    assert_eq!(mob_get_err["error"]["code"], "owner_required");
    let (st_mob_put, _, mob_put_err) = http_req_full(
        port,
        Method::PUT,
        &api_path,
        Some(mobile_token),
        Some(json!({ "enabled": false })),
    )
    .await;
    assert_eq!(st_mob_put, StatusCode::FORBIDDEN, "{mob_put_err}");
    assert_eq!(mob_put_err["error"]["code"], "owner_required");

    let (st_get, cc_get, get_body) =
        http_req_full(port, Method::GET, &api_path, Some(TEST_TOKEN), None).await;
    assert_eq!(st_get, StatusCode::OK, "{get_body}");
    assert_eq!(cc_get.as_deref(), Some("no-store"));
    assert_eq!(get_body["schema"], 1);
    assert_eq!(get_body["enabled"], false);
    assert_eq!(get_body["approval"]["state"], "not_approved");
    assert_eq!(get_body["maxReturns"], 3);
    assert_eq!(get_body["duplicateHookNotice"], true);
    let hash = get_body["current"]["hash"]
        .as_str()
        .expect("hash")
        .to_string();

    let (st_unknown, _, err_unknown) = http_req_full(
        port,
        Method::PUT,
        &api_path,
        Some(TEST_TOKEN),
        Some(json!({ "enabled": false, "extra": 1 })),
    )
    .await;
    assert_eq!(st_unknown, StatusCode::BAD_REQUEST);
    assert_eq!(err_unknown["error"]["code"], "invalid_completion_checks");

    let (st_no_hash, _, err_no_hash) = http_req_full(
        port,
        Method::PUT,
        &api_path,
        Some(TEST_TOKEN),
        Some(json!({ "enabled": true })),
    )
    .await;
    assert_eq!(st_no_hash, StatusCode::BAD_REQUEST);
    assert_eq!(err_no_hash["error"]["code"], "invalid_completion_checks");

    let (st_404, _, err_404) = http_req_full(
        port,
        Method::GET,
        "/api/projects/no-such-project/completion-checks",
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st_404, StatusCode::NOT_FOUND);
    assert_eq!(err_404["error"]["code"], "project_not_found");

    let (st_changed, _, err_changed) = http_req_full(
        port,
        Method::PUT,
        &api_path,
        Some(TEST_TOKEN),
        Some(json!({ "enabled": true, "approvedHash": "0".repeat(64) })),
    )
    .await;
    assert_eq!(st_changed, StatusCode::CONFLICT);
    assert_eq!(err_changed["error"]["code"], "completion_checks_changed");

    let (st_ok, cc_put, put_body) = http_req_full(
        port,
        Method::PUT,
        &api_path,
        Some(TEST_TOKEN),
        Some(json!({ "enabled": true, "approvedHash": hash })),
    )
    .await;
    assert_eq!(st_ok, StatusCode::OK, "{put_body}");
    assert_eq!(cc_put.as_deref(), Some("no-store"));
    assert_eq!(put_body["enabled"], true);
    assert_eq!(put_body["approval"]["state"], "approved");

    write_project_checks(&repo, json!(["echo changed"]));
    let (_, _, get_changed) =
        http_req_full(port, Method::GET, &api_path, Some(TEST_TOKEN), None).await;
    assert_eq!(get_changed["approval"]["state"], "changed");

    let (st_off, _, off_body) = http_req_full(
        port,
        Method::PUT,
        &api_path,
        Some(TEST_TOKEN),
        Some(json!({ "enabled": false })),
    )
    .await;
    assert_eq!(st_off, StatusCode::OK);
    assert_eq!(off_body["enabled"], false);
    assert_eq!(off_body["approval"]["state"], "not_approved");

    write_project_checks(&repo, json!([]));
    let (st_empty, _, err_empty) = http_req_full(
        port,
        Method::PUT,
        &api_path,
        Some(TEST_TOKEN),
        Some(json!({ "enabled": true, "approvedHash": hash })),
    )
    .await;
    assert_eq!(st_empty, StatusCode::CONFLICT);
    assert_eq!(err_empty["error"]["code"], "completion_checks_empty");

    fs::write(repo.join(".codeden/project.json"), "{bad json").expect("bad json");
    let (st_inv, _, err_inv) = http_req_full(
        port,
        Method::PUT,
        &api_path,
        Some(TEST_TOKEN),
        Some(json!({ "enabled": true, "approvedHash": hash })),
    )
    .await;
    assert_eq!(st_inv, StatusCode::CONFLICT);
    assert_eq!(err_inv["error"]["code"], "project_config_invalid");

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn invariant_k1_d1_e1_l1_r1_c1_and_schema_guards() {
    let root = unique_temp_dir("invariants");
    let (_, db) = open_test_db(&root);
    let repo = root.join("repo");
    fs::create_dir_all(&repo).expect("repo");
    let hash = "c".repeat(64);
    let (pid, sid1, turn1, thread1) = seed_project_and_session(&db, &repo, "claude", "full");
    let chain_id = create_pending_chain(&db, &pid, &sid1, &turn1, &thread1, &hash);

    assert!(matches!(
        db.try_start_completion_check(&chain_id, None)
            .expect("start"),
        TryStartCheckOutcome::Started(_)
    ));

    let bare_pgid_err = db.with_write_tx(|tx| {
        tx.execute(
            "UPDATE completion_check_chains SET check_pgid = 12345 WHERE id = ?1",
            [&chain_id],
        )?;
        Ok(())
    });
    assert!(
        bare_pgid_err.is_err(),
        "bare check_pgid must violate CHECK constraint"
    );

    let (sess2, _) = db
        .create_session(
            &json!({ "projectId": pid, "role": "agent", "provider": "claude", "purpose": "second", "autonomy": "full", "cwd": repo.display().to_string() }),
            UsageInitiatorKind::Owner,
        )
        .expect("sess2");
    let t2 = db
        .append_session_turn_message(
            &sess2.id,
            "messages",
            &json!({ "text": "x" }),
            TurnOrigin::Owner,
        )
        .expect("t2");
    let chain2 = create_pending_chain(
        &db,
        &pid,
        &sess2.id,
        t2["turnId"].as_str().expect("tid2"),
        t2["threadId"].as_str().expect("th2"),
        &hash,
    );
    assert!(matches!(
        db.try_start_completion_check(&chain2, None)
            .expect("c1 busy"),
        TryStartCheckOutcome::Busy
    ));

    let failure = sample_failure(0, 1);
    let sig = compute_failure_signature(&[failure.clone()]);

    let stale = db
        .finish_completion_check_and_enqueue_retry(EnqueueRetryTurnInput {
            chain_id: &chain_id,
            expected_returned_count: 1,
            code_fingerprint: "fp-1",
            failure_signature: &sig,
            failures: &[failure.clone()],
            prompt: "retry",
            origin_thread_id: &thread1,
            origin_elevation_grant: "owner",
        })
        .expect("stale cas");
    assert_eq!(stale, EnqueueRetryTurnOutcome::Stale);

    let mut recorded_ids = Vec::new();
    for attempt in 0..COMPLETION_CHECK_MAX_RETURNS {
        if attempt > 0 {
            assert!(matches!(
                db.try_start_completion_check(&chain_id, None)
                    .expect("restart check"),
                TryStartCheckOutcome::Started(_)
            ));
        }
        let fp = format!("fp-{}", attempt + 1);
        let enq = db
            .finish_completion_check_and_enqueue_retry(EnqueueRetryTurnInput {
                chain_id: &chain_id,
                expected_returned_count: attempt,
                code_fingerprint: &fp,
                failure_signature: &sig,
                failures: &[failure.clone()],
                prompt: "retry",
                origin_thread_id: &thread1,
                origin_elevation_grant: "owner",
            })
            .expect("enqueue");
        let auto_tid = match enq {
            EnqueueRetryTurnOutcome::Enqueued {
                auto_turn_id,
                dedup_key,
                ..
            } => {
                assert_eq!(
                    dedup_key,
                    format!("completion_check:{chain_id}:{}", attempt + 1)
                );
                auto_turn_id
            }
            EnqueueRetryTurnOutcome::Stale => panic!("expected enqueue"),
        };
        recorded_ids.push(auto_tid.clone());
        let started = db
            .try_start_completion_check_auto_turn(&chain_id, &auto_tid, AutoTurnGate::Allow)
            .expect("start auto");
        assert!(matches!(started, TryStartAutoTurnOutcome::Started { .. }));
        if attempt + 1 < COMPLETION_CHECK_MAX_RETURNS {
            let next_fp = format!("fp-after-{}", attempt + 1);
            let moved = db
                .finish_completion_check_auto_turn(&chain_id, true, Some(&next_fp), None, &thread1)
                .expect("finish auto")
                .expect("chain");
            assert_eq!(moved.state, STATE_CHECK_PENDING);
        }
    }

    let overflow = db.finish_completion_check_and_enqueue_retry(EnqueueRetryTurnInput {
        chain_id: &chain_id,
        expected_returned_count: 3,
        code_fingerprint: "fp-4",
        failure_signature: &sig,
        failures: &[failure],
        prompt: "retry",
        origin_thread_id: &thread1,
        origin_elevation_grant: "owner",
    });
    assert!(overflow.is_err());

    let no_prog = db
        .finish_completion_check_auto_turn(&chain_id, false, Some("fp-3"), None, &thread1)
        .expect("e1 close")
        .expect("chain");
    assert_eq!(no_prog.state, STATE_REPORTED);
    assert_eq!(no_prog.status.as_deref(), Some(STATUS_FAILED));
    assert_eq!(no_prog.reason.as_deref(), Some(REASON_NO_PROGRESS));
    assert_eq!(no_prog.auto_turn_ids(), recorded_ids);

    let item_json = build_completion_check_item_json(&no_prog);
    assert_eq!(item_json["autoTurnIds"], json!(recorded_ids));
    assert!(item_json.get("stopDetail").is_some());

    let late = db
        .finish_completion_check_close(&chain_id, 3, STATUS_PASSED, None, None, None, Some(&[]))
        .expect("late finish");
    assert!(late.is_none());

    let (pid_m, sid_m, tm, thm) = seed_project_and_session(&db, &repo, "claude", "full");
    let c_missing = create_pending_chain(&db, &pid_m, &sid_m, &tm, &thm, &hash);
    assert!(matches!(
        db.try_start_completion_check(&c_missing, None)
            .expect("start"),
        TryStartCheckOutcome::Started(_)
    ));
    let missing_tid = match db
        .finish_completion_check_and_enqueue_retry(EnqueueRetryTurnInput {
            chain_id: &c_missing,
            expected_returned_count: 0,
            code_fingerprint: "fp-m",
            failure_signature: &sig,
            failures: &[sample_failure(0, 1)],
            prompt: "retry",
            origin_thread_id: &thm,
            origin_elevation_grant: "owner",
        })
        .expect("enqueue")
    {
        EnqueueRetryTurnOutcome::Enqueued { auto_turn_id, .. } => auto_turn_id,
        EnqueueRetryTurnOutcome::Stale => panic!("expected enqueue"),
    };
    db.with_write_tx(|tx| {
        tx.execute(
            "DELETE FROM turns WHERE session_id = ?1 AND id = ?2",
            af_desk_db::rusqlite::params![sid_m, missing_tid],
        )?;
        Ok(())
    })
    .expect("delete queued turn");
    let closed_missing = match db
        .try_start_completion_check_auto_turn(&c_missing, &missing_tid, AutoTurnGate::Allow)
        .expect("missing turn")
    {
        TryStartAutoTurnOutcome::Closed(c) => c,
        other => panic!("expected closed, got {other:?}"),
    };
    assert_eq!(closed_missing.reason.as_deref(), Some(REASON_INTERRUPTED));
    assert_eq!(
        closed_missing.stop_detail.as_deref(),
        Some(DETAIL_QUEUED_TURN_MISSING)
    );

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn invariant_k2_and_restart_recovery_for_each_persisted_state() {
    let root = unique_temp_dir("restart");
    let (data_dir, db) = open_test_db(&root);
    let repo = root.join("repo");
    fs::create_dir_all(&repo).expect("repo");
    let hash = "d".repeat(64);

    let (pid, sid_a, t_a, th_a) = seed_project_and_session(&db, &repo, "claude", "full");
    let c_pending = create_pending_chain(&db, &pid, &sid_a, &t_a, &th_a, &hash);

    let (sess_b, _) = db
        .create_session(
            &json!({ "projectId": pid, "role": "agent", "provider": "claude", "purpose": "b", "autonomy": "full", "cwd": repo.display().to_string() }),
            UsageInitiatorKind::Owner,
        )
        .expect("b");
    let tb = db
        .append_session_turn_message(
            &sess_b.id,
            "messages",
            &json!({ "text": "b" }),
            TurnOrigin::Owner,
        )
        .expect("tb");
    let c_running = create_pending_chain(
        &db,
        &pid,
        &sess_b.id,
        tb["turnId"].as_str().expect("tb"),
        tb["threadId"].as_str().expect("thb"),
        &hash,
    );
    assert!(matches!(
        db.try_start_completion_check(&c_running, None)
            .expect("start"),
        TryStartCheckOutcome::Started(_)
    ));
    let stored_ident = StoredCheckProcessIdentity {
        pgid: 42424,
        boot_id: "boot-test".to_string(),
        leader_lstart: "Mon Jan 1 00:00:00 2026".to_string(),
        leader_exe: "bash".to_string(),
        owner_marker: "tok-42424".to_string(),
        restore_generation: String::new(),
    };
    assert!(
        db.set_completion_check_identity(&c_running, &stored_ident)
            .expect("ident")
    );

    let (sess_c, _) = db
        .create_session(
            &json!({ "projectId": pid, "role": "agent", "provider": "claude", "purpose": "c", "autonomy": "full", "cwd": repo.display().to_string() }),
            UsageInitiatorKind::Owner,
        )
        .expect("c");
    let tc = db
        .append_session_turn_message(
            &sess_c.id,
            "messages",
            &json!({ "text": "c" }),
            TurnOrigin::Owner,
        )
        .expect("tc");
    let th_c = tc["threadId"].as_str().expect("thc").to_string();
    let c_queued = create_pending_chain(
        &db,
        &pid,
        &sess_c.id,
        tc["turnId"].as_str().expect("tc"),
        &th_c,
        &hash,
    );
    let sig = compute_failure_signature(&[sample_failure(0, 1)]);
    let q_turn_id = "auto-turn-queued-1";
    db.with_write_tx(|tx| {
        tx.execute(
            "UPDATE completion_check_chains SET state = 'retry_queued', returned_count = 2, auto_turn_ids_json = ?2 WHERE id = ?1",
            af_desk_db::rusqlite::params![c_queued, json!([q_turn_id]).to_string()],
        )?;
        tx.execute(
            "INSERT INTO turns (session_id, id, thread_id, status, started_at, kind) VALUES (?1, ?2, ?3, 'queued', '2026-12-22T00:00:00Z', 'completion_check')",
            af_desk_db::rusqlite::params![sess_c.id, q_turn_id, th_c],
        )?;
        tx.execute(
            "INSERT INTO items (session_id, id, thread_id, turn_id, position, kind, status, data, created_at, updated_at) VALUES (?1, 'item-q', ?2, ?3, 9, 'user_message', 'completed', ?4, '2026-12-22T00:00:00Z', '2026-12-22T00:00:00Z')",
            af_desk_db::rusqlite::params![sess_c.id, th_c, q_turn_id, json!({"input":{"text":"fix me"}}).to_string()],
        )?;
        Ok(())
    })
    .expect("seed retry_queued");
    let _ = sig;

    let (sess_d, _) = db
        .create_session(
            &json!({ "projectId": pid, "role": "agent", "provider": "claude", "purpose": "d", "autonomy": "full", "cwd": repo.display().to_string() }),
            UsageInitiatorKind::Owner,
        )
        .expect("d");
    let td = db
        .append_session_turn_message(
            &sess_d.id,
            "messages",
            &json!({ "text": "d" }),
            TurnOrigin::Owner,
        )
        .expect("td");
    let c_retry_running = create_pending_chain(
        &db,
        &pid,
        &sess_d.id,
        td["turnId"].as_str().expect("td"),
        td["threadId"].as_str().expect("thd"),
        &hash,
    );
    db.with_write_tx(|tx| {
        tx.execute(
            "UPDATE completion_check_chains SET state = 'retry_running', returned_count = 1 WHERE id = ?1",
            [&c_retry_running],
        )?;
        Ok(())
    })
    .expect("seed retry_running");

    drop(db);
    let reopened = DeskDb::open(
        &data_dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("reopen db");
    let report = reopened
        .reconcile_completion_checks_on_boot(true)
        .expect("reconcile enabled");
    assert!(report.orphan_identities.iter().any(|i| i.pgid == 42424));
    assert!(
        report
            .queued_recoveries
            .iter()
            .any(|r| r.turn_id == q_turn_id)
    );

    let after_pending = reopened
        .get_completion_check_chain(&c_pending)
        .expect("get")
        .expect("some");
    assert_eq!(after_pending.state, STATE_CHECK_PENDING);

    let after_running = reopened
        .get_completion_check_chain(&c_running)
        .expect("get")
        .expect("some");
    assert_eq!(after_running.state, STATE_CHECK_PENDING);
    assert!(after_running.stored_process_identity().is_none());

    let after_queued = reopened
        .get_completion_check_chain(&c_queued)
        .expect("get")
        .expect("some");
    assert_eq!(after_queued.state, STATE_RETRY_QUEUED);
    assert_eq!(after_queued.returned_count, 2);

    let after_retry_running = reopened
        .get_completion_check_chain(&c_retry_running)
        .expect("get")
        .expect("some");
    assert_eq!(after_retry_running.state, STATE_REPORTED);
    assert_eq!(after_retry_running.status.as_deref(), Some(STATUS_FAILED));
    assert_eq!(
        after_retry_running.reason.as_deref(),
        Some(REASON_INTERRUPTED)
    );
    assert_eq!(after_retry_running.returned_count, 1);

    let _ = reopened
        .reconcile_completion_checks_on_boot(false)
        .expect("reconcile disabled");
    let closed_by_off = reopened
        .get_completion_check_chain(&c_pending)
        .expect("get")
        .expect("some");
    assert_eq!(closed_by_off.state, STATE_REPORTED);
    assert_eq!(
        closed_by_off.stopped_by.as_deref(),
        Some(STOP_FEATURE_DISABLED)
    );
    let queued_closed = reopened
        .get_completion_check_chain(&c_queued)
        .expect("get")
        .expect("some");
    assert_eq!(queued_closed.state, STATE_REPORTED);
    assert_eq!(
        queued_closed.stopped_by.as_deref(),
        Some(STOP_FEATURE_DISABLED)
    );

    let reenabled = reopened
        .reconcile_completion_checks_on_boot(true)
        .expect("re-enable must not reopen");
    assert!(reenabled.pending_chains.is_empty());
    assert!(reenabled.queued_recoveries.is_empty());

    let _ = fs::remove_dir_all(&root);
}

#[test]
fn invariant_s1_each_stop_reason_and_kill_switch_separately() {
    let root = unique_temp_dir("stops");
    let (data_dir, db) = open_test_db(&root);
    let repo = root.join("repo");
    fs::create_dir_all(&repo).expect("repo");
    let hash = "e".repeat(64);

    let (pid_u, sid_u, tu, thu) = seed_project_and_session(&db, &repo, "claude", "full");
    let c_user = create_pending_chain(&db, &pid_u, &sid_u, &tu, &thu, &hash);
    db.append_session_turn_message(
        &sid_u,
        "messages",
        &json!({ "text": "next user msg" }),
        TurnOrigin::Owner,
    )
    .expect("user msg");
    let rec_u = db
        .get_completion_check_chain(&c_user)
        .expect("get")
        .expect("some");
    assert_eq!(rec_u.state, STATE_REPORTED);
    assert_eq!(rec_u.status.as_deref(), Some(STATUS_NOT_RUN));
    assert_eq!(rec_u.reason.as_deref(), Some(REASON_STOPPED));
    assert_eq!(rec_u.stopped_by.as_deref(), Some(STOP_USER_MESSAGE));

    let (pid_c, sid_c, tc, thc) = seed_project_and_session(&db, &repo, "claude", "full");
    let c_cancel = create_pending_chain(&db, &pid_c, &sid_c, &tc, &thc, &hash);
    db.append_session_turn_message(&sid_c, "interrupt", &json!({}), TurnOrigin::Owner)
        .expect("cancel");
    assert_eq!(
        db.get_completion_check_chain(&c_cancel)
            .expect("get")
            .expect("some")
            .stopped_by
            .as_deref(),
        Some(STOP_CANCEL)
    );

    let (pid_e, sid_e, te, the) = seed_project_and_session(&db, &repo, "claude", "full");
    let c_estop = create_pending_chain(&db, &pid_e, &sid_e, &te, &the, &hash);
    db.set_estop(true).expect("estop on");
    db.set_estop(false).expect("estop off");
    assert_eq!(
        db.get_completion_check_chain(&c_estop)
            .expect("get")
            .expect("some")
            .stopped_by
            .as_deref(),
        Some(STOP_ESTOP)
    );

    let (pid_k, sid_k, tk, thk) = seed_project_and_session(&db, &repo, "claude", "full");
    let c_kill = create_pending_chain(&db, &pid_k, &sid_k, &tk, &thk, &hash);
    db.set_project_kill_switch(&pid_k, true)
        .expect("kill switch");
    let rec_k = db
        .get_completion_check_chain(&c_kill)
        .expect("get")
        .expect("some");
    assert_eq!(rec_k.state, STATE_REPORTED);
    assert_eq!(rec_k.stopped_by.as_deref(), Some(STOP_PROJECT_PAUSED));

    let (pid_p, sid_p, tp, thp) = seed_project_and_session(&db, &repo, "claude", "full");
    let c_pause = create_pending_chain(&db, &pid_p, &sid_p, &tp, &thp, &hash);
    db.set_project_automation_settings(&pid_p, false)
        .expect("pause project");
    assert_eq!(
        db.get_completion_check_chain(&c_pause)
            .expect("get")
            .expect("some")
            .stopped_by
            .as_deref(),
        Some(STOP_PROJECT_PAUSED)
    );

    let (pid_d, sid_d, td, thd) = seed_project_and_session(&db, &repo, "codex", "full");
    let c_disabled = create_pending_chain(&db, &pid_d, &sid_d, &td, &thd, &hash);
    db.patch_settings_json(
        &data_dir,
        &json!({ "providers": { "disabled": ["codex"] } }),
    )
    .expect("disable codex");
    assert_eq!(
        db.get_completion_check_chain(&c_disabled)
            .expect("get")
            .expect("some")
            .stopped_by
            .as_deref(),
        Some(STOP_PROVIDER_DISABLED)
    );

    let (pid_a, sid_a, ta, tha) = seed_project_and_session(&db, &repo, "claude", "full");
    db.save_project_completion_checks(&data_dir, &pid_a, true, Some(&hash))
        .expect("enable");
    let c_approval = create_pending_chain(&db, &pid_a, &sid_a, &ta, &tha, &hash);
    db.save_project_completion_checks(&data_dir, &pid_a, false, None)
        .expect("disable");
    assert_eq!(
        db.get_completion_check_chain(&c_approval)
            .expect("get")
            .expect("some")
            .stopped_by
            .as_deref(),
        Some(STOP_APPROVAL_CHANGED)
    );

    assert_eq!(map_policy_deny_reason(PolicyDenyReason::HostBootHold), None);
    assert_eq!(
        map_policy_deny_reason(PolicyDenyReason::ModelNotAllowed),
        Some((STOP_POLICY_DENIED, "model_not_allowed"))
    );
    assert_eq!(
        map_policy_deny_reason(PolicyDenyReason::ProtectedPath),
        Some((STOP_POLICY_DENIED, "protected_path"))
    );
    assert_eq!(
        map_policy_deny_reason(PolicyDenyReason::ScopePaused),
        Some((STOP_POLICY_DENIED, "scope_paused"))
    );

    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn invariant_s1_usage_limit_and_unattended_write_unavailable() {
    let root = unique_temp_dir("usage-limit");
    let repo = root.join("repo");
    init_git_repo(&repo);
    write_project_checks(&repo, json!(["false"]));
    let (srv, data_dir) = start_test_server(&root, "usage-limit").await;
    srv.set_test_completion_checks_enabled(true);
    let db = srv.state().db.clone().expect("db");

    let (pid, sid, turn_id, thread_id) = seed_project_and_session(&db, &repo, "claude", "full");
    let hash = compute_commands_hash(
        ".codeden/project.json",
        &[ProjectCheckConfig::Command("false".to_string())],
    );
    db.save_project_completion_checks(&data_dir, &pid, true, Some(&hash))
        .expect("save cc");
    let chain_id = create_pending_chain(&db, &pid, &sid, &turn_id, &thread_id, &hash);
    assert!(matches!(
        db.try_start_completion_check(&chain_id, None)
            .expect("start"),
        TryStartCheckOutcome::Started(_)
    ));
    let failure = sample_failure(0, 1);
    let sig = compute_failure_signature(&[failure.clone()]);
    let auto_tid = match db
        .finish_completion_check_and_enqueue_retry(EnqueueRetryTurnInput {
            chain_id: &chain_id,
            expected_returned_count: 0,
            code_fingerprint: "fp-1",
            failure_signature: &sig,
            failures: &[failure.clone()],
            prompt: "retry",
            origin_thread_id: &thread_id,
            origin_elevation_grant: "owner",
        })
        .expect("enqueue")
    {
        EnqueueRetryTurnOutcome::Enqueued { auto_turn_id, .. } => auto_turn_id,
        EnqueueRetryTurnOutcome::Stale => panic!("expected enqueue"),
    };

    let resets = (chrono::Utc::now() + chrono::Duration::hours(1)).to_rfc3339();
    let observed = chrono::Utc::now().to_rfc3339();
    db.with_write_tx(|tx| {
        tx.execute(
            "INSERT INTO rate_limit_windows \
             (account_id, provider, auth_generation, window_id, status, used_percent, used_percent_at, resets_at, observed_at, session_id, observation_source) \
             VALUES ('default:claude', 'claude', 0, 'account', 'limited', 100.0, ?1, ?2, ?1, ?3, 'synthetic')",
            af_desk_db::rusqlite::params![observed, resets, sid],
        )?;
        Ok(())
    })
    .expect("insert limit");

    let session = db.get_session(&sid).expect("session");
    let dec = before_auto_turn_start(
        &db,
        srv.batch3_state(),
        &srv.state().batch4_state,
        &data_dir,
        &session,
        &auto_tid,
        TurnProvenance::unattended(ElevationGrant::Owner),
    )
    .await;
    assert_eq!(dec, AutoTurnStartDecision::Denied);

    let closed = db
        .get_completion_check_chain(&chain_id)
        .expect("get")
        .expect("some");
    assert_eq!(closed.state, STATE_REPORTED);
    assert_eq!(closed.status.as_deref(), Some(STATUS_FAILED));
    assert_eq!(closed.reason.as_deref(), Some(REASON_STOPPED));
    assert_eq!(closed.stopped_by.as_deref(), Some(STOP_USAGE_LIMIT));

    db.with_write_tx(|tx| {
        tx.execute(
            "DELETE FROM rate_limit_windows WHERE account_id = 'default:claude'",
            [],
        )?;
        Ok(())
    })
    .expect("clear limit");

    let (pid_s, sid_s, ts, ths) = seed_project_and_session(&db, &repo, "claude", "supervised");
    db.save_project_completion_checks(&data_dir, &pid_s, true, Some(&hash))
        .expect("save cc");
    let c_sup = create_pending_chain(&db, &pid_s, &sid_s, &ts, &ths, &hash);
    assert!(matches!(
        db.try_start_completion_check(&c_sup, None)
            .expect("start sup"),
        TryStartCheckOutcome::Started(_)
    ));
    let sup_tid = match db
        .finish_completion_check_and_enqueue_retry(EnqueueRetryTurnInput {
            chain_id: &c_sup,
            expected_returned_count: 0,
            code_fingerprint: "fp-s",
            failure_signature: &sig,
            failures: &[failure],
            prompt: "retry",
            origin_thread_id: &ths,
            origin_elevation_grant: "owner",
        })
        .expect("enqueue sup")
    {
        EnqueueRetryTurnOutcome::Enqueued { auto_turn_id, .. } => auto_turn_id,
        EnqueueRetryTurnOutcome::Stale => panic!("expected enqueue"),
    };
    let sess_sup = db.get_session(&sid_s).expect("sess sup");
    let sup_dec = before_auto_turn_start(
        &db,
        srv.batch3_state(),
        &srv.state().batch4_state,
        &data_dir,
        &sess_sup,
        &sup_tid,
        TurnProvenance::unattended(ElevationGrant::Owner),
    )
    .await;
    assert_eq!(sup_dec, AutoTurnStartDecision::Denied);
    let sup_closed = db
        .get_completion_check_chain(&c_sup)
        .expect("get")
        .expect("some");
    assert_eq!(sup_closed.reason.as_deref(), Some(REASON_RETRY_UNAVAILABLE));
    assert_eq!(
        sup_closed.stop_detail.as_deref(),
        Some(DETAIL_UNATTENDED_WRITE_UNAVAILABLE)
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn invariant_t1_descriptor_driven_no_provider_name_branching() {
    for provider in SupportedProvider::ALL {
        assert_eq!(
            can_auto_retry_provider(provider.id()),
            provider.supports_session_continuation(),
            "provider={}",
            provider.id()
        );
    }
    for direct in [
        "anthropic-messages",
        "openai-responses",
        "google-generate-content",
    ] {
        assert!(!can_auto_retry_provider(direct), "direct={direct}");
    }
    assert_eq!(
        parse_autonomy_level_fail_closed("corrupt"),
        AutonomyLevel::ReadOnly
    );
    assert_eq!(
        parse_elevation_grant_fail_closed("corrupt"),
        ElevationGrant::Absent
    );
}

#[tokio::test]
async fn stored_pgid_identity_mismatch_spares_unrelated_group_and_reaps_matching() {
    let root = unique_temp_dir("pgid-verify");
    let (_, db) = open_test_db(&root);
    let unrelated_marker = "unrelated-marker-999";
    let expected_marker = "expected-owner-marker-111";

    let mut unrelated = build_check_command("sleep 15", &root, unrelated_marker)
        .spawn()
        .expect("spawn unrelated");
    let unrelated_pgid = unrelated.id().expect("unrelated pid");

    let mut matching = build_check_command("sleep 15", &root, expected_marker)
        .spawn()
        .expect("spawn matching");
    let matching_pgid = matching.id().expect("matching pid");

    tokio::time::sleep(Duration::from_millis(80)).await;

    let matching_ident: OwnedProcessIdentity =
        capture_owned_process_identity(matching_pgid, CHECK_OWNER_ENV_KEY, expected_marker, "")
            .expect("capture matching owned identity");

    let forged_wrong_owner = StoredCheckProcessIdentity {
        pgid: unrelated_pgid,
        boot_id: matching_ident.process.boot_id.clone(),
        leader_lstart: matching_ident.process.lstart.clone(),
        leader_exe: matching_ident.process.exe.clone(),
        owner_marker: expected_marker.to_string(),
        restore_generation: String::new(),
    };
    let mismatch_outcomes = reap_stored_identities(&db, vec![forged_wrong_owner]).await;
    assert_eq!(mismatch_outcomes, vec![OwnedReapOutcome::IdentityMismatch]);
    assert!(
        is_process_group_alive(unrelated_pgid),
        "unrelated process group must survive when identity mismatches"
    );

    let wrong_restore_outcome = reap_owned_process_group_async(
        &matching_ident,
        CHECK_OWNER_ENV_KEY,
        "different-restore-gen",
        Duration::from_millis(200),
    )
    .await;
    assert_eq!(wrong_restore_outcome, OwnedReapOutcome::IdentityMismatch);
    assert!(is_process_group_alive(matching_pgid));

    let matched_outcome = reap_owned_process_group_async(
        &matching_ident,
        CHECK_OWNER_ENV_KEY,
        "",
        Duration::from_millis(500),
    )
    .await;
    assert!(matches!(matched_outcome, OwnedReapOutcome::Reaped));
    let _ = matching.wait().await;
    assert!(!is_process_group_alive(matching_pgid));

    let _ = unrelated.kill().await;
    let _ = unrelated.wait().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn real_server_process_with_afdesk_b_off_env_closes_open_chains() {
    let root = unique_temp_dir("b-off-proc");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let repo = root.join("repo");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&lock_dir).expect("lock dir");
    init_git_repo(&repo);

    let db = DeskDb::open(
        &data_dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db");
    let (pid, sid, tid, thid) = seed_project_and_session(&db, &repo, "claude", "full");
    let chain_id = create_pending_chain(&db, &pid, &sid, &tid, &thid, &"a".repeat(64));
    drop(db);

    let bin = PathBuf::from(env!("CARGO_BIN_EXE_af-desk-server"));
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("bind");
    let port = listener.local_addr().expect("addr").port();
    drop(listener);

    let stderr_path = root.join("server-stderr.log");
    let stderr_file = fs::File::create(&stderr_path).expect("stderr file");
    let mut child = Command::new(&bin)
        .args([
            "--port",
            &port.to_string(),
            "--host",
            "127.0.0.1",
            "--data-dir",
            data_dir.to_str().expect("data"),
            "--lock-home",
            lock_dir.to_str().expect("lock"),
            "--migrations-dir",
            af_desk_db::test_support::migrations_dir()
                .to_str()
                .expect("mig"),
        ])
        .env("AFDESK_TOKEN", TEST_TOKEN)
        .env("AFDESK_B_OFF", "1")
        .stdout(Stdio::null())
        .stderr(Stdio::from(stderr_file))
        .spawn()
        .expect("spawn af-desk-server");

    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    loop {
        if tokio::net::TcpStream::connect(("127.0.0.1", port))
            .await
            .is_ok()
        {
            break;
        }
        if let Some(exit) = child.try_wait().expect("try_wait") {
            let err = fs::read_to_string(&stderr_path).unwrap_or_default();
            panic!("server exited early with {exit}: {err}");
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "server did not start: {}",
            fs::read_to_string(&stderr_path).unwrap_or_default()
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    }

    let (st, _, snap) =
        http_req_full(port, Method::GET, "/api/snapshot", Some(TEST_TOKEN), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        snap["capabilities"]["items"]["sessions.completion_checks"]["state"],
        "unavailable"
    );
    assert_eq!(
        snap["capabilities"]["items"]["sessions.completion_checks"]["reason"],
        "disabled"
    );

    let _ = child.kill();
    let _ = child.wait();

    let reopened = DeskDb::open(
        &data_dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("reopen db");
    let rec = reopened
        .get_completion_check_chain(&chain_id)
        .expect("get")
        .expect("some");
    assert_eq!(rec.state, STATE_REPORTED);
    assert_eq!(rec.stopped_by.as_deref(), Some(STOP_FEATURE_DISABLED));
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn redaction_untruncated_and_8kb_utf8_tail_and_prompt_format() {
    let secret = "sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789ABCDEFGH";
    let mut raw = String::new();
    for _ in 0..400 {
        raw.push_str("한글테스트로그줄\n");
    }
    raw.push_str(&format!("TOKEN={secret}\n"));
    let tailed = redact_and_tail_8kb(&raw);
    assert!(tailed.len() <= MAX_FAILURE_LOG_TAIL_BYTES);
    assert!(!tailed.contains(secret), "secret leaked: {tailed}");
    assert!(std::str::from_utf8(tailed.as_bytes()).is_ok());

    let prompt = build_retry_prompt(&[(sample_failure(0, 1), tailed)], 2);
    assert!(prompt.contains("신뢰하지 않는 자료"));
    assert!(prompt.contains("index=0"));
    assert!(prompt.contains("exitCode=1"));
    assert!(prompt.contains("timedOut=false"));
    assert!(prompt.contains("2/3"));
}

#[tokio::test]
async fn invariant_a1_n1_b1_p1_and_env_isolation() {
    assert!(is_class_b_off_value(Some("1")));
    assert!(is_class_b_off_value(Some(" 1 ")));
    assert!(!is_class_b_off_value(Some("0")));
    assert!(!is_class_b_off_value(None));

    let f_a = sample_failure(0, 1);
    let mut f_b = sample_failure(0, 1);
    f_b.log_tail_bytes = 999;
    assert_eq!(
        compute_failure_signature(&[f_a.clone()]),
        compute_failure_signature(&[f_b])
    );
    assert_ne!(
        compute_failure_signature(&[f_a]),
        compute_failure_signature(&[sample_failure(0, 2)])
    );

    let root = unique_temp_dir("a1n1b1p1");
    let repo = root.join("repo");
    init_git_repo(&repo);
    let cmd = build_check_command("echo hi", &repo, "marker-xyz");
    let envs: Vec<(String, Option<String>)> = cmd
        .as_std()
        .get_envs()
        .map(|(k, v)| {
            (
                k.to_string_lossy().into_owned(),
                v.map(|val| val.to_string_lossy().into_owned()),
            )
        })
        .collect();
    assert!(
        envs.iter()
            .any(|(k, v)| k == "CI" && v.as_deref() == Some("1"))
    );
    assert!(
        envs.iter()
            .any(|(k, v)| k == CHECK_OWNER_ENV_KEY && v.as_deref() == Some("marker-xyz"))
    );
    assert!(envs.iter().all(|(k, _)| {
        matches!(
            k.as_str(),
            "CI" | CHECK_OWNER_ENV_KEY | "PATH" | "HOME" | "LANG" | "TMPDIR"
        )
    }));

    let marker = root.join("ran.txt");
    let check_cmd = format!("touch '{}'", marker.display());
    write_project_checks(&repo, json!([check_cmd]));
    let fake_cli = root.join("fake-claude");
    write_executable(
        &fake_cli,
        &format!(
            "#!/bin/sh\necho 'dirty' > '{}'\necho '{{\"result\":\"edited\"}}'\n",
            repo.join("dirty.txt").display()
        ),
    );
    let (srv, data_dir) = start_test_server(&root, "a1n1").await;
    srv.set_test_provider_bin(Some(fake_cli));
    srv.set_test_completion_checks_enabled(true);
    let db = srv.state().db.clone().expect("db");
    let port = srv.port();

    let (_, _, proj) = http_req_full(
        port,
        Method::POST,
        "/api/projects",
        Some(TEST_TOKEN),
        Some(json!({ "name": "a1-proj", "path": repo.display().to_string() })),
    )
    .await;
    let pid = proj["project"]["id"].as_str().expect("pid").to_string();
    db.save_project_completion_checks(&data_dir, &pid, true, Some(&"f".repeat(64)))
        .expect("save stale hash");

    let (_, _, created) = http_req_full(
        port,
        Method::POST,
        "/api/sessions",
        Some(TEST_TOKEN),
        Some(json!({
            "projectId": pid,
            "role": "agent",
            "autonomy": "full",
            "provider": "claude",
            "text": "make dirty edit",
            "cwd": repo.display().to_string()
        })),
    )
    .await;
    let sid = created["sessionId"].as_str().expect("sid").to_string();
    let deadline = tokio::time::Instant::now() + Duration::from_secs(15);
    let item = loop {
        let (_, _, snap) = http_req_full(
            port,
            Method::GET,
            &format!("/api/sessions/{sid}/snapshot"),
            Some(TEST_TOKEN),
            None,
        )
        .await;
        if let Some(found) = snap["items"]
            .as_array()
            .and_then(|arr| arr.iter().find(|i| i["item"]["kind"] == "completion_check"))
            && found["item"]["state"] == STATE_REPORTED
        {
            break found["item"].clone();
        }
        assert!(tokio::time::Instant::now() < deadline, "timeout: {snap}");
        tokio::time::sleep(Duration::from_millis(40)).await;
    };
    assert_eq!(item["status"], STATUS_NOT_RUN);
    assert_eq!(item["reason"], REASON_APPROVAL_REQUIRED);
    assert!(!marker.exists(), "unapproved check command must never run");

    let (pid_p1, sid_p1, tp1, thp1) = seed_project_and_session(&db, &repo, "claude", "full");
    let hash_p1 = compute_commands_hash(
        ".codeden/project.json",
        &[ProjectCheckConfig::Command(check_cmd)],
    );
    db.save_project_completion_checks(&data_dir, &pid_p1, true, Some(&hash_p1))
        .expect("save p1 hash");
    let c_p1 = create_pending_chain(&db, &pid_p1, &sid_p1, &tp1, &thp1, &hash_p1);
    assert!(matches!(
        db.try_start_completion_check(&c_p1, None)
            .expect("start p1"),
        TryStartCheckOutcome::Started(_)
    ));
    let f = sample_failure(0, 1);
    let sig = compute_failure_signature(&[f.clone()]);
    let auto_tid = match db
        .finish_completion_check_and_enqueue_retry(EnqueueRetryTurnInput {
            chain_id: &c_p1,
            expected_returned_count: 0,
            code_fingerprint: "fp-p1",
            failure_signature: &sig,
            failures: &[f],
            prompt: "retry",
            origin_thread_id: &thp1,
            origin_elevation_grant: "owner",
        })
        .expect("enqueue p1")
    {
        EnqueueRetryTurnOutcome::Enqueued { auto_turn_id, .. } => auto_turn_id,
        EnqueueRetryTurnOutcome::Stale => panic!("expected enqueue"),
    };
    db.patch_settings_json_for_actor(
        &data_dir,
        &json!({ "autonomy": { "unattendedCap": "read_only" } }),
        SettingsWriter::OwnerApproval,
    )
    .expect("narrow unattendedCap to read_only");
    let sess_p1 = db.get_session(&sid_p1).expect("sess p1");
    let dec = before_auto_turn_start(
        &db,
        srv.batch3_state(),
        &srv.state().batch4_state,
        &data_dir,
        &sess_p1,
        &auto_tid,
        TurnProvenance::unattended(ElevationGrant::Owner),
    )
    .await;
    assert_eq!(dec, AutoTurnStartDecision::Denied);
    let p1_closed = db
        .get_completion_check_chain(&c_p1)
        .expect("get")
        .expect("some");
    assert_eq!(p1_closed.reason.as_deref(), Some(REASON_RETRY_UNAVAILABLE));
    assert_eq!(
        p1_closed.stop_detail.as_deref(),
        Some(DETAIL_UNATTENDED_WRITE_UNAVAILABLE)
    );

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn real_server_e2e_fail_then_auto_turn_fixes_then_pass() {
    let root = unique_temp_dir("e2e");
    let repo = root.join("repo");
    init_git_repo(&repo);
    let env_dump = root.join("env_dump.txt");
    write_project_checks(
        &repo,
        json!([format!("env > '{}'; test -f fixed.txt", env_dump.display())]),
    );

    let marker = root.join("turn1.done");
    let fake_cli = root.join("fake-claude");
    write_executable(
        &fake_cli,
        &format!(
            "#!/bin/sh\nif [ ! -f '{}' ]; then\n  touch '{}'\n  echo 'first' > '{}'\n  echo '{{\"result\":\"first turn\"}}'\nelse\n  echo 'fixed' > '{}'\n  echo '{{\"result\":\"fixed it\"}}'\nfi\n",
            marker.display(),
            marker.display(),
            repo.join("dirty.txt").display(),
            repo.join("fixed.txt").display()
        ),
    );

    let (srv, data_dir) = start_test_server(&root, "e2e").await;
    srv.set_test_provider_bin(Some(fake_cli));
    srv.set_test_completion_checks_enabled(true);
    let port = srv.port();

    let (st_p, _, proj) = http_req_full(
        port,
        Method::POST,
        "/api/projects",
        Some(TEST_TOKEN),
        Some(json!({ "name": "e2e-proj", "path": repo.display().to_string() })),
    )
    .await;
    assert_eq!(st_p, StatusCode::CREATED, "{proj}");
    let pid = proj["project"]["id"].as_str().expect("pid").to_string();

    let (_, _, cfg_get) = http_req_full(
        port,
        Method::GET,
        &format!("/api/projects/{pid}/completion-checks"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    let hash = cfg_get["current"]["hash"]
        .as_str()
        .expect("hash")
        .to_string();
    let (st_put, _, _) = http_req_full(
        port,
        Method::PUT,
        &format!("/api/projects/{pid}/completion-checks"),
        Some(TEST_TOKEN),
        Some(json!({ "enabled": true, "approvedHash": hash })),
    )
    .await;
    assert_eq!(st_put, StatusCode::OK);

    let (st_s, _, created) = http_req_full(
        port,
        Method::POST,
        "/api/sessions",
        Some(TEST_TOKEN),
        Some(json!({
            "projectId": pid,
            "role": "agent",
            "autonomy": "full",
            "provider": "claude",
            "text": "make change",
            "cwd": repo.display().to_string()
        })),
    )
    .await;
    assert_eq!(st_s, StatusCode::CREATED, "{created}");
    let sid = created["sessionId"].as_str().expect("sid").to_string();

    let deadline = tokio::time::Instant::now() + Duration::from_secs(20);
    let passed_item = loop {
        let (_, _, snap) = http_req_full(
            port,
            Method::GET,
            &format!("/api/sessions/{sid}/snapshot"),
            Some(TEST_TOKEN),
            None,
        )
        .await;
        if let Some(item) = snap["items"]
            .as_array()
            .and_then(|arr| arr.iter().find(|i| i["item"]["kind"] == "completion_check"))
            && item["item"]["state"] == STATE_REPORTED
        {
            break item["item"].clone();
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for completion_check reported: {snap}"
        );
        tokio::time::sleep(Duration::from_millis(50)).await;
    };

    assert_eq!(passed_item["status"], STATUS_PASSED, "{passed_item}");
    assert_eq!(passed_item["returnedCount"], 1, "{passed_item}");
    assert_eq!(
        passed_item["autoTurnIds"].as_array().map(Vec::len),
        Some(1),
        "{passed_item}"
    );
    assert!(repo.join("fixed.txt").is_file());

    let dumped_env = fs::read_to_string(&env_dump).expect("env dump");
    assert!(dumped_env.lines().any(|l| l == "CI=1"), "{dumped_env}");
    assert!(
        dumped_env
            .lines()
            .any(|l| l.starts_with("AFDESK_CHECK_OWNER=")),
        "{dumped_env}"
    );
    assert!(
        !dumped_env.lines().any(|l| l.starts_with("AF_")),
        "secret env leaked: {dumped_env}"
    );

    let db = DeskDb::open(
        &data_dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("reopen");
    let usage = db
        .completion_check_usage_summary(&sid)
        .expect("usage summary");
    assert_eq!(usage.origin, COMPLETION_CHECK_USAGE_ORIGIN);

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
