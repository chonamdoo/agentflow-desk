#![forbid(unsafe_code)]

use std::fs;
use std::io::{BufRead, BufReader};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::spawn_server;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const TEST_TOKEN: &str = "self-improvement-test-token-0123456789abcdef0123456789";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let dir = std::env::temp_dir().join(format!(
        "af-desk-si-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

async fn http_req_with_token(
    port: u16,
    method: Method,
    path: &str,
    token: &str,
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
        .map(|v| serde_json::to_vec(&v).expect("encode"))
        .unwrap_or_default();
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {token}"));
    if !bytes.is_empty() {
        builder = builder.header("content-type", "application/json");
    }
    let req = builder
        .body(Full::new(bytes::Bytes::from(bytes)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let json_val = serde_json::from_slice(&raw)
        .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&raw) }));
    (status, json_val)
}

async fn http_req(
    port: u16,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    http_req_with_token(port, method, path, TEST_TOKEN, body).await
}

fn test_config(data_dir: &Path, lock_dir: &Path) -> Config {
    Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        token: TEST_TOKEN.to_string(),
        version: "0.1.0-test".to_string(),
        data_dir: Some(data_dir.to_path_buf()),
        migrations_dir: Some(migrations_dir()),
        web_dir: None,
        lock_home: lock_dir.to_path_buf(),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        instance_id: "inst-self-improvement-test".to_string(),
        headless_host: true,
        enable_ssh_attach: false,
        host_mode: HostMode::Normal,
        resume_cmd: None,
        attach_port: None,
    }
}

fn sample_retro_report() -> Value {
    json!({
        "format": "af-retro/1",
        "read_only": true,
        "run": null,
        "runs_analyzed": 2,
        "outcomes": {
            "done": 2,
            "aborted": 0,
            "active": 0,
            "blocked_events": 0,
            "task_failures": 0,
            "provider_errors": 0
        },
        "verify": {
            "total": 2,
            "green": 2,
            "failed": 0,
            "error": 0,
            "unavailable": 0,
            "incomplete": 0,
            "invalid": 0,
            "flaky": 0,
            "contract_broken": 0,
            "test_first": 0,
            "failing_gates": {}
        },
        "cost": {
            "calls": 4,
            "usd": 0.42,
            "known_usd": 0.42,
            "usd_missing": 0,
            "effort_drift_calls": 0,
            "effort_unknown_calls": 0,
            "model_drift_calls": 0
        },
        "review": {
            "total": 2,
            "approve": 2,
            "request_changes": 0,
            "unavailable": 0,
            "rework_renders": 0,
            "ungrounded_findings": 0,
            "partial_or_failed_coverage": 0,
            "limit_reached": 0,
            "max_request_changes_per_run": 0
        },
        "skills": {
            "renders": 2,
            "budget_over_renders": 0,
            "truncated_renders": 0,
            "total_render_bytes": 512,
            "total_skill_bytes": 128,
            "skipped_skill_events": 0,
            "skill_reads": 1,
            "full_reads": 1,
            "partial_reads": 0,
            "duplicate_reads": 0,
            "top_read_files": []
        },
        "runs": [
            {
                "run": "run-1",
                "composition": "default",
                "model_observed": "model-a",
                "status": "done",
                "verify_total": 1,
                "verify_failed": 0,
                "verify_error": 0,
                "verify_unavailable": 0,
                "verify_incomplete": 0,
                "verify_invalid": 0,
                "verify_flaky": 0,
                "review_request_changes": 0,
                "rework_renders": 0,
                "calls": 2,
                "known_usd": 0.21,
                "usd_missing": 0,
                "effort_drift_calls": 0,
                "skill_reads": 1,
                "duplicate_skill_reads": 0,
                "budget_over_renders": 0
            },
            {
                "run": "run-2",
                "composition": "default",
                "model_observed": "model-a",
                "status": "done",
                "verify_total": 1,
                "verify_failed": 0,
                "verify_error": 0,
                "verify_unavailable": 0,
                "verify_incomplete": 0,
                "verify_invalid": 0,
                "verify_flaky": 0,
                "review_request_changes": 0,
                "rework_renders": 0,
                "calls": 2,
                "known_usd": 0.21,
                "usd_missing": 0,
                "effort_drift_calls": 0,
                "skill_reads": 0,
                "duplicate_skill_reads": 0,
                "budget_over_renders": 0
            }
        ],
        "recommendations": [
            {
                "code": "auth_scope_leak",
                "severity": "high",
                "category": "security",
                "targetSurface": "auth",
                "evidence": "Token leaked in log",
                "action": "Harden redaction gate"
            },
            {
                "code": "verify_flaky_gate",
                "severity": "medium",
                "category": "verify",
                "targetSurface": "gates",
                "evidence": "2 flaky runs",
                "action": "Stabilize fixture"
            },
            {
                "code": "skill_budget_trim",
                "severity": "low",
                "category": "skills",
                "targetSurface": "skills",
                "evidence": "Repeated reads with Bearer retroSecretToken88888",
                "action": "Keep skill prompt concise without api_key=sk-1234567890abcdef123456"
            }
        ]
    })
}

#[tokio::test]
async fn self_improvement_end_to_end_guards_export_and_lessons() {
    let data_dir = unique_temp_dir("data");
    let lock_dir = unique_temp_dir("lock");
    let project_dir = unique_temp_dir("repo");
    fs::write(
        data_dir.join("settings.json"),
        serde_json::to_string(&json!({
            "providers": { "disabled": ["claude", "codex", "cursor", "gemini"] }
        }))
        .expect("serialize"),
    )
    .expect("write settings");

    let handle = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let port = handle.port();

    let (st_proj, created_proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "Self Improvement Test",
            "path": project_dir.display().to_string(),
            "projectMode": "coding"
        })),
    )
    .await;
    assert_eq!(st_proj, StatusCode::CREATED);
    let project_id = created_proj["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    for blocked_mode in ["staged", "local", "team", "auto_promote"] {
        let (st, err) = http_req(
            port,
            Method::PATCH,
            "/api/settings",
            Some(json!({ "selfImprovement": { "proposalMode": blocked_mode } })),
        )
        .await;
        assert_eq!(st, StatusCode::FORBIDDEN);
        assert_eq!(err["error"]["code"], "promotion_gated_by_m7_g7");
    }

    let (st_disabled, disabled_body) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/refresh"),
        Some(json!({ "retro": sample_retro_report() })),
    )
    .await;
    assert_eq!(st_disabled, StatusCode::CONFLICT);
    assert_eq!(disabled_body["error"]["code"], "self_improvement_disabled");

    let (st_lesson_disabled, lesson_disabled_body) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/lessons"),
        Some(json!({ "text": "Should fail while disabled" })),
    )
    .await;
    assert_eq!(st_lesson_disabled, StatusCode::CONFLICT);
    assert_eq!(
        lesson_disabled_body["error"]["code"],
        "self_improvement_disabled"
    );

    let (st_enable_no_capture, enabled_no_capture) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "selfImprovement": {
                "enabled": true,
                "captureReviewLessons": false,
                "proposalMode": "draft_only"
            }
        })),
    )
    .await;
    assert_eq!(st_enable_no_capture, StatusCode::OK);
    assert_eq!(enabled_no_capture["selfImprovement"]["enabled"], true);
    assert_eq!(
        enabled_no_capture["selfImprovement"]["captureReviewLessons"],
        false
    );
    assert_eq!(enabled_no_capture["factory"]["enabled"], false);

    let (st_cap_off, cap_off_body) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/lessons"),
        Some(json!({ "text": "Should fail while captureReviewLessons is false" })),
    )
    .await;
    assert_eq!(st_cap_off, StatusCode::CONFLICT);
    assert_eq!(
        cap_off_body["error"]["code"],
        "review_lessons_capture_disabled"
    );

    let (st_enable, _) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "selfImprovement": {
                "enabled": true,
                "captureReviewLessons": true,
                "proposalMode": "draft_only"
            }
        })),
    )
    .await;
    assert_eq!(st_enable, StatusCode::OK);

    let (st_refresh, refreshed) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/refresh"),
        Some(json!({
            "retro": sample_retro_report(),
            "modelObserved": "model-a",
            "attachedLessons": [{
                "lessonId": "lx-old-workaround",
                "attachedAtModel": "model-b",
                "category": "prompt_aid",
                "relatedCodes": ["legacy_prompt_bug"]
            }],
            "minSustainedDoneRunsForSubtraction": 2
        })),
    )
    .await;
    assert_eq!(st_refresh, StatusCode::OK);
    assert_eq!(refreshed["g7PromotionBlocked"], true);
    assert_eq!(refreshed["maxAllowedStage"], "proposed");
    assert_eq!(
        refreshed["projection"]["schemaVersion"],
        "af-retro-proposals/1"
    );
    assert_eq!(refreshed["projection"]["provenance"], "client");
    assert_eq!(refreshed["projection"]["modelObserved"], Value::Null);
    assert_eq!(refreshed["projection"]["llmCallsUsed"], 0);
    let proposals = refreshed["proposals"].as_array().expect("proposals");
    assert_eq!(proposals.len(), 3);
    assert!(proposals.iter().all(|p| p["kind"] != "subtract_lx_skill"));
    assert!(proposals.iter().all(|p| p["provenance"] == "client"));
    assert!(
        proposals
            .iter()
            .all(|p| p["reviewStatus"] == "inconclusive")
    );
    assert!(proposals.iter().all(|p| p["modelObserved"].is_null()));

    let serialized_refreshed = serde_json::to_string(&refreshed["proposals"]).expect("serialize");
    assert!(!serialized_refreshed.contains("retroSecretToken88888"));
    assert!(!serialized_refreshed.contains("sk-1234567890abcdef123456"));

    let lx_proposal = proposals
        .iter()
        .find(|p| p["kind"] == "lx_experience_draft")
        .expect("lx proposal");
    let lx_id = lx_proposal["id"].as_str().expect("proposal id");

    for stage in ["staged", "local", "team", "promote"] {
        let (st_stage, err_stage) = http_req(
            port,
            Method::PATCH,
            &format!("/api/projects/{project_id}/self-improvement/proposals/{lx_id}"),
            Some(json!({ "stage": stage })),
        )
        .await;
        assert_eq!(st_stage, StatusCode::FORBIDDEN);
        assert_eq!(err_stage["error"]["code"], "promotion_gated_by_m7_g7");

        let (st_status, err_status) = http_req(
            port,
            Method::PATCH,
            &format!("/api/projects/{project_id}/self-improvement/proposals/{lx_id}"),
            Some(json!({ "status": stage })),
        )
        .await;
        assert_eq!(st_status, StatusCode::FORBIDDEN);
        assert_eq!(err_status["error"]["code"], "promotion_gated_by_m7_g7");
    }

    let (st_export, exported) = http_req(
        port,
        Method::GET,
        &format!("/api/projects/{project_id}/self-improvement/proposals/{lx_id}/export"),
        None,
    )
    .await;
    assert_eq!(st_export, StatusCode::OK);
    assert_eq!(exported["g7PromotionBlocked"], true);
    assert!(
        exported["targetPath"]
            .as_str()
            .expect("targetPath")
            .starts_with(".agent-flow/lessons/lx-")
    );
    let md = exported["markdown"].as_str().expect("markdown");
    assert!(md.contains("- **cue:**"));
    assert!(md.contains("- **lesson:**"));
    assert!(md.contains("- **evidence:**"));
    assert!(md.contains("- **remove_when:**"));
    assert!(md.contains("- **model_observed:** unknown"));
    assert!(!md.contains("retroSecretToken88888"));
    assert!(!md.contains("sk-1234567890abcdef123456"));
    assert!(
        !project_dir.join(".agent-flow").exists(),
        "Export must be strictly read-only and never write to disk"
    );

    let (st_dismiss, dismissed) = http_req(
        port,
        Method::PATCH,
        &format!("/api/projects/{project_id}/self-improvement/proposals/{lx_id}"),
        Some(json!({ "status": "dismissed" })),
    )
    .await;
    assert_eq!(st_dismiss, StatusCode::OK);
    assert_eq!(dismissed["proposal"]["status"], "dismissed");

    let (st_re_refresh, re_refreshed) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/refresh"),
        Some(json!({ "retro": sample_retro_report() })),
    )
    .await;
    assert_eq!(st_re_refresh, StatusCode::OK);
    let reloaded_lx = re_refreshed["proposals"]
        .as_array()
        .expect("proposals")
        .iter()
        .find(|p| p["id"] == lx_id)
        .expect("reloaded lx");
    assert_eq!(reloaded_lx["status"], "dismissed");

    let (st_lesson, lesson_resp) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/lessons"),
        Some(json!({
            "text": "Never commit Bearer superSecret99999999 or token=ghp_1234567890abcdef123456",
            "sourceRef": "review-1"
        })),
    )
    .await;
    assert_eq!(st_lesson, StatusCode::OK);
    let lesson_id = lesson_resp["lesson"]["id"]
        .as_str()
        .expect("lesson id")
        .to_string();
    let saved_text = lesson_resp["lesson"]["text"].as_str().expect("text");
    assert!(!saved_text.contains("superSecret99999999"));
    assert!(!saved_text.contains("ghp_1234567890abcdef123456"));

    let (st_disable_again, _) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "selfImprovement": { "enabled": false } })),
    )
    .await;
    assert_eq!(st_disable_again, StatusCode::OK);

    let (st_patch_disabled, patch_disabled_body) = http_req(
        port,
        Method::PATCH,
        &format!("/api/projects/{project_id}/self-improvement/proposals/{lx_id}"),
        Some(json!({ "status": "proposed" })),
    )
    .await;
    assert_eq!(st_patch_disabled, StatusCode::CONFLICT);
    assert_eq!(
        patch_disabled_body["error"]["code"],
        "self_improvement_disabled"
    );

    let (st_export_disabled, export_disabled_body) = http_req(
        port,
        Method::GET,
        &format!("/api/projects/{project_id}/self-improvement/proposals/{lx_id}/export"),
        None,
    )
    .await;
    assert_eq!(st_export_disabled, StatusCode::CONFLICT);
    assert_eq!(
        export_disabled_body["error"]["code"],
        "self_improvement_disabled"
    );

    let (st_get_while_disabled, state_while_disabled) = http_req(
        port,
        Method::GET,
        &format!("/api/projects/{project_id}/self-improvement"),
        None,
    )
    .await;
    assert_eq!(st_get_while_disabled, StatusCode::OK);
    assert_eq!(state_while_disabled["settings"]["enabled"], false);

    let (st_del, del_resp) = http_req(
        port,
        Method::DELETE,
        &format!("/api/projects/{project_id}/self-improvement/lessons/{lesson_id}"),
        None,
    )
    .await;
    assert_eq!(st_del, StatusCode::OK);
    assert_eq!(del_resp["forgotten"], true);

    let (st_reenable, _) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "selfImprovement": { "enabled": true, "captureReviewLessons": true }
        })),
    )
    .await;
    assert_eq!(st_reenable, StatusCode::OK);

    let (st_readd, readd_resp) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/lessons"),
        Some(json!({
            "text": "Never commit Bearer superSecret99999999 or token=ghp_1234567890abcdef123456"
        })),
    )
    .await;
    assert_eq!(st_readd, StatusCode::OK);
    assert_eq!(readd_resp["lesson"]["forgotten"], true);
    assert_eq!(readd_resp["lesson"]["relearned"], false);

    let (st_list, list_resp) = http_req(
        port,
        Method::GET,
        &format!("/api/projects/{project_id}/self-improvement/lessons"),
        None,
    )
    .await;
    assert_eq!(st_list, StatusCode::OK);
    assert_eq!(list_resp["lessons"].as_array().expect("lessons").len(), 0);

    let (st_af_proj, af_proj) = http_req(
        port,
        Method::POST,
        "/api/af/retro/proposals",
        Some(json!({
            "projectId": project_id,
            "report": sample_retro_report(),
            "modelObserved": "model-a"
        })),
    )
    .await;
    assert_eq!(st_af_proj, StatusCode::OK);
    assert_eq!(af_proj["schemaVersion"], "af-retro-proposals/1");
    assert_eq!(af_proj["provenance"], "client");
    assert_eq!(af_proj["llmCallsUsed"], 0);
    assert_eq!(af_proj["proposals"].as_array().expect("proposals").len(), 3);

    let (st_cohort, cohort_resp) = http_req(
        port,
        Method::POST,
        "/api/af/retro/incident-cohort",
        Some(json!({
            "projectId": project_id,
            "cohortScope": "all_started_runs",
            "totalStartedRuns": 1,
            "startedRuns": [{
                "runId": "run-1",
                "status": "done",
                "startedAt": "2026-12-01T00:00:00Z"
            }],
            "incidents": [{
                "incidentId": "inc-1",
                "runId": "run-1",
                "ownerConfirmed": true,
                "classification": "confirmed_recurrence",
                "linkedIssueId": "issue-1"
            }]
        })),
    )
    .await;
    assert_eq!(st_cohort, StatusCode::OK);
    assert_eq!(cohort_resp["format"], "af-retro-incident-cohort/1");
    assert_eq!(cohort_resp["effectVerified"], false);
    assert_eq!(
        cohort_resp["incidentBreakdown"]["confirmedRecurrenceCount"],
        1
    );

    assert_eq!(cohort_resp["regressionReview"]["candidates"], json!([]));
    let incident = |index: u64, run: &str, test: &str, confirmed: bool| {
        json!({
            "incidentId":format!("inc-{index}"),"runId":run,"ownerConfirmed":confirmed,
            "classification":"confirmed_recurrence","linkedIssueId":"issue-1","linkedRegressionTestId":test
        })
    };
    let (status,observed)=http_req(port,Method::POST,"/api/af/retro/incident-cohort",Some(json!({
        "projectId":project_id,"cohortScope":"all_started_runs","totalStartedRuns":4,
        "startedRuns":[
            {"runId":"a","status":"done","startedAt":"2026-12-01T00:00:00Z"},
            {"runId":"b","status":"aborted","startedAt":"2026-12-02T00:00:00Z"},
            {"runId":"c","status":"active","startedAt":"2026-12-03T00:00:00Z"},
            {"runId":"d","status":"done","verifyError":1,"startedAt":"2026-12-04T00:00:00Z"}
        ],
        "incidents":[incident(1,"a","cards",true),incident(2,"a","cards",true),
            incident(3,"b","cards",true),incident(4,"c","cards",true),incident(5,"d","cards",true),
            incident(6,"a","badge",true),incident(7,"b","badge",false),incident(8,"other","badge",true)],
        "deployedSampleRunIds":["b"]
    }))).await;
    assert_eq!(status, StatusCode::OK);
    assert_eq!(
        observed["regressionReview"],
        json!({
            "requiresHumanReview":true,"excludedConfirmedIncidents":2,
            "candidates":[{"issueId":"issue-1","regressionTestId":"cards","distinctTerminalRuns":2,"inDeployedSample":1,"outsideDeployedSample":1}]
        })
    );
    assert_eq!(observed["effectVerified"], false);
    assert_eq!(observed["mutatesLedger"], false);
    eprintln!("cohort review {}", observed["regressionReview"]);

    handle.shutdown().await;
    let _ = fs::remove_dir_all(&data_dir);
    let _ = fs::remove_dir_all(&lock_dir);
    let _ = fs::remove_dir_all(&project_dir);
}

#[tokio::test]
async fn arch_proposals_endpoint_is_readonly_deterministic_zero_llm_and_g7_gated() {
    let data_dir = unique_temp_dir("arch-data");
    let lock_dir = unique_temp_dir("arch-lock");
    let repo_dir = unique_temp_dir("arch-repo");

    let run_git = |args: &[&str]| {
        let out = af_desk_server::git_env::git_std_command()
            .arg("-C")
            .arg(&repo_dir)
            .args(args)
            .output()
            .expect("spawn git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run_git(&["init", "-b", "main"]);
    run_git(&["config", "user.name", "Test"]);
    run_git(&["config", "user.email", "test@example.com"]);
    fs::write(
        repo_dir.join("Cargo.toml"),
        "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n",
    )
    .expect("write");
    fs::write(repo_dir.join("lib.rs"), "pub fn ok() -> i32 { 1 }\n").expect("write");
    run_git(&["add", "."]);
    run_git(&["commit", "-m", "feat: initial"]);
    fs::write(
        repo_dir.join("lib.rs"),
        "pub fn bad() -> i32 { LEGACY_HACK }\n",
    )
    .expect("write");
    run_git(&["add", "."]);
    run_git(&["commit", "-m", "feat: add hack"]);
    fs::write(repo_dir.join("lib.rs"), "pub fn ok() -> i32 { 2 }\n").expect("write");
    run_git(&["add", "."]);
    run_git(&["commit", "-m", "fix: remove hack"]);

    fs::write(
        data_dir.join("settings.json"),
        serde_json::to_string(&json!({
            "providers": { "disabled": ["claude", "codex", "cursor", "gemini"] }
        }))
        .expect("serialize"),
    )
    .expect("write settings");

    let handle = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let port = handle.port();

    let (st_proj, created_proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "Arch Proposal Test",
            "path": repo_dir.display().to_string()
        })),
    )
    .await;
    assert_eq!(st_proj, StatusCode::CREATED);
    let project_id = created_proj["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let endpoint = format!("/api/projects/{project_id}/self-improvement/arch-proposals");

    let (st_disabled, err_disabled) =
        http_req(port, Method::POST, &endpoint, Some(json!({}))).await;
    assert_eq!(st_disabled, StatusCode::CONFLICT);
    assert_eq!(err_disabled["error"]["code"], "self_improvement_disabled");

    let (st_enable, _) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "selfImprovement": { "enabled": true, "proposalMode": "draft_only" }
        })),
    )
    .await;
    assert_eq!(st_enable, StatusCode::OK);

    for blocked_body in [
        json!({ "apply": true }),
        json!({ "apply": "true" }),
        json!({ "promote": true }),
        json!({ "promote": 1 }),
        json!({ "autoApply": true }),
        json!({ "auto_apply": "yes" }),
        json!({ "writeFiles": true }),
        json!({ "write_files": {} }),
        json!({ "stage": "local" }),
        json!({ "targetStage": "promote" }),
        json!({ "requestedStage": "team" }),
    ] {
        let (st, err) = http_req(port, Method::POST, &endpoint, Some(blocked_body)).await;
        assert_eq!(st, StatusCode::FORBIDDEN);
        assert_eq!(err["error"]["code"], "promotion_gated_by_m7_g7");
    }

    let evil_output = repo_dir.join("should-not-exist");
    let (st_bad_branch, err_bad_branch) = http_req(
        port,
        Method::POST,
        &endpoint,
        Some(json!({ "branch": format!("--output={}", evil_output.display()) })),
    )
    .await;
    assert_eq!(st_bad_branch, StatusCode::BAD_REQUEST);
    assert_eq!(err_bad_branch["error"]["code"], "invalid_branch");
    assert!(
        !evil_output.exists(),
        "git option injection must be rejected without creating files"
    );

    let shadow_toml = r#"schema_version = "af-arch-rules/1"

[repo]
default_branch = "main"
baseline_file = ".agent-flow/arch-baseline.json"
exclude_globs = []

[[rules]]
id = "shadow-no-legacy-hack"
kind = "diff_token_ratchet"
mode = "shadow"
enabled = true
tokens = ["LEGACY_HACK"]
net_delta = false
origin = "test"
max_dismissal_rate = 0.25
min_eval_samples = 10
"#;

    let (st1, resp1) = http_req(
        port,
        Method::POST,
        &endpoint,
        Some(json!({ "commits": 20, "configToml": shadow_toml })),
    )
    .await;
    assert_eq!(st1, StatusCode::OK);
    assert_eq!(resp1["g7PromotionBlocked"], true);
    assert_eq!(resp1["maxAllowedStage"], "proposed");
    assert_eq!(resp1["applyCandidate"], false);
    assert_eq!(resp1["llmCallsUsed"], 0);
    assert_eq!(resp1["provenance"], "git_history");
    assert_eq!(resp1["discovery"]["schemaVersion"], "af-arch-discovery/1");
    assert!(
        !repo_dir.join(".agent-flow").exists(),
        "arch-proposals must never write files into user repo"
    );

    let (st2, resp2) = http_req(
        port,
        Method::POST,
        &endpoint,
        Some(json!({ "commits": 20, "configToml": shadow_toml })),
    )
    .await;
    assert_eq!(st2, StatusCode::OK);
    assert_eq!(resp1["backtest"], resp2["backtest"]);
    assert_eq!(resp1["discovery"], resp2["discovery"]);

    let proposals = resp1["proposals"].as_array().expect("proposals");
    let arch_prop = proposals
        .iter()
        .find(|p| p["kind"] == "arch_rule_proposal")
        .expect("persisted arch_rule_proposal");
    assert_eq!(arch_prop["deviceClass"], "J");
    assert_eq!(arch_prop["status"], "proposed");
    assert_eq!(arch_prop["maxAllowedStage"], "proposed");
    assert_eq!(arch_prop["provenance"], "git_history");

    let prop_id = arch_prop["id"].as_str().expect("id");
    let (st_prom, err_prom) = http_req(
        port,
        Method::PATCH,
        &format!("/api/projects/{project_id}/self-improvement/proposals/{prop_id}"),
        Some(json!({ "stage": "promote" })),
    )
    .await;
    assert_eq!(st_prom, StatusCode::FORBIDDEN);
    assert_eq!(err_prom["error"]["code"], "promotion_gated_by_m7_g7");

    let (st_bad_dism, err_bad_dism) = http_req(
        port,
        Method::POST,
        &endpoint,
        Some(json!({ "dismissals": "not-an-object" })),
    )
    .await;
    assert_eq!(st_bad_dism, StatusCode::BAD_REQUEST);
    assert_eq!(err_bad_dism["error"]["code"], "invalid_dismissals");

    let (st_bad_toml, err_bad_toml) = http_req(
        port,
        Method::POST,
        &endpoint,
        Some(json!({ "configToml": "not = valid [ toml" })),
    )
    .await;
    assert_eq!(st_bad_toml, StatusCode::BAD_REQUEST);
    assert_eq!(err_bad_toml["error"]["code"], "arch_backtest_failed");

    handle.shutdown().await;
    let _ = fs::remove_dir_all(&data_dir);
    let _ = fs::remove_dir_all(&lock_dir);
    let _ = fs::remove_dir_all(&repo_dir);
}

struct ChildServer {
    child: Child,
    port: u16,
}

impl Drop for ChildServer {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

async fn spawn_isolated_server(
    root: &Path,
    data_dir: &Path,
    lock_dir: &Path,
    home_dir: &Path,
    af_bin: Option<&Path>,
) -> ChildServer {
    let token_path = root.join("token.txt");
    fs::write(&token_path, format!("{TEST_TOKEN}\n")).expect("write token");
    fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod token");

    let xdg_state = root.join("xdg-state");
    fs::create_dir_all(&xdg_state).expect("xdg state dir");

    let mut cmd =
        af_desk_server::git_env::command_std_without_git_env(env!("CARGO_BIN_EXE_af-desk-server"));
    cmd.env("HOME", home_dir)
        .env("XDG_STATE_HOME", &xdg_state)
        .env_remove("AGENT_FLOW_STATE_ROOT")
        .env_remove("AFDESK_B_OFF")
        .env("AFDESK_MIGRATIONS_DIR", migrations_dir())
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .args([
            "--host",
            "127.0.0.1",
            "--port",
            "0",
            "--token-file",
            token_path.to_str().expect("utf8 token"),
            "--lock-home",
            lock_dir.to_str().expect("utf8 lock"),
            "--data-dir",
            data_dir.to_str().expect("utf8 data"),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    if let Some(af_bin_path) = af_bin {
        cmd.env("AF_BIN", af_bin_path);
    } else {
        cmd.env_remove("AF_BIN");
    }

    let mut child = cmd.spawn().expect("spawn af-desk-server");
    let stdout = child.stdout.take().expect("stdout pipe");
    let mut srv = ChildServer { child, port: 0 };
    let mut reader = BufReader::new(stdout);
    let mut line = String::new();
    let n = reader.read_line(&mut line).expect("read ready line");
    assert!(n > 0, "af-desk-server exited before ready line");
    let ready: Value = serde_json::from_str(line.trim()).expect("parse ready line");
    srv.port = ready["port"].as_u64().expect("ready port") as u16;

    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        if let Ok(stream) = TcpStream::connect(("127.0.0.1", srv.port)).await {
            drop(stream);
            let (st, _) = http_req(srv.port, Method::GET, "/api/health", None).await;
            if st == StatusCode::OK {
                break;
            }
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "server did not become healthy"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    srv
}

fn sample_review_findings_retro_report() -> Value {
    let mut report = sample_retro_report();
    report["review"] = json!({
        "total": 3,
        "approve": 1,
        "request_changes": 2,
        "unavailable": 0,
        "rework_renders": 1,
        "ungrounded_findings": 1,
        "partial_or_failed_coverage": 0,
        "limit_reached": 0,
        "max_request_changes_per_run": 2
    });
    report["runs"][0]["review_request_changes"] = json!(2);
    report["runs"][0]["rework_renders"] = json!(1);
    report["recommendations"] = json!([
        {
            "code": "auth_scope_leak",
            "severity": "high",
            "category": "security",
            "targetSurface": "auth",
            "evidence": "Token leaked in log",
            "action": "Harden non-review security boundary"
        },
        {
            "code": "verify_flaky_gate",
            "severity": "medium",
            "category": "verify",
            "targetSurface": "gates",
            "evidence": "2 flaky runs",
            "action": "Stabilize non-review verify fixture"
        },
        {
            "code": "review_contract_drift",
            "severity": "high",
            "category": "review",
            "targetSurface": "skills",
            "evidence": "Repeated review rework with Bearer autoSecret1234567890",
            "action": "Verify contract fields before review without api_key=sk-proj-9876543210abcdef"
        }
    ]);
    report
}

fn sample_per_run_rework_only_report(rework_count: u64) -> Value {
    let mut report = sample_retro_report();
    report["review"] = json!({
        "total": 2,
        "approve": 2,
        "request_changes": 0,
        "unavailable": 0,
        "rework_renders": 0,
        "ungrounded_findings": 0,
        "partial_or_failed_coverage": 0,
        "limit_reached": 0,
        "max_request_changes_per_run": 0
    });
    report["runs"][0]["review_request_changes"] = json!(rework_count);
    report["runs"][0]["rework_renders"] = json!(rework_count);
    report
}

#[tokio::test]
async fn capture_review_lessons_automatically_records_redacted_lessons_and_respects_opt_out() {
    let data_dir = unique_temp_dir("cap-data");
    let lock_dir = unique_temp_dir("cap-lock");
    let project_dir = unique_temp_dir("cap-repo");
    fs::write(
        data_dir.join("settings.json"),
        serde_json::to_string(&json!({
            "providers": { "disabled": ["claude", "codex", "cursor", "gemini"] }
        }))
        .expect("serialize"),
    )
    .expect("write settings");

    let handle = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let port = handle.port();

    let (st_proj, created_proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "Capture Review Lessons",
            "path": project_dir.display().to_string(),
            "projectMode": "coding"
        })),
    )
    .await;
    assert_eq!(st_proj, StatusCode::CREATED);
    let project_id = created_proj["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (st_off, _) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "selfImprovement": {
                "enabled": true,
                "captureReviewLessons": false,
                "proposalMode": "draft_only"
            }
        })),
    )
    .await;
    assert_eq!(st_off, StatusCode::OK);

    let (st_refresh_off, refreshed_off) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/refresh"),
        Some(json!({ "retro": sample_review_findings_retro_report() })),
    )
    .await;
    assert_eq!(st_refresh_off, StatusCode::OK);
    assert_eq!(
        refreshed_off["lessons"].as_array().expect("lessons").len(),
        0
    );

    let (st_on, _) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "selfImprovement": {
                "enabled": true,
                "captureReviewLessons": true,
                "proposalMode": "draft_only"
            }
        })),
    )
    .await;
    assert_eq!(st_on, StatusCode::OK);

    let (st_refresh_on, refreshed_on) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/refresh"),
        Some(json!({ "retro": sample_review_findings_retro_report() })),
    )
    .await;
    assert_eq!(st_refresh_on, StatusCode::OK);
    let lessons = refreshed_on["lessons"].as_array().expect("lessons");
    assert!(!lessons.is_empty());

    let (st_get, state_after) = http_req(
        port,
        Method::GET,
        &format!("/api/projects/{project_id}/self-improvement"),
        None,
    )
    .await;
    assert_eq!(st_get, StatusCode::OK);
    let persisted_lessons = state_after["lessons"]
        .as_array()
        .expect("persisted lessons");
    assert!(!persisted_lessons.is_empty());

    let serialized_lessons = serde_json::to_string(&persisted_lessons).expect("serialize");
    assert_eq!(persisted_lessons.len(), 1);
    assert!(!serialized_lessons.contains("Harden non-review security boundary"));
    assert!(!serialized_lessons.contains("Stabilize non-review verify fixture"));
    assert!(!serialized_lessons.contains("autoSecret1234567890"));
    assert!(!serialized_lessons.contains("sk-proj-9876543210abcdef"));
    assert!(serialized_lessons.contains("[REDACTED]"));

    let lesson_id = persisted_lessons[0]["id"]
        .as_str()
        .expect("lesson id")
        .to_string();
    let (st_forget, _) = http_req(
        port,
        Method::DELETE,
        &format!("/api/projects/{project_id}/self-improvement/lessons/{lesson_id}"),
        None,
    )
    .await;
    assert_eq!(st_forget, StatusCode::OK);

    let (st_re_refresh, re_refreshed) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/refresh"),
        Some(json!({ "retro": sample_review_findings_retro_report() })),
    )
    .await;
    assert_eq!(st_re_refresh, StatusCode::OK);
    assert!(
        re_refreshed["lessons"]
            .as_array()
            .expect("lessons")
            .iter()
            .all(|l| l["id"] != lesson_id)
    );

    let (st_fb_1, fb_1) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/refresh"),
        Some(json!({ "retro": sample_per_run_rework_only_report(2) })),
    )
    .await;
    assert_eq!(st_fb_1, StatusCode::OK);
    let fb_lessons_1 = fb_1["lessons"].as_array().expect("fallback lessons");
    assert_eq!(fb_lessons_1.len(), 1);
    assert_eq!(fb_lessons_1[0]["sourceRef"], "retro:review_rework");
    let fb_lesson_id = fb_lessons_1[0]["id"].as_str().expect("id").to_string();

    let (st_fb_2, fb_2) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/refresh"),
        Some(json!({ "retro": sample_per_run_rework_only_report(3) })),
    )
    .await;
    assert_eq!(st_fb_2, StatusCode::OK);
    let fb_lessons_2 = fb_2["lessons"].as_array().expect("fallback lessons");
    assert_eq!(fb_lessons_2.len(), 1);
    assert_eq!(fb_lessons_2[0]["id"], fb_lesson_id);

    let (st_forget_fb, _) = http_req(
        port,
        Method::DELETE,
        &format!("/api/projects/{project_id}/self-improvement/lessons/{fb_lesson_id}"),
        None,
    )
    .await;
    assert_eq!(st_forget_fb, StatusCode::OK);

    let (st_fb_3, fb_3) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/refresh"),
        Some(json!({ "retro": sample_per_run_rework_only_report(4) })),
    )
    .await;
    assert_eq!(st_fb_3, StatusCode::OK);
    assert_eq!(
        fb_3["lessons"]
            .as_array()
            .expect("lessons after forget")
            .len(),
        0
    );

    handle.shutdown().await;
    let _ = fs::remove_dir_all(&data_dir);
    let _ = fs::remove_dir_all(&lock_dir);
    let _ = fs::remove_dir_all(&project_dir);
}

#[tokio::test]
async fn refresh_with_real_af_bin_and_explicit_modes_works_end_to_end() {
    let root = unique_temp_dir("af-bin-root");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let home_dir = root.join("home");
    let project_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&lock_dir).expect("lock dir");
    fs::create_dir_all(&home_dir).expect("home dir");
    fs::create_dir_all(&project_dir).expect("project dir");

    fs::write(
        data_dir.join("settings.json"),
        serde_json::to_string(&json!({
            "providers": { "disabled": ["claude", "codex", "cursor", "gemini"] },
            "selfImprovement": {
                "enabled": true,
                "captureReviewLessons": true,
                "proposalMode": "draft_only"
            }
        }))
        .expect("serialize"),
    )
    .expect("write settings");

    let calls_log = root.join("af-calls.log");
    let retro_payload =
        serde_json::to_string(&sample_review_findings_retro_report()).expect("json");
    let retro_json_path = root.join("retro-report.json");
    fs::write(&retro_json_path, &retro_payload).expect("write retro fixture");

    let fake_af = root.join("fake-af.sh");
    let script = format!(
        "#!/bin/sh\nset -eu\nif [ \"${{1:-}}\" = \"state-root\" ]; then\n  printf '{{\"resolved\":\"{state_root}\",\"source\":\"env\"}}\\n'\n  exit 0\nfi\necho \"$*\" >> \"{log}\"\nif [ \"${{1:-}}\" = \"retro\" ]; then\n  cat \"{retro}\"\n  exit 0\nfi\necho \"unexpected args: $*\" >&2\nexit 2\n",
        state_root = root.join("state-root").display(),
        log = calls_log.display(),
        retro = retro_json_path.display()
    );
    fs::write(&fake_af, script).expect("write fake af");
    fs::set_permissions(&fake_af, fs::Permissions::from_mode(0o755)).expect("chmod fake af");

    let srv = spawn_isolated_server(&root, &data_dir, &lock_dir, &home_dir, Some(&fake_af)).await;
    let port = srv.port;

    let (st_proj, created_proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "Fake AF Refresh",
            "path": project_dir.display().to_string(),
            "projectMode": "coding"
        })),
    )
    .await;
    assert_eq!(st_proj, StatusCode::CREATED);
    let project_id = created_proj["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (st_retro, retro_resp) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/refresh"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st_retro, StatusCode::OK);
    assert_eq!(retro_resp["projection"]["provenance"], "ledger");
    assert_eq!(retro_resp["projection"]["modelObserved"], "model-a");
    assert!(
        !retro_resp["proposals"]
            .as_array()
            .expect("proposals")
            .is_empty()
    );
    let lessons = retro_resp["lessons"].as_array().expect("lessons");
    assert!(!lessons.is_empty());
    let serialized_lessons = serde_json::to_string(lessons).expect("serialize");
    assert!(!serialized_lessons.contains("autoSecret1234567890"));
    assert!(!serialized_lessons.contains("sk-proj-9876543210abcdef"));
    assert!(serialized_lessons.contains("[REDACTED]"));

    let (st_auto_with_af, auto_with_af) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/refresh"),
        Some(json!({ "mode": "auto" })),
    )
    .await;
    assert_eq!(st_auto_with_af, StatusCode::OK);
    assert_eq!(auto_with_af["projection"]["provenance"], "ledger");

    let logged = fs::read_to_string(&calls_log).expect("read calls log");
    let retro_calls = logged
        .lines()
        .filter(|line| *line == "retro --json")
        .count();
    assert_eq!(retro_calls, 2);

    drop(srv);

    let no_af_root = unique_temp_dir("no-af-root");
    let no_af_data = no_af_root.join("data");
    let no_af_lock = no_af_root.join("lock");
    let no_af_home = no_af_root.join("home");
    let no_af_proj_dir = no_af_root.join("repo");
    fs::create_dir_all(&no_af_data).expect("no-af data dir");
    fs::create_dir_all(&no_af_lock).expect("no-af lock dir");
    fs::create_dir_all(&no_af_home).expect("no-af home dir");
    fs::create_dir_all(&no_af_proj_dir).expect("no-af proj dir");
    fs::write(
        no_af_data.join("settings.json"),
        serde_json::to_string(&json!({
            "providers": { "disabled": ["claude", "codex", "cursor", "gemini"] },
            "selfImprovement": {
                "enabled": true,
                "captureReviewLessons": true,
                "proposalMode": "draft_only"
            }
        }))
        .expect("serialize"),
    )
    .expect("write settings");

    let no_af_srv =
        spawn_isolated_server(&no_af_root, &no_af_data, &no_af_lock, &no_af_home, None).await;
    let no_af_port = no_af_srv.port;

    let (st_p2, created_p2) = http_req(
        no_af_port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "No AF Mode Fallback",
            "path": no_af_proj_dir.display().to_string(),
            "projectMode": "coding"
        })),
    )
    .await;
    assert_eq!(st_p2, StatusCode::CREATED);
    let pid2 = created_p2["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (st_omitted_missing, omitted_missing) = http_req(
        no_af_port,
        Method::POST,
        &format!("/api/projects/{pid2}/self-improvement/refresh"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st_omitted_missing, StatusCode::BAD_GATEWAY);
    assert_eq!(omitted_missing["error"]["code"], "tools_lock_missing");

    let (st_missing_retro, missing_retro) = http_req(
        no_af_port,
        Method::POST,
        &format!("/api/projects/{pid2}/self-improvement/refresh"),
        Some(json!({ "mode": "retro" })),
    )
    .await;
    assert_eq!(st_missing_retro, StatusCode::BAD_GATEWAY);
    assert_eq!(missing_retro["error"]["code"], "tools_lock_missing");

    let (st_auto_fallback, auto_fallback) = http_req(
        no_af_port,
        Method::POST,
        &format!("/api/projects/{pid2}/self-improvement/refresh"),
        Some(json!({ "mode": "auto" })),
    )
    .await;
    assert_eq!(st_auto_fallback, StatusCode::OK);
    assert_eq!(auto_fallback["projection"]["provenance"], "local");
    assert_eq!(
        auto_fallback["projection"]["fallbackReason"],
        "tools_lock_missing"
    );

    let (st_local, local_resp) = http_req(
        no_af_port,
        Method::POST,
        &format!("/api/projects/{pid2}/self-improvement/refresh"),
        Some(json!({ "mode": "local" })),
    )
    .await;
    assert_eq!(st_local, StatusCode::OK);
    assert_eq!(local_resp["projection"]["provenance"], "local");

    let (st_invalid_mode, invalid_mode) = http_req(
        no_af_port,
        Method::POST,
        &format!("/api/projects/{pid2}/self-improvement/refresh"),
        Some(json!({ "mode": "bogus" })),
    )
    .await;
    assert_eq!(st_invalid_mode, StatusCode::BAD_REQUEST);
    assert_eq!(invalid_mode["error"]["code"], "invalid_refresh_mode");

    let (st_non_str_mode, non_str_mode) = http_req(
        no_af_port,
        Method::POST,
        &format!("/api/projects/{pid2}/self-improvement/refresh"),
        Some(json!({ "mode": 123 })),
    )
    .await;
    assert_eq!(st_non_str_mode, StatusCode::BAD_REQUEST);
    assert_eq!(non_str_mode["error"]["code"], "invalid_refresh_mode");

    drop(no_af_srv);

    let fail_af_root = unique_temp_dir("fail-af-root");
    let fail_af_data = fail_af_root.join("data");
    let fail_af_lock = fail_af_root.join("lock");
    let fail_af_home = fail_af_root.join("home");
    let fail_af_repo = fail_af_root.join("git-repo");
    fs::create_dir_all(&fail_af_data).expect("fail-af data dir");
    fs::create_dir_all(&fail_af_lock).expect("fail-af lock dir");
    fs::create_dir_all(&fail_af_home).expect("fail-af home dir");
    fs::create_dir_all(&fail_af_repo).expect("fail-af repo dir");
    let run_git = |args: &[&str]| {
        let out = af_desk_server::git_env::git_std_command()
            .arg("-C")
            .arg(&fail_af_repo)
            .args(args)
            .output()
            .expect("spawn git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
    };
    run_git(&["init", "-b", "main"]);
    run_git(&["config", "user.name", "Test"]);
    run_git(&["config", "user.email", "test@example.com"]);
    fs::create_dir_all(fail_af_repo.join(".agent-flow")).expect("create .agent-flow");
    fs::write(
        fail_af_repo.join(".agent-flow/arch-rules.toml"),
        "schema_version = \"af-arch-rules/1\"\n\n[repo]\ndefault_branch = \"main\"\nbaseline_file = \".agent-flow/arch-baseline.json\"\nexclude_globs = []\n\n[[rules]]\nid = \"shadow-no-legacy-hack\"\nkind = \"diff_token_ratchet\"\nmode = \"shadow\"\nenabled = true\ntokens = [\"LEGACY_HACK\"]\nnet_delta = false\norigin = \"test\"\nmax_dismissal_rate = 0.25\nmin_eval_samples = 10\n",
    )
    .expect("write rules");
    fs::write(fail_af_repo.join("lib.rs"), "pub fn ok() -> i32 { 1 }\n").expect("write");
    run_git(&["add", "."]);
    run_git(&["commit", "-m", "feat: initial"]);
    fs::write(
        fail_af_repo.join("lib.rs"),
        "pub fn bad() -> i32 { LEGACY_HACK }\n",
    )
    .expect("write");
    run_git(&["add", "."]);
    run_git(&["commit", "-m", "feat: add hack"]);
    fs::write(fail_af_repo.join("lib.rs"), "pub fn ok() -> i32 { 2 }\n").expect("write");
    run_git(&["add", "."]);
    run_git(&["commit", "-m", "fix: remove hack"]);

    fs::write(
        fail_af_data.join("settings.json"),
        serde_json::to_string(&json!({
            "providers": { "disabled": ["claude", "codex", "cursor", "gemini"] },
            "selfImprovement": {
                "enabled": true,
                "captureReviewLessons": true,
                "proposalMode": "draft_only"
            }
        }))
        .expect("serialize"),
    )
    .expect("write settings");

    let failing_af = fail_af_root.join("failing-af.sh");
    fs::write(
        &failing_af,
        "#!/bin/sh\nif [ \"${1:-}\" = \"state-root\" ]; then printf '{\"resolved\":\"%s/state-root\",\"source\":\"env\"}\\n' \"$(CDPATH= cd -- \"$(dirname \"$0\")\" && pwd)\"; exit 0; fi\necho 'retro broken' >&2\nexit 2\n",
    )
    .expect("write failing af");
    fs::set_permissions(&failing_af, fs::Permissions::from_mode(0o755)).expect("chmod failing af");

    let fail_af_srv = spawn_isolated_server(
        &fail_af_root,
        &fail_af_data,
        &fail_af_lock,
        &fail_af_home,
        Some(&failing_af),
    )
    .await;
    let fail_af_port = fail_af_srv.port;

    let (st_p3, created_p3) = http_req(
        fail_af_port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "Fail AF & Local Git Backtest",
            "path": fail_af_repo.display().to_string()
        })),
    )
    .await;
    assert_eq!(st_p3, StatusCode::CREATED);
    let pid3 = created_p3["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (st_auto_err, auto_err) = http_req(
        fail_af_port,
        Method::POST,
        &format!("/api/projects/{pid3}/self-improvement/refresh"),
        Some(json!({ "mode": "auto" })),
    )
    .await;
    assert_eq!(st_auto_err, StatusCode::BAD_GATEWAY);
    assert_eq!(auto_err["error"]["code"], "af_retro_failed");

    let (st_local_git, local_git) = http_req(
        fail_af_port,
        Method::POST,
        &format!("/api/projects/{pid3}/self-improvement/refresh"),
        Some(json!({ "mode": "local" })),
    )
    .await;
    assert_eq!(st_local_git, StatusCode::OK);
    assert_eq!(local_git["projection"]["provenance"], "local");
    assert!(
        !local_git["proposals"]
            .as_array()
            .expect("proposals")
            .is_empty()
    );
    assert!(
        !local_git["projection"]["proposals"]
            .as_array()
            .expect("projection proposals")
            .is_empty()
    );

    fs::write(
        fail_af_repo.join(".agent-flow/arch-rules.toml"),
        "invalid = [toml",
    )
    .expect("write invalid arch-rules.toml");
    let (st_bad_toml, bad_toml) = http_req(
        fail_af_port,
        Method::POST,
        &format!("/api/projects/{pid3}/self-improvement/refresh"),
        Some(json!({ "mode": "local" })),
    )
    .await;
    assert_eq!(st_bad_toml, StatusCode::BAD_REQUEST);
    assert_eq!(bad_toml["error"]["code"], "arch_backtest_failed");

    fs::write(
        fail_af_repo.join(".agent-flow/arch-rules.toml"),
        "schema_version = \"af-arch-rules/1\"\n\n[repo]\ndefault_branch = \"main\"\nbaseline_file = \".agent-flow/arch-baseline.json\"\nexclude_globs = []\n\n[[rules]]\nid = \"shadow-empty\"\nkind = \"diff_token_ratchet\"\nmode = \"shadow\"\nenabled = true\ntokens = [\"NEVER_MATCHES_ANYTHING_HERE\"]\nnet_delta = false\norigin = \"test\"\nmax_dismissal_rate = 0.25\nmin_eval_samples = 10\n",
    )
    .expect("write empty-match arch-rules.toml");
    let (st_empty_local, empty_local) = http_req(
        fail_af_port,
        Method::POST,
        &format!("/api/projects/{pid3}/self-improvement/refresh"),
        Some(json!({ "mode": "local" })),
    )
    .await;
    assert_eq!(st_empty_local, StatusCode::OK);
    assert_eq!(empty_local["projection"]["provenance"], "local");
    assert_eq!(
        empty_local["projection"]["proposals"]
            .as_array()
            .expect("projection proposals")
            .len(),
        0
    );
    assert_eq!(
        empty_local["proposals"]
            .as_array()
            .expect("persisted proposals")
            .len(),
        1
    );

    fs::write(
        fail_af_repo.join(".git/HEAD"),
        "ref: refs/heads/missing-branch\n",
    )
    .expect("point HEAD to missing branch");
    let (st_bad_backtest, bad_backtest) = http_req(
        fail_af_port,
        Method::POST,
        &format!("/api/projects/{pid3}/self-improvement/refresh"),
        Some(json!({ "mode": "local" })),
    )
    .await;
    assert_eq!(st_bad_backtest, StatusCode::BAD_REQUEST);
    assert_eq!(bad_backtest["error"]["code"], "arch_backtest_failed");

    drop(fail_af_srv);
    let _ = fs::remove_dir_all(&root);
    let _ = fs::remove_dir_all(&no_af_root);
    let _ = fs::remove_dir_all(&fail_af_root);
}

#[tokio::test]
async fn retro_proposals_sc7_disqualifies_sandbox_failure_arm_over_http() {
    let data_dir = unique_temp_dir("sc7-data");
    let lock_dir = unique_temp_dir("sc7-lock");
    let handle = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let port = handle.port();

    let mut report = sample_retro_report();
    report["observations"] = json!({
        "confirmed_started_runs": 2,
        "comparability": { "status": "comparable", "reason": "matched_arm" },
        "cohorts": [
            { "treatment_digest": "td-control", "runs_started": 1, "done": 1, "aborted": 0, "active": 0 },
            {
                "treatment_digest": "td-arm-unisolated",
                "environment": { "sandbox_failure": true },
                "runs_started": 1,
                "done": 1,
                "aborted": 0,
                "active": 0
            }
        ]
    });

    let (st, resp) = http_req(
        port,
        Method::POST,
        "/api/af/retro/proposals",
        Some(json!({
            "projectId": "proj-sc7",
            "report": report,
            "modelObserved": "model-a"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(resp["judgmentHeld"], true);
    assert_eq!(resp["observationsSummary"]["sandboxFailureCohorts"], 1);
    assert_eq!(
        resp["observationsSummary"]["sandboxFailureDisqualified"],
        true
    );
    assert!(
        resp["holdReasons"]
            .as_array()
            .expect("holdReasons")
            .iter()
            .any(|r| r
                .as_str()
                .is_some_and(|s| s.contains("sandbox_failure_disqualified")
                    && s.contains("td-arm-unisolated")))
    );
    assert_eq!(resp["proposals"].as_array().expect("proposals").len(), 0);

    handle.shutdown().await;
    let _ = fs::remove_dir_all(&data_dir);
    let _ = fs::remove_dir_all(&lock_dir);
}

#[tokio::test]
async fn impossible_ledger_and_strengthened_replay_real_server() {
    let root = unique_temp_dir("replay");
    let repo = root.join("repo");
    fs::create_dir(&repo).unwrap();
    fs::create_dir(root.join("data")).unwrap();
    fs::write(
        root.join("data/settings.json"),
        json!({"providers":{"disabled":["codex","claude","agy"]}}).to_string(),
    )
    .unwrap();
    let srv = spawn_isolated_server(
        &root,
        &root.join("data"),
        &root.join("lock"),
        &root.join("home"),
        None,
    )
    .await;
    let port = srv.port;
    let (st, project) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({"name":"Replay","path":repo})),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{project}");
    let path = format!(
        "/api/projects/{}/self-improvement/impossible",
        project["project"]["id"].as_str().unwrap()
    );
    let mut input = json!({"asked":"Rebuild the cache","wentWrong":format!("Stale rows survived {TEST_TOKEN}"),"failedModel":"old","reasonCategory":"other"});
    let (st, _) = http_req(port, Method::POST, &path, Some(input.clone())).await;
    assert_eq!(st, StatusCode::CONFLICT);
    let (st, _) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({"selfImprovement":{"enabled":true}})),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, err) = http_req(port, Method::POST, &path, Some(input.clone())).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(err["error"]["code"], "invalid_reason_category");
    let (st, err) = http_req(port, Method::POST, &path, Some(json!({}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(err["error"]["code"], "invalid_impossible_task");
    for reason in ["unclear_request", "verification_gap", "real_model_limit"] {
        input["reasonCategory"] = json!(reason);
        let (st, created) = http_req(port, Method::POST, &path, Some(input.clone())).await;
        assert_eq!(st, StatusCode::CREATED, "{created}");
        assert_eq!(created["proposal"]["deviceClass"], "class_b");
        assert!(!created.to_string().contains(TEST_TOKEN));
        assert!(
            created["proposal"]["payload"]["wentWrong"]
                .as_str()
                .unwrap()
                .contains("[REDACTED]")
        );
    }
    let (st, list) = http_req(
        port,
        Method::GET,
        &format!("{path}?candidateModel=new"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let entries = list["proposals"].as_array().unwrap();
    assert_eq!(entries.len(), 3);
    assert!(entries.iter().all(|entry| entry["replayCandidate"] == true));
    let dismissed = entries[1]["id"].as_str().unwrap();
    let proposals = path.strip_suffix("/impossible").unwrap();
    let (st, result) = http_req(
        port,
        Method::PATCH,
        &format!("{proposals}/proposals/{dismissed}"),
        Some(json!({"status":"dismissed"})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{result}");
    let (st, list) = http_req(
        port,
        Method::GET,
        &format!("{path}?candidateModel=new"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let entry = list["proposals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == dismissed)
        .unwrap();
    assert_eq!(entry["replayCandidate"], false);
    let replay = format!("{path}/{}/replay", entries[0]["id"].as_str().unwrap());
    let (st, err) = http_req(port, Method::POST, &replay, Some(json!({}))).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(err["error"]["code"], "model_required");
    let mut request = json!({"model":"new","verifyCommand":"cargo test cache"});
    let (st, err) = http_req(port, Method::POST, &replay, Some(request.clone())).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(err["error"]["code"], "acceptance_criteria_required");
    request["acceptanceCriteria"] = json!(["Old rows are absent"]);
    request["verifyCommand"] = Value::Null;
    let (st, err) = http_req(port, Method::POST, &replay, Some(request.clone())).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(err["error"]["code"], "verify_command_required");
    request["verifyCommand"] = json!("cargo test cache");
    request["model"] = json!("old");
    let (st, _) = http_req(port, Method::POST, &replay, Some(request.clone())).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    request["allowSameModelWithNewVerification"] = json!(true);
    let (st, _) = http_req(port, Method::POST, &replay, Some(request.clone())).await;
    assert_eq!(st, StatusCode::OK);
    request["model"] = json!("new");
    request["allowSameModelWithNewVerification"] = json!(false);
    let mut oversized = request.clone();
    oversized["verifyCommand"] = json!("a".repeat(1300));
    let (st, err) = http_req(port, Method::POST, &replay, Some(oversized)).await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(err["error"]["code"], "invalid_replay_spec");
    let (st, result) = http_req(port, Method::POST, &replay, Some(request)).await;
    assert_eq!(st, StatusCode::OK, "{result}");
    let spec = &result["replaySpec"];
    assert_eq!(spec["verifyCommand"], "cargo test cache");
    let prompt = spec["prompt"].as_str().unwrap();
    assert!(!prompt.contains(TEST_TOKEN));
    for required in [
        "# Done when",
        "- [ ] Old rows are absent",
        "Rebuild the cache",
        "Stale rows survived",
        "Before you call it done, what are you missing to check your own work?",
    ] {
        assert!(prompt.contains(required), "{prompt}");
    }
    let (_, list) = http_req(port, Method::GET, &path, None).await;
    assert!(
        list["proposals"]
            .as_array()
            .unwrap()
            .iter()
            .any(|p| p["payload"]["lastReplay"]["model"] == "new"
                && p["payload"]["replayCount"] == 2)
    );
    drop(srv);
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn c27_duplicate_reports_failure_rates_approver_cancellation_and_lifecycle_separation() {
    let root = unique_temp_dir("c27-retro");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let home_dir = root.join("home");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).unwrap();
    fs::create_dir_all(&lock_dir).unwrap();
    fs::create_dir_all(&home_dir).unwrap();
    fs::create_dir_all(repo_dir.join(".agent-flow")).unwrap();

    let agents_md_orig = "# Protected Agents Contract\nDo not auto-edit.\n";
    let arch_rules_orig = "schema_version = \"af-arch-rules/1\"\n";
    fs::write(repo_dir.join("AGENTS.md"), agents_md_orig).unwrap();
    fs::write(
        repo_dir.join(".agent-flow/arch-rules.toml"),
        arch_rules_orig,
    )
    .unwrap();
    fs::write(
        data_dir.join("settings.json"),
        serde_json::to_string(&json!({
            "providers": { "disabled": ["claude", "codex", "cursor", "gemini"] },
            "selfImprovement": {
                "enabled": true,
                "captureReviewLessons": true,
                "proposalMode": "draft_only"
            }
        }))
        .unwrap(),
    )
    .unwrap();

    let mut retro = sample_retro_report();
    retro["outcomes"]["done"] = json!(1);
    retro["outcomes"]["aborted"] = json!(1);
    retro["runs"][1]["status"] = json!("aborted");
    retro["recommendations"] = json!([
        {
            "code": "skill_budget_trim",
            "severity": "low",
            "category": "skills",
            "targetSurface": "skills",
            "evidence": "Run 1 duplicated skill reads",
            "action": "Keep skill prompt concise"
        },
        {
            "code": "skill_budget_trim",
            "severity": "low",
            "category": "skills",
            "targetSurface": "skills",
            "evidence": "Run 1 duplicated skill reads",
            "action": "Keep skill prompt concise"
        },
        {
            "code": "skill_budget_trim",
            "severity": "medium",
            "category": "skills",
            "targetSurface": "skills",
            "evidence": "Run 2 duplicated skill reads again",
            "action": "Keep skill prompt concise"
        }
    ]);
    let retro_path = root.join("retro-c27.json");
    fs::write(&retro_path, serde_json::to_string(&retro).unwrap()).unwrap();
    let fake_af = root.join("fake-af-c27.sh");
    fs::write(
        &fake_af,
        format!(
            "#!/bin/sh\nset -eu\nif [ \"${{1:-}}\" = \"state-root\" ]; then\n  printf '{{\"resolved\":\"{state_root}\",\"source\":\"env\"}}\\n'\n  exit 0\nfi\nif [ \"${{1:-}}\" = \"retro\" ]; then\n  cat \"{retro}\"\n  exit 0\nfi\nexit 2\n",
            state_root = root.join("state-root").display(),
            retro = retro_path.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&fake_af, fs::Permissions::from_mode(0o755)).unwrap();

    let srv = spawn_isolated_server(&root, &data_dir, &lock_dir, &home_dir, Some(&fake_af)).await;
    let port = srv.port;

    let (st, proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "C27 Retro", "path": repo_dir, "projectMode": "coding" })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{proj}");
    let pid = proj["project"]["id"].as_str().unwrap().to_string();

    let (st1, r1) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{pid}/self-improvement/refresh"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st1, StatusCode::OK, "{r1}");
    assert_eq!(r1["projection"]["provenance"], "ledger");
    assert_eq!(r1["projection"]["currentPhase"], "hypothesis");
    assert_eq!(r1["projection"]["autoDeployBlocked"], true);
    assert_eq!(r1["projection"]["metricsSummary"]["comparableRuns"], 2);
    assert_eq!(
        r1["projection"]["metricsSummary"]["failedComparableRuns"],
        1
    );
    assert_eq!(r1["projection"]["metricsSummary"]["failureRate"], 0.5);
    let props1 = r1["proposals"].as_array().unwrap();
    assert_eq!(props1.len(), 1);
    assert_eq!(props1[0]["reportCount"], 3);
    assert_eq!(props1[0]["payload"]["duplicateReportCount"], 2);
    assert_eq!(props1[0]["evidence"].as_array().unwrap().len(), 2);
    assert_eq!(props1[0]["lifecyclePhase"], "hypothesis");
    assert_eq!(props1[0]["autoDeployBlocked"], true);
    let prop_id = props1[0]["id"].as_str().unwrap().to_string();

    let (st2, r2) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{pid}/self-improvement/refresh"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st2, StatusCode::OK, "{r2}");
    let props2 = r2["proposals"].as_array().unwrap();
    assert_eq!(props2.len(), 1);
    assert_eq!(props2[0]["id"], prop_id);
    assert_eq!(props2[0]["reportCount"], 6);
    assert_eq!(props2[0]["evidence"].as_array().unwrap().len(), 2);

    let (st_cohort, cohort) = http_req(
        port,
        Method::POST,
        "/api/af/retro/incident-cohort",
        Some(json!({
            "projectId": pid,
            "cohortScope": "all_started_runs",
            "totalStartedRuns": 4,
            "startedRuns": [
                { "runId": "run-before-1", "status": "aborted", "startedAt": "2026-12-01T00:00:00Z" },
                { "runId": "run-before-2", "status": "done", "startedAt": "2026-12-02T00:00:00Z" },
                { "runId": "run-after-1", "status": "done", "startedAt": "2026-12-03T00:00:00Z" },
                { "runId": "run-after-2", "status": "done", "startedAt": "2026-12-04T00:00:00Z" }
            ],
            "incidents": [
                {
                    "incidentId": "inc-before-1",
                    "runId": "run-before-1",
                    "ownerConfirmed": true,
                    "classification": "confirmed_recurrence",
                    "linkedIssueId": "issue-837"
                },
                {
                    "incidentId": "inc-before-dup",
                    "runId": "run-before-1",
                    "ownerConfirmed": true,
                    "classification": "duplicate"
                }
            ],
            "deployedSampleRunIds": ["run-after-1", "run-after-2"]
        })),
    )
    .await;
    assert_eq!(st_cohort, StatusCode::OK, "{cohort}");
    assert_eq!(cohort["lifecyclePhase"], "verification");
    assert_eq!(cohort["autoDeployBlocked"], true);
    assert_eq!(cohort["effectVerified"], false);
    assert_eq!(cohort["effectDeclared"], false);
    assert_eq!(cohort["incidentBreakdown"]["confirmedRecurrenceCount"], 1);
    assert_eq!(
        cohort["incidentBreakdown"]["misclassifiedOrDuplicateCount"],
        1
    );
    assert_eq!(cohort["failureRateComparison"]["comparable"], true);
    assert_eq!(
        cohort["failureRateComparison"]["before"]["failureRate"],
        0.5
    );
    assert_eq!(
        cohort["failureRateComparison"]["before"]["incidentRate"],
        0.5
    );
    assert_eq!(cohort["failureRateComparison"]["after"]["failureRate"], 0.0);
    assert_eq!(
        cohort["failureRateComparison"]["after"]["incidentRate"],
        0.0
    );
    assert_eq!(cohort["failureRateComparison"]["deltaFailureRate"], -0.5);
    assert_eq!(cohort["failureRateComparison"]["deltaIncidentRate"], -0.5);

    let (st_active_cohort, active_cohort) = http_req(
        port,
        Method::POST,
        "/api/af/retro/incident-cohort",
        Some(json!({
            "projectId": pid,
            "cohortScope": "all_started_runs",
            "totalStartedRuns": 3,
            "startedRuns": [
                { "runId": "r-pre-1", "status": "done", "startedAt": "2026-12-01T00:00:00Z", "verifyFailed": 1 },
                { "runId": "r-pre-2", "status": "done", "startedAt": "2026-12-02T00:00:00Z" },
                { "runId": "r-post-active", "status": "active", "startedAt": "2026-12-03T00:00:00Z" }
            ],
            "incidents": [],
            "deployedSampleRunIds": ["r-post-active"]
        })),
    )
    .await;
    assert_eq!(st_active_cohort, StatusCode::OK, "{active_cohort}");
    assert_eq!(active_cohort["failureRateComparison"]["comparable"], false);
    assert_eq!(
        active_cohort["failureRateComparison"]["before"]["failedRunCount"],
        1
    );
    assert_eq!(
        active_cohort["failureRateComparison"]["before"]["failureRate"],
        0.5
    );
    assert_eq!(
        active_cohort["failureRateComparison"]["after"]["terminalRunCount"],
        0
    );
    assert!(active_cohort["failureRateComparison"]["after"]["failureRate"].is_null());
    assert!(active_cohort["failureRateComparison"]["deltaFailureRate"].is_null());

    let refresh_url = format!("/api/projects/{pid}/self-improvement/refresh");
    let ((st_conc_1, _), (st_conc_2, _)) = tokio::join!(
        http_req(port, Method::POST, &refresh_url, Some(json!({}))),
        http_req(port, Method::POST, &refresh_url, Some(json!({}))),
    );
    assert_eq!(st_conc_1, StatusCode::OK);
    assert_eq!(st_conc_2, StatusCode::OK);
    let (_, after_conc) = http_req(
        port,
        Method::GET,
        &format!("/api/projects/{pid}/self-improvement"),
        None,
    )
    .await;
    assert_eq!(after_conc["proposals"].as_array().unwrap().len(), 1);
    assert_eq!(after_conc["proposals"][0]["reportCount"], 12);

    let review_path = format!("/api/projects/{pid}/self-improvement/proposals/{prop_id}/review");
    let (st_spoof_rev, err_spoof_rev) = http_req(
        port,
        Method::POST,
        &review_path,
        Some(json!({
            "confirmedDeviceClass": "B",
            "reviewerId": "spoofed-reviewer",
            "decision": "approve_draft"
        })),
    )
    .await;
    assert_eq!(st_spoof_rev, StatusCode::FORBIDDEN, "{err_spoof_rev}");
    assert_eq!(err_spoof_rev["error"]["code"], "identity_spoofing_rejected");

    let (st_spoof_auth, err_spoof_auth) = http_req(
        port,
        Method::POST,
        &review_path,
        Some(json!({
            "confirmedDeviceClass": "B",
            "authorId": "spoofed-author",
            "decision": "approve_draft"
        })),
    )
    .await;
    assert_eq!(st_spoof_auth, StatusCode::FORBIDDEN, "{err_spoof_auth}");
    assert_eq!(
        err_spoof_auth["error"]["code"],
        "identity_spoofing_rejected"
    );

    let (st_prom, err_prom) = http_req(
        port,
        Method::POST,
        &review_path,
        Some(json!({
            "confirmedDeviceClass": "B",
            "decision": "approve_draft",
            "targetStage": "staged"
        })),
    )
    .await;
    assert_eq!(st_prom, StatusCode::FORBIDDEN, "{err_prom}");
    assert_eq!(err_prom["error"]["code"], "stage_locked_before_m7_g7");

    let (st_auto, err_auto) = http_req(
        port,
        Method::POST,
        &review_path,
        Some(json!({
            "confirmedDeviceClass": "B",
            "decision": "approve_draft",
            "autoDeploy": true
        })),
    )
    .await;
    assert_eq!(st_auto, StatusCode::FORBIDDEN, "{err_auto}");
    assert_eq!(err_auto["error"]["code"], "promotion_gated_by_m7_g7");

    let (_, before_valid_review) = http_req(
        port,
        Method::GET,
        &format!("/api/projects/{pid}/self-improvement"),
        None,
    )
    .await;
    assert!(before_valid_review["proposals"][0]["approvedBy"].is_null());

    let (st_ok, reviewed) = http_req(
        port,
        Method::POST,
        &review_path,
        Some(json!({
            "confirmedDeviceClass": "B",
            "decision": "approve_draft"
        })),
    )
    .await;
    assert_eq!(st_ok, StatusCode::OK, "{reviewed}");
    assert_eq!(
        reviewed["proposal"]["approvedBy"],
        "desktop_owner:local-human"
    );
    assert_eq!(
        reviewed["proposal"]["reviewedBy"],
        "desktop_owner:local-human"
    );
    assert_eq!(reviewed["proposal"]["reviewStatus"], "reviewed");
    assert_eq!(reviewed["proposal"]["status"], "proposed");
    assert_eq!(reviewed["proposal"]["lifecyclePhase"], "verification");
    assert_eq!(reviewed["autoDeployBlocked"], true);
    assert_eq!(reviewed["g7PromotionBlocked"], true);

    let (st_cancel, cancelled) = http_req(
        port,
        Method::PATCH,
        &format!("/api/projects/{pid}/self-improvement/proposals/{prop_id}"),
        Some(json!({
            "status": "dismissed",
            "cancelReason": "Superseded by deterministic gate"
        })),
    )
    .await;
    assert_eq!(st_cancel, StatusCode::OK, "{cancelled}");
    assert_eq!(cancelled["proposal"]["status"], "dismissed");
    assert_eq!(
        cancelled["proposal"]["dismissedBy"],
        "desktop_owner:local-human"
    );
    assert_eq!(
        cancelled["proposal"]["cancelReason"],
        "Superseded by deterministic gate"
    );
    let dismissed_at_orig = cancelled["proposal"]["dismissedAt"]
        .as_str()
        .unwrap()
        .to_string();
    assert_eq!(
        cancelled["proposal"]["payload"]["cancellationHistory"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let (st_edit_dismissed, edited_dismissed) = http_req(
        port,
        Method::PATCH,
        &format!("/api/projects/{pid}/self-improvement/proposals/{prop_id}"),
        Some(json!({
            "lesson": "Updated note after dismissal",
            "cancelReason": "Should not overwrite original reason"
        })),
    )
    .await;
    assert_eq!(st_edit_dismissed, StatusCode::OK, "{edited_dismissed}");
    assert_eq!(
        edited_dismissed["proposal"]["dismissedAt"],
        dismissed_at_orig
    );
    assert_eq!(
        edited_dismissed["proposal"]["cancelReason"],
        "Superseded by deterministic gate"
    );
    assert_eq!(
        edited_dismissed["proposal"]["payload"]["cancellationHistory"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    let (st_rev_dismissed, err_rev_dismissed) = http_req(
        port,
        Method::POST,
        &review_path,
        Some(json!({
            "confirmedDeviceClass": "B",
            "decision": "approve_draft"
        })),
    )
    .await;
    assert_eq!(
        st_rev_dismissed,
        StatusCode::CONFLICT,
        "{err_rev_dismissed}"
    );
    assert_eq!(err_rev_dismissed["error"]["code"], "proposal_dismissed");
    let (_, after_blocked_review) = http_req(
        port,
        Method::GET,
        &format!("/api/projects/{pid}/self-improvement"),
        None,
    )
    .await;
    assert_eq!(
        after_blocked_review["proposals"][0]["payload"]["reviewHistory"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    assert_eq!(
        fs::read_to_string(repo_dir.join("AGENTS.md")).unwrap(),
        agents_md_orig
    );
    assert_eq!(
        fs::read_to_string(repo_dir.join(".agent-flow/arch-rules.toml")).unwrap(),
        arch_rules_orig
    );

    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn c27_third_round_cap_same_pr_fourth_patch_block_model_switch_replay_and_permissions() {
    let data_dir = unique_temp_dir("c27-perm-data");
    let lock_dir = unique_temp_dir("c27-perm-lock");
    let repo_dir = unique_temp_dir("c27-perm-repo");
    fs::create_dir_all(repo_dir.join(".agent-flow")).unwrap();
    let agents_md_orig = "# Protected\n";
    let arch_rules_orig = "schema_version = \"af-arch-rules/1\"\n";
    fs::write(repo_dir.join("AGENTS.md"), agents_md_orig).unwrap();
    fs::write(
        repo_dir.join(".agent-flow/arch-rules.toml"),
        arch_rules_orig,
    )
    .unwrap();
    fs::write(
        data_dir.join("settings.json"),
        serde_json::to_string(&json!({
            "providers": { "disabled": ["claude", "codex", "cursor", "gemini"] },
            "selfImprovement": {
                "enabled": true,
                "captureReviewLessons": true,
                "proposalMode": "draft_only"
            }
        }))
        .unwrap(),
    )
    .unwrap();

    let handle = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let port = handle.port();

    let (st_proj, created_proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "C27 Permissions", "path": repo_dir, "projectMode": "coding" })),
    )
    .await;
    assert_eq!(st_proj, StatusCode::CREATED, "{created_proj}");
    let pid = created_proj["project"]["id"].as_str().unwrap().to_string();
    let imp_path = format!("/api/projects/{pid}/self-improvement/impossible");

    let (st_auto_imp, err_auto_imp) = http_req(
        port,
        Method::POST,
        &imp_path,
        Some(json!({
            "asked": "Fix retry loop",
            "wentWrong": "Still flaky after 3 rounds",
            "reasonCategory": "verification_gap",
            "autoExecute": true
        })),
    )
    .await;
    assert_eq!(st_auto_imp, StatusCode::FORBIDDEN, "{err_auto_imp}");
    assert_eq!(err_auto_imp["error"]["code"], "auto_execution_blocked");

    let imp_body = json!({
        "asked": "Fix retry loop without race condition",
        "wentWrong": "Review round 3 still found stale lock race",
        "reasonCategory": "verification_gap",
        "failedProvider": "codex",
        "failedModel": "model-v1",
        "sourceSessionId": "sess-pr-837",
        "sourcePrId": "pr-837",
        "roundsAttempted": 3,
        "evidence": [
            "Review round 3 still found stale lock race",
            "Review round 3 still found stale lock race"
        ],
        "sourceRunIds": ["run-a"]
    });
    let (st_c1, c1) = http_req(port, Method::POST, &imp_path, Some(imp_body.clone())).await;
    assert_eq!(st_c1, StatusCode::CREATED, "{c1}");
    assert_eq!(c1["deduplicated"], false);
    assert_eq!(c1["proposal"]["reportCount"], 1);
    assert_eq!(c1["proposal"]["evidence"].as_array().unwrap().len(), 1);
    assert_eq!(c1["proposal"]["sourceRunIds"], json!(["run-a"]));
    let imp_id = c1["proposal"]["id"].as_str().unwrap().to_string();

    let mut imp_body_dup = imp_body.clone();
    imp_body_dup["evidence"] = json!([
        "Review round 3 still found stale lock race",
        "Additional deadlock trace on retry"
    ]);
    imp_body_dup["sourceRunIds"] = json!(["run-a", "run-b"]);
    let (st_c2, c2) = http_req(port, Method::POST, &imp_path, Some(imp_body_dup)).await;
    assert_eq!(st_c2, StatusCode::OK, "{c2}");
    assert_eq!(c2["deduplicated"], true);
    assert_eq!(c2["proposal"]["id"], imp_id);
    assert_eq!(c2["proposal"]["reportCount"], 2);
    assert_eq!(c2["proposal"]["payload"]["duplicateReportCount"], 1);
    assert_eq!(
        c2["proposal"]["evidence"],
        json!([
            "Review round 3 still found stale lock race",
            "Additional deadlock trace on retry"
        ])
    );
    assert_eq!(c2["proposal"]["sourceRunIds"], json!(["run-a", "run-b"]));

    let (st_self_imp, err_self_imp) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{pid}/self-improvement/proposals/{imp_id}/review"),
        Some(json!({
            "confirmedDeviceClass": "B",
            "decision": "approve_draft"
        })),
    )
    .await;
    assert_eq!(st_self_imp, StatusCode::FORBIDDEN, "{err_self_imp}");
    assert_eq!(err_self_imp["error"]["code"], "self_approval_forbidden");

    let (st_list, list) = http_req(
        port,
        Method::GET,
        &format!("{imp_path}?candidateModel=model-v2"),
        None,
    )
    .await;
    assert_eq!(st_list, StatusCode::OK);
    assert_eq!(list["proposals"].as_array().unwrap().len(), 1);

    let replay_path = format!("{imp_path}/{imp_id}/replay");

    let (st_blind, err_blind) = http_req(
        port,
        Method::POST,
        &replay_path,
        Some(json!({
            "model": "model-v2",
            "acceptanceCriteria": ["Fix retry loop without race condition"],
            "verifyCommand": "cargo test retry"
        })),
    )
    .await;
    assert_eq!(st_blind, StatusCode::BAD_REQUEST, "{err_blind}");
    assert_eq!(err_blind["error"]["code"], "blind_replay_forbidden");

    let (st_auto_replay, err_auto_replay) = http_req(
        port,
        Method::POST,
        &replay_path,
        Some(json!({
            "model": "model-v2",
            "acceptanceCriteria": ["Lock is released before retry"],
            "verifyCommand": "cargo test retry",
            "autoExecute": true
        })),
    )
    .await;
    assert_eq!(st_auto_replay, StatusCode::FORBIDDEN, "{err_auto_replay}");
    assert_eq!(err_auto_replay["error"]["code"], "auto_execution_blocked");

    for fourth_patch_body in [
        json!({
            "model": "model-v2",
            "acceptanceCriteria": ["Lock is released before retry"],
            "verifyCommand": "cargo test retry",
            "patchRound": 4
        }),
        json!({
            "model": "model-v2",
            "acceptanceCriteria": ["Lock is released before retry"],
            "verifyCommand": "cargo test retry",
            "samePr": true
        }),
        json!({
            "model": "model-v2",
            "acceptanceCriteria": ["Lock is released before retry"],
            "verifyCommand": "cargo test retry",
            "prId": "pr-837"
        }),
    ] {
        let (st_cap, err_cap) =
            http_req(port, Method::POST, &replay_path, Some(fourth_patch_body)).await;
        assert_eq!(st_cap, StatusCode::CONFLICT, "{err_cap}");
        assert_eq!(err_cap["error"]["code"], "same_pr_round_cap_reached");
    }

    let (st_ok_replay, ok_replay) = http_req(
        port,
        Method::POST,
        &replay_path,
        Some(json!({
            "model": "model-v2",
            "prId": "pr-837-fresh",
            "acceptanceCriteria": ["Lock is released before retry", "Concurrent calls pass 0 flakes"],
            "verifyCommand": "cargo test -p af-desk-server retry_lock"
        })),
    )
    .await;
    assert_eq!(st_ok_replay, StatusCode::OK, "{ok_replay}");
    let spec = &ok_replay["replaySpec"];
    assert_eq!(spec["lifecyclePhase"], "verification");
    assert_eq!(spec["autoExecuted"], false);
    assert_eq!(spec["approvalRequired"], true);
    assert_eq!(spec["autoDeployBlocked"], true);
    assert_eq!(spec["samePrPatchBlocked"], true);
    assert_eq!(spec["requiresFreshApproach"], true);

    let (st_snap, snap) = http_req(port, Method::GET, "/api/snapshot", None).await;
    assert_eq!(st_snap, StatusCode::OK);
    assert_eq!(snap["sessions"].as_array().unwrap().len(), 0);

    let (st_pair_ro, pair_ro) = http_req(
        port,
        Method::POST,
        "/api/network/mobile-pair",
        Some(json!({ "scope": "mobile:readonly", "allowLoopback": true })),
    )
    .await;
    assert_eq!(st_pair_ro, StatusCode::OK, "{pair_ro}");
    let (st_ex_ro, ex_ro) = http_req(
        port,
        Method::POST,
        "/api/auth/pair/exchange",
        Some(json!({ "code": pair_ro["code"], "deviceName": "ReadOnlyPhone" })),
    )
    .await;
    assert_eq!(st_ex_ro, StatusCode::OK, "{ex_ro}");
    let ro_token = ex_ro["sessionToken"].as_str().unwrap().to_string();

    let (st_pair_std, pair_std) = http_req(
        port,
        Method::POST,
        "/api/network/mobile-pair",
        Some(json!({ "scope": "mobile:standard", "allowLoopback": true })),
    )
    .await;
    assert_eq!(st_pair_std, StatusCode::OK, "{pair_std}");
    let (st_ex_std, ex_std) = http_req(
        port,
        Method::POST,
        "/api/auth/pair/exchange",
        Some(json!({ "code": pair_std["code"], "deviceName": "RevokedPhone" })),
    )
    .await;
    assert_eq!(st_ex_std, StatusCode::OK, "{ex_std}");
    let revoked_token = ex_std["sessionToken"].as_str().unwrap().to_string();
    let (st_rev, rev_body) = http_req_with_token(
        port,
        Method::DELETE,
        "/api/mobile/devices/current",
        &revoked_token,
        None,
    )
    .await;
    assert_eq!(st_rev, StatusCode::OK, "{rev_body}");
    assert_eq!(rev_body["revoked"], true);

    let (_, state_before_denied) = http_req(
        port,
        Method::GET,
        &format!("/api/projects/{pid}/self-improvement"),
        None,
    )
    .await;
    let prop_count_before = state_before_denied["proposals"].as_array().unwrap().len();
    let lesson_count_before = state_before_denied["lessons"].as_array().unwrap().len();

    let mutating_calls = [
        (
            Method::POST,
            imp_path.clone(),
            json!({
                "asked": "Unauthorized task",
                "wentWrong": "Should never persist",
                "reasonCategory": "unclear_request"
            }),
        ),
        (
            Method::POST,
            replay_path.clone(),
            json!({
                "model": "model-v3",
                "acceptanceCriteria": ["Must not execute"],
                "verifyCommand": "cargo test"
            }),
        ),
        (
            Method::PATCH,
            format!("/api/projects/{pid}/self-improvement/proposals/{imp_id}"),
            json!({ "status": "dismissed" }),
        ),
        (
            Method::POST,
            format!("/api/projects/{pid}/self-improvement/lessons"),
            json!({ "text": "Unauthorized lesson" }),
        ),
    ];

    for (method, path, payload) in &mutating_calls {
        let (st_ro, _) =
            http_req_with_token(port, method.clone(), path, &ro_token, Some(payload.clone())).await;
        assert_eq!(st_ro, StatusCode::FORBIDDEN, "{method} {path}");
        let (st_rv, _) = http_req_with_token(
            port,
            method.clone(),
            path,
            &revoked_token,
            Some(payload.clone()),
        )
        .await;
        assert_eq!(st_rv, StatusCode::UNAUTHORIZED, "{method} {path}");
    }

    let (_, state_after_denied) = http_req(
        port,
        Method::GET,
        &format!("/api/projects/{pid}/self-improvement"),
        None,
    )
    .await;
    assert_eq!(
        state_after_denied["proposals"].as_array().unwrap().len(),
        prop_count_before
    );
    assert_eq!(
        state_after_denied["lessons"].as_array().unwrap().len(),
        lesson_count_before
    );
    assert_eq!(state_after_denied["proposals"][0]["status"], "proposed");
    assert_eq!(
        state_after_denied["proposals"][0]["payload"]["replayCount"],
        1
    );

    let (st_dismiss, _) = http_req(
        port,
        Method::PATCH,
        &format!("/api/projects/{pid}/self-improvement/proposals/{imp_id}"),
        Some(json!({ "status": "dismissed", "cancelReason": "Closed" })),
    )
    .await;
    assert_eq!(st_dismiss, StatusCode::OK);
    let (st_dis_replay, err_dis_replay) = http_req(
        port,
        Method::POST,
        &replay_path,
        Some(json!({
            "model": "model-v2",
            "acceptanceCriteria": ["Should be rejected"],
            "verifyCommand": "cargo test"
        })),
    )
    .await;
    assert_eq!(st_dis_replay, StatusCode::CONFLICT, "{err_dis_replay}");
    assert_eq!(err_dis_replay["error"]["code"], "proposal_dismissed");

    let (st_race_seed, race_seed) = http_req(
        port,
        Method::POST,
        &imp_path,
        Some(json!({
            "asked": "Resolve concurrent PR retry race",
            "wentWrong": "Second attempt failed verification",
            "reasonCategory": "verification_gap",
            "failedProvider": "codex",
            "failedModel": "model-v1",
            "sourcePrId": "pr-race-837",
            "roundsAttempted": 2
        })),
    )
    .await;
    assert_eq!(st_race_seed, StatusCode::CREATED, "{race_seed}");
    let race_id = race_seed["proposal"]["id"].as_str().unwrap().to_string();
    let race_replay_path = format!("{imp_path}/{race_id}/replay");
    let race_req_1 = json!({
        "model": "model-v2",
        "prId": "pr-race-837",
        "acceptanceCriteria": ["Concurrent attempt 1 passes verify"],
        "verifyCommand": "cargo test race_1"
    });
    let race_req_2 = json!({
        "model": "model-v2",
        "prId": "pr-race-837",
        "acceptanceCriteria": ["Concurrent attempt 2 passes verify"],
        "verifyCommand": "cargo test race_2"
    });
    let ((st_r1, b_r1), (st_r2, b_r2)) = tokio::join!(
        http_req(port, Method::POST, &race_replay_path, Some(race_req_1)),
        http_req(port, Method::POST, &race_replay_path, Some(race_req_2)),
    );
    let statuses = [st_r1, st_r2];
    assert_eq!(
        statuses.iter().filter(|s| **s == StatusCode::OK).count(),
        1,
        "r1={st_r1:?} {b_r1}, r2={st_r2:?} {b_r2}"
    );
    assert_eq!(
        statuses
            .iter()
            .filter(|s| **s == StatusCode::CONFLICT)
            .count(),
        1,
        "r1={st_r1:?} {b_r1}, r2={st_r2:?} {b_r2}"
    );
    let conflict_body = if st_r1 == StatusCode::CONFLICT {
        &b_r1
    } else {
        &b_r2
    };
    assert_eq!(conflict_body["error"]["code"], "same_pr_round_cap_reached");

    let (st_r4, b_r4) = http_req(
        port,
        Method::POST,
        &race_replay_path,
        Some(json!({
            "model": "model-v2",
            "prId": "pr-race-837",
            "acceptanceCriteria": ["Sequential 4th attempt must be blocked"],
            "verifyCommand": "cargo test race_4"
        })),
    )
    .await;
    assert_eq!(st_r4, StatusCode::CONFLICT, "{b_r4}");
    assert_eq!(b_r4["error"]["code"], "same_pr_round_cap_reached");

    let (st_new_pr, b_new_pr) = http_req(
        port,
        Method::POST,
        &race_replay_path,
        Some(json!({
            "model": "model-v2",
            "prId": "pr-new-838",
            "acceptanceCriteria": ["Fresh PR starts independent attempt counter"],
            "verifyCommand": "cargo test fresh_pr"
        })),
    )
    .await;
    assert_eq!(st_new_pr, StatusCode::OK, "{b_new_pr}");
    assert_eq!(b_new_pr["replaySpec"]["prAttemptTotal"], 1);

    let (_, after_race_list) = http_req(port, Method::GET, &imp_path, None).await;
    let race_entry = after_race_list["proposals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == race_id)
        .unwrap();
    assert_eq!(race_entry["payload"]["replayCount"], 2);
    assert_eq!(
        race_entry["payload"]["samePrReplayCounts"]["pr-race-837"],
        1
    );
    assert_eq!(race_entry["payload"]["samePrReplayCounts"]["pr-new-838"], 1);

    let db_arc = handle.state().db.as_ref().unwrap().clone();
    let pid_cb = pid.clone();
    let (ledger_cb, _) = tokio::task::spawn_blocking(move || {
        db_arc.record_impossible_task(
            &pid_cb,
            "review-cap-cb-test",
            Some("review-cap:cb-test"),
            &json!({
                "asked": "Review cap class_b normalization check",
                "wentWrong": "Exceeded MAX_REVIEW_ROUNDS (3)",
                "reasonCategory": "verification_gap",
                "deviceClass": "class_b",
                "provenance": "ledger",
                "modelObserved": "model-v1",
                "authorId": "system:review_cap",
                "roundsAttempted": 3,
            }),
        )
    })
    .await
    .unwrap()
    .unwrap();
    assert_eq!(ledger_cb["deviceClass"], "class_b");
    let cb_review_url =
        format!("/api/projects/{pid}/self-improvement/proposals/review-cap-cb-test/review");
    let (st_cb_mismatch, err_cb_mismatch) = http_req(
        port,
        Method::POST,
        &cb_review_url,
        Some(json!({
            "confirmedDeviceClass": "A",
            "decision": "approve_draft"
        })),
    )
    .await;
    assert_eq!(st_cb_mismatch, StatusCode::BAD_REQUEST, "{err_cb_mismatch}");
    assert_eq!(
        err_cb_mismatch["error"]["code"],
        "device_class_confirmation_mismatch"
    );
    let (st_cb_ok, cb_ok) = http_req(
        port,
        Method::POST,
        &cb_review_url,
        Some(json!({
            "confirmedDeviceClass": "B",
            "decision": "approve_draft"
        })),
    )
    .await;
    assert_eq!(st_cb_ok, StatusCode::OK, "{cb_ok}");
    assert_eq!(cb_ok["proposal"]["approvedBy"], "desktop_owner:local-human");
    assert_eq!(cb_ok["proposal"]["reviewStatus"], "reviewed");

    let (st_pair_std2, pair_std2) = http_req(
        port,
        Method::POST,
        "/api/network/mobile-pair",
        Some(json!({ "scope": "mobile:standard", "allowLoopback": true })),
    )
    .await;
    assert_eq!(st_pair_std2, StatusCode::OK, "{pair_std2}");
    let (st_ex_std2, ex_std2) = http_req(
        port,
        Method::POST,
        "/api/auth/pair/exchange",
        Some(json!({ "code": pair_std2["code"], "deviceName": "ReviewerPhone" })),
    )
    .await;
    assert_eq!(st_ex_std2, StatusCode::OK, "{ex_std2}");
    let std_token = ex_std2["sessionToken"].as_str().unwrap().to_string();

    let db_arc2 = handle.state().db.as_ref().unwrap().clone();
    let pid_owner = pid.clone();
    tokio::task::spawn_blocking(move || {
        db_arc2.record_impossible_task(
            &pid_owner,
            "owner-authored-cb",
            Some("owner-authored:cb"),
            &json!({
                "asked": "Owner authored ledger entry",
                "wentWrong": "Needs second reviewer",
                "reasonCategory": "real_model_limit",
                "deviceClass": "class_b",
                "provenance": "ledger",
                "modelObserved": "model-v1",
                "authorId": "desktop_owner:local-human",
                "roundsAttempted": 3,
            }),
        )
    })
    .await
    .unwrap()
    .unwrap();
    let owner_cb_review =
        format!("/api/projects/{pid}/self-improvement/proposals/owner-authored-cb/review");
    let (st_self_block, err_self_block) = http_req(
        port,
        Method::POST,
        &owner_cb_review,
        Some(json!({
            "confirmedDeviceClass": "B",
            "decision": "approve_draft"
        })),
    )
    .await;
    assert_eq!(st_self_block, StatusCode::FORBIDDEN, "{err_self_block}");
    assert_eq!(err_self_block["error"]["code"], "self_approval_forbidden");
    let (st_other_ok, other_ok) = http_req_with_token(
        port,
        Method::POST,
        &owner_cb_review,
        &std_token,
        Some(json!({
            "confirmedDeviceClass": "class_b",
            "decision": "approve_draft"
        })),
    )
    .await;
    assert_eq!(st_other_ok, StatusCode::OK, "{other_ok}");
    assert_eq!(other_ok["proposal"]["approvedBy"], "mobile:standard");
    assert_eq!(other_ok["proposal"]["reviewedBy"], "mobile:standard");

    assert_eq!(
        fs::read_to_string(repo_dir.join("AGENTS.md")).unwrap(),
        agents_md_orig
    );
    assert_eq!(
        fs::read_to_string(repo_dir.join(".agent-flow/arch-rules.toml")).unwrap(),
        arch_rules_orig
    );

    handle.shutdown().await;
    let _ = fs::remove_dir_all(&data_dir);
    let _ = fs::remove_dir_all(&lock_dir);
    let _ = fs::remove_dir_all(&repo_dir);
}

#[tokio::test]
async fn r3_legacy_unknown_author_conflicting_pr_and_approval_refresh_e2e() {
    let root = unique_temp_dir("r3-e2e");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let home_dir = root.join("home");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).unwrap();
    fs::create_dir_all(&lock_dir).unwrap();
    fs::create_dir_all(&home_dir).unwrap();
    fs::create_dir_all(repo_dir.join(".agent-flow")).unwrap();

    fs::write(
        data_dir.join("settings.json"),
        serde_json::to_string(&json!({
            "providers": { "disabled": ["claude", "codex", "cursor", "gemini"] },
            "selfImprovement": {
                "enabled": true,
                "captureReviewLessons": true,
                "proposalMode": "draft_only"
            }
        }))
        .unwrap(),
    )
    .unwrap();

    let mut retro_v1 = sample_retro_report();
    retro_v1["recommendations"] = json!([
        {
            "code": "r3_budget_trim",
            "severity": "low",
            "category": "skills",
            "targetSurface": "skills",
            "evidence": "Run 1 duplicated skill reads",
            "action": "Keep skill prompt concise"
        }
    ]);
    let retro_path = root.join("retro-r3.json");
    fs::write(&retro_path, serde_json::to_string(&retro_v1).unwrap()).unwrap();
    let fake_af = root.join("fake-af-r3.sh");
    fs::write(
        &fake_af,
        format!(
            "#!/bin/sh\nset -eu\nif [ \"${{1:-}}\" = \"state-root\" ]; then\n  printf '{{\"resolved\":\"{state_root}\",\"source\":\"env\"}}\\n'\n  exit 0\nfi\nif [ \"${{1:-}}\" = \"retro\" ]; then\n  cat \"{retro}\"\n  exit 0\nfi\nexit 2\n",
            state_root = root.join("state-root").display(),
            retro = retro_path.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&fake_af, fs::Permissions::from_mode(0o755)).unwrap();

    let srv = spawn_isolated_server(&root, &data_dir, &lock_dir, &home_dir, Some(&fake_af)).await;
    let port = srv.port;

    let (st_proj, proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "R3 E2E", "path": repo_dir, "projectMode": "coding" })),
    )
    .await;
    assert_eq!(st_proj, StatusCode::CREATED, "{proj}");
    let pid = proj["project"]["id"].as_str().unwrap().to_string();

    let db_path = data_dir.join("agentflow.db");
    let pid_leg = pid.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_path, None).expect("open server sqlite db");
        db.with_write_tx(|tx| {
            tx.execute(
                "INSERT INTO self_improvement_proposals (
                    id, project_id, kind, device_class, status, cue, lesson, evidence_json,
                    remove_when, model_observed, review_status, target_path,
                    suggested_command, source_run_ids_json, payload_json, created_at, updated_at
                 ) VALUES (
                    'legacy-no-author', ?1, 'lx_experience_draft', 'B', 'proposed',
                    'legacy cue', 'legacy lesson', '[\"ev-leg\"]',
                    'legacy rw', 'model-v1', 'pending_human_review', '.agent-flow/lessons/lx-leg/EXPERIENCE.md',
                    NULL, '[]',
                    '{\"provenance\":\"ledger\",\"modelObserved\":\"model-v1\"}',
                    '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z'
                 )",
                [&pid_leg],
            )?;
            tx.execute(
                "INSERT INTO self_improvement_proposals (
                    id, project_id, kind, device_class, status, cue, lesson, evidence_json,
                    remove_when, model_observed, review_status, target_path,
                    suggested_command, source_run_ids_json, payload_json, created_at, updated_at
                 ) VALUES (
                    'spoofed-sys-client', ?1, 'lx_experience_draft', 'B', 'proposed',
                    'client cue', 'client lesson', '[\"ev-cli\"]',
                    'client rw', 'model-v1', 'pending_human_review', '.agent-flow/lessons/lx-cli/EXPERIENCE.md',
                    NULL, '[]',
                    '{\"provenance\":\"client\",\"authorId\":\"system:af_retro\",\"modelObserved\":\"model-v1\"}',
                    '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z'
                 )",
                [&pid_leg],
            )?;
            Ok(())
        })
    })
    .await
    .unwrap()
    .unwrap();

    let (st_no_auth, err_no_auth) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{pid}/self-improvement/proposals/legacy-no-author/review"),
        Some(json!({
            "confirmedDeviceClass": "B",
            "decision": "approve_draft"
        })),
    )
    .await;
    assert_eq!(st_no_auth, StatusCode::FORBIDDEN, "{err_no_auth}");
    assert_eq!(
        err_no_auth["error"]["code"],
        "author_unknown_review_blocked"
    );

    let (st_spoof_sys, err_spoof_sys) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{pid}/self-improvement/proposals/spoofed-sys-client/review"),
        Some(json!({
            "confirmedDeviceClass": "B",
            "decision": "approve_draft"
        })),
    )
    .await;
    assert_eq!(st_spoof_sys, StatusCode::FORBIDDEN, "{err_spoof_sys}");
    assert_eq!(
        err_spoof_sys["error"]["code"],
        "unverified_system_author_blocked"
    );

    let (_, state_after_blocked) = http_req(
        port,
        Method::GET,
        &format!("/api/projects/{pid}/self-improvement"),
        None,
    )
    .await;
    let legacy_row = state_after_blocked["proposals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "legacy-no-author")
        .unwrap();
    assert!(legacy_row["approvedBy"].is_null());
    assert_eq!(legacy_row["reviewStatus"], "pending_human_review");
    assert_eq!(legacy_row["lifecyclePhase"], "hypothesis");

    let refresh_url = format!("/api/projects/{pid}/self-improvement/refresh");
    let (st_ref1, ref1) = http_req(port, Method::POST, &refresh_url, Some(json!({}))).await;
    assert_eq!(st_ref1, StatusCode::OK, "{ref1}");
    let lx_prop = ref1["proposals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| {
            p["kind"] == "lx_experience_draft"
                && p["payload"]["recommendationCode"] == "r3_budget_trim"
        })
        .unwrap();
    let lx_id = lx_prop["id"].as_str().unwrap().to_string();
    assert_eq!(lx_prop["payload"]["authorId"], "system:af_retro");
    assert_eq!(lx_prop["lifecyclePhase"], "hypothesis");

    let (st_rev, rev_ok) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{pid}/self-improvement/proposals/{lx_id}/review"),
        Some(json!({
            "confirmedDeviceClass": "B",
            "decision": "approve_draft"
        })),
    )
    .await;
    assert_eq!(st_rev, StatusCode::OK, "{rev_ok}");
    assert_eq!(
        rev_ok["proposal"]["approvedBy"],
        "desktop_owner:local-human"
    );
    assert_eq!(rev_ok["proposal"]["reviewStatus"], "reviewed");
    assert_eq!(rev_ok["proposal"]["lifecyclePhase"], "verification");
    assert_eq!(
        rev_ok["proposal"]["payload"]["lifecyclePhase"],
        "verification"
    );

    let mut retro_v2_same = retro_v1.clone();
    retro_v2_same["recommendations"][0]["evidence"] =
        json!("Run 2 confirmed same skill read duplication");
    fs::write(&retro_path, serde_json::to_string(&retro_v2_same).unwrap()).unwrap();
    let (st_ref2, ref2) = http_req(port, Method::POST, &refresh_url, Some(json!({}))).await;
    assert_eq!(st_ref2, StatusCode::OK, "{ref2}");
    assert_eq!(
        ref2["projection"]["proposals"][0]["lifecyclePhase"],
        "verification"
    );
    assert_eq!(
        ref2["projection"]["proposals"][0]["reviewStatus"],
        "reviewed"
    );
    let lx_after_same = ref2["proposals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == lx_id)
        .unwrap();
    assert_eq!(lx_after_same["approvedBy"], "desktop_owner:local-human");
    assert_eq!(lx_after_same["reviewStatus"], "reviewed");
    assert_eq!(lx_after_same["lifecyclePhase"], "verification");
    assert_eq!(lx_after_same["payload"]["lifecyclePhase"], "verification");

    let mut retro_v3_diff_kind = retro_v1.clone();
    retro_v3_diff_kind["recommendations"] = json!([
        {
            "code": "r3_budget_trim",
            "severity": "medium",
            "category": "skills",
            "targetSurface": "verify",
            "evidence": "Gate verifier signal with same code",
            "action": "Prefer deterministic gate check"
        }
    ]);
    fs::write(
        &retro_path,
        serde_json::to_string(&retro_v3_diff_kind).unwrap(),
    )
    .unwrap();
    let (st_ref3, ref3) = http_req(port, Method::POST, &refresh_url, Some(json!({}))).await;
    assert_eq!(st_ref3, StatusCode::OK, "{ref3}");
    let gate_prop = ref3["proposals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| {
            p["kind"] == "gate_first_note" && p["payload"]["recommendationCode"] == "r3_budget_trim"
        })
        .unwrap();
    assert_ne!(gate_prop["id"], lx_id);
    assert!(gate_prop["approvedBy"].is_null());
    assert_eq!(gate_prop["reviewStatus"], "pending_human_review");
    assert_eq!(gate_prop["lifecyclePhase"], "hypothesis");
    let lx_still_approved = ref3["proposals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == lx_id)
        .unwrap();
    assert_eq!(lx_still_approved["approvedBy"], "desktop_owner:local-human");
    assert_eq!(lx_still_approved["lifecyclePhase"], "verification");

    let mut retro_v4_changed_lesson = retro_v1;
    retro_v4_changed_lesson["recommendations"][0]["action"] =
        json!("Completely changed guidance requiring fresh human approval");
    retro_v4_changed_lesson["recommendations"][0]["evidence"] =
        json!("Run 3 showed different failure mode");
    fs::write(
        &retro_path,
        serde_json::to_string(&retro_v4_changed_lesson).unwrap(),
    )
    .unwrap();
    let (st_ref4, ref4) = http_req(port, Method::POST, &refresh_url, Some(json!({}))).await;
    assert_eq!(st_ref4, StatusCode::OK, "{ref4}");
    assert_eq!(
        ref4["projection"]["proposals"][0]["lifecyclePhase"],
        "hypothesis"
    );
    let lx_after_change = ref4["proposals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == lx_id)
        .unwrap();
    assert!(lx_after_change["approvedBy"].is_null());
    assert_eq!(lx_after_change["reviewStatus"], "pending_human_review");
    assert_eq!(lx_after_change["lifecyclePhase"], "hypothesis");
    assert_eq!(lx_after_change["payload"]["lifecyclePhase"], "hypothesis");

    let (st_imp, imp_created) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{pid}/self-improvement/impossible"),
        Some(json!({
            "asked": "Verify PR conflict and unified counter",
            "wentWrong": "Two rounds already failed on pr-P",
            "reasonCategory": "verification_gap",
            "failedModel": "model-v1",
            "sourcePrId": "pr-P",
            "roundsAttempted": 2
        })),
    )
    .await;
    assert_eq!(st_imp, StatusCode::CREATED, "{imp_created}");
    let imp_id = imp_created["proposal"]["id"].as_str().unwrap().to_string();
    let replay_url = format!("/api/projects/{pid}/self-improvement/impossible/{imp_id}/replay");

    let (st_conf, err_conf) = http_req(
        port,
        Method::POST,
        &replay_url,
        Some(json!({
            "model": "model-v2",
            "samePr": true,
            "prId": "pr-Q",
            "acceptanceCriteria": ["Must reject conflicting samePr and pr-Q"],
            "verifyCommand": "cargo test r3"
        })),
    )
    .await;
    assert_eq!(st_conf, StatusCode::BAD_REQUEST, "{err_conf}");
    assert_eq!(err_conf["error"]["code"], "conflicting_pr_reference");

    let ((st_c1, body_c1), (st_c2, body_c2)) = tokio::join!(
        http_req(
            port,
            Method::POST,
            &replay_url,
            Some(json!({
                "model": "model-v2",
                "prId": "pr-P",
                "acceptanceCriteria": ["Concurrent attempt with pr-P"],
                "verifyCommand": "cargo test r3"
            })),
        ),
        http_req(
            port,
            Method::POST,
            &replay_url,
            Some(json!({
                "model": "model-v2",
                "samePr": true,
                "acceptanceCriteria": ["Concurrent attempt with samePr flag"],
                "verifyCommand": "cargo test r3"
            })),
        ),
    );
    let statuses = [st_c1, st_c2];
    assert_eq!(
        statuses.iter().filter(|s| **s == StatusCode::OK).count(),
        1,
        "{body_c1} / {body_c2}"
    );
    assert_eq!(
        statuses
            .iter()
            .filter(|s| **s == StatusCode::CONFLICT)
            .count(),
        1,
        "{body_c1} / {body_c2}"
    );
    let conflict_body = if st_c1 == StatusCode::CONFLICT {
        &body_c1
    } else {
        &body_c2
    };
    assert_eq!(conflict_body["error"]["code"], "same_pr_round_cap_reached");

    let (st_new_pr, ok_new_pr) = http_req(
        port,
        Method::POST,
        &replay_url,
        Some(json!({
            "model": "model-v2",
            "samePr": false,
            "prId": "pr-Q",
            "acceptanceCriteria": ["Fresh PR pr-Q succeeds independently"],
            "verifyCommand": "cargo test r3"
        })),
    )
    .await;
    assert_eq!(st_new_pr, StatusCode::OK, "{ok_new_pr}");
    assert_eq!(ok_new_pr["replaySpec"]["prAttemptTotal"], 1);

    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn rd837_legacy_author_promotion_rollback_lower_bound_and_projection_parity_e2e() {
    let root = unique_temp_dir("rd837-e2e");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let home_dir = root.join("home");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).unwrap();
    fs::create_dir_all(&lock_dir).unwrap();
    fs::create_dir_all(&home_dir).unwrap();
    fs::create_dir_all(repo_dir.join(".agent-flow")).unwrap();

    fs::write(
        data_dir.join("settings.json"),
        serde_json::to_string(&json!({
            "providers": { "disabled": ["claude", "codex", "cursor", "gemini"] },
            "selfImprovement": {
                "enabled": true,
                "captureReviewLessons": true,
                "proposalMode": "draft_only"
            }
        }))
        .unwrap(),
    )
    .unwrap();

    let mut retro_v1 = sample_retro_report();
    retro_v1["recommendations"] = json!([
        {
            "code": "rd837_main_compat",
            "severity": "low",
            "category": "skills",
            "targetSurface": "skills",
            "evidence": "Ledger run 2 observed duplicate skill prompt",
            "action": "Keep skill prompt concise"
        }
    ]);
    let retro_path = root.join("retro-rd837.json");
    fs::write(&retro_path, serde_json::to_string(&retro_v1).unwrap()).unwrap();
    let fake_af = root.join("fake-af-rd837.sh");
    fs::write(
        &fake_af,
        format!(
            "#!/bin/sh\nset -eu\nif [ \"${{1:-}}\" = \"state-root\" ]; then\n  printf '{{\"resolved\":\"{state_root}\",\"source\":\"env\"}}\\n'\n  exit 0\nfi\nif [ \"${{1:-}}\" = \"retro\" ]; then\n  cat \"{retro}\"\n  exit 0\nfi\nexit 2\n",
            state_root = root.join("state-root").display(),
            retro = retro_path.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&fake_af, fs::Permissions::from_mode(0o755)).unwrap();

    let srv = spawn_isolated_server(&root, &data_dir, &lock_dir, &home_dir, Some(&fake_af)).await;
    let port = srv.port;

    let (st_proj, proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "RD837 E2E", "path": repo_dir, "projectMode": "coding" })),
    )
    .await;
    assert_eq!(st_proj, StatusCode::CREATED, "{proj}");
    let pid = proj["project"]["id"].as_str().unwrap().to_string();

    let refresh_url = format!("/api/projects/{pid}/self-improvement/refresh");
    let (st_probe, probe_resp) = http_req(
        port,
        Method::POST,
        "/api/af/retro/proposals",
        Some(json!({
            "projectId": pid,
            "report": retro_v1,
        })),
    )
    .await;
    assert_eq!(st_probe, StatusCode::OK, "{probe_resp}");
    let expected_prop = &probe_resp["proposals"][0];
    let expected_target_path = expected_prop["targetLessonPath"]
        .as_str()
        .unwrap()
        .to_string();
    let expected_lesson_id = expected_prop["lessonId"].as_str().unwrap().to_string();
    let expected_cue = expected_prop["cue"].as_str().unwrap().to_string();
    let expected_lesson = expected_prop["lesson"].as_str().unwrap().to_string();
    let expected_remove_when = expected_prop["removeWhen"].as_str().unwrap().to_string();

    let db_path = data_dir.join("agentflow.db");
    let pid_seed = pid.clone();
    let ten_days_ago_dt = chrono::Utc::now() - chrono::Duration::days(10);
    let ten_days_ago = ten_days_ago_dt.to_rfc3339();
    let ten_days_ago_plus_us = (ten_days_ago_dt + chrono::Duration::microseconds(50)).to_rfc3339();
    let two_days_ago = (chrono::Utc::now() - chrono::Duration::days(2)).to_rfc3339();
    let main_rb_text = "[rollback] Restored checkpoint 4 for RD837 main row";
    let seeded_target_path = expected_target_path.clone();
    let seeded_lesson_id = expected_lesson_id.clone();
    let seeded_cue = expected_cue.clone();
    let seeded_lesson = expected_lesson.clone();
    let seeded_remove_when = expected_remove_when.clone();
    let seeded_ten_days = ten_days_ago.clone();
    let seeded_ten_plus_us = ten_days_ago_plus_us.clone();
    let seeded_two_days = two_days_ago.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_path, None).expect("open server sqlite db");
        let seeded_rb = db
            .upsert_self_improvement_lesson(&pid_seed, main_rb_text, Some("sess-main-rd837:4"))
            .expect("seed rollback lesson");
        let seeded_rb_id = seeded_rb["id"].as_str().unwrap().to_string();
        db.with_write_tx(|tx| {
            let legacy_payload = json!({
                "category": "skills",
                "recommendationCode": "rd837_main_compat",
                "targetSurface": "skills",
                "lessonId": seeded_lesson_id,
                "provenance": "ledger",
                "modelObserved": "model-v1",
                "approvedBy": "stale-owner",
                "reviewedBy": "stale-owner",
            })
            .to_string();
            tx.execute(
                "INSERT INTO self_improvement_proposals (
                    id, project_id, kind, device_class, status, cue, lesson, evidence_json,
                    remove_when, model_observed, review_status, target_path,
                    suggested_command, source_run_ids_json, payload_json, created_at, updated_at
                 ) VALUES (
                    'main-authorless-prop', ?1, 'lx_experience_draft', 'B', 'proposed',
                    ?2, ?3, '[\"ev-leg-1\", \"ev-leg-1\"]',
                    ?4, 'model-v1', 'reviewed', ?5,
                    NULL, '[\"run-1\", \"run-1\"]', ?6,
                    '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z'
                 )",
                [
                    pid_seed.as_str(),
                    seeded_cue.as_str(),
                    seeded_lesson.as_str(),
                    seeded_remove_when.as_str(),
                    seeded_target_path.as_str(),
                    legacy_payload.as_str(),
                ],
            )?;
            let main_rb_json = json!({
                "text": main_rb_text,
                "sourceRef": "sess-main-rd837:4",
                "createdAt": seeded_ten_days,
            })
            .to_string();
            tx.execute(
                "UPDATE self_improvement_lessons
                 SET lesson = ?2, last_seen_at = ?3
                 WHERE id = ?1",
                [
                    seeded_rb_id.as_str(),
                    main_rb_json.as_str(),
                    seeded_two_days.as_str(),
                ],
            )?;
            tx.execute(
                "UPDATE events
                 SET ts = ?2
                 WHERE type = 'self_improvement.lesson.created'
                   AND json_extract(payload, '$.lessonId') = ?1",
                [seeded_rb_id.as_str(), seeded_ten_plus_us.as_str()],
            )?;
            Ok(())
        })
    })
    .await
    .unwrap()
    .unwrap();

    let review_legacy_url =
        format!("/api/projects/{pid}/self-improvement/proposals/main-authorless-prop/review");
    let (st_pre_block, err_pre_block) = http_req(
        port,
        Method::POST,
        &review_legacy_url,
        Some(json!({
            "confirmedDeviceClass": "B",
            "decision": "approve_draft"
        })),
    )
    .await;
    assert_eq!(st_pre_block, StatusCode::FORBIDDEN, "{err_pre_block}");
    assert_eq!(
        err_pre_block["error"]["code"],
        "author_unknown_review_blocked"
    );

    let (st_cli_ref, cli_ref) = http_req(
        port,
        Method::POST,
        &refresh_url,
        Some(json!({ "retro": retro_v1 })),
    )
    .await;
    assert_eq!(st_cli_ref, StatusCode::OK, "{cli_ref}");
    let cli_prop = cli_ref["proposals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "main-authorless-prop")
        .unwrap();
    assert!(cli_prop["payload"].get("authorId").is_none());
    assert!(cli_prop["approvedBy"].is_null());

    let (st_still_block, err_still_block) = http_req(
        port,
        Method::POST,
        &review_legacy_url,
        Some(json!({
            "confirmedDeviceClass": "B",
            "decision": "approve_draft"
        })),
    )
    .await;
    assert_eq!(st_still_block, StatusCode::FORBIDDEN, "{err_still_block}");
    assert_eq!(
        err_still_block["error"]["code"],
        "author_unknown_review_blocked"
    );

    let (st_led_ref, led_ref) = http_req(port, Method::POST, &refresh_url, Some(json!({}))).await;
    assert_eq!(st_led_ref, StatusCode::OK, "{led_ref}");
    let led_proj = &led_ref["projection"]["proposals"][0];
    let led_persisted = led_ref["proposals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "main-authorless-prop")
        .unwrap();
    assert_eq!(led_proj["proposalId"], "main-authorless-prop");
    assert_eq!(led_proj["reviewStatus"], "pending_human_review");
    assert_eq!(led_proj["lifecyclePhase"], "hypothesis");
    assert_eq!(led_proj["recurrenceCount"], 2);
    assert_eq!(led_persisted["payload"]["authorId"], "system:af_retro");
    assert!(led_persisted["approvedBy"].is_null());
    assert_eq!(led_persisted["reviewStatus"], "pending_human_review");
    assert_eq!(led_persisted["lifecyclePhase"], "hypothesis");
    assert_eq!(led_persisted["payload"]["recurrenceCount"], 2);

    let (st_rev_ok, rev_ok) = http_req(
        port,
        Method::POST,
        &review_legacy_url,
        Some(json!({
            "confirmedDeviceClass": "B",
            "decision": "approve_draft"
        })),
    )
    .await;
    assert_eq!(st_rev_ok, StatusCode::OK, "{rev_ok}");
    assert_eq!(rev_ok["proposal"]["reviewStatus"], "reviewed");
    assert_eq!(
        rev_ok["proposal"]["approvedBy"],
        "desktop_owner:local-human"
    );
    assert_eq!(rev_ok["proposal"]["lifecyclePhase"], "verification");

    let mut retro_surface_change = retro_v1.clone();
    retro_surface_change["recommendations"][0]["targetSurface"] = json!("prompt_aid");
    retro_surface_change["recommendations"][0]["evidence"] =
        json!("Ledger run 3 shifted surface to prompt_aid");
    fs::write(
        &retro_path,
        serde_json::to_string(&retro_surface_change).unwrap(),
    )
    .unwrap();
    let (st_surf, surf_resp) = http_req(port, Method::POST, &refresh_url, Some(json!({}))).await;
    assert_eq!(st_surf, StatusCode::OK, "{surf_resp}");
    assert_eq!(
        surf_resp["projection"]["proposals"][0]["reviewStatus"],
        "pending_human_review"
    );
    assert_eq!(
        surf_resp["projection"]["proposals"][0]["lifecyclePhase"],
        "hypothesis"
    );
    let surf_persisted = surf_resp["proposals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == "main-authorless-prop")
        .unwrap();
    assert_eq!(surf_persisted["reviewStatus"], "pending_human_review");
    assert_eq!(surf_persisted["lifecyclePhase"], "hypothesis");
    assert!(surf_persisted["approvedBy"].is_null());

    let (st_get_rb1, state_rb1) = http_req(
        port,
        Method::GET,
        &format!("/api/projects/{pid}/self-improvement"),
        None,
    )
    .await;
    assert_eq!(st_get_rb1, StatusCode::OK, "{state_rb1}");
    let rf1 = &state_rb1["slopMeter"]["rollbackFrequency"];
    assert_eq!(rf1["totalRollbackEvents"], 2);
    assert_eq!(rf1["totalRollbackEventsLowerBound"], true);
    assert_eq!(rf1["recent7dExact"], false);
    assert_eq!(rf1["exact"], false);
    assert!(rf1["recent7dRollbackEvents"].is_null());
    assert_eq!(rf1["recent7dKnownRollbackEvents"], 1);

    let (st_post_rb, post_rb) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{pid}/self-improvement/lessons"),
        Some(json!({
            "text": main_rb_text,
            "sourceRef": "sess-main-rd837:5"
        })),
    )
    .await;
    assert_eq!(st_post_rb, StatusCode::OK, "{post_rb}");
    assert_eq!(post_rb["lesson"]["deduplicated"], true);
    assert_eq!(post_rb["lesson"]["occurrenceCount"], 3);
    assert_eq!(post_rb["lesson"]["occurrenceCountLowerBound"], true);

    let (st_get_rb2, state_rb2) = http_req(
        port,
        Method::GET,
        &format!("/api/projects/{pid}/self-improvement"),
        None,
    )
    .await;
    assert_eq!(st_get_rb2, StatusCode::OK, "{state_rb2}");
    let rf2 = &state_rb2["slopMeter"]["rollbackFrequency"];
    assert_eq!(rf2["totalRollbackEvents"], 3);
    assert_eq!(rf2["totalRollbackEventsLowerBound"], true);
    assert_eq!(rf2["recent7dExact"], false);
    assert_eq!(rf2["exact"], false);
    assert!(rf2["recent7dRollbackEvents"].is_null());
    assert_eq!(rf2["recent7dKnownRollbackEvents"], 2);

    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn r2_patch_invalidates_approval_non_approval_clears_approver_and_replay_cap_e2e() {
    let root = unique_temp_dir("rd837-r2-e2e");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let home_dir = root.join("home");
    let repo_dir = root.join("repo");
    fs::create_dir_all(&data_dir).unwrap();
    fs::create_dir_all(&lock_dir).unwrap();
    fs::create_dir_all(&home_dir).unwrap();
    fs::create_dir_all(repo_dir.join(".agent-flow")).unwrap();

    fs::write(
        data_dir.join("settings.json"),
        serde_json::to_string(&json!({
            "providers": { "disabled": ["claude", "codex", "cursor", "gemini"] },
            "selfImprovement": {
                "enabled": true,
                "captureReviewLessons": true,
                "proposalMode": "draft_only"
            }
        }))
        .unwrap(),
    )
    .unwrap();

    let mut retro = sample_retro_report();
    retro["recommendations"] = json!([
        {
            "code": "r2_budget_trim",
            "severity": "low",
            "category": "skills",
            "targetSurface": "skills",
            "evidence": "Run 1 duplicated skill reads",
            "action": "Keep skill instructions brief"
        }
    ]);
    let retro_path = root.join("retro-r2.json");
    fs::write(&retro_path, serde_json::to_string(&retro).unwrap()).unwrap();
    let fake_af = root.join("fake-af-r2.sh");
    fs::write(
        &fake_af,
        format!(
            "#!/bin/sh\nset -eu\nif [ \"${{1:-}}\" = \"state-root\" ]; then\n  printf '{{\"resolved\":\"{state_root}\",\"source\":\"env\"}}\\n'\n  exit 0\nfi\nif [ \"${{1:-}}\" = \"retro\" ]; then\n  cat \"{retro}\"\n  exit 0\nfi\nexit 2\n",
            state_root = root.join("state-root").display(),
            retro = retro_path.display()
        ),
    )
    .unwrap();
    fs::set_permissions(&fake_af, fs::Permissions::from_mode(0o755)).unwrap();

    let srv = spawn_isolated_server(&root, &data_dir, &lock_dir, &home_dir, Some(&fake_af)).await;
    let port = srv.port;

    let (st_proj, proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({ "name": "RD837 R2 E2E", "path": repo_dir, "projectMode": "coding" })),
    )
    .await;
    assert_eq!(st_proj, StatusCode::CREATED, "{proj}");
    let pid = proj["project"]["id"].as_str().unwrap().to_string();

    let refresh_url = format!("/api/projects/{pid}/self-improvement/refresh");
    let (st_ref, ref_body) = http_req(port, Method::POST, &refresh_url, Some(json!({}))).await;
    assert_eq!(st_ref, StatusCode::OK, "{ref_body}");
    let prop_id = ref_body["proposals"][0]["id"].as_str().unwrap().to_string();
    let patch_url = format!("/api/projects/{pid}/self-improvement/proposals/{prop_id}");
    let review_url = format!("{patch_url}/review");

    let approve_body = json!({
        "confirmedDeviceClass": "B",
        "decision": "approve_draft"
    });
    let (st_app1, app1) =
        http_req(port, Method::POST, &review_url, Some(approve_body.clone())).await;
    assert_eq!(st_app1, StatusCode::OK, "{app1}");
    assert_eq!(app1["proposal"]["approvedBy"], "desktop_owner:local-human");
    assert_eq!(app1["proposal"]["lifecyclePhase"], "verification");

    let (st_patch_lesson, patched_lesson) = http_req(
        port,
        Method::PATCH,
        &patch_url,
        Some(json!({ "lesson": "Edited guidance must drop prior approval" })),
    )
    .await;
    assert_eq!(st_patch_lesson, StatusCode::OK, "{patched_lesson}");
    assert!(patched_lesson["proposal"]["approvedBy"].is_null());
    assert_eq!(
        patched_lesson["proposal"]["reviewStatus"],
        "pending_human_review"
    );
    assert_eq!(patched_lesson["proposal"]["lifecyclePhase"], "hypothesis");

    let (st_app2, _) = http_req(port, Method::POST, &review_url, Some(approve_body.clone())).await;
    assert_eq!(st_app2, StatusCode::OK);
    let (st_patch_rw, patched_rw) = http_req(
        port,
        Method::PATCH,
        &patch_url,
        Some(json!({ "removeWhen": "Retire after 12 clean runs" })),
    )
    .await;
    assert_eq!(st_patch_rw, StatusCode::OK, "{patched_rw}");
    assert!(patched_rw["proposal"]["approvedBy"].is_null());
    assert_eq!(
        patched_rw["proposal"]["reviewStatus"],
        "pending_human_review"
    );
    assert_eq!(patched_rw["proposal"]["lifecyclePhase"], "hypothesis");

    let (st_app3, _) = http_req(port, Method::POST, &review_url, Some(approve_body.clone())).await;
    assert_eq!(st_app3, StatusCode::OK);
    let (st_dis, dis_body) = http_req(
        port,
        Method::PATCH,
        &patch_url,
        Some(json!({ "status": "dismissed", "cancelReason": "Temporary hold" })),
    )
    .await;
    assert_eq!(st_dis, StatusCode::OK, "{dis_body}");
    assert!(dis_body["proposal"]["approvedBy"].is_null());
    assert_eq!(dis_body["proposal"]["lifecyclePhase"], "hypothesis");

    let (st_reopen, reopen_body) = http_req(
        port,
        Method::PATCH,
        &patch_url,
        Some(json!({ "status": "proposed" })),
    )
    .await;
    assert_eq!(st_reopen, StatusCode::OK, "{reopen_body}");
    assert!(reopen_body["proposal"]["approvedBy"].is_null());
    assert_eq!(
        reopen_body["proposal"]["reviewStatus"],
        "pending_human_review"
    );
    assert_eq!(reopen_body["proposal"]["lifecyclePhase"], "hypothesis");

    let (st_app4, _) = http_req(port, Method::POST, &review_url, Some(approve_body.clone())).await;
    assert_eq!(st_app4, StatusCode::OK);
    let (st_more, more_body) = http_req(
        port,
        Method::POST,
        &review_url,
        Some(json!({
            "confirmedDeviceClass": "B",
            "decision": "request_more_evidence"
        })),
    )
    .await;
    assert_eq!(st_more, StatusCode::OK, "{more_body}");
    assert!(more_body["proposal"]["approvedBy"].is_null());
    assert!(more_body["proposal"]["payload"].get("approvedBy").is_none());
    assert!(more_body["proposal"]["payload"].get("approvedAt").is_none());
    assert_eq!(more_body["proposal"]["lifecyclePhase"], "hypothesis");
    assert_eq!(
        more_body["proposal"]["payload"]["lifecyclePhase"],
        "hypothesis"
    );

    let (st_ref_after_more, ref_after_more) =
        http_req(port, Method::POST, &refresh_url, Some(json!({}))).await;
    assert_eq!(st_ref_after_more, StatusCode::OK, "{ref_after_more}");
    assert_eq!(
        ref_after_more["projection"]["proposals"][0]["lifecyclePhase"],
        "hypothesis"
    );
    let persisted_after_more = ref_after_more["proposals"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p["id"] == prop_id)
        .unwrap();
    assert!(persisted_after_more["approvedBy"].is_null());
    assert_eq!(persisted_after_more["lifecyclePhase"], "hypothesis");

    let (st_app5, _) = http_req(port, Method::POST, &review_url, Some(approve_body)).await;
    assert_eq!(st_app5, StatusCode::OK);
    let (st_rej, rej_body) = http_req(
        port,
        Method::POST,
        &review_url,
        Some(json!({
            "confirmedDeviceClass": "B",
            "decision": "reject",
            "reason": "False alarm"
        })),
    )
    .await;
    assert_eq!(st_rej, StatusCode::OK, "{rej_body}");
    assert_eq!(rej_body["proposal"]["status"], "dismissed");
    assert!(rej_body["proposal"]["approvedBy"].is_null());
    assert!(rej_body["proposal"]["payload"].get("approvedBy").is_none());
    assert_eq!(rej_body["proposal"]["lifecyclePhase"], "hypothesis");

    let imp_url = format!("/api/projects/{pid}/self-improvement/impossible");
    let (st_imp, imp_body) = http_req(
        port,
        Method::POST,
        &imp_url,
        Some(json!({
            "asked": "Verify prAttemptTotal cap signal",
            "wentWrong": "Failed round 2",
            "reasonCategory": "verification_gap",
            "failedModel": "model-v1",
            "sourcePrId": "pr-cap-r2",
            "roundsAttempted": 2
        })),
    )
    .await;
    assert_eq!(st_imp, StatusCode::CREATED, "{imp_body}");
    let imp_id = imp_body["proposal"]["id"].as_str().unwrap().to_string();
    let (st_rep, rep_body) = http_req(
        port,
        Method::POST,
        &format!("{imp_url}/{imp_id}/replay"),
        Some(json!({
            "model": "model-v2",
            "prId": "pr-cap-r2",
            "acceptanceCriteria": ["Round 3 hits cap"],
            "verifyCommand": "cargo test r2_cap"
        })),
    )
    .await;
    assert_eq!(st_rep, StatusCode::OK, "{rep_body}");
    assert_eq!(rep_body["replaySpec"]["prAttemptTotal"], 3);
    assert_eq!(rep_body["replaySpec"]["samePrPatchBlocked"], true);
    assert_eq!(rep_body["replaySpec"]["requiresFreshApproach"], true);

    drop(srv);
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn skill_evaluation_owner_plan_is_revocable_and_versioned() {
    let root = unique_temp_dir("evaluation");
    let project = root.join("project");
    fs::create_dir(&project).unwrap();
    let handle = spawn_server(test_config(&root.join("data"), &root.join("locks")), None)
        .await
        .unwrap();
    let port = handle.port();
    let (_, created) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({"name":"Evaluation","path":project})),
    )
    .await;
    let pid = created["project"]["id"].as_str().unwrap();
    let url = format!("/api/projects/{pid}/skill-evaluation");
    let (status, state) = http_req(port, Method::GET, &url, None).await;
    assert_eq!(status, StatusCode::OK, "{state}");
    assert_eq!(state["config"]["enabled"], false);
    let mut config = state["config"].clone();
    config["enabled"] = json!(true);
    let save = json!({"revision":0,"action":"save","config":config});
    assert!(
        !http_req_with_token(port, Method::POST, &url, "invalid", Some(save.clone()))
            .await
            .0
            .is_success()
    );
    let (status, saved) = http_req(port, Method::POST, &url, Some(save.clone())).await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    assert_eq!(
        http_req(port, Method::POST, &url, Some(save)).await.0,
        StatusCode::CONFLICT
    );
    let (_, approved) = http_req(
        port,
        Method::POST,
        &url,
        Some(json!({"action":"approve","revision":1})),
    )
    .await;
    assert_eq!(approved["plan"]["projectId"], pid, "{approved}");
    assert_eq!(approved["used"], 0);
    let (_, restored) = http_req(
        port,
        Method::POST,
        &url,
        Some(json!({"action":"restore","revision":2})),
    )
    .await;
    assert_eq!(restored["config"], state["config"]);
    assert!(restored["plan"].is_null());
    let (status, _) = http_req(
        port,
        Method::POST,
        &url,
        Some(json!({"action":"evaluate","revision":3})),
    )
    .await;
    assert_eq!(status, StatusCode::CONFLICT);
    handle.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn skill_evaluation_write_routes_permanently_retire_cli_plan() {
    let root = unique_temp_dir("skill-eval-write-routes");
    let project = root.join("project");
    let codeden_dir = project.join(".codeden");
    fs::create_dir_all(&codeden_dir).unwrap();
    fs::write(
        codeden_dir.join("project.json"),
        json!({ "checks": ["echo ok"] }).to_string(),
    )
    .unwrap();
    let handle = spawn_server(test_config(&root.join("data"), &root.join("locks")), None)
        .await
        .unwrap();
    handle.set_test_completion_checks_enabled(true);
    let port = handle.port();
    let (status, created) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({"name":"WriteRoutes","path":project,"agentCiEnv":true})),
    )
    .await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    let pid = created["project"]["id"].as_str().unwrap();
    let eval_url = format!("/api/projects/{pid}/skill-evaluation");
    let project_url = format!("/api/projects/{pid}");
    let checks_url = format!("/api/projects/{pid}/completion-checks");

    let (_, initial) = http_req(port, Method::GET, &eval_url, None).await;
    let mut config = initial["config"].clone();
    config["enabled"] = json!(true);
    let (status, saved) = http_req(
        port,
        Method::POST,
        &eval_url,
        Some(json!({"revision":0,"action":"save","config":config})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");
    let rev = saved["revision"].as_u64().unwrap();

    let (status, plan1) = http_req(
        port,
        Method::POST,
        &eval_url,
        Some(json!({"revision":rev,"action":"approveprofile"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{plan1}");
    let plan1_id = plan1["planId"].as_str().unwrap().to_owned();
    let plan1_rev = plan1["revision"].as_u64().unwrap();

    let (status, _) = http_req(
        port,
        Method::PATCH,
        &project_url,
        Some(json!({"name":"WriteRoutesRenamed"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, after_rename) = http_req(port, Method::GET, &eval_url, None).await;
    assert_eq!(after_rename["planId"], plan1_id);
    assert_eq!(after_rename["revision"], plan1_rev);

    let (status, _) = http_req(
        port,
        Method::PATCH,
        &project_url,
        Some(json!({"agentCiEnv":false})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = http_req(
        port,
        Method::PATCH,
        &project_url,
        Some(json!({"agentCiEnv":true})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, after_ci_revert) = http_req(port, Method::GET, &eval_url, None).await;
    assert!(after_ci_revert["plan"].is_null());
    assert!(after_ci_revert["planId"].is_null());
    assert!(after_ci_revert["revision"].as_u64().unwrap() > plan1_rev);

    let (status, checks_meta) = http_req(port, Method::GET, &checks_url, None).await;
    assert_eq!(status, StatusCode::OK, "{checks_meta}");
    let checks_hash = checks_meta["current"]["hash"].as_str().unwrap().to_owned();
    let (status, _) = http_req(
        port,
        Method::PUT,
        &checks_url,
        Some(json!({"enabled":true,"approvedHash":checks_hash})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);

    let (_, before_plan2) = http_req(port, Method::GET, &eval_url, None).await;
    let rev2 = before_plan2["revision"].as_u64().unwrap();
    let (status, plan2) = http_req(
        port,
        Method::POST,
        &eval_url,
        Some(json!({"revision":rev2,"action":"approveprofile"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{plan2}");
    let plan2_rev = plan2["revision"].as_u64().unwrap();
    assert!(!plan2["planId"].is_null());

    let (status, _) = http_req(port, Method::DELETE, &checks_url, None).await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = http_req(
        port,
        Method::PUT,
        &checks_url,
        Some(json!({"enabled":true,"approvedHash":checks_hash})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, after_cc_reapprove) = http_req(port, Method::GET, &eval_url, None).await;
    assert!(after_cc_reapprove["plan"].is_null());
    assert!(after_cc_reapprove["planId"].is_null());
    assert!(after_cc_reapprove["revision"].as_u64().unwrap() > plan2_rev);

    let rev3 = after_cc_reapprove["revision"].as_u64().unwrap();
    let (status, plan3) = http_req(
        port,
        Method::POST,
        &eval_url,
        Some(json!({"revision":rev3,"action":"approveprofile"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{plan3}");
    let plan3_id = plan3["planId"].as_str().unwrap().to_owned();
    let plan3_rev = plan3["revision"].as_u64().unwrap();

    let vision_url = format!("/api/projects/{pid}/vision");
    let (status, _) = http_req(
        port,
        Method::PUT,
        &vision_url,
        Some(json!({"vision":"# Goals\n- Keep plan"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, after_vision) = http_req(port, Method::GET, &eval_url, None).await;
    assert_eq!(after_vision["planId"], plan3_id);
    assert_eq!(after_vision["revision"], plan3_rev);

    let autonomy_url = format!("/api/projects/{pid}/autonomy");
    let (status, _) = http_req(
        port,
        Method::PUT,
        &autonomy_url,
        Some(json!({"mode":"assisted"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (status, _) = http_req(
        port,
        Method::PUT,
        &autonomy_url,
        Some(json!({"mode":"manual"})),
    )
    .await;
    assert_eq!(status, StatusCode::OK);
    let (_, after_autonomy_revert) = http_req(port, Method::GET, &eval_url, None).await;
    assert!(after_autonomy_revert["plan"].is_null());
    assert!(after_autonomy_revert["planId"].is_null());
    assert!(after_autonomy_revert["revision"].as_u64().unwrap() > plan3_rev);

    handle.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn skill_evaluation_disabled_rejects_approval() {
    if std::env::var_os("AFDESK_B_OFF").as_deref() != Some(std::ffi::OsStr::new("1")) {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .env("AFDESK_B_OFF", "1")
            .args(["--exact", "skill_evaluation_disabled_rejects_approval"])
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    let root = unique_temp_dir("disabled");
    let handle = spawn_server(test_config(&root.join("data"), &root.join("locks")), None)
        .await
        .unwrap();
    let (status, body) = http_req(
        handle.port(),
        Method::POST,
        "/api/projects/example/skill-evaluation",
        Some(json!({"revision":0,"action":"approve"})),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    assert_eq!(body["error"]["code"], "evaluation_disabled");
    handle.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn capture_review_lessons_blocked_when_class_b_off() {
    if std::env::var_os("AFDESK_B_OFF").as_deref() != Some(std::ffi::OsStr::new("1")) {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .env("AFDESK_B_OFF", "1")
            .args(["--exact", "capture_review_lessons_blocked_when_class_b_off"])
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    let root = unique_temp_dir("cap-class-b-off");
    let data_dir = root.join("data");
    let lock_dir = root.join("locks");
    let project_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&lock_dir).expect("lock dir");
    fs::create_dir_all(&project_dir).expect("project dir");
    fs::write(
        data_dir.join("settings.json"),
        serde_json::to_string(&json!({
            "providers": { "disabled": ["claude", "codex", "cursor", "gemini"] },
            "selfImprovement": {
                "enabled": true,
                "captureReviewLessons": true,
                "proposalMode": "draft_only"
            }
        }))
        .expect("serialize"),
    )
    .expect("write settings");

    let handle = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let port = handle.port();

    let (st_proj, created_proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "Class B Off Lessons",
            "path": project_dir.display().to_string(),
            "projectMode": "coding"
        })),
    )
    .await;
    assert_eq!(st_proj, StatusCode::CREATED);
    let project_id = created_proj["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (st_post, post_err) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/lessons"),
        Some(json!({ "text": "Must be blocked when Class B is off" })),
    )
    .await;
    assert_eq!(st_post, StatusCode::CONFLICT);
    assert_eq!(post_err["error"]["code"], "class_b_disabled");

    let (st_refresh, refreshed) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/refresh"),
        Some(json!({ "retro": sample_review_findings_retro_report() })),
    )
    .await;
    assert_eq!(st_refresh, StatusCode::OK);
    assert_eq!(refreshed["lessons"].as_array().expect("lessons").len(), 0);

    handle.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn proposal_mode_draft_only_enforced_without_auto_execute() {
    let root = unique_temp_dir("proposal-mode-draft-only");
    let data_dir = root.join("data");
    let lock_dir = root.join("locks");
    let project_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&lock_dir).expect("lock dir");
    fs::create_dir_all(&project_dir).expect("project dir");
    fs::write(
        data_dir.join("settings.json"),
        serde_json::to_string(&json!({
            "providers": { "disabled": ["claude", "codex", "cursor", "gemini"] },
            "selfImprovement": {
                "enabled": true,
                "captureReviewLessons": true,
                "proposalMode": "auto_promote"
            }
        }))
        .expect("serialize"),
    )
    .expect("write settings");

    let handle = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let port = handle.port();

    let (st_proj, created_proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "Draft Only Policy",
            "path": project_dir.display().to_string(),
            "projectMode": "coding"
        })),
    )
    .await;
    assert_eq!(st_proj, StatusCode::CREATED);
    let project_id = created_proj["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (st_get, state) = http_req(
        port,
        Method::GET,
        &format!("/api/projects/{project_id}/self-improvement"),
        None,
    )
    .await;
    assert_eq!(st_get, StatusCode::OK);
    assert_eq!(state["settings"]["proposalMode"], "draft_only");
    assert_eq!(state["settings"]["enabled"], false);
    assert_eq!(state["g7PromotionBlocked"], true);
    assert_eq!(state["maxAllowedStage"], "proposed");

    let (st_tampered, tampered_err) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/refresh"),
        Some(json!({ "retro": sample_retro_report() })),
    )
    .await;
    assert_eq!(st_tampered, StatusCode::FORBIDDEN);
    assert_eq!(tampered_err["error"]["code"], "promotion_gated_by_m7_g7");

    let (st_tampered_lesson, tampered_lesson_err) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/lessons"),
        Some(json!({ "text": "Must fail closed under non-draft proposalMode" })),
    )
    .await;
    assert_eq!(st_tampered_lesson, StatusCode::FORBIDDEN);
    assert_eq!(
        tampered_lesson_err["error"]["code"],
        "promotion_gated_by_m7_g7"
    );

    let (st_patch_tampered, _) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "selfImprovement": {
                "enabled": true,
                "captureReviewLessons": true,
                "proposalMode": "draft_only"
            }
        })),
    )
    .await;
    assert_eq!(st_patch_tampered, StatusCode::INTERNAL_SERVER_ERROR);

    fs::write(
        data_dir.join("settings.json"),
        serde_json::to_string(&json!({
            "providers": { "disabled": ["claude", "codex", "cursor", "gemini"] },
            "selfImprovement": {
                "enabled": true,
                "captureReviewLessons": true,
                "proposalMode": "draft_only"
            }
        }))
        .expect("serialize"),
    )
    .expect("restore valid draft_only settings");

    let (st_refresh, refreshed) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/refresh"),
        Some(json!({ "retro": sample_retro_report() })),
    )
    .await;
    assert_eq!(st_refresh, StatusCode::OK);
    assert_eq!(refreshed["settings"]["proposalMode"], "draft_only");
    assert_eq!(refreshed["g7PromotionBlocked"], true);
    assert_eq!(refreshed["maxAllowedStage"], "proposed");

    let lx_id = refreshed["proposals"]
        .as_array()
        .expect("proposals")
        .iter()
        .find(|p| p["kind"] == "lx_experience_draft")
        .and_then(|p| p["id"].as_str())
        .expect("lx proposal id")
        .to_string();

    let (st_auto, auto_err) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/proposals/{lx_id}/review"),
        Some(json!({
            "confirmedDeviceClass": "class_j",
            "decision": "approve",
            "autoExecute": true,
            "autoDeploy": true
        })),
    )
    .await;
    assert_eq!(st_auto, StatusCode::FORBIDDEN);
    assert_eq!(auto_err["error"]["code"], "promotion_gated_by_m7_g7");

    let (st_patch, patched) = http_req(
        port,
        Method::PATCH,
        &format!("/api/projects/{project_id}/self-improvement/proposals/{lx_id}"),
        Some(json!({ "lesson": "Draft lesson kept non-deployed" })),
    )
    .await;
    assert_eq!(st_patch, StatusCode::OK);
    assert_eq!(patched["g7PromotionBlocked"], true);
    assert_eq!(patched["autoDeployBlocked"], true);
    assert_eq!(patched["maxAllowedStage"], "proposed");

    let (st_export, exported) = http_req(
        port,
        Method::GET,
        &format!("/api/projects/{project_id}/self-improvement/proposals/{lx_id}/export"),
        None,
    )
    .await;
    assert_eq!(st_export, StatusCode::OK);
    assert_eq!(exported["g7PromotionBlocked"], true);
    assert!(!project_dir.join(".agent-flow").exists());

    handle.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

async fn run_improvement_refutation_scenario(expect_class_b_off: bool) {
    assert_eq!(
        af_desk_server::self_improvement::class_b_off(),
        expect_class_b_off
    );
    let label = if expect_class_b_off {
        "impr-refute-b-off"
    } else {
        "impr-refute"
    };
    let root = unique_temp_dir(label);
    let data_dir = root.join("data");
    let lock_dir = root.join("locks");
    let project_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("create data dir");
    fs::create_dir_all(&project_dir).expect("create project dir");
    fs::write(
        data_dir.join("settings.json"),
        serde_json::to_string(&json!({
            "providers": { "disabled": ["claude", "codex", "cursor", "gemini"] },
            "selfImprovement": { "enabled": false, "proposalMode": "draft_only" }
        }))
        .expect("serialize"),
    )
    .expect("write settings");

    let handle = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let port = handle.port();

    let (st_proj, created_proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "Refutation Test",
            "path": project_dir.display().to_string(),
            "projectMode": "coding"
        })),
    )
    .await;
    assert_eq!(st_proj, StatusCode::CREATED, "{created_proj}");
    let project_id = created_proj["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (st_snap_off, snap_off) = http_req(port, Method::GET, "/api/snapshot", None).await;
    assert_eq!(st_snap_off, StatusCode::OK);
    assert_eq!(
        snap_off["capabilities"]["items"]["bots.project_improvement"]["state"],
        "unavailable"
    );
    assert_eq!(
        snap_off["capabilities"]["items"]["bots.project_improvement"]["reason"],
        "disabled"
    );
    assert_eq!(
        snap_off["capabilities"]["items"]["bots.project_improvement_handoff"]["state"],
        "unavailable"
    );

    let (st_cap_off, cap_off) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/reports"),
        Some(json!({
            "botId": "bot-prop",
            "conversationId": "conv-1",
            "clientMessageId": "cm-off",
            "report": { "messageId": "msg-1" }
        })),
    )
    .await;
    assert_eq!(st_cap_off, StatusCode::SERVICE_UNAVAILABLE, "{cap_off}");
    assert_eq!(cap_off["error"]["code"], "capability_unavailable");
    assert_eq!(cap_off["error"]["capability"], "bots.project_improvement");

    let (st_enable, _) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({
            "selfImprovement": { "enabled": true, "proposalMode": "draft_only" }
        })),
    )
    .await;
    assert_eq!(st_enable, StatusCode::OK);

    let (st_snap_on, snap_on) = http_req(port, Method::GET, "/api/snapshot", None).await;
    assert_eq!(st_snap_on, StatusCode::OK);
    assert_eq!(
        snap_on["capabilities"]["items"]["bots.project_improvement"]["state"],
        "available"
    );
    assert_eq!(
        snap_on["capabilities"]["items"]["bots.project_improvement_handoff"]["state"],
        "available"
    );

    let (st_overview, overview) = http_req(
        port,
        Method::GET,
        &format!("/api/projects/{project_id}/self-improvement"),
        None,
    )
    .await;
    assert_eq!(st_overview, StatusCode::OK);
    assert_eq!(overview["g7PromotionBlocked"], true);
    assert_eq!(overview["maxAllowedStage"], "proposed");

    let (st_pair_ro, pair_ro) = http_req(
        port,
        Method::POST,
        "/api/network/mobile-pair",
        Some(json!({ "scope": "mobile:readonly", "allowLoopback": true })),
    )
    .await;
    assert_eq!(st_pair_ro, StatusCode::OK, "{pair_ro}");
    let (st_ex_ro, ex_ro) = http_req(
        port,
        Method::POST,
        "/api/auth/pair/exchange",
        Some(json!({ "code": pair_ro["code"], "deviceName": "RoPhone" })),
    )
    .await;
    assert_eq!(st_ex_ro, StatusCode::OK, "{ex_ro}");
    let ro_token = ex_ro["sessionToken"].as_str().unwrap().to_string();

    let (st_non_owner, non_owner) = http_req_with_token(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/reports"),
        &ro_token,
        Some(json!({
            "botId": "bot-prop",
            "conversationId": "conv-1",
            "clientMessageId": "cm-ro",
            "report": { "messageId": "msg-1" }
        })),
    )
    .await;
    assert_eq!(st_non_owner, StatusCode::FORBIDDEN, "{non_owner}");

    let (st_pair_std, pair_std) = http_req(
        port,
        Method::POST,
        "/api/network/mobile-pair",
        Some(json!({ "scope": "mobile:standard", "allowLoopback": true })),
    )
    .await;
    assert_eq!(st_pair_std, StatusCode::OK, "{pair_std}");
    let (st_ex_std, ex_std) = http_req(
        port,
        Method::POST,
        "/api/auth/pair/exchange",
        Some(json!({ "code": pair_std["code"], "deviceName": "StdPhone" })),
    )
    .await;
    assert_eq!(st_ex_std, StatusCode::OK, "{ex_std}");
    let std_token = ex_std["sessionToken"].as_str().unwrap().to_string();

    let (st_std_owner, std_owner) = http_req_with_token(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/reports"),
        &std_token,
        Some(json!({
            "botId": "bot-prop",
            "conversationId": "conv-1",
            "clientMessageId": "cm-std",
            "report": { "messageId": "msg-1" }
        })),
    )
    .await;
    assert_eq!(st_std_owner, StatusCode::FORBIDDEN, "{std_owner}");
    assert_eq!(std_owner["error"]["code"], "owner_required");

    let (st_forged, forged) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/reports"),
        Some(json!({
            "botId": "bot-prop",
            "conversationId": "conv-1",
            "clientMessageId": "cm-forged",
            "report": { "messageId": "msg-1" },
            "verdict": "proceed"
        })),
    )
    .await;
    assert_eq!(st_forged, StatusCode::BAD_REQUEST, "{forged}");
    assert_eq!(forged["error"]["code"], "invalid_request");

    let (st_missing_proj, missing_proj) = http_req(
        port,
        Method::POST,
        "/api/projects/no-such-project/self-improvement/reports",
        Some(json!({
            "botId": "bot-prop",
            "conversationId": "conv-1",
            "clientMessageId": "cm-miss",
            "report": { "messageId": "msg-1" }
        })),
    )
    .await;
    assert_eq!(st_missing_proj, StatusCode::NOT_FOUND, "{missing_proj}");
    assert_eq!(missing_proj["error"]["code"], "report_not_found");

    let db_path = data_dir.join("agentflow.db");
    let pid_seed = project_id.clone();
    let commit_a = "1111111111111111111111111111111111111111";
    let commit_b = "2222222222222222222222222222222222222222";
    let soul_sha = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let db_path_seed = db_path.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_path_seed, None).expect("open db");
        db.with_write_tx(|tx| {
            tx.execute(
                "INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, autonomy_level, exec_tier, binding_id, policy_epoch, state, created_at, updated_at) \
                 VALUES ('bot-prop', 'bot-prop', 'Proposer', 'specialist', 'reviewer', ?1, 0, 1, NULL, 1, 'active', 1000, 1000)",
                [soul_sha],
            )?;
            tx.execute(
                "INSERT INTO bot_conversations (conversation_id, bot_id, title, created_at, updated_at) \
                 VALUES ('conv-1', 'bot-prop', 'Improvement', 1000, 1000)",
                [],
            )?;
            tx.execute(
                "INSERT INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, linked_project_id, tool_events_json, phase, created_at) \
                 VALUES ('msg-ordinary', 'conv-1', 'bot-prop', 1, 'assistant', 'ordinary chat', ?1, NULL, 'done', 1000)",
                [&pid_seed],
            )?;
            tx.execute(
                "INSERT INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, linked_project_id, tool_events_json, phase, created_at) \
                 VALUES ('msg-tools', 'conv-1', 'bot-prop', 2, 'assistant', 'tool output', ?1, '[{\"callId\":\"call-verified-1\",\"tool\":\"read_file\",\"status\":\"done\",\"durationMs\":42}]', 'done', 1001)",
                [&pid_seed],
            )?;
            Ok(())
        })
        .expect("seed db");
    })
    .await
    .expect("join seed");

    let (st_ordinary, ordinary) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/reports"),
        Some(json!({
            "botId": "bot-prop",
            "conversationId": "conv-1",
            "clientMessageId": "cm-ordinary",
            "report": { "messageId": "msg-ordinary" }
        })),
    )
    .await;
    assert_eq!(st_ordinary, StatusCode::BAD_REQUEST, "{ordinary}");
    assert_eq!(ordinary["error"]["code"], "invalid_request");

    let report_payload = json!({
        "schema": "improvement-report/1",
        "projectId": project_id,
        "commit": commit_a,
        "asOfMs": 1798416000000i64,
        "coverage": [],
        "measurements": [
            {
                "id": "m-tool-ok",
                "projectId": project_id,
                "check": "tools",
                "target": "read_file",
                "metric": "duration_sum",
                "unit": "ms",
                "lowerIsBetter": true,
                "before": {
                    "commit": null,
                    "environment": "lab-a",
                    "inputDigest": soul_sha,
                    "value": 42.0,
                    "samples": 1,
                    "evidenceRefs": ["call-verified-1"]
                },
                "after": null,
                "improvement": null,
                "improvementPct": null,
                "reproduce": ["replay-1"],
                "rollback": "none",
                "verifiedScope": ["conv-1"],
                "unverifiedScope": []
            },
            {
                "id": "m-url-bad",
                "projectId": project_id,
                "check": "tests",
                "target": "suite-a",
                "metric": "test_total",
                "unit": "ms",
                "lowerIsBetter": true,
                "before": {
                    "commit": commit_a,
                    "environment": "lab-a",
                    "inputDigest": soul_sha,
                    "value": 1000.0,
                    "samples": 1,
                    "evidenceRefs": ["https://example.invalid/fake", "/etc/passwd"]
                },
                "after": null,
                "improvement": null,
                "improvementPct": null,
                "reproduce": ["replay-2"],
                "rollback": "revert commit",
                "verifiedScope": [],
                "unverifiedScope": ["manual"]
            },
            {
                "id": "m-missing-ev",
                "projectId": project_id,
                "check": "history",
                "target": "dev-a",
                "metric": "missing_ms",
                "unit": "ms",
                "lowerIsBetter": true,
                "before": {
                    "commit": null,
                    "environment": "lab-a",
                    "inputDigest": soul_sha,
                    "value": 10.0,
                    "samples": 1,
                    "evidenceRefs": ["nonexistent-ref"]
                },
                "after": null,
                "improvement": null,
                "improvementPct": null,
                "reproduce": ["replay-3"],
                "rollback": "none",
                "verifiedScope": [],
                "unverifiedScope": ["missing"]
            }
        ],
        "findings": [
            { "check": "tools", "target": "read_file", "measurementIds": ["m-tool-ok"], "reasonCode": "slow_tool" },
            { "check": "tests", "target": "suite-a", "measurementIds": ["m-url-bad"], "reasonCode": "slow_tests" },
            { "check": "history", "target": "dev-a", "measurementIds": ["m-missing-ev"], "reasonCode": "short_retention" },
            { "check": "compute", "target": "host-a", "measurementIds": ["m-missing-ev"], "reasonCode": "high_cpu" }
        ],
        "gaps": []
    });

    let create_body = json!({
        "botId": "bot-prop",
        "conversationId": "conv-1",
        "clientMessageId": "cm-report-1",
        "report": report_payload
    });
    let (st_create, created) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/reports"),
        Some(create_body.clone()),
    )
    .await;
    assert_eq!(st_create, StatusCode::CREATED, "{created}");
    let report_id = created["reportId"].as_str().unwrap().to_string();
    let msg_id = created["messageId"].as_str().unwrap().to_string();
    assert_eq!(created["revision"], 1);

    let (st_replay, replayed) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/reports"),
        Some(create_body),
    )
    .await;
    assert_eq!(st_replay, StatusCode::CREATED, "{replayed}");
    assert_eq!(replayed["reportId"], report_id);
    assert_eq!(replayed["messageId"], msg_id);

    let mut conflict_report = report_payload.clone();
    conflict_report["commit"] = json!(commit_b);
    let (st_conflict, conflict) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/reports"),
        Some(json!({
            "botId": "bot-prop",
            "conversationId": "conv-1",
            "clientMessageId": "cm-report-1",
            "report": conflict_report
        })),
    )
    .await;
    assert_eq!(st_conflict, StatusCode::CONFLICT, "{conflict}");
    assert_eq!(conflict["error"]["code"], "request_conflict");

    let (st_get, got) = http_req(
        port,
        Method::GET,
        &format!("/api/projects/{project_id}/self-improvement/reports/{report_id}"),
        None,
    )
    .await;
    assert_eq!(st_get, StatusCode::OK, "{got}");
    assert_eq!(got["statusCode"], "ready");
    let cands = got["candidates"].as_array().expect("candidates");
    assert_eq!(cands.len(), 3);
    assert_eq!(cands[0]["verdict"], "needs_check");
    assert_eq!(cands[0]["reasonCode"], "refutation_required");
    assert_eq!(cands[1]["verdict"], "needs_check");
    assert_eq!(cands[1]["reasonCode"], "head_unreadable");
    assert_eq!(cands[2]["verdict"], "needs_check");
    assert_eq!(cands[2]["reasonCode"], "evidence_unverified");

    let (st_select_unrefuted, select_unrefuted) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/reports/{report_id}/select"),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-sel-1"
        })),
    )
    .await;
    assert_eq!(
        st_select_unrefuted,
        StatusCode::CONFLICT,
        "{select_unrefuted}"
    );
    assert_eq!(select_unrefuted["error"]["code"], "refutation_required");

    let (st_stale, stale) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/reports/{report_id}/refute"),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 99,
            "clientMessageId": "cm-ref-stale"
        })),
    )
    .await;
    assert_eq!(st_stale, StatusCode::CONFLICT, "{stale}");
    assert_eq!(stale["error"]["code"], "stale_report");

    let (st_no_rev, no_rev) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/reports/{report_id}/refute"),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-ref-none"
        })),
    )
    .await;
    assert_eq!(st_no_rev, StatusCode::CONFLICT, "{no_rev}");
    assert_eq!(no_rev["error"]["code"], "reviewer_unavailable");

    let db_path_rev = db_path.clone();
    let pid_rev = project_id.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_path_rev, None).expect("open db");
        db.with_write_tx(|tx| {
            tx.execute(
                "INSERT INTO provider_bindings (binding_id, harness, model, auth_mode) \
                 VALUES ('bind-rev-1', 'codex', 'gpt-5', 'host_cli_login')",
                [],
            )?;
            tx.execute(
                "INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, autonomy_level, exec_tier, binding_id, policy_epoch, state, created_at, updated_at) \
                 VALUES ('bot-reviewer', 'bot-reviewer', 'Reviewer', 'specialist', 'reviewer', ?1, 0, 1, 'bind-rev-1', 1, 'active', 1002, 1002)",
                [soul_sha],
            )?;
            tx.execute(
                "INSERT INTO desk_flags (key, value, updated_at) VALUES ('bot_project_id:bot-reviewer', ?1, 1002)",
                [&pid_rev],
            )?;
            tx.execute(
                "INSERT INTO rate_limit_windows (account_id, provider, auth_generation, window_id, status, used_percent, resets_at, observed_at, observation_source) \
                 VALUES ('default:codex', 'codex', 0, '5h', 'ok', 10.0, '2099-01-01T00:00:00Z', ?1, 'synthetic')",
                [chrono::Utc::now().to_rfc3339()],
            )?;
            Ok(())
        })
        .expect("seed reviewer");
    })
    .await
    .expect("join seed reviewer");

    struct ScriptedReviewerRunner {
        result: std::sync::Mutex<Result<String, String>>,
    }
    impl af_desk_server::self_improvement::project_improvement::ImprovementReviewerRunner
        for ScriptedReviewerRunner
    {
        fn run_review<'a>(
            &'a self,
            _project_id: &'a str,
            reviewer_bot_id: &'a str,
            _review_turn_id: &'a str,
            prompt: &'a str,
            _timeout: Duration,
        ) -> af_desk_server::self_improvement::project_improvement::ReviewerTurnFuture<'a> {
            assert_eq!(reviewer_bot_id, "bot-reviewer");
            assert!(prompt.contains("evidenceDigest"));
            assert!(prompt.contains("requiredChecks"));
            let res = self.result.lock().unwrap().clone();
            Box::pin(async move {
                let raw = res?;
                af_desk_server::self_improvement::project_improvement::parse_reviewer_verdict_json(
                    &raw,
                )
            })
        }
    }

    handle.set_test_improvement_reviewer_runner(Some(std::sync::Arc::new(
        ScriptedReviewerRunner {
            result: std::sync::Mutex::new(Ok(json!({
                "verdict": "proceed",
                "checks": ["evidence_refs", "scope_check", "report_consistency"],
                "evidenceRefs": ["call-verified-1"]
            })
            .to_string())),
        },
    )));

    let (st_ref1, ref1) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/reports/{report_id}/refute"),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-ref-1"
        })),
    )
    .await;
    assert_eq!(st_ref1, StatusCode::ACCEPTED, "{ref1}");
    let turn_1 = ref1["reviewTurnId"].as_str().unwrap().to_string();

    let (st_ref1_replay, ref1_replay) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/reports/{report_id}/refute"),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-ref-1"
        })),
    )
    .await;
    assert_eq!(st_ref1_replay, StatusCode::ACCEPTED, "{ref1_replay}");
    assert_eq!(ref1_replay["reviewTurnId"], turn_1);

    let (st_ref2, ref2) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/reports/{report_id}/refute"),
        Some(json!({
            "candidateId": "cand-2",
            "expectedRevision": 1,
            "clientMessageId": "cm-ref-2"
        })),
    )
    .await;
    assert_eq!(st_ref2, StatusCode::ACCEPTED, "{ref2}");
    let turn_2 = ref2["reviewTurnId"].as_str().unwrap().to_string();

    let (st_ref3, ref3) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/reports/{report_id}/refute"),
        Some(json!({
            "candidateId": "cand-3",
            "expectedRevision": 1,
            "clientMessageId": "cm-ref-3"
        })),
    )
    .await;
    assert_eq!(st_ref3, StatusCode::ACCEPTED, "{ref3}");
    let _turn_3 = ref3["reviewTurnId"].as_str().unwrap().to_string();

    let (st_ref1_late_replay, ref1_late_replay) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/reports/{report_id}/refute"),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-ref-1"
        })),
    )
    .await;
    assert_eq!(
        st_ref1_late_replay,
        StatusCode::ACCEPTED,
        "{ref1_late_replay}"
    );
    assert_eq!(ref1_late_replay["reviewTurnId"], turn_1);
    assert_eq!(ref1_late_replay["candidateId"], "cand-1");

    let (st_ref1_conflict, ref1_conflict) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/reports/{report_id}/refute"),
        Some(json!({
            "candidateId": "cand-2",
            "expectedRevision": 1,
            "clientMessageId": "cm-ref-1"
        })),
    )
    .await;
    assert_eq!(st_ref1_conflict, StatusCode::CONFLICT, "{ref1_conflict}");
    assert_eq!(ref1_conflict["error"]["code"], "request_conflict");

    let mut settled_after = Value::Null;
    for _ in 0..80 {
        let (st_poll, polled) = http_req(
            port,
            Method::GET,
            &format!("/api/projects/{project_id}/self-improvement/reports/{report_id}"),
            None,
        )
        .await;
        assert_eq!(st_poll, StatusCode::OK, "{polled}");
        let all_done = polled["candidates"]
            .as_array()
            .expect("candidates")
            .iter()
            .all(|c| c["reasonCode"].as_str() != Some("refutation_running"));
        settled_after = polled;
        if all_done {
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(
        settled_after["candidates"][0]["verdict"], "proceed",
        "{settled_after}"
    );
    assert!(
        settled_after["candidates"][0]["reasonCode"].is_null(),
        "{settled_after}"
    );
    assert_eq!(
        settled_after["candidates"][1]["verdict"], "needs_check",
        "{settled_after}"
    );
    assert_eq!(
        settled_after["candidates"][1]["reasonCode"], "head_unreadable",
        "{settled_after}"
    );
    assert_eq!(
        settled_after["candidates"][2]["verdict"], "needs_check",
        "{settled_after}"
    );
    assert_eq!(
        settled_after["candidates"][2]["reasonCode"], "evidence_unverified",
        "{settled_after}"
    );
    let _ = turn_2;

    let (st_msg_ref_create, msg_ref_created) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/reports"),
        Some(json!({
            "botId": "bot-prop",
            "conversationId": "conv-1",
            "clientMessageId": "cm-report-msgref",
            "report": { "messageId": msg_id }
        })),
    )
    .await;
    assert_eq!(st_msg_ref_create, StatusCode::CREATED, "{msg_ref_created}");
    let msgref_report_id = msg_ref_created["reportId"].as_str().unwrap().to_string();

    let db_path_r2 = db_path.clone();
    let pid_r2 = project_id.clone();
    let msg_id_del = msg_id.clone();
    let msgref_rid = msgref_report_id.clone();
    let commit_a_r2 = commit_a.to_string();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_path_r2, None).expect("open db");
        db.with_write_tx(|tx| {
            let lesson_json = json!({ "text": "Lesson text", "sourceRef": "src-1" }).to_string();
            tx.execute(
                "INSERT INTO self_improvement_lessons (id, project_id, key, lesson, last_seen_at, removed_at) \
                 VALUES ('lesson-not-ci', ?1, 'k-lesson-not-ci', ?2, '2026-12-29T00:00:00Z', NULL)",
                [pid_r2.as_str(), lesson_json.as_str()],
            )?;
            tx.execute(
                "INSERT INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, linked_project_id, tool_events_json, phase, created_at) \
                 VALUES ('msg-fake-id-tool', 'conv-1', 'bot-prop', 99, 'assistant', 'fake', ?1, '[{\"id\":\"fake-id-only\",\"status\":\"done\",\"durationMs\":5},{\"callId\":\"call-dur-only\",\"status\":\"done\",\"durationMs\":5},{\"callId\":\"call-no-status\",\"tool\":\"read_file\",\"durationMs\":5}]', 'done', 1005)",
                [&pid_r2],
            )?;
            let receipt_tests_ok = json!({
                "headCommitSha": commit_a_r2,
                "tests": { "passed": true, "exitCode": 0, "failed": 0 }
            })
            .to_string();
            let receipt_ci_ok = json!({
                "headCommitSha": commit_a_r2,
                "ci": { "success": true }
            })
            .to_string();
            let receipt_generic = json!({
                "headCommitSha": commit_a_r2,
                "passed": true,
                "exitCode": 0
            })
            .to_string();
            let receipt_conflict_sha = json!({
                "headCommitSha": commit_a_r2,
                "baseSha": "2222222222222222222222222222222222222222",
                "tests": { "passed": true, "exitCode": 0, "failed": 0 }
            })
            .to_string();
            tx.execute(
                "INSERT INTO af_delegations (delegation_id, request_id, bot_id, run_id, step_id, repo_id, task_sha256, repeat_failed_task_key, taint, af_run_id, status, observed_at, receipt_json) \
                 VALUES ('deleg-pass-1', 'req-pass-1', 'bot-prop', 'run-pass-1', 'step-1', ?1, 'cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc', 'k1', 0, 'afrun-pass-1', 'DONE_VERIFIED', 1005, ?2)",
                [pid_r2.as_str(), receipt_tests_ok.as_str()],
            )?;
            tx.execute(
                "INSERT INTO af_delegations (delegation_id, request_id, bot_id, run_id, step_id, repo_id, task_sha256, repeat_failed_task_key, taint, af_run_id, status, observed_at, receipt_json) \
                 VALUES ('deleg-ci-pass-1', 'req-ci-pass-1', 'bot-prop', 'run-ci-pass-1', 'step-1', ?1, 'cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc', 'k2', 0, 'afrun-ci-pass-1', 'DONE_VERIFIED', 1005, ?2)",
                [pid_r2.as_str(), receipt_ci_ok.as_str()],
            )?;
            tx.execute(
                "INSERT INTO af_delegations (delegation_id, request_id, bot_id, run_id, step_id, repo_id, task_sha256, repeat_failed_task_key, taint, af_run_id, status, observed_at, receipt_json) \
                 VALUES ('deleg-generic-1', 'req-generic-1', 'bot-prop', 'run-generic-1', 'step-1', ?1, 'cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc', 'k3', 0, 'afrun-generic-1', 'DONE_VERIFIED', 1005, ?2)",
                [pid_r2.as_str(), receipt_generic.as_str()],
            )?;
            tx.execute(
                "INSERT INTO af_delegations (delegation_id, request_id, bot_id, run_id, step_id, repo_id, task_sha256, repeat_failed_task_key, taint, af_run_id, status, observed_at, receipt_json) \
                 VALUES ('deleg-conflict-1', 'req-conflict-1', 'bot-prop', 'run-conflict-1', 'step-1', ?1, 'cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc', 'k4', 0, 'afrun-conflict-1', 'DONE_VERIFIED', 1005, ?2)",
                [pid_r2.as_str(), receipt_conflict_sha.as_str()],
            )?;
            Ok(())
        })
        .expect("seed r2 fixtures");

        assert!(
            !db.has_verified_project_evidence_ref_for_check(
                &pid_r2,
                "bot-prop",
                "conv-1",
                "tests",
                "msg-ordinary",
                Some(&commit_a_r2),
            )
            .expect("check tests msg"),
            "chat message_id must not verify tests evidence"
        );
        assert!(
            !db.has_verified_project_evidence_ref_for_check(
                &pid_r2,
                "bot-prop",
                "conv-1",
                "ci",
                "lesson-not-ci",
                Some(&commit_a_r2),
            )
            .expect("check ci lesson"),
            "lesson id must not verify ci evidence"
        );
        assert!(
            !db.has_verified_project_evidence_ref_for_check(
                &pid_r2,
                "bot-prop",
                "conv-1",
                "tools",
                "fake-id-only",
                None,
            )
            .expect("check fake id tool"),
            "tool event with only id must not verify tools evidence"
        );
        assert!(
            !db.has_verified_project_evidence_ref_for_check(
                &pid_r2,
                "bot-prop",
                "conv-1",
                "tools",
                "call-dur-only",
                None,
            )
            .expect("check duration only tool"),
            "duration-only tool event without tool name/kind must not verify tools evidence"
        );
        assert!(
            !db.has_verified_project_evidence_ref_for_check(
                &pid_r2,
                "bot-prop",
                "conv-1",
                "tools",
                "call-no-status",
                None,
            )
            .expect("check no-status tool"),
            "tool event without completed status must not verify tools evidence"
        );
        assert!(
            !db.has_verified_project_evidence_ref_for_check(
                &pid_r2,
                "bot-prop",
                "conv-1",
                "tests",
                "deleg-generic-1",
                Some(&commit_a_r2),
            )
            .expect("check generic tests receipt"),
            "generic success receipt without tests proof must not verify tests evidence"
        );
        assert!(
            !db.has_verified_project_evidence_ref_for_check(
                &pid_r2,
                "bot-prop",
                "conv-1",
                "ci",
                "deleg-generic-1",
                Some(&commit_a_r2),
            )
            .expect("check generic ci receipt"),
            "generic success receipt without ci proof must not verify ci evidence"
        );
        assert!(
            !db.has_verified_project_evidence_ref_for_check(
                &pid_r2,
                "bot-prop",
                "conv-1",
                "tests",
                "deleg-conflict-1",
                Some(&commit_a_r2),
            )
            .expect("check conflicting commit receipt"),
            "receipt with conflicting commit fields must not verify tests evidence"
        );
        assert!(
            db.has_verified_project_evidence_ref_for_check(
                &pid_r2,
                "bot-prop",
                "conv-1",
                "tests",
                "deleg-pass-1",
                Some(&commit_a_r2),
            )
            .expect("check tests deleg"),
            "commit-bound DONE_VERIFIED af_delegations record with tests proof should verify"
        );
        assert!(
            db.has_verified_project_evidence_ref_for_check(
                &pid_r2,
                "bot-prop",
                "conv-1",
                "ci",
                "deleg-ci-pass-1",
                Some(&commit_a_r2),
            )
            .expect("check ci deleg"),
            "commit-bound DONE_VERIFIED af_delegations record with ci proof should verify"
        );

        let running_created = db
            .create_improvement_report(af_desk_db::write_bots::CreateImprovementReportDbInput {
                project_id: &pid_r2,
                bot_id: "bot-prop",
                conversation_id: "conv-1",
                client_message_id: "cm-running-rep",
                payload_sha256: "dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd",
                status_code: af_protocol::project_improvement::ImprovementReportStatus::Running,
                base_sha: None,
                source_kind: "structured",
                source_message_id: None,
                proposal_turn_id: None,
                report_json: "{}",
                evidence_digest: "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee",
                message_content: "running",
                candidates: &[],
            })
            .expect("create running report");
        let af_desk_db::write_bots::CreateImprovementReportDbOutcome::Created {
            report_id: running_rid,
            ..
        } = running_created
        else {
            panic!("expected created");
        };
        let running_refute = db.start_improvement_refutation(
            af_desk_db::write_bots::StartRefutationDbInput {
                project_id: &pid_r2,
                report_id: &running_rid,
                candidate_id: "cand-1",
                expected_revision: 1,
                client_message_id: "cm-ref-running",
                preferred_reviewer_id: None,
            },
        );
        assert!(matches!(
            running_refute,
            Err(af_desk_db::DbError::Conflict {
                code: "stale_report",
                ..
            })
        ));
    })
    .await
    .expect("join r2 checks");

    let db_path_verify = db_path.clone();
    let pid_verify = project_id.clone();
    let rep_verify = report_id.clone();
    let commit_a_s = commit_a.to_string();
    let commit_b_s = commit_b.to_string();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_path_verify, None).expect("open db");
        let rec = db
            .get_improvement_report(&pid_verify, &rep_verify)
            .expect("get report");
        let c1 = &rec.candidates[0];
        let c2 = &rec.candidates[1];
        let c3 = &rec.candidates[2];

        let double_apply = af_desk_server::self_improvement::project_improvement::apply_verified_refutation_outcome(
            &db,
            &pid_verify,
            &af_protocol::project_improvement::HostRefutationOutcome {
                report_id: rep_verify.clone(),
                candidate_id: c1.candidate_id.clone(),
                expected_revision: 1,
                base_sha: c1.base_sha.clone(),
                evidence_digest: c1.evidence_digest.clone(),
                proposer_id: "bot-prop".to_string(),
                reviewer_id: "bot-reviewer".to_string(),
                review_turn_id: turn_1.clone(),
                checks: vec!["refs".to_string()],
                evidence_refs: vec!["call-verified-1".to_string()],
                counter_evidence: vec![],
                unchecked: vec![],
                verdict: af_protocol::project_improvement::RefutationVerdict::Keep,
            },
            true,
        );
        assert!(matches!(
            double_apply,
            Err(af_desk_db::DbError::Conflict {
                code: "stale_report",
                ..
            })
        ));

        let next_cands_for_unit: Vec<_> = rec
            .candidates
            .iter()
            .map(|c| af_desk_db::write_bots::CreateImprovementCandidateDbInput {
                candidate_id: c.candidate_id.clone(),
                check_scope: c.check_scope.clone(),
                check_key: c.check_key.clone(),
                action_kind: c.action_kind.clone(),
                target: c.target.clone(),
                task: c.task.clone(),
                risk: c.risk,
                base_sha: c.base_sha.clone(),
                evidence_digest: c.evidence_digest.clone(),
                measurement_ids: c.measurement_ids.clone(),
                evidence_refs: c.evidence_refs.clone(),
                verified_evidence: c.verified_evidence.clone(),
                proposal_turn_id: c.proposal_turn_id.clone(),
                proposer_id: c.proposer_id.clone(),
                reason_code: None,
            })
            .collect();
        let bump_report_revision_for_test =
            |db: &af_desk_db::DeskDb,
             project_id: &str,
             report_id: &str,
             expected_revision: u64,
             new_base_sha: Option<&str>,
             new_evidence_digest: &str,
             candidates: &[af_desk_db::write_bots::CreateImprovementCandidateDbInput]| {
                let next_rev = expected_revision + 1;
                db.with_write_tx(|tx| {
                    let changed = tx.execute(
                        "UPDATE improvement_reports \
                         SET revision = ?1, status_code = 'ready', base_sha = ?2, evidence_digest = ?3, selected_candidate_id = NULL, updated_at = 2000 \
                         WHERE report_id = ?4 AND project_id = ?5 AND revision = ?6",
                        af_desk_db::rusqlite::params![
                            next_rev as i64,
                            new_base_sha,
                            new_evidence_digest,
                            report_id,
                            project_id,
                            expected_revision as i64,
                        ],
                    )?;
                    assert_eq!(changed, 1);
                    for cand in candidates {
                        let mids = serde_json::to_string(&cand.measurement_ids).unwrap();
                        let erefs = serde_json::to_string(&cand.evidence_refs).unwrap();
                        let vev = serde_json::to_string(&cand.verified_evidence).unwrap();
                        tx.execute(
                            "INSERT INTO improvement_candidates (report_id, revision, candidate_id, check_scope, check_key, action_kind, target, task, risk, base_sha, evidence_digest, measurement_ids_json, evidence_refs_json, verified_evidence_json, proposal_turn_id, proposer_id, verdict, reason_code, created_at, updated_at) \
                             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, 'needs_check', 'revision_changed', 2000, 2000)",
                            af_desk_db::rusqlite::params![
                                report_id,
                                next_rev as i64,
                                cand.candidate_id,
                                cand.check_scope,
                                cand.check_key,
                                cand.action_kind,
                                cand.target,
                                cand.task,
                                cand.risk.as_str(),
                                cand.base_sha.as_deref(),
                                cand.evidence_digest,
                                mids,
                                erefs,
                                vev,
                                cand.proposal_turn_id.as_deref(),
                                cand.proposer_id,
                            ],
                        )?;
                    }
                    Ok(())
                })
                .expect("bump report revision for test");
                db.get_improvement_report(project_id, report_id)
                    .expect("get bumped report")
            };

        let rev2 = bump_report_revision_for_test(
            &db,
            &pid_verify,
            &rep_verify,
            1,
            Some(&commit_a_s),
            &rec.evidence_digest,
            &next_cands_for_unit,
        );
        assert_eq!(rev2.revision, 2);
        let t1 = match db
            .start_improvement_refutation(af_desk_db::write_bots::StartRefutationDbInput {
                project_id: &pid_verify,
                report_id: &rep_verify,
                candidate_id: &c1.candidate_id,
                expected_revision: 2,
                client_message_id: "cm-u-1",
                preferred_reviewer_id: Some("bot-reviewer"),
            })
            .expect("start u1")
        {
            af_desk_db::write_bots::StartRefutationDbOutcome::Started { review_turn_id, .. } => {
                review_turn_id
            }
            _ => panic!("expected started"),
        };
        let t2 = match db
            .start_improvement_refutation(af_desk_db::write_bots::StartRefutationDbInput {
                project_id: &pid_verify,
                report_id: &rep_verify,
                candidate_id: &c2.candidate_id,
                expected_revision: 2,
                client_message_id: "cm-u-2",
                preferred_reviewer_id: Some("bot-reviewer"),
            })
            .expect("start u2")
        {
            af_desk_db::write_bots::StartRefutationDbOutcome::Started { review_turn_id, .. } => {
                review_turn_id
            }
            _ => panic!("expected started"),
        };
        let t3 = match db
            .start_improvement_refutation(af_desk_db::write_bots::StartRefutationDbInput {
                project_id: &pid_verify,
                report_id: &rep_verify,
                candidate_id: &c3.candidate_id,
                expected_revision: 2,
                client_message_id: "cm-u-3",
                preferred_reviewer_id: Some("bot-reviewer"),
            })
            .expect("start u3")
        {
            af_desk_db::write_bots::StartRefutationDbOutcome::Started { review_turn_id, .. } => {
                review_turn_id
            }
            _ => panic!("expected started"),
        };

        let self_review = af_desk_server::self_improvement::project_improvement::apply_verified_refutation_outcome(
            &db,
            &pid_verify,
            &af_protocol::project_improvement::HostRefutationOutcome {
                report_id: rep_verify.clone(),
                candidate_id: c1.candidate_id.clone(),
                expected_revision: 2,
                base_sha: c1.base_sha.clone(),
                evidence_digest: c1.evidence_digest.clone(),
                proposer_id: "bot-prop".to_string(),
                reviewer_id: "bot-prop".to_string(),
                review_turn_id: t1.clone(),
                checks: vec!["refs".to_string()],
                evidence_refs: vec!["call-verified-1".to_string()],
                counter_evidence: vec![],
                unchecked: vec![],
                verdict: af_protocol::project_improvement::RefutationVerdict::Proceed,
            },
            true,
        );
        assert!(matches!(
            self_review,
            Err(af_desk_db::DbError::Conflict {
                code: "self_review_forbidden",
                ..
            })
        ));

        let wrong_reviewer = af_desk_server::self_improvement::project_improvement::apply_verified_refutation_outcome(
            &db,
            &pid_verify,
            &af_protocol::project_improvement::HostRefutationOutcome {
                report_id: rep_verify.clone(),
                candidate_id: c1.candidate_id.clone(),
                expected_revision: 2,
                base_sha: c1.base_sha.clone(),
                evidence_digest: c1.evidence_digest.clone(),
                proposer_id: "bot-prop".to_string(),
                reviewer_id: "bot-other".to_string(),
                review_turn_id: t1.clone(),
                checks: vec!["refs".to_string()],
                evidence_refs: vec!["call-verified-1".to_string()],
                counter_evidence: vec![],
                unchecked: vec![],
                verdict: af_protocol::project_improvement::RefutationVerdict::Proceed,
            },
            true,
        );
        assert!(matches!(
            wrong_reviewer,
            Err(af_desk_db::DbError::Conflict {
                code: "reviewer_mismatch",
                ..
            })
        ));

        let unknown_verdict = db.apply_host_refutation_result(
            af_desk_db::write_bots::ApplyHostRefutationDbInput {
                project_id: &pid_verify,
                report_id: &rep_verify,
                candidate_id: &c1.candidate_id,
                expected_revision: 2,
                base_sha: c1.base_sha.as_deref(),
                evidence_digest: &c1.evidence_digest,
                proposer_id: "bot-prop",
                reviewer_id: "bot-reviewer",
                review_turn_id: &t1,
                checks: &["refs".to_string()],
                evidence_refs: &["call-verified-1".to_string()],
                counter_evidence: &[],
                unchecked: &[],
                verdict_raw: "auto_approve",
                evidence_verified: true,
            },
        );
        assert!(matches!(
            unknown_verdict,
            Err(af_desk_db::DbError::InvalidInput {
                code: "invalid_verdict",
                ..
            })
        ));

        let caller_cannot_promote_unverified = af_desk_server::self_improvement::project_improvement::apply_verified_refutation_outcome(
            &db,
            &pid_verify,
            &af_protocol::project_improvement::HostRefutationOutcome {
                report_id: rep_verify.clone(),
                candidate_id: c3.candidate_id.clone(),
                expected_revision: 2,
                base_sha: c3.base_sha.clone(),
                evidence_digest: c3.evidence_digest.clone(),
                proposer_id: "bot-prop".to_string(),
                reviewer_id: "bot-reviewer".to_string(),
                review_turn_id: t3.clone(),
                checks: vec!["refs".to_string()],
                evidence_refs: vec!["nonexistent-ref".to_string()],
                counter_evidence: vec![],
                unchecked: vec![],
                verdict: af_protocol::project_improvement::RefutationVerdict::Proceed,
            },
            true,
        )
        .expect("caller true cannot promote unverified");
        assert_eq!(
            caller_cannot_promote_unverified.verdict,
            af_protocol::project_improvement::RefutationVerdict::NeedsCheck
        );
        assert_eq!(
            caller_cannot_promote_unverified.reason_code.as_deref(),
            Some("evidence_unverified")
        );

        let drift = af_desk_server::self_improvement::project_improvement::apply_verified_refutation_outcome(
            &db,
            &pid_verify,
            &af_protocol::project_improvement::HostRefutationOutcome {
                report_id: rep_verify.clone(),
                candidate_id: c2.candidate_id.clone(),
                expected_revision: 2,
                base_sha: Some(commit_b_s.clone()),
                evidence_digest: c2.evidence_digest.clone(),
                proposer_id: "bot-prop".to_string(),
                reviewer_id: "bot-reviewer".to_string(),
                review_turn_id: t2.clone(),
                checks: vec!["refs".to_string()],
                evidence_refs: vec!["call-verified-1".to_string()],
                counter_evidence: vec![],
                unchecked: vec![],
                verdict: af_protocol::project_improvement::RefutationVerdict::Proceed,
            },
            true,
        )
        .expect("drift");
        assert_eq!(
            drift.verdict,
            af_protocol::project_improvement::RefutationVerdict::NeedsCheck
        );
        assert_eq!(drift.reason_code.as_deref(), Some("stale_base_sha"));

        let proceed_res = af_desk_server::self_improvement::project_improvement::apply_verified_refutation_outcome(
            &db,
            &pid_verify,
            &af_protocol::project_improvement::HostRefutationOutcome {
                report_id: rep_verify.clone(),
                candidate_id: c1.candidate_id.clone(),
                expected_revision: 2,
                base_sha: c1.base_sha.clone(),
                evidence_digest: c1.evidence_digest.clone(),
                proposer_id: "bot-prop".to_string(),
                reviewer_id: "bot-reviewer".to_string(),
                review_turn_id: t1.clone(),
                checks: vec![
                    "evidence_refs".to_string(),
                    "scope_check".to_string(),
                    "report_consistency".to_string(),
                ],
                evidence_refs: vec!["call-verified-1".to_string()],
                counter_evidence: vec![],
                unchecked: vec![],
                verdict: af_protocol::project_improvement::RefutationVerdict::Proceed,
            },
            true,
        )
        .expect("proceed");
        assert_eq!(
            proceed_res.verdict,
            af_protocol::project_improvement::RefutationVerdict::Proceed
        );
        assert_eq!(proceed_res.reason_code, None);

        let rev2_replay_after_finalize = af_desk_server::self_improvement::project_improvement::apply_verified_refutation_outcome(
            &db,
            &pid_verify,
            &af_protocol::project_improvement::HostRefutationOutcome {
                report_id: rep_verify.clone(),
                candidate_id: c1.candidate_id.clone(),
                expected_revision: 2,
                base_sha: c1.base_sha.clone(),
                evidence_digest: c1.evidence_digest.clone(),
                proposer_id: "bot-prop".to_string(),
                reviewer_id: "bot-reviewer".to_string(),
                review_turn_id: t1,
                checks: vec!["refs".to_string()],
                evidence_refs: vec!["call-verified-1".to_string()],
                counter_evidence: vec!["too late".to_string()],
                unchecked: vec![],
                verdict: af_protocol::project_improvement::RefutationVerdict::Keep,
            },
            true,
        );
        assert!(matches!(
            rev2_replay_after_finalize,
            Err(af_desk_db::DbError::Conflict {
                code: "stale_report",
                ..
            })
        ));
    })
    .await
    .expect("join verify");

    let (st_after, after) = http_req(
        port,
        Method::GET,
        &format!("/api/projects/{project_id}/self-improvement/reports/{report_id}"),
        None,
    )
    .await;
    assert_eq!(st_after, StatusCode::OK, "{after}");
    assert_eq!(after["revision"], 2);
    assert_eq!(after["candidates"][0]["verdict"], "proceed");
    assert_eq!(after["candidates"][1]["verdict"], "needs_check");
    assert_eq!(after["candidates"][1]["reasonCode"], "stale_base_sha");
    assert_eq!(after["candidates"][2]["verdict"], "needs_check");
    assert_eq!(after["candidates"][2]["reasonCode"], "evidence_unverified");

    let db_path_bump = db_path.clone();
    let pid_bump = project_id.clone();
    let rep_bump = report_id.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_path_bump, None).expect("open db");
        let current = db
            .get_improvement_report(&pid_bump, &rep_bump)
            .expect("get before bump");
        let next_cands: Vec<_> = current
            .candidates
            .iter()
            .map(|c| af_desk_db::write_bots::CreateImprovementCandidateDbInput {
                candidate_id: c.candidate_id.clone(),
                check_scope: c.check_scope.clone(),
                check_key: c.check_key.clone(),
                action_kind: c.action_kind.clone(),
                target: c.target.clone(),
                task: c.task.clone(),
                risk: c.risk,
                base_sha: if c.check_scope == "coding" {
                    Some(commit_b.to_string())
                } else {
                    None
                },
                evidence_digest: c.evidence_digest.clone(),
                measurement_ids: c.measurement_ids.clone(),
                evidence_refs: c.evidence_refs.clone(),
                verified_evidence: c.verified_evidence.clone(),
                proposal_turn_id: c.proposal_turn_id.clone(),
                proposer_id: c.proposer_id.clone(),
                reason_code: None,
            })
            .collect();
        let bumped = {
            let next_rev = 3i64;
            db.with_write_tx(|tx| {
                let changed = tx.execute(
                    "UPDATE improvement_reports \
                     SET revision = ?1, status_code = 'ready', base_sha = ?2, evidence_digest = ?3, selected_candidate_id = NULL, updated_at = 3000 \
                     WHERE report_id = ?4 AND project_id = ?5 AND revision = 2",
                    af_desk_db::rusqlite::params![
                        next_rev,
                        commit_b,
                        current.evidence_digest,
                        rep_bump,
                        pid_bump,
                    ],
                )?;
                assert_eq!(changed, 1);
                for cand in &next_cands {
                    let mids = serde_json::to_string(&cand.measurement_ids).unwrap();
                    let erefs = serde_json::to_string(&cand.evidence_refs).unwrap();
                    let vev = serde_json::to_string(&cand.verified_evidence).unwrap();
                    tx.execute(
                        "INSERT INTO improvement_candidates (report_id, revision, candidate_id, check_scope, check_key, action_kind, target, task, risk, base_sha, evidence_digest, measurement_ids_json, evidence_refs_json, verified_evidence_json, proposal_turn_id, proposer_id, verdict, reason_code, created_at, updated_at) \
                         VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, 'needs_check', 'revision_changed', 3000, 3000)",
                        af_desk_db::rusqlite::params![
                            rep_bump,
                            next_rev,
                            cand.candidate_id,
                            cand.check_scope,
                            cand.check_key,
                            cand.action_kind,
                            cand.target,
                            cand.task,
                            cand.risk.as_str(),
                            cand.base_sha.as_deref(),
                            cand.evidence_digest,
                            mids,
                            erefs,
                            vev,
                            cand.proposal_turn_id.as_deref(),
                            cand.proposer_id,
                        ],
                    )?;
                }
                Ok(())
            })
            .expect("bump revision for test");
            db.get_improvement_report(&pid_bump, &rep_bump)
                .expect("get bumped rev3")
        };
        assert_eq!(bumped.revision, 3);
        assert_eq!(bumped.selected_candidate_id, None);
        for c in &bumped.candidates {
            assert_eq!(
                c.verdict,
                af_protocol::project_improvement::RefutationVerdict::NeedsCheck
            );
            assert_eq!(c.reason_code.as_deref(), Some("revision_changed"));
            assert_eq!(c.reviewer_id, None);
            assert_eq!(c.review_turn_id, None);
        }
    })
    .await
    .expect("join bump");

    let db_path_del = db_path.clone();
    let pid_del = project_id.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_path_del, None).expect("open db");
        db.with_write_tx(|tx| {
            tx.execute(
                "DELETE FROM bot_chat_messages WHERE message_id = ?1",
                [&msg_id_del],
            )?;
            Ok(())
        })
        .expect("delete source message");
        let invalidated = db
            .get_improvement_report(&pid_del, &msgref_rid)
            .expect("get invalidated report");
        assert!(invalidated.source_evidence_invalidated);
        for c in &invalidated.candidates {
            assert_eq!(
                c.verdict,
                af_protocol::project_improvement::RefutationVerdict::NeedsCheck
            );
            assert_eq!(c.reason_code.as_deref(), Some("source_evidence_deleted"));
        }
        let refute_after_del =
            db.start_improvement_refutation(af_desk_db::write_bots::StartRefutationDbInput {
                project_id: &pid_del,
                report_id: &msgref_rid,
                candidate_id: "cand-1",
                expected_revision: 1,
                client_message_id: "cm-ref-after-del",
                preferred_reviewer_id: None,
            });
        assert!(matches!(
            refute_after_del,
            Err(af_desk_db::DbError::Conflict {
                code: "stale_report",
                ..
            })
        ));
    })
    .await
    .expect("join source delete");

    let db_path_r3 = db_path.clone();
    let pid_r3 = project_id.clone();
    let soul_sha_r3 = soul_sha.to_string();
    let r3_report_payload = json!({
        "schema": "improvement-report/1",
        "projectId": project_id,
        "commit": null,
        "asOfMs": 1798416000000i64,
        "coverage": [],
        "measurements": [
            {
                "id": "m-r3-tool",
                "projectId": project_id,
                "check": "tools",
                "target": "read_file",
                "metric": "duration_sum",
                "unit": "ms",
                "lowerIsBetter": true,
                "before": {
                    "commit": null,
                    "environment": "lab-a",
                    "inputDigest": soul_sha_r3,
                    "value": 42.0,
                    "samples": 1,
                    "evidenceRefs": ["call-verified-1"]
                },
                "after": null,
                "improvement": null,
                "improvementPct": null,
                "reproduce": ["replay-1"],
                "rollback": "none",
                "verifiedScope": ["conv-1"],
                "unverifiedScope": []
            },
            {
                "id": "m-r3-coding-nocommit",
                "projectId": project_id,
                "check": "tests",
                "target": "suite-b",
                "metric": "test_total",
                "unit": "ms",
                "lowerIsBetter": true,
                "before": {
                    "commit": null,
                    "environment": "lab-a",
                    "inputDigest": soul_sha_r3,
                    "value": 100.0,
                    "samples": 1,
                    "evidenceRefs": ["deleg-pass-1"]
                },
                "after": null,
                "improvement": null,
                "improvementPct": null,
                "reproduce": ["replay-2"],
                "rollback": "none",
                "verifiedScope": [],
                "unverifiedScope": []
            }
        ],
        "findings": [
            { "check": "tools", "target": "read_file", "measurementIds": ["m-r3-tool"], "reasonCode": "slow_tool" },
            { "check": "tests", "target": "suite-b", "measurementIds": ["m-r3-coding-nocommit"], "reasonCode": "slow_tests" }
        ],
        "gaps": []
    });
    let (st_r3_create, r3_created) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/reports"),
        Some(json!({
            "botId": "bot-prop",
            "conversationId": "conv-1",
            "clientMessageId": "cm-report-r3",
            "report": r3_report_payload
        })),
    )
    .await;
    assert_eq!(st_r3_create, StatusCode::CREATED, "{r3_created}");
    let r3_report_id = r3_created["reportId"].as_str().unwrap().to_string();

    let r3_rid_q = r3_report_id.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_path_r3, None).expect("open db");
        db.with_write_tx(|tx| {
            tx.execute(
                "INSERT OR REPLACE INTO rate_limit_windows (account_id, provider, auth_generation, window_id, status, used_percent, resets_at, observed_at, observation_source) \
                 VALUES ('default:codex', 'codex', 0, '5h', 'limited', 100.0, '2099-01-01T00:00:00Z', ?1, 'synthetic')",
                [chrono::Utc::now().to_rfc3339()],
            )?;
            Ok(())
        })
        .expect("seed limited quota window");
        let blocked_limited = db.start_improvement_refutation(
            af_desk_db::write_bots::StartRefutationDbInput {
                project_id: &pid_r3,
                report_id: &r3_rid_q,
                candidate_id: "cand-1",
                expected_revision: 1,
                client_message_id: "cm-quota-limited",
                preferred_reviewer_id: Some("bot-reviewer"),
            },
        );
        assert!(matches!(
            blocked_limited,
            Err(af_desk_db::DbError::Conflict {
                code: "reviewer_unavailable",
                ..
            })
        ));
    })
    .await
    .expect("join quota limited check");

    let (st_quota_http, quota_http) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/reports/{r3_report_id}/refute"),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-quota-limited-http"
        })),
    )
    .await;
    assert_eq!(st_quota_http, StatusCode::CONFLICT, "{quota_http}");
    assert_eq!(quota_http["error"]["code"], "reviewer_unavailable");

    let db_path_r3q = db_path.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_path_r3q, None).expect("open db");
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE rate_limit_windows SET status = 'stale', used_percent = 10.0 WHERE account_id = 'default:codex'",
                [],
            )?;
            Ok(())
        })
        .expect("set stale quota window");
    })
    .await
    .expect("join stale quota setup");

    let (st_stale_q, stale_q) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/reports/{r3_report_id}/refute"),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-quota-stale-http"
        })),
    )
    .await;
    assert_eq!(st_stale_q, StatusCode::CONFLICT, "{stale_q}");
    assert_eq!(stale_q["error"]["code"], "reviewer_unavailable");

    let db_path_r3rest = db_path.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_path_r3rest, None).expect("open db");
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE rate_limit_windows SET status = 'restricted', used_percent = 50.0 WHERE account_id = 'default:codex'",
                [],
            )?;
            Ok(())
        })
        .expect("set restricted quota window");
    })
    .await
    .expect("join restricted quota setup");

    let (st_rest_q, rest_q) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/reports/{r3_report_id}/refute"),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-quota-restricted-http"
        })),
    )
    .await;
    assert_eq!(st_rest_q, StatusCode::CONFLICT, "{rest_q}");
    assert_eq!(rest_q["error"]["code"], "reviewer_unavailable");

    let db_path_r3acc = db_path.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_path_r3acc, None).expect("open db");
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE rate_limit_windows SET status = 'expired' WHERE account_id = 'default:codex'",
                [],
            )?;
            Ok(())
        })
        .expect("set expired quota window");
    })
    .await
    .expect("join expired quota setup");

    let (st_exp_q, exp_q) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/reports/{r3_report_id}/refute"),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-quota-expired-http"
        })),
    )
    .await;
    assert_eq!(st_exp_q, StatusCode::CONFLICT, "{exp_q}");
    assert_eq!(exp_q["error"]["code"], "reviewer_unavailable");

    let db_path_r3ok = db_path.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_path_r3ok, None).expect("open db");
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE rate_limit_windows SET status = 'warning', used_percent = 50.0, resets_at = '2099-01-01T00:00:00Z', observed_at = ?1 WHERE account_id = 'default:codex'",
                [chrono::Utc::now().to_rfc3339()],
            )?;
            Ok(())
        })
        .expect("set healthy warning quota window");
    })
    .await
    .expect("join healthy warning quota setup");

    handle.set_test_improvement_reviewer_runner(Some(std::sync::Arc::new(
        ScriptedReviewerRunner {
            result: std::sync::Mutex::new(Ok(json!({
                "verdict": "reject",
                "counterexample": "cold cache artifact",
                "checks": ["reviewer_counter"],
                "evidenceRefs": ["call-verified-1"]
            })
            .to_string())),
        },
    )));
    let (st_reject, reject_res) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/reports/{r3_report_id}/refute"),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-r3-reject"
        })),
    )
    .await;
    assert_eq!(st_reject, StatusCode::ACCEPTED, "{reject_res}");

    let mut r3_settled = Value::Null;
    for _ in 0..80 {
        let (st_poll, polled) = http_req(
            port,
            Method::GET,
            &format!("/api/projects/{project_id}/self-improvement/reports/{r3_report_id}"),
            None,
        )
        .await;
        assert_eq!(st_poll, StatusCode::OK, "{polled}");
        if polled["candidates"][0]["reasonCode"].as_str() != Some("refutation_running") {
            r3_settled = polled;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(
        r3_settled["candidates"][0]["verdict"], "keep",
        "{r3_settled}"
    );
    assert_eq!(
        r3_settled["candidates"][0]["reasonCode"], "counter_evidence_found",
        "{r3_settled}"
    );

    handle.set_test_improvement_reviewer_runner(Some(std::sync::Arc::new(
        ScriptedReviewerRunner {
            result: std::sync::Mutex::new(Ok(json!({
                "verdict": "proceed",
                "checks": ["evidence_refs", "scope_check", "report_consistency", "head_commit"],
                "evidenceRefs": ["deleg-pass-1"]
            })
            .to_string())),
        },
    )));
    let (st_nocommit_ref, nocommit_ref) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/reports/{r3_report_id}/refute"),
        Some(json!({
            "candidateId": "cand-2",
            "expectedRevision": 1,
            "clientMessageId": "cm-r3-nocommit"
        })),
    )
    .await;
    assert_eq!(st_nocommit_ref, StatusCode::ACCEPTED, "{nocommit_ref}");
    let mut nocommit_settled = Value::Null;
    for _ in 0..80 {
        let (st_poll, polled) = http_req(
            port,
            Method::GET,
            &format!("/api/projects/{project_id}/self-improvement/reports/{r3_report_id}"),
            None,
        )
        .await;
        assert_eq!(st_poll, StatusCode::OK, "{polled}");
        if polled["candidates"][1]["reasonCode"].as_str() != Some("refutation_running") {
            nocommit_settled = polled;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(
        nocommit_settled["candidates"][1]["verdict"], "needs_check",
        "{nocommit_settled}"
    );
    assert_eq!(
        nocommit_settled["candidates"][1]["reasonCode"], "missing_commit",
        "{nocommit_settled}"
    );

    let (st_fail_create, fail_created) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/reports"),
        Some(json!({
            "botId": "bot-prop",
            "conversationId": "conv-1",
            "clientMessageId": "cm-report-r3-fail",
            "report": r3_report_payload
        })),
    )
    .await;
    assert_eq!(st_fail_create, StatusCode::CREATED, "{fail_created}");
    let fail_report_id = fail_created["reportId"].as_str().unwrap().to_string();

    handle.set_test_improvement_reviewer_runner(Some(std::sync::Arc::new(
        ScriptedReviewerRunner {
            result: std::sync::Mutex::new(Ok("not-json-at-all".to_string())),
        },
    )));
    let (st_bad_json, bad_json_res) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/reports/{fail_report_id}/refute"),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-r3-bad-json"
        })),
    )
    .await;
    assert_eq!(st_bad_json, StatusCode::ACCEPTED, "{bad_json_res}");

    let mut bad_json_settled = Value::Null;
    for _ in 0..80 {
        let (st_poll, polled) = http_req(
            port,
            Method::GET,
            &format!("/api/projects/{project_id}/self-improvement/reports/{fail_report_id}"),
            None,
        )
        .await;
        assert_eq!(st_poll, StatusCode::OK, "{polled}");
        if polled["candidates"][0]["reasonCode"].as_str() != Some("refutation_running") {
            bad_json_settled = polled;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(
        bad_json_settled["candidates"][0]["verdict"], "needs_check",
        "{bad_json_settled}"
    );
    assert_eq!(
        bad_json_settled["candidates"][0]["reasonCode"], "reviewer_execution_failed",
        "{bad_json_settled}"
    );

    handle.set_test_improvement_reviewer_runner(None);
    let (st_real_fail, real_fail_res) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/reports/{fail_report_id}/refute"),
        Some(json!({
            "candidateId": "cand-2",
            "expectedRevision": 1,
            "clientMessageId": "cm-r3-real-runner-err"
        })),
    )
    .await;
    assert_eq!(st_real_fail, StatusCode::ACCEPTED, "{real_fail_res}");

    let mut real_fail_settled = Value::Null;
    for _ in 0..80 {
        let (st_poll, polled) = http_req(
            port,
            Method::GET,
            &format!("/api/projects/{project_id}/self-improvement/reports/{fail_report_id}"),
            None,
        )
        .await;
        assert_eq!(st_poll, StatusCode::OK, "{polled}");
        if polled["candidates"][1]["reasonCode"].as_str() != Some("refutation_running") {
            real_fail_settled = polled;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(
        real_fail_settled["candidates"][1]["verdict"], "needs_check",
        "{real_fail_settled}"
    );
    assert_eq!(
        real_fail_settled["candidates"][1]["reasonCode"], "reviewer_execution_failed",
        "{real_fail_settled}"
    );

    let db_path_r3_missing_acc = db_path.clone();
    let pid_missing_acc = project_id.clone();
    let rep_missing_acc = fail_report_id.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_path_r3_missing_acc, None).expect("open db");
        let r3_rec = db
            .get_improvement_report(&pid_missing_acc, &r3_report_id)
            .expect("get r3 report");
        assert_eq!(
            r3_rec.candidates[0].counter_evidence.as_deref(),
            Some(&["cold cache artifact".to_string()][..])
        );
        db.with_conn(|conn| {
            conn.execute_batch("PRAGMA foreign_keys = OFF;")?;
            conn.execute(
                "UPDATE provider_bindings SET account_id = 'missing-acc' WHERE binding_id = 'bind-rev-1'",
                [],
            )?;
            conn.execute_batch("PRAGMA foreign_keys = ON;")?;
            Ok(())
        })
        .expect("point binding to missing account");
        let missing_acc_res = db.start_improvement_refutation(
            af_desk_db::write_bots::StartRefutationDbInput {
                project_id: &pid_missing_acc,
                report_id: &rep_missing_acc,
                candidate_id: "cand-1",
                expected_revision: 1,
                client_message_id: "cm-r3-missing-acc",
                preferred_reviewer_id: Some("bot-reviewer"),
            },
        );
        assert!(matches!(
            missing_acc_res,
            Err(af_desk_db::DbError::Conflict {
                code: "reviewer_unavailable",
                ..
            })
        ));
    })
    .await
    .expect("join missing account check");

    handle.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn improvement_refutation() {
    run_improvement_refutation_scenario(false).await;
}

#[tokio::test]
async fn improvement_refutation_class_b_off() {
    if std::env::var_os("AFDESK_B_OFF").as_deref() != Some(std::ffi::OsStr::new("1")) {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .env("AFDESK_B_OFF", "1")
            .args(["--exact", "improvement_refutation_class_b_off"])
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    run_improvement_refutation_scenario(true).await;
}

#[tokio::test]
async fn improvement_refutation_r3_fixes() {
    use af_desk_server::self_improvement::project_improvement::{
        ReviewerTurnFuture, parse_reviewer_verdict_json,
    };

    for bad_json in [
        r#"{"verdict":"proceed","unchecked":"failed","checks":["c1"],"evidenceRefs":["e1"]}"#,
        r#"{"verdict":"proceed","unchecked":null,"checks":["c1"],"evidenceRefs":["e1"]}"#,
        r#"{"verdict":"proceed","unchecked":[1],"checks":["c1"],"evidenceRefs":["e1"]}"#,
        r#"{"verdict":"proceed","evidenceRefs":"deleg-1","checks":["c1"]}"#,
        r#"{"verdict":"proceed","evidenceRefs":[42],"checks":["c1"]}"#,
        r#"{"verdict":"proceed","counterexample":123,"checks":["c1"],"evidenceRefs":["e1"]}"#,
        r#"{"verdict":"proceed","counterEvidence":"nope","checks":["c1"],"evidenceRefs":["e1"]}"#,
        r#"{"verdict":"proceed","checks":"ok","evidenceRefs":["e1"]}"#,
        r#"{"verdict":"proceed","reasonCode":true,"checks":["c1"],"evidenceRefs":["e1"]}"#,
        r#"{"verdict":"proceed","checks":["c1"]}"#,
        r#"{"verdict":"proceed","evidenceRefs":["e1"]}"#,
        r#"{"verdict":"proceed","checks":[],"evidenceRefs":["e1"]}"#,
        r#"{"verdict":"proceed","checks":["c1"],"evidenceRefs":[]}"#,
    ] {
        assert!(
            parse_reviewer_verdict_json(bad_json).is_err(),
            "expected parse error for {bad_json}"
        );
    }

    let ok_parsed = parse_reviewer_verdict_json(
        r#"{"verdict":"proceed","checks":["c1"],"unchecked":[],"evidenceRefs":["deleg-1"],"counterexample":null,"reasonCode":null}"#,
    )
    .expect("valid verdict JSON");
    assert_eq!(
        ok_parsed.verdict,
        af_protocol::project_improvement::RefutationVerdict::Proceed
    );

    let root = unique_temp_dir("impr-r3-fixes");
    let data_dir = root.join("data");
    let lock_dir = root.join("locks");
    let project_dir = root.join("repo");
    fs::create_dir_all(&data_dir).expect("create data dir");
    fs::create_dir_all(&project_dir).expect("create project dir");

    let run_git = |args: &[&str]| -> String {
        let out = af_desk_server::git_env::git_std_command()
            .arg("-C")
            .arg(&project_dir)
            .args(args)
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    run_git(&["init", "-b", "main"]);
    fs::write(project_dir.join("a.txt"), "one\n").expect("write a");
    run_git(&["add", "a.txt"]);
    run_git(&["commit", "-m", "initial"]);
    let commit_a = run_git(&["rev-parse", "HEAD"]);

    fs::write(
        data_dir.join("settings.json"),
        serde_json::to_string(&json!({
            "providers": { "disabled": ["claude", "codex", "cursor", "gemini"] },
            "selfImprovement": { "enabled": true, "proposalMode": "draft_only" }
        }))
        .expect("serialize"),
    )
    .expect("write settings");

    let handle = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let port = handle.port();

    let (st_proj, created_proj) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "R3 Fixes Repo",
            "path": project_dir.display().to_string(),
            "projectMode": "coding"
        })),
    )
    .await;
    assert_eq!(st_proj, StatusCode::CREATED, "{created_proj}");
    let project_id = created_proj["project"]["id"].as_str().unwrap().to_string();

    let db_path = data_dir.join("agentflow.db");
    let soul_sha = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let pid_seed = project_id.clone();
    let commit_a_seed = commit_a.clone();
    let db_path_seed = db_path.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_path_seed, None).expect("open db");
        let good_tests_receipt = json!({
            "headCommitSha": commit_a_seed,
            "kind": "tests",
            "target": "suite-a",
            "samples": 1,
            "passed": true,
            "durationMs": 100.0,
            "checks": [{ "kind": "tests", "target": "suite-a", "samples": 1, "passed": true, "durationMs": 100.0 }]
        })
        .to_string();
        let bad_tests_bool = json!({
            "headCommitSha": commit_a_seed,
            "kind": "tests",
            "passed": true,
            "checks": [{ "kind": "tests", "passed": false }]
        })
        .to_string();
        let bad_tests_status = json!({
            "headCommitSha": commit_a_seed,
            "kind": "tests",
            "passed": true,
            "checks": [{ "kind": "tests", "status": "failed" }]
        })
        .to_string();
        let bad_tests_sibling = json!({
            "headCommitSha": commit_a_seed,
            "kind": "tests",
            "passed": true,
            "checks": [
                { "kind": "tests", "passed": true },
                { "kind": "lint", "status": "failed" }
            ]
        })
        .to_string();
        let good_ci_receipt = json!({
            "headCommitSha": commit_a_seed,
            "kind": "ci",
            "passed": true,
            "checks": [{ "kind": "ci", "passed": true }]
        })
        .to_string();
        let bad_ci_bool = json!({
            "headCommitSha": commit_a_seed,
            "kind": "ci",
            "passed": true,
            "checks": [{ "kind": "ci", "passed": false }]
        })
        .to_string();
        let bad_ci_status = json!({
            "headCommitSha": commit_a_seed,
            "kind": "ci",
            "passed": true,
            "checks": [{ "kind": "ci", "status": "error" }]
        })
        .to_string();
        db.with_write_tx(|tx| {
            tx.execute(
                "INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, autonomy_level, exec_tier, binding_id, policy_epoch, state, created_at, updated_at) \
                 VALUES ('bot-prop', 'bot-prop', 'Proposer', 'specialist', 'reviewer', ?1, 0, 1, NULL, 1, 'active', 1000, 1000)",
                [soul_sha],
            )?;
            tx.execute(
                "INSERT INTO provider_bindings (binding_id, harness, model, auth_mode) \
                 VALUES ('bind-rev-1', 'codex', 'gpt-5', 'host_cli_login')",
                [],
            )?;
            tx.execute(
                "INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, autonomy_level, exec_tier, binding_id, policy_epoch, state, created_at, updated_at) \
                 VALUES ('bot-reviewer', 'bot-reviewer', 'Independent Reviewer', 'specialist', 'reviewer', ?1, 0, 1, 'bind-rev-1', 1, 'active', 1001, 1001)",
                [soul_sha],
            )?;
            tx.execute(
                "INSERT INTO desk_flags (key, value, updated_at) VALUES ('bot_project_id:bot-reviewer', ?1, 1001)",
                [&pid_seed],
            )?;
            tx.execute(
                "INSERT INTO bot_conversations (conversation_id, bot_id, title, created_at, updated_at) \
                 VALUES ('conv-1', 'bot-prop', 'Improvement', 1000, 1000)",
                [],
            )?;
            tx.execute(
                "INSERT INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, linked_project_id, tool_events_json, phase, created_at) \
                 VALUES ('msg-tools', 'conv-1', 'bot-prop', 1, 'assistant', 'tool output', ?1, '[{\"callId\":\"call-verified-1\",\"tool\":\"read_file\",\"status\":\"done\",\"durationMs\":42}]', 'done', 1001)",
                [&pid_seed],
            )?;
            for (idx, (id, receipt)) in [
                ("deleg-tests-good", good_tests_receipt),
                ("deleg-tests-bad-bool", bad_tests_bool),
                ("deleg-tests-bad-status", bad_tests_status),
                ("deleg-tests-bad-sibling", bad_tests_sibling),
                ("deleg-ci-good", good_ci_receipt),
                ("deleg-ci-bad-bool", bad_ci_bool),
                ("deleg-ci-bad-status", bad_ci_status),
            ]
            .into_iter()
            .enumerate()
            {
                let req_id = format!("req-r3-{idx}");
                let run_id = format!("run-r3-{idx}");
                let af_run_id = format!("afrun-r3-{idx}");
                let key = format!("k-r3-{idx}");
                tx.execute(
                    "INSERT INTO af_delegations (delegation_id, request_id, bot_id, run_id, step_id, repo_id, task_sha256, repeat_failed_task_key, taint, af_run_id, status, observed_at, receipt_json) \
                     VALUES (?1, ?2, 'bot-prop', ?3, 'step-1', ?4, 'cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc', ?5, 0, ?6, 'DONE_VERIFIED', 1005, ?7)",
                    af_desk_db::rusqlite::params![id, req_id, run_id, &pid_seed, key, af_run_id, receipt],
                )?;
            }
            Ok(())
        })
        .expect("seed r3 fixtures");

        assert!(
            db.has_verified_project_evidence_ref_for_check(
                &pid_seed,
                "bot-prop",
                "conv-1",
                "tests",
                "deleg-tests-good",
                Some(&commit_a_seed),
            )
            .expect("check tests good")
        );
        for bad_ref in [
            "deleg-tests-bad-bool",
            "deleg-tests-bad-status",
            "deleg-tests-bad-sibling",
        ] {
            assert!(
                !db.has_verified_project_evidence_ref_for_check(
                    &pid_seed,
                    "bot-prop",
                    "conv-1",
                    "tests",
                    bad_ref,
                    Some(&commit_a_seed),
                )
                .expect("check tests bad"),
                "expected {bad_ref} to fail"
            );
        }
        assert!(
            db.has_verified_project_evidence_ref_for_check(
                &pid_seed,
                "bot-prop",
                "conv-1",
                "ci",
                "deleg-ci-good",
                Some(&commit_a_seed),
            )
            .expect("check ci good")
        );
        for bad_ref in ["deleg-ci-bad-bool", "deleg-ci-bad-status"] {
            assert!(
                !db.has_verified_project_evidence_ref_for_check(
                    &pid_seed,
                    "bot-prop",
                    "conv-1",
                    "ci",
                    bad_ref,
                    Some(&commit_a_seed),
                )
                .expect("check ci bad"),
                "expected {bad_ref} to fail"
            );
        }
    })
    .await
    .expect("join M4 checks");

    let make_report_payload = |commit_val: Option<&str>| {
        json!({
            "schema": "improvement-report/1",
            "projectId": project_id,
            "commit": commit_val,
            "asOfMs": 1798416000000i64,
            "coverage": [],
            "measurements": [
                {
                    "id": "m-test-1",
                    "projectId": project_id,
                    "check": "tests",
                    "target": "suite-a",
                    "metric": "test_total",
                    "unit": "ms",
                    "lowerIsBetter": true,
                    "before": {
                        "commit": commit_val,
                        "environment": "lab-a",
                        "inputDigest": soul_sha,
                        "value": 100.0,
                        "samples": 1,
                        "evidenceRefs": ["deleg-tests-good"]
                    },
                    "after": null,
                    "improvement": null,
                    "improvementPct": null,
                    "reproduce": ["replay-1"],
                    "rollback": "none",
                    "verifiedScope": ["suite-a"],
                    "unverifiedScope": []
                },
                {
                    "id": "m-tool-1",
                    "projectId": project_id,
                    "check": "tools",
                    "target": "read_file",
                    "metric": "duration_sum",
                    "unit": "ms",
                    "lowerIsBetter": true,
                    "before": {
                        "commit": null,
                        "environment": "lab-a",
                        "inputDigest": soul_sha,
                        "value": 42.0,
                        "samples": 1,
                        "evidenceRefs": ["call-verified-1"]
                    },
                    "after": null,
                    "improvement": null,
                    "improvementPct": null,
                    "reproduce": ["replay-2"],
                    "rollback": "none",
                    "verifiedScope": ["conv-1"],
                    "unverifiedScope": []
                }
            ],
            "findings": [
                { "check": "tests", "target": "suite-a", "measurementIds": ["m-test-1"], "reasonCode": "slow_tests" },
                { "check": "tools", "target": "read_file", "measurementIds": ["m-tool-1"], "reasonCode": "slow_tool" }
            ],
            "gaps": []
        })
    };

    let (st_rep1, rep1) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/reports"),
        Some(json!({
            "botId": "bot-prop",
            "conversationId": "conv-1",
            "clientMessageId": "cm-r3-rep-1",
            "report": make_report_payload(Some(&commit_a))
        })),
    )
    .await;
    assert_eq!(st_rep1, StatusCode::CREATED, "{rep1}");
    let rep1_id = rep1["reportId"].as_str().unwrap().to_string();

    let db_path_m3 = db_path.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_path_m3, None).expect("open db");
        db.with_write_tx(|tx| {
            let now_rfc3339 = chrono::Utc::now().to_rfc3339();
            tx.execute(
                "INSERT INTO rate_limit_windows (account_id, provider, auth_generation, window_id, status, used_percent, resets_at, observed_at, observation_source) \
                 VALUES ('default:codex', 'codex', 0, '5h', 'stale', 10.0, '2099-01-01T00:00:00Z', ?1, 'synthetic')",
                [&now_rfc3339],
            )?;
            tx.execute(
                "INSERT INTO rate_limit_windows (account_id, provider, auth_generation, window_id, status, used_percent, resets_at, observed_at, observation_source) \
                 VALUES ('default:codex', 'codex', 0, '7d', 'expired', 20.0, '2020-01-01T00:00:00Z', ?1, 'synthetic')",
                [&now_rfc3339],
            )?;
            Ok(())
        })
        .expect("seed stale+expired quota windows");
    })
    .await
    .expect("join M3 seed");

    let (st_m3_blocked, m3_blocked) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/reports/{rep1_id}/refute"),
        Some(json!({
            "candidateId": "cand-2",
            "expectedRevision": 1,
            "clientMessageId": "cm-m3-stale-expired"
        })),
    )
    .await;
    assert_eq!(st_m3_blocked, StatusCode::CONFLICT, "{m3_blocked}");
    assert_eq!(m3_blocked["error"]["code"], "reviewer_unavailable");

    let db_path_m3_ok = db_path.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_path_m3_ok, None).expect("open db");
        db.with_write_tx(|tx| {
            tx.execute(
                "INSERT INTO rate_limit_windows (account_id, provider, auth_generation, window_id, status, used_percent, resets_at, observed_at, observation_source) \
                 VALUES ('default:codex', 'codex', 0, 'daily', 'ok', 10.0, '2099-01-01T00:00:00Z', ?1, 'synthetic')",
                [chrono::Utc::now().to_rfc3339()],
            )?;
            Ok(())
        })
        .expect("seed fresh ok quota window");
    })
    .await
    .expect("join M3 ok seed");

    struct MutatingRunner {
        action: std::sync::Mutex<Option<Box<dyn FnOnce() + Send>>>,
        reply: String,
    }
    impl af_desk_server::self_improvement::project_improvement::ImprovementReviewerRunner
        for MutatingRunner
    {
        fn run_review<'a>(
            &'a self,
            _project_id: &'a str,
            _reviewer_bot_id: &'a str,
            _review_turn_id: &'a str,
            _prompt: &'a str,
            _timeout: Duration,
        ) -> ReviewerTurnFuture<'a> {
            if let Some(f) = self.action.lock().unwrap().take() {
                f();
            }
            let reply = self.reply.clone();
            Box::pin(async move { parse_reviewer_verdict_json(&reply) })
        }
    }

    handle.set_test_improvement_reviewer_runner(Some(std::sync::Arc::new(MutatingRunner {
        action: std::sync::Mutex::new(None),
        reply: r#"{"verdict":"proceed","unchecked":"failed","checks":["evidence_refs","scope_check","report_consistency"],"evidenceRefs":["call-verified-1"]}"#.to_string(),
    })));
    let (st_m1_ref, m1_ref) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/reports/{rep1_id}/refute"),
        Some(json!({
            "candidateId": "cand-2",
            "expectedRevision": 1,
            "clientMessageId": "cm-m1-bad-unchecked"
        })),
    )
    .await;
    assert_eq!(st_m1_ref, StatusCode::ACCEPTED, "{m1_ref}");

    let mut m1_settled = Value::Null;
    for _ in 0..80 {
        let (st_poll, polled) = http_req(
            port,
            Method::GET,
            &format!("/api/projects/{project_id}/self-improvement/reports/{rep1_id}"),
            None,
        )
        .await;
        assert_eq!(st_poll, StatusCode::OK, "{polled}");
        if polled["candidates"][1]["reasonCode"].as_str() != Some("refutation_running") {
            m1_settled = polled;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(
        m1_settled["candidates"][1]["verdict"], "needs_check",
        "{m1_settled}"
    );
    assert_eq!(
        m1_settled["candidates"][1]["reasonCode"], "reviewer_execution_failed",
        "{m1_settled}"
    );

    let drift_repo_dir = project_dir.clone();
    handle.set_test_improvement_reviewer_runner(Some(std::sync::Arc::new(MutatingRunner {
        action: std::sync::Mutex::new(Some(Box::new(move || {
            fs::write(drift_repo_dir.join("a.txt"), "two\n").expect("write a2");
            for args in [vec!["add", "a.txt"], vec!["commit", "-m", "advance-head"]] {
                let out = af_desk_server::git_env::git_std_command()
                    .arg("-C")
                    .arg(&drift_repo_dir)
                    .args(&args)
                    .env("GIT_AUTHOR_NAME", "Test")
                    .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
                    .env("GIT_COMMITTER_NAME", "Test")
                    .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
                    .output()
                    .expect("advance git head");
                assert!(out.status.success());
            }
        }))),
        reply: r#"{"verdict":"proceed","checks":["evidence_refs","scope_check","report_consistency","head_commit"],"evidenceRefs":["deleg-tests-good"]}"#.to_string(),
    })));
    let (st_m2_drift, m2_drift) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/reports/{rep1_id}/refute"),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-m2-post-turn-drift"
        })),
    )
    .await;
    assert_eq!(st_m2_drift, StatusCode::ACCEPTED, "{m2_drift}");

    let mut m2_drift_settled = Value::Null;
    for _ in 0..80 {
        let (st_poll, polled) = http_req(
            port,
            Method::GET,
            &format!("/api/projects/{project_id}/self-improvement/reports/{rep1_id}"),
            None,
        )
        .await;
        assert_eq!(st_poll, StatusCode::OK, "{polled}");
        if polled["candidates"][0]["reasonCode"].as_str() != Some("refutation_running") {
            m2_drift_settled = polled;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(
        m2_drift_settled["candidates"][0]["verdict"], "needs_check",
        "{m2_drift_settled}"
    );
    assert_eq!(
        m2_drift_settled["candidates"][0]["reasonCode"], "stale_base_sha",
        "{m2_drift_settled}"
    );

    let commit_b = run_git(&["rev-parse", "HEAD"]);
    assert_ne!(commit_a, commit_b);
    let (st_rep2, rep2) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/reports"),
        Some(json!({
            "botId": "bot-prop",
            "conversationId": "conv-1",
            "clientMessageId": "cm-r3-rep-2",
            "report": make_report_payload(Some(&commit_b))
        })),
    )
    .await;
    assert_eq!(st_rep2, StatusCode::CREATED, "{rep2}");
    let rep2_id = rep2["reportId"].as_str().unwrap().to_string();

    let corrupt_repo_dir = project_dir.clone();
    handle.set_test_improvement_reviewer_runner(Some(std::sync::Arc::new(MutatingRunner {
        action: std::sync::Mutex::new(Some(Box::new(move || {
            fs::write(
                corrupt_repo_dir.join(".git/HEAD"),
                "ref: refs/heads/missing\n",
            )
            .expect("point HEAD to missing ref");
        }))),
        reply: r#"{"verdict":"proceed","checks":["evidence_refs","scope_check","report_consistency","head_commit"],"evidenceRefs":["deleg-tests-good"]}"#.to_string(),
    })));
    let (st_m2_unr, m2_unr) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/reports/{rep2_id}/refute"),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-m2-post-turn-unreadable"
        })),
    )
    .await;
    assert_eq!(st_m2_unr, StatusCode::ACCEPTED, "{m2_unr}");

    let mut m2_unr_settled = Value::Null;
    for _ in 0..80 {
        let (st_poll, polled) = http_req(
            port,
            Method::GET,
            &format!("/api/projects/{project_id}/self-improvement/reports/{rep2_id}"),
            None,
        )
        .await;
        assert_eq!(st_poll, StatusCode::OK, "{polled}");
        if polled["candidates"][0]["reasonCode"].as_str() != Some("refutation_running") {
            m2_unr_settled = polled;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(
        m2_unr_settled["candidates"][0]["verdict"], "needs_check",
        "{m2_unr_settled}"
    );
    assert_eq!(
        m2_unr_settled["candidates"][0]["reasonCode"], "head_unreadable",
        "{m2_unr_settled}"
    );

    let (st_rep3, rep3) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/reports"),
        Some(json!({
            "botId": "bot-prop",
            "conversationId": "conv-1",
            "clientMessageId": "cm-r3-rep-3",
            "report": make_report_payload(None)
        })),
    )
    .await;
    assert_eq!(st_rep3, StatusCode::CREATED, "{rep3}");
    let rep3_id = rep3["reportId"].as_str().unwrap().to_string();

    let db_path_m5_m1 = db_path.clone();
    let pid_m5_m1 = project_id.clone();
    let rep2_m5 = rep2_id.clone();
    let rep3_m1 = rep3_id.clone();
    let commit_b_m1 = commit_b.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_path_m5_m1, None).expect("open db");

        let old_turn = match db
            .start_improvement_refutation(af_desk_db::write_bots::StartRefutationDbInput {
                project_id: &pid_m5_m1,
                report_id: &rep2_m5,
                candidate_id: "cand-2",
                expected_revision: 1,
                client_message_id: "cm-m5-start-1",
                preferred_reviewer_id: Some("bot-reviewer"),
            })
            .expect("start m5 turn 1")
        {
            af_desk_db::write_bots::StartRefutationDbOutcome::Started { review_turn_id, .. } => {
                review_turn_id
            }
            _ => panic!("expected started"),
        };
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system time")
            .as_millis() as i64;
        let expired_ts =
            now_ms.saturating_sub(af_desk_db::write_bots::REFUTATION_LEASE_TIMEOUT_MS + 1_000);
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE improvement_candidates SET updated_at = ?1 WHERE report_id = ?2 AND candidate_id = 'cand-2'",
                af_desk_db::rusqlite::params![expired_ts, &rep2_m5],
            )?;
            Ok(())
        })
        .expect("backdate updated_at");

        let timed_out_rep = db
            .get_improvement_report(&pid_m5_m1, &rep2_m5)
            .expect("get timed out report");
        assert_eq!(
            timed_out_rep.candidates[1].verdict,
            af_protocol::project_improvement::RefutationVerdict::NeedsCheck
        );
        assert_eq!(
            timed_out_rep.candidates[1].reason_code.as_deref(),
            Some("refutation_timed_out")
        );

        let stale_apply = db.apply_host_refutation_result(
            af_desk_db::write_bots::ApplyHostRefutationDbInput {
                project_id: &pid_m5_m1,
                report_id: &rep2_m5,
                candidate_id: "cand-2",
                expected_revision: 1,
                base_sha: None,
                evidence_digest: &timed_out_rep.candidates[1].evidence_digest,
                proposer_id: "bot-prop",
                reviewer_id: "bot-reviewer",
                review_turn_id: &old_turn,
                checks: &["refs".to_string()],
                evidence_refs: &["call-verified-1".to_string()],
                counter_evidence: &[],
                unchecked: &[],
                verdict_raw: "proceed",
                evidence_verified: true,
            },
        );
        assert!(matches!(
            stale_apply,
            Err(af_desk_db::DbError::Conflict {
                code: "stale_report",
                ..
            })
        ));

        let new_turn = match db
            .start_improvement_refutation(af_desk_db::write_bots::StartRefutationDbInput {
                project_id: &pid_m5_m1,
                report_id: &rep2_m5,
                candidate_id: "cand-2",
                expected_revision: 1,
                client_message_id: "cm-m5-start-2",
                preferred_reviewer_id: Some("bot-reviewer"),
            })
            .expect("restart after lease timeout")
        {
            af_desk_db::write_bots::StartRefutationDbOutcome::Started { review_turn_id, .. } => {
                review_turn_id
            }
            _ => panic!("expected restarted"),
        };
        assert_ne!(old_turn, new_turn);

        let gen_unr = db
            .apply_host_refutation_result(af_desk_db::write_bots::ApplyHostRefutationDbInput {
                project_id: &pid_m5_m1,
                report_id: &rep2_m5,
                candidate_id: "cand-2",
                expected_revision: 1,
                base_sha: None,
                evidence_digest: &timed_out_rep.candidates[1].evidence_digest,
                proposer_id: "bot-prop",
                reviewer_id: "bot-reviewer",
                review_turn_id: &new_turn,
                checks: &["refs".to_string()],
                evidence_refs: &["call-verified-1".to_string()],
                counter_evidence: &[],
                unchecked: &["head_unreadable".to_string()],
                verdict_raw: "proceed",
                evidence_verified: true,
            })
            .expect("general head_unreadable ignored as structural code");
        assert_eq!(
            gen_unr.verdict,
            af_protocol::project_improvement::RefutationVerdict::NeedsCheck
        );
        assert_eq!(gen_unr.reason_code.as_deref(), Some("incomplete_refutation"));

        let rep3_rec = db
            .get_improvement_report(&pid_m5_m1, &rep3_m1)
            .expect("get rep3");
        let missing_turn = match db
            .start_improvement_refutation(af_desk_db::write_bots::StartRefutationDbInput {
                project_id: &pid_m5_m1,
                report_id: &rep3_m1,
                candidate_id: "cand-1",
                expected_revision: 1,
                client_message_id: "cm-m1-missing",
                preferred_reviewer_id: Some("bot-reviewer"),
            })
            .expect("start missing commit")
        {
            af_desk_db::write_bots::StartRefutationDbOutcome::Started { review_turn_id, .. } => {
                review_turn_id
            }
            _ => panic!("expected started"),
        };
        let missing_res = db
            .apply_host_refutation_result(af_desk_db::write_bots::ApplyHostRefutationDbInput {
                project_id: &pid_m5_m1,
                report_id: &rep3_m1,
                candidate_id: "cand-1",
                expected_revision: 1,
                base_sha: None,
                evidence_digest: &rep3_rec.candidates[0].evidence_digest,
                proposer_id: "bot-prop",
                reviewer_id: "bot-reviewer",
                review_turn_id: &missing_turn,
                checks: &["head_commit".to_string()],
                evidence_refs: &["deleg-tests-good".to_string()],
                counter_evidence: &["reviewer counterexample".to_string()],
                unchecked: &[],
                verdict_raw: "keep",
                evidence_verified: false,
            })
            .expect("missing commit precedence");
        assert_eq!(
            missing_res.verdict,
            af_protocol::project_improvement::RefutationVerdict::NeedsCheck
        );
        assert_eq!(missing_res.reason_code.as_deref(), Some("missing_commit"));

        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE improvement_candidates SET reason_code = 'refutation_running', review_turn_id = 'revturn_head_prec', reviewer_id = 'bot-reviewer', updated_at = ?1 WHERE report_id = ?2 AND candidate_id = 'cand-1'",
                af_desk_db::rusqlite::params![now_ms, &rep2_m5],
            )?;
            Ok(())
        })
        .expect("reopen rep2 cand-1 for head_unreadable precedence");
        let rep2_rec = db
            .get_improvement_report(&pid_m5_m1, &rep2_m5)
            .expect("get rep2");
        let unr_prec = db
            .apply_host_refutation_result(af_desk_db::write_bots::ApplyHostRefutationDbInput {
                project_id: &pid_m5_m1,
                report_id: &rep2_m5,
                candidate_id: "cand-1",
                expected_revision: 1,
                base_sha: Some(&commit_b_m1),
                evidence_digest: &rep2_rec.candidates[0].evidence_digest,
                proposer_id: "bot-prop",
                reviewer_id: "bot-reviewer",
                review_turn_id: "revturn_head_prec",
                checks: &["head_commit".to_string()],
                evidence_refs: &["deleg-tests-good".to_string()],
                counter_evidence: &["reviewer counterexample".to_string()],
                unchecked: &["head_unreadable".to_string()],
                verdict_raw: "keep",
                evidence_verified: true,
            })
            .expect("head unreadable precedence");
        assert_eq!(
            unr_prec.verdict,
            af_protocol::project_improvement::RefutationVerdict::NeedsCheck
        );
        assert_eq!(unr_prec.reason_code.as_deref(), Some("head_unreadable"));
    })
    .await
    .expect("join M5 and m1 checks");

    handle.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn improvement_refutation_r2_fixes() {
    use af_desk_server::self_improvement::project_improvement::{
        ImprovementProposalRunner, ImprovementReviewerRunner, ProposalTurnFuture,
        ProposalTurnResult, ReviewerTurnFuture, RunProposalTurnInput, parse_reviewer_verdict_json,
        run_proposal_turn_for_report,
    };

    let root = unique_temp_dir("impr-r2-fixes");
    let data_dir = root.join("data");
    let lock_dir = root.join("locks");
    let proj_a_dir = root.join("repo-a");
    let proj_b_dir = root.join("repo-b");
    fs::create_dir_all(&data_dir).expect("create data dir");
    fs::create_dir_all(&proj_a_dir).expect("create proj a dir");
    fs::create_dir_all(&proj_b_dir).expect("create proj b dir");

    let run_git = |dir: &std::path::Path, args: &[&str]| -> String {
        let out = af_desk_server::git_env::git_std_command()
            .arg("-C")
            .arg(dir)
            .args(args)
            .env("GIT_AUTHOR_NAME", "Test")
            .env("GIT_AUTHOR_EMAIL", "test@example.invalid")
            .env("GIT_COMMITTER_NAME", "Test")
            .env("GIT_COMMITTER_EMAIL", "test@example.invalid")
            .output()
            .expect("run git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    run_git(&proj_a_dir, &["init", "-b", "main"]);
    fs::write(proj_a_dir.join("a.txt"), "one\n").expect("write a");
    run_git(&proj_a_dir, &["add", "a.txt"]);
    run_git(&proj_a_dir, &["commit", "-m", "initial"]);
    let commit_a = run_git(&proj_a_dir, &["rev-parse", "HEAD"]);

    run_git(&proj_b_dir, &["init", "-b", "main"]);
    fs::write(proj_b_dir.join("b.txt"), "b\n").expect("write b");
    run_git(&proj_b_dir, &["add", "b.txt"]);
    run_git(&proj_b_dir, &["commit", "-m", "init-b"]);

    fs::write(
        data_dir.join("settings.json"),
        serde_json::to_string(&json!({
            "providers": { "disabled": ["claude", "codex", "cursor", "gemini"] },
            "selfImprovement": { "enabled": true, "proposalMode": "draft_only" }
        }))
        .expect("serialize"),
    )
    .expect("write settings");

    let handle = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let port = handle.port();

    let (st_a, res_a) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "R2 Repo A",
            "path": proj_a_dir.display().to_string(),
            "projectMode": "coding"
        })),
    )
    .await;
    assert_eq!(st_a, StatusCode::CREATED, "{res_a}");
    let project_a = res_a["project"]["id"].as_str().unwrap().to_string();

    let (st_b, res_b) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "R2 Repo B",
            "path": proj_b_dir.display().to_string(),
            "projectMode": "coding"
        })),
    )
    .await;
    assert_eq!(st_b, StatusCode::CREATED, "{res_b}");
    let project_b = res_b["project"]["id"].as_str().unwrap().to_string();

    let db_path = data_dir.join("agentflow.db");
    let soul_sha = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let done_sha = "1111111111111111111111111111111111111111111111111111111111111111";
    let tamper_sha = "2222222222222222222222222222222222222222222222222222222222222222";
    let scope_sha = "3333333333333333333333333333333333333333333333333333333333333333";
    let comp_sha = "4444444444444444444444444444444444444444444444444444444444444444";
    let base_commit = "5555555555555555555555555555555555555555";
    let real_af_run_receipt = json!({
        "type": "af_run",
        "delegationId": "deleg-real-1",
        "stepId": "step-real-1",
        "afRunId": "afrun-real-1",
        "repoId": project_a,
        "projectId": project_a,
        "projectName": "R2 Repo A",
        "terminalStatus": "done",
        "runDoneVerified": true,
        "tamperPassed": true,
        "verificationPending": false,
        "branch": "main",
        "worktree": "/tmp/wt",
        "target": "suite-real",
        "samples": 1,
        "baseCommit": base_commit,
        "summarySha": commit_a,
        "headCommitSha": commit_a,
        "runDoneEventSha256": done_sha,
        "tamperVerdictSha256": tamper_sha,
        "scopeExecOutputSha256": scope_sha,
        "compositeArtifactSha256": comp_sha
    })
    .to_string();

    let forged_af_run_with_tests = json!({
        "type": "af_run",
        "delegationId": "deleg-real-forged-tests",
        "stepId": "step-real-1",
        "afRunId": "afrun-real-forged-tests",
        "repoId": project_a,
        "projectId": project_a,
        "terminalStatus": "done",
        "runDoneVerified": true,
        "tamperPassed": true,
        "verificationPending": false,
        "target": "suite-real",
        "samples": 1,
        "headCommitSha": commit_a,
        "summarySha": commit_a,
        "runDoneEventSha256": done_sha,
        "tamperVerdictSha256": tamper_sha,
        "scopeExecOutputSha256": scope_sha,
        "compositeArtifactSha256": comp_sha,
        "tests": { "passed": true, "exitCode": 0, "failed": 0 }
    })
    .to_string();

    let receipt_no_target = json!({
        "headCommitSha": commit_a,
        "kind": "tests",
        "passed": true,
        "durationMs": 100.0,
        "samples": 1,
        "checks": [{ "kind": "tests", "passed": true, "durationMs": 100.0, "samples": 1 }]
    })
    .to_string();

    let receipt_tests_s1 = json!({
        "headCommitSha": commit_a,
        "kind": "tests",
        "target": "suite-s",
        "samples": 1,
        "passed": true,
        "durationMs": 100.0,
        "checks": [{ "kind": "tests", "target": "suite-s", "samples": 1, "passed": true, "durationMs": 100.0 }]
    })
    .to_string();

    let mk_tests_duration_receipt = |target: &str, samples: u64, duration_ms: f64| {
        json!({
            "headCommitSha": commit_a,
            "kind": "tests",
            "target": target,
            "samples": samples,
            "passed": true,
            "durationMs": duration_ms,
            "checks": [{ "kind": "tests", "target": target, "samples": samples, "passed": true, "durationMs": duration_ms }]
        })
        .to_string()
    };
    let receipt_med_100 = mk_tests_duration_receipt("suite-med", 1, 100.0);
    let receipt_med_200 = mk_tests_duration_receipt("suite-med", 1, 200.0);
    let receipt_med_300 = mk_tests_duration_receipt("suite-med", 1, 300.0);
    let receipt_med_500 = mk_tests_duration_receipt("suite-med", 1, 500.0);
    let receipt_med_multi = mk_tests_duration_receipt("suite-med", 2, 100.0);
    let mk_tests_count_receipt = |passed_val: Value| {
        json!({
            "headCommitSha": commit_a,
            "kind": "tests",
            "target": "suite-cnt",
            "samples": 1,
            "passed": true,
            "checks": [{ "kind": "tests", "target": "suite-cnt", "samples": 1, "status": "passed", "passed": passed_val, "failed": 0, "ignored": 1 }]
        })
        .to_string()
    };
    let receipt_cnt_2 = mk_tests_count_receipt(json!(2));
    let receipt_cnt_3 = mk_tests_count_receipt(json!(3));
    let receipt_cnt_frac = mk_tests_count_receipt(json!(2.5));
    let mk_ci_duration_receipt = |target: &str, duration_ms: f64| {
        json!({
            "headCommitSha": commit_a,
            "kind": "ci",
            "target": target,
            "samples": 1,
            "passed": true,
            "durationMs": duration_ms,
            "checks": [{ "kind": "ci", "target": target, "samples": 1, "passed": true, "durationMs": duration_ms }]
        })
        .to_string()
    };
    let receipt_ci_med_100 = mk_ci_duration_receipt("ci-med", 100.0);
    let receipt_ci_med_300 = mk_ci_duration_receipt("ci-med", 300.0);

    let receipt_ci_s1 = json!({
        "headCommitSha": commit_a,
        "kind": "ci",
        "target": "ci-s",
        "samples": 1,
        "passed": true,
        "durationMs": 200.0,
        "checks": [{ "kind": "ci", "target": "ci-s", "samples": 1, "passed": true, "durationMs": 200.0 }]
    })
    .to_string();

    let real_af_run_bad_pending = json!({
        "type": "af_run",
        "delegationId": "deleg-real-pending",
        "stepId": "step-real-1",
        "afRunId": "afrun-real-pending",
        "repoId": project_a,
        "projectId": project_a,
        "terminalStatus": "done",
        "runDoneVerified": true,
        "tamperPassed": true,
        "verificationPending": true,
        "headCommitSha": commit_a,
        "summarySha": commit_a,
        "runDoneEventSha256": done_sha,
        "tamperVerdictSha256": tamper_sha,
        "scopeExecOutputSha256": scope_sha,
        "compositeArtifactSha256": comp_sha
    })
    .to_string();

    let real_af_run_bad_check = json!({
        "type": "af_run",
        "delegationId": "deleg-real-badchk",
        "stepId": "step-real-1",
        "afRunId": "afrun-real-badchk",
        "repoId": project_a,
        "projectId": project_a,
        "terminalStatus": "done",
        "runDoneVerified": true,
        "tamperPassed": true,
        "verificationPending": false,
        "headCommitSha": commit_a,
        "summarySha": commit_a,
        "runDoneEventSha256": done_sha,
        "tamperVerdictSha256": tamper_sha,
        "scopeExecOutputSha256": scope_sha,
        "compositeArtifactSha256": comp_sha,
        "tests": { "passed": false, "exitCode": 1 }
    })
    .to_string();

    let pid_a_seed = project_a.clone();
    let pid_b_seed = project_b.clone();
    let db_path_seed = db_path.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_path_seed, None).expect("open db");
        db.with_write_tx(|tx| {
            tx.execute(
                "INSERT INTO provider_bindings (binding_id, harness, model, auth_mode) \
                 VALUES ('bind-rev-a', 'codex', 'gpt-5', 'host_cli_login')",
                [],
            )?;
            tx.execute(
                "INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, autonomy_level, exec_tier, binding_id, policy_epoch, state, created_at, updated_at) \
                 VALUES ('bot-prop', 'bot-prop', 'Proposer', 'specialist', 'reviewer', ?1, 0, 1, NULL, 1, 'active', 1000, 1000)",
                [soul_sha],
            )?;
            tx.execute(
                "INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, autonomy_level, exec_tier, binding_id, policy_epoch, state, created_at, updated_at) \
                 VALUES ('bot-rev-b', 'bot-rev-b', 'Reviewer B', 'specialist', 'reviewer', ?1, 0, 1, 'bind-rev-a', 1, 'active', 1001, 1001)",
                [soul_sha],
            )?;
            tx.execute(
                "INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, autonomy_level, exec_tier, binding_id, policy_epoch, state, created_at, updated_at) \
                 VALUES ('bot-rev-unbound', 'bot-rev-unbound', 'Reviewer Unbound', 'specialist', 'reviewer', ?1, 0, 1, 'bind-rev-a', 1, 'active', 1001, 1001)",
                [soul_sha],
            )?;
            tx.execute(
                "INSERT INTO desk_flags (key, value, updated_at) VALUES ('bot_project_id:bot-prop', ?1, 1000)",
                [&pid_a_seed],
            )?;
            tx.execute(
                "INSERT INTO desk_flags (key, value, updated_at) VALUES ('bot_project_id:bot-rev-b', ?1, 1001)",
                [&pid_b_seed],
            )?;
            tx.execute(
                "INSERT INTO bot_conversations (conversation_id, bot_id, title, created_at, updated_at) \
                 VALUES ('conv-r2', 'bot-prop', 'R2', 1000, 1000)",
                [],
            )?;
            tx.execute(
                "INSERT INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, linked_project_id, tool_events_json, phase, created_at) \
                 VALUES ('msg-tool-r2', 'conv-r2', 'bot-prop', 1, 'assistant', 'tool output', ?1, '[{\"callId\":\"call-r2-1\",\"tool\":\"read_file\",\"status\":\"done\",\"durationMs\":42}]', 'done', 1001)",
                [&pid_a_seed],
            )?;
            tx.execute(
                "INSERT INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, linked_project_id, tool_events_json, phase, created_at) \
                 VALUES ('msg-unrelated-r2', 'conv-r2', 'bot-prop', 2, 'assistant', 'unrelated chat', ?1, NULL, 'done', 1002)",
                [&pid_a_seed],
            )?;
            tx.execute(
                "INSERT INTO self_improvement_lessons (id, project_id, key, lesson, last_seen_at, removed_at) \
                 VALUES ('lesson-unrelated-r2', ?1, 'k-unrel', ?2, '2026-12-29T00:00:00Z', NULL)",
                [&pid_a_seed, r#"{"text":"plain lesson"}"#],
            )?;
            tx.execute(
                "INSERT INTO af_delegations (delegation_id, request_id, bot_id, run_id, step_id, repo_id, task_sha256, repeat_failed_task_key, taint, af_run_id, status, observed_at, run_done_event_sha256, tamper_verdict_sha256, receipt_json) \
                 VALUES ('deleg-real-1', 'req-real-1', 'bot-prop', 'run-real-1', 'step-real-1', ?1, 'cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc', 'k-real-1', 0, 'afrun-real-1', 'DONE_VERIFIED', 1005, ?2, ?3, ?4)",
                af_desk_db::rusqlite::params![&pid_a_seed, done_sha, tamper_sha, real_af_run_receipt],
            )?;
            tx.execute(
                "INSERT INTO af_delegations (delegation_id, request_id, bot_id, run_id, step_id, repo_id, task_sha256, repeat_failed_task_key, taint, af_run_id, status, observed_at, run_done_event_sha256, tamper_verdict_sha256, receipt_json) \
                 VALUES ('deleg-real-pending', 'req-real-p', 'bot-prop', 'run-real-p', 'step-real-1', ?1, 'cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc', 'k-real-p', 0, 'afrun-real-pending', 'DONE_VERIFIED', 1005, ?2, ?3, ?4)",
                af_desk_db::rusqlite::params![&pid_a_seed, done_sha, tamper_sha, real_af_run_bad_pending],
            )?;
            tx.execute(
                "INSERT INTO af_delegations (delegation_id, request_id, bot_id, run_id, step_id, repo_id, task_sha256, repeat_failed_task_key, taint, af_run_id, status, observed_at, run_done_event_sha256, tamper_verdict_sha256, receipt_json) \
                 VALUES ('deleg-real-badchk', 'req-real-b', 'bot-prop', 'run-real-b', 'step-real-1', ?1, 'cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc', 'k-real-b', 0, 'afrun-real-badchk', 'DONE_VERIFIED', 1005, ?2, ?3, ?4)",
                af_desk_db::rusqlite::params![&pid_a_seed, done_sha, tamper_sha, real_af_run_bad_check],
            )?;
            tx.execute(
                "INSERT INTO af_delegations (delegation_id, request_id, bot_id, run_id, step_id, repo_id, task_sha256, repeat_failed_task_key, taint, af_run_id, status, observed_at, run_done_event_sha256, tamper_verdict_sha256, receipt_json) \
                 VALUES ('deleg-real-badcol', 'req-real-c', 'bot-prop', 'run-real-c', 'step-real-1', ?1, 'cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc', 'k-real-c', 0, 'afrun-real-badcol', 'DONE_VERIFIED', 1005, ?2, ?3, ?4)",
                af_desk_db::rusqlite::params![&pid_a_seed, comp_sha, tamper_sha, real_af_run_receipt],
            )?;
            tx.execute(
                "INSERT INTO af_delegations (delegation_id, request_id, bot_id, run_id, step_id, repo_id, task_sha256, repeat_failed_task_key, taint, af_run_id, status, observed_at, run_done_event_sha256, tamper_verdict_sha256, receipt_json) \
                 VALUES ('deleg-real-forged-tests', 'req-real-ft', 'bot-prop', 'run-real-ft', 'step-real-1', ?1, 'cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc', 'k-real-ft', 0, 'afrun-real-forged-tests', 'DONE_VERIFIED', 1005, ?2, ?3, ?4)",
                af_desk_db::rusqlite::params![&pid_a_seed, comp_sha, tamper_sha, forged_af_run_with_tests],
            )?;
            tx.execute(
                "INSERT INTO af_delegations (delegation_id, request_id, bot_id, run_id, step_id, repo_id, task_sha256, repeat_failed_task_key, taint, af_run_id, status, observed_at, receipt_json) \
                 VALUES ('deleg-no-target', 'req-no-tgt', 'bot-prop', 'run-no-tgt', 'step-real-1', ?1, 'cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc', 'k-no-tgt', 0, 'afrun-no-tgt', 'DONE_VERIFIED', 1005, ?2)",
                af_desk_db::rusqlite::params![&pid_a_seed, receipt_no_target],
            )?;
            tx.execute(
                "INSERT INTO af_delegations (delegation_id, request_id, bot_id, run_id, step_id, repo_id, task_sha256, repeat_failed_task_key, taint, af_run_id, status, observed_at, receipt_json) \
                 VALUES ('deleg-tests-s1', 'req-tests-s1', 'bot-prop', 'run-tests-s1', 'step-real-1', ?1, 'cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc', 'k-tests-s1', 0, 'afrun-tests-s1', 'DONE_VERIFIED', 1005, ?2)",
                af_desk_db::rusqlite::params![&pid_a_seed, receipt_tests_s1],
            )?;
            tx.execute(
                "INSERT INTO af_delegations (delegation_id, request_id, bot_id, run_id, step_id, repo_id, task_sha256, repeat_failed_task_key, taint, af_run_id, status, observed_at, receipt_json) \
                 VALUES ('deleg-tests-s2', 'req-tests-s2', 'bot-prop', 'run-tests-s2', 'step-real-1', ?1, 'cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc', 'k-tests-s2', 0, 'afrun-tests-s2', 'DONE_VERIFIED', 1005, ?2)",
                af_desk_db::rusqlite::params![&pid_a_seed, receipt_tests_s1],
            )?;
            tx.execute(
                "INSERT INTO af_delegations (delegation_id, request_id, bot_id, run_id, step_id, repo_id, task_sha256, repeat_failed_task_key, taint, af_run_id, status, observed_at, receipt_json) \
                 VALUES ('deleg-ci-s1', 'req-ci-s1', 'bot-prop', 'run-ci-s1', 'step-real-1', ?1, 'cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc', 'k-ci-s1', 0, 'afrun-ci-s1', 'DONE_VERIFIED', 1005, ?2)",
                af_desk_db::rusqlite::params![&pid_a_seed, receipt_ci_s1],
            )?;
            for (did, rid, run_id, key, af_run_id, receipt) in [
                ("deleg-med-100", "req-med-100", "run-med-100", "k-med-100", "afrun-med-100", &receipt_med_100),
                ("deleg-med-200", "req-med-200", "run-med-200", "k-med-200", "afrun-med-200", &receipt_med_200),
                ("deleg-med-300", "req-med-300", "run-med-300", "k-med-300", "afrun-med-300", &receipt_med_300),
                ("deleg-med-500", "req-med-500", "run-med-500", "k-med-500", "afrun-med-500", &receipt_med_500),
                ("deleg-med-multi", "req-med-multi", "run-med-multi", "k-med-multi", "afrun-med-multi", &receipt_med_multi),
                ("deleg-cnt-2", "req-cnt-2", "run-cnt-2", "k-cnt-2", "afrun-cnt-2", &receipt_cnt_2),
                ("deleg-cnt-3", "req-cnt-3", "run-cnt-3", "k-cnt-3", "afrun-cnt-3", &receipt_cnt_3),
                ("deleg-cnt-frac", "req-cnt-frac", "run-cnt-frac", "k-cnt-frac", "afrun-cnt-frac", &receipt_cnt_frac),
                ("deleg-ci-med-100", "req-ci-med-100", "run-ci-med-100", "k-ci-med-100", "afrun-ci-med-100", &receipt_ci_med_100),
                ("deleg-ci-med-300", "req-ci-med-300", "run-ci-med-300", "k-ci-med-300", "afrun-ci-med-300", &receipt_ci_med_300),
            ] {
                tx.execute(
                    "INSERT INTO af_delegations (delegation_id, request_id, bot_id, run_id, step_id, repo_id, task_sha256, repeat_failed_task_key, taint, af_run_id, status, observed_at, receipt_json) \
                     VALUES (?1, ?2, 'bot-prop', ?3, 'step-real-1', ?4, 'cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc', ?5, 0, ?6, 'DONE_VERIFIED', 1005, ?7)",
                    af_desk_db::rusqlite::params![did, rid, run_id, &pid_a_seed, key, af_run_id, receipt],
                )?;
            }
            let structured_event = json!([{
                "kind": "project_improvement_measurement",
                "projectId": &pid_a_seed,
                "check": "history",
                "target": "hist-a",
                "metric": "latency_ms",
                "unit": "ms",
                "value": 50.0,
                "samples": 2,
                "inputDigest": soul_sha
            }])
            .to_string();
            tx.execute(
                "INSERT INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, linked_project_id, tool_events_json, phase, created_at) \
                 VALUES ('msg-struct-r3', 'conv-r2', 'bot-prop', 3, 'assistant', 'structured', ?1, ?2, 'done', 1003)",
                af_desk_db::rusqlite::params![&pid_a_seed, structured_event],
            )?;
            Ok(())
        })
        .expect("seed r2 db");
    })
    .await
    .expect("join r2 seed");

    let db_path_receipt = db_path.clone();
    let pid_a_rec = project_a.clone();
    let commit_a_rec = commit_a.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_path_receipt, None).expect("open db");
        assert!(
            db.has_verified_project_evidence_ref_for_check(
                &pid_a_rec,
                "bot-prop",
                "conv-r2",
                "tests",
                "deleg-real-1",
                Some(&commit_a_rec),
            )
            .expect("real af_run tests ref")
        );
        assert!(
            db.has_verified_project_evidence_ref_for_check(
                &pid_a_rec,
                "bot-prop",
                "conv-r2",
                "ci",
                "deleg-real-1",
                Some(&commit_a_rec),
            )
            .expect("real af_run ci ref")
        );
        for bad_ref in [
            "deleg-real-pending",
            "deleg-real-badchk",
            "deleg-real-badcol",
            "deleg-real-forged-tests",
        ] {
            assert!(
                !db.has_verified_project_evidence_ref_for_check(
                    &pid_a_rec,
                    "bot-prop",
                    "conv-r2",
                    "tests",
                    bad_ref,
                    Some(&commit_a_rec),
                )
                .expect("bad real af_run"),
                "expected {bad_ref} to fail"
            );
        }
        let mut has_legacy_col = false;
        db.with_conn(|conn| {
            let mut stmt = conn.prepare("PRAGMA table_info(improvement_candidates)")?;
            let names = stmt
                .query_map([], |row| row.get::<_, String>(1))?
                .collect::<Result<Vec<_>, _>>()?;
            has_legacy_col = names.iter().any(|n| n == "refute_client_message_id");
            Ok(())
        })
        .expect("pragma table_info");
        assert!(!has_legacy_col);
        let mk_obs = |ev_ref: &str, samples: u32, digest: &str, val: f64| {
            af_protocol::project_improvement::Observation {
                commit: Some(commit_a_rec.clone()),
                environment: "lab-a".to_string(),
                input_digest: digest.to_string(),
                value: val,
                samples,
                evidence_refs: vec![ev_ref.to_string()],
            }
        };
        let mk_meas = |id: &str, check: &str, target: &str, metric: &str, unit: &str, obs| {
            af_protocol::project_improvement::ImprovementMeasurementRecord {
                id: id.to_string(),
                project_id: pid_a_rec.clone(),
                check: check.to_string(),
                target: target.to_string(),
                metric: metric.to_string(),
                unit: unit.to_string(),
                lower_is_better: true,
                before: obs,
                after: None,
                improvement: None,
                improvement_pct: None,
                reproduce: vec!["r".to_string()],
                rollback: "none".to_string(),
                verified_scope: vec![],
                unverified_scope: vec![],
            }
        };
        assert!(
            !db.verify_improvement_measurement_evidence(
                &pid_a_rec,
                "bot-prop",
                "conv-r2",
                &mk_meas(
                    "m-no-tgt",
                    "tests",
                    "suite-any",
                    "duration_ms",
                    "ms",
                    mk_obs("deleg-no-target", 1, soul_sha, 100.0)
                ),
                Some(&commit_a_rec),
            )
            .expect("verify no target")
        );
        assert!(
            db.verify_improvement_measurement_evidence(
                &pid_a_rec,
                "bot-prop",
                "conv-r2",
                &mk_meas(
                    "m-tests-s1",
                    "tests",
                    "suite-s",
                    "duration_ms",
                    "ms",
                    mk_obs("deleg-tests-s1", 1, soul_sha, 100.0)
                ),
                Some(&commit_a_rec),
            )
            .expect("verify tests s1")
        );
        assert!(
            !db.verify_improvement_measurement_evidence(
                &pid_a_rec,
                "bot-prop",
                "conv-r2",
                &mk_meas(
                    "m-tests-s2",
                    "tests",
                    "suite-s",
                    "duration_ms",
                    "ms",
                    mk_obs("deleg-tests-s1", 2, soul_sha, 100.0)
                ),
                Some(&commit_a_rec),
            )
            .expect("verify tests bad samples")
        );
        let dup_receipt_obs = af_protocol::project_improvement::Observation {
            commit: Some(commit_a_rec.clone()),
            environment: "lab-a".to_string(),
            input_digest: soul_sha.to_string(),
            value: 100.0,
            samples: 2,
            evidence_refs: vec!["deleg-tests-s1".to_string(), "afrun-tests-s1".to_string()],
        };
        assert!(
            !db.verify_improvement_measurement_evidence(
                &pid_a_rec,
                "bot-prop",
                "conv-r2",
                &mk_meas(
                    "m-tests-dup-alias-s2",
                    "tests",
                    "suite-s",
                    "duration_ms",
                    "ms",
                    dup_receipt_obs.clone()
                ),
                Some(&commit_a_rec),
            )
            .expect("verify dup receipt alias rejects sample 2")
        );
        let mut dup_receipt_obs_s1 = dup_receipt_obs;
        dup_receipt_obs_s1.samples = 1;
        assert!(
            db.verify_improvement_measurement_evidence(
                &pid_a_rec,
                "bot-prop",
                "conv-r2",
                &mk_meas(
                    "m-tests-dup-alias-s1",
                    "tests",
                    "suite-s",
                    "duration_ms",
                    "ms",
                    dup_receipt_obs_s1
                ),
                Some(&commit_a_rec),
            )
            .expect("verify dup receipt alias counts as 1")
        );
        assert!(
            !db.verify_improvement_measurement_evidence(
                &pid_a_rec,
                "bot-prop",
                "conv-r2",
                &mk_meas(
                    "m-ci-s2",
                    "ci",
                    "ci-s",
                    "duration_ms",
                    "ms",
                    mk_obs("deleg-ci-s1", 2, soul_sha, 200.0)
                ),
                Some(&commit_a_rec),
            )
            .expect("verify ci bad samples")
        );
        assert!(
            db.verify_improvement_measurement_evidence(
                &pid_a_rec,
                "bot-prop",
                "conv-r2",
                &mk_meas(
                    "m-hist-ok",
                    "history",
                    "hist-a",
                    "latency_ms",
                    "ms",
                    mk_obs("msg-struct-r3", 2, soul_sha, 50.0)
                ),
                Some(&commit_a_rec),
            )
            .expect("verify structured ok")
        );
        let mk_multi_obs = |refs: &[&str], samples: u32, value: f64| {
            af_protocol::project_improvement::Observation {
                commit: Some(commit_a_rec.clone()),
                environment: "lab-a".to_string(),
                input_digest: soul_sha.to_string(),
                value,
                samples,
                evidence_refs: refs.iter().map(|s| (*s).to_string()).collect(),
            }
        };
        assert!(
            db.verify_improvement_measurement_evidence(
                &pid_a_rec,
                "bot-prop",
                "conv-r2",
                &mk_meas(
                    "m-med-odd-ok",
                    "tests",
                    "suite-med",
                    "test_total",
                    "ms",
                    mk_multi_obs(
                        &["deleg-med-500", "deleg-med-100", "deleg-med-300"],
                        3,
                        300.0
                    )
                ),
                Some(&commit_a_rec),
            )
            .expect("median odd ok")
        );
        assert!(
            !db.verify_improvement_measurement_evidence(
                &pid_a_rec,
                "bot-prop",
                "conv-r2",
                &mk_meas(
                    "m-med-odd-sum-bad",
                    "tests",
                    "suite-med",
                    "test_total",
                    "ms",
                    mk_multi_obs(
                        &["deleg-med-500", "deleg-med-100", "deleg-med-300"],
                        3,
                        900.0
                    )
                ),
                Some(&commit_a_rec),
            )
            .expect("median odd rejects sum")
        );
        assert!(
            db.verify_improvement_measurement_evidence(
                &pid_a_rec,
                "bot-prop",
                "conv-r2",
                &mk_meas(
                    "m-med-even-ok",
                    "tests",
                    "suite-med",
                    "test_total",
                    "ms",
                    mk_multi_obs(&["deleg-med-100", "deleg-med-200"], 2, 150.0)
                ),
                Some(&commit_a_rec),
            )
            .expect("median even ok")
        );
        assert!(
            !db.verify_improvement_measurement_evidence(
                &pid_a_rec,
                "bot-prop",
                "conv-r2",
                &mk_meas(
                    "m-med-even-sum-bad",
                    "tests",
                    "suite-med",
                    "test_total",
                    "ms",
                    mk_multi_obs(&["deleg-med-100", "deleg-med-200"], 2, 300.0)
                ),
                Some(&commit_a_rec),
            )
            .expect("median even rejects sum")
        );
        assert!(
            !db.verify_improvement_measurement_evidence(
                &pid_a_rec,
                "bot-prop",
                "conv-r2",
                &mk_meas(
                    "m-med-mixed-multi-bad",
                    "tests",
                    "suite-med",
                    "test_total",
                    "ms",
                    mk_multi_obs(&["deleg-med-multi", "deleg-med-200"], 3, 150.0)
                ),
                Some(&commit_a_rec),
            )
            .expect("median rejects mixed multi-sample receipt")
        );
        assert!(
            db.verify_improvement_measurement_evidence(
                &pid_a_rec,
                "bot-prop",
                "conv-r2",
                &mk_meas(
                    "m-ci-med-ok",
                    "ci",
                    "ci-med",
                    "critical_path",
                    "ms",
                    mk_multi_obs(&["deleg-ci-med-100", "deleg-ci-med-300"], 2, 200.0)
                ),
                Some(&commit_a_rec),
            )
            .expect("critical_path median ok")
        );
        assert!(
            !db.verify_improvement_measurement_evidence(
                &pid_a_rec,
                "bot-prop",
                "conv-r2",
                &mk_meas(
                    "m-ci-med-sum-bad",
                    "ci",
                    "ci-med",
                    "critical_path",
                    "ms",
                    mk_multi_obs(&["deleg-ci-med-100", "deleg-ci-med-300"], 2, 400.0)
                ),
                Some(&commit_a_rec),
            )
            .expect("critical_path median rejects sum")
        );
        assert!(
            !db.verify_improvement_measurement_evidence(
                &pid_a_rec,
                "bot-prop",
                "conv-r2",
                &mk_meas(
                    "m-cnt-bad-unit-ms",
                    "tests",
                    "suite-cnt",
                    "passed_count",
                    "ms",
                    mk_multi_obs(&["deleg-cnt-2", "deleg-cnt-3"], 2, 5.0)
                ),
                Some(&commit_a_rec),
            )
            .expect("passed_count rejects ms unit")
        );
        assert!(
            !db.verify_improvement_measurement_evidence(
                &pid_a_rec,
                "bot-prop",
                "conv-r2",
                &mk_meas(
                    "m-cnt-frac-obs",
                    "tests",
                    "suite-cnt",
                    "passed_count",
                    "count",
                    mk_multi_obs(&["deleg-cnt-2", "deleg-cnt-3"], 2, 5.5)
                ),
                Some(&commit_a_rec),
            )
            .expect("passed_count rejects fractional value")
        );
        assert!(
            !db.verify_improvement_measurement_evidence(
                &pid_a_rec,
                "bot-prop",
                "conv-r2",
                &mk_meas(
                    "m-cnt-frac-receipt",
                    "tests",
                    "suite-cnt",
                    "passed_count",
                    "count",
                    mk_multi_obs(&["deleg-cnt-frac"], 1, 2.5)
                ),
                Some(&commit_a_rec),
            )
            .expect("passed_count rejects fractional receipt")
        );
        assert!(
            !db.verify_improvement_measurement_evidence(
                &pid_a_rec,
                "bot-prop",
                "conv-r2",
                &mk_meas(
                    "m-status-bad-unit",
                    "tests",
                    "suite-cnt",
                    "status",
                    "ms",
                    mk_multi_obs(&["deleg-cnt-2"], 1, 2.0)
                ),
                Some(&commit_a_rec),
            )
            .expect("status rejects ms unit")
        );
        assert!(
            !db.verify_improvement_measurement_evidence(
                &pid_a_rec,
                "bot-prop",
                "conv-r2",
                &mk_meas(
                    "m-ignored-bad-unit",
                    "tests",
                    "suite-cnt",
                    "ignored_count",
                    "%",
                    mk_multi_obs(&["deleg-cnt-2", "deleg-cnt-3"], 2, 2.0)
                ),
                Some(&commit_a_rec),
            )
            .expect("ignored_count rejects percent unit")
        );
        assert!(
            db.verify_improvement_measurement_evidence(
                &pid_a_rec,
                "bot-prop",
                "conv-r2",
                &mk_meas(
                    "m-cnt-ok",
                    "tests",
                    "suite-cnt",
                    "passed_count",
                    "count",
                    mk_multi_obs(&["deleg-cnt-2", "deleg-cnt-3"], 2, 5.0)
                ),
                Some(&commit_a_rec),
            )
            .expect("passed_count ok")
        );
        assert!(
            !db.verify_improvement_measurement_evidence(
                &pid_a_rec,
                "bot-prop",
                "conv-r2",
                &mk_meas(
                    "m-hist-bad-samples",
                    "history",
                    "hist-a",
                    "latency_ms",
                    "ms",
                    mk_obs("msg-struct-r3", 3, soul_sha, 50.0)
                ),
                Some(&commit_a_rec),
            )
            .expect("verify structured bad samples")
        );
        assert!(
            !db.verify_improvement_measurement_evidence(
                &pid_a_rec,
                "bot-prop",
                "conv-r2",
                &mk_meas(
                    "m-hist-bad-digest",
                    "history",
                    "hist-a",
                    "latency_ms",
                    "ms",
                    mk_obs("msg-struct-r3", 2, comp_sha, 50.0)
                ),
                Some(&commit_a_rec),
            )
            .expect("verify structured bad digest")
        );
        assert!(
            !db.has_verified_project_evidence_ref_for_check(
                &pid_a_rec,
                "bot-prop",
                "conv-r2",
                "history",
                "msg-unrelated-r2",
                None,
            )
            .expect("unrelated msg must fail history")
        );
        assert!(
            !db.has_verified_project_evidence_ref_for_check(
                &pid_a_rec,
                "bot-prop",
                "conv-r2",
                "compute",
                "lesson-unrelated-r2",
                None,
            )
            .expect("unrelated lesson must fail compute")
        );
    })
    .await
    .expect("join r2 receipt checks");

    let fake_metric_report = json!({
        "schema": "improvement-report/1",
        "projectId": project_a,
        "commit": commit_a,
        "asOfMs": 1798416000000i64,
        "coverage": [],
        "measurements": [
            {
                "id": "m-fake-val",
                "projectId": project_a,
                "check": "tools",
                "target": "read_file",
                "metric": "duration_ms",
                "unit": "ms",
                "lowerIsBetter": true,
                "before": {
                    "commit": null,
                    "environment": "lab-a",
                    "inputDigest": soul_sha,
                    "value": 9999.0,
                    "samples": 1,
                    "evidenceRefs": ["call-r2-1"]
                },
                "after": null,
                "improvement": null,
                "improvementPct": null,
                "reproduce": ["replay-1"],
                "rollback": "none",
                "verifiedScope": ["conv-r2"],
                "unverifiedScope": []
            },
            {
                "id": "m-wrong-target",
                "projectId": project_a,
                "check": "tools",
                "target": "write_file",
                "metric": "duration_ms",
                "unit": "ms",
                "lowerIsBetter": true,
                "before": {
                    "commit": null,
                    "environment": "lab-a",
                    "inputDigest": soul_sha,
                    "value": 42.0,
                    "samples": 1,
                    "evidenceRefs": ["call-r2-1"]
                },
                "after": null,
                "improvement": null,
                "improvementPct": null,
                "reproduce": ["replay-1"],
                "rollback": "none",
                "verifiedScope": ["conv-r2"],
                "unverifiedScope": []
            },
            {
                "id": "m-unverified-num",
                "projectId": project_a,
                "check": "tests",
                "target": "suite-real",
                "metric": "duration_ms",
                "unit": "ms",
                "lowerIsBetter": true,
                "before": {
                    "commit": commit_a,
                    "environment": "lab-a",
                    "inputDigest": soul_sha,
                    "value": 1234.0,
                    "samples": 1,
                    "evidenceRefs": ["deleg-real-1"]
                },
                "after": null,
                "improvement": null,
                "improvementPct": null,
                "reproduce": ["replay-tests"],
                "rollback": "none",
                "verifiedScope": ["suite-real"],
                "unverifiedScope": []
            }
        ],
        "findings": [
            { "check": "tools", "target": "read_file", "measurementIds": ["m-fake-val"], "reasonCode": "slow_tool" },
            { "check": "tools", "target": "write_file", "measurementIds": ["m-wrong-target"], "reasonCode": "wrong_target" },
            { "check": "tests", "target": "suite-real", "measurementIds": ["m-unverified-num"], "reasonCode": "unverified_duration" }
        ],
        "gaps": []
    });
    let (st_fake, fake_created) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_a}/self-improvement/reports"),
        Some(json!({
            "botId": "bot-prop",
            "conversationId": "conv-r2",
            "clientMessageId": "cm-r2-fake-metric",
            "report": fake_metric_report
        })),
    )
    .await;
    assert_eq!(st_fake, StatusCode::CREATED, "{fake_created}");
    let fake_rid = fake_created["reportId"].as_str().unwrap().to_string();
    let (st_fake_get, fake_got) = http_req(
        port,
        Method::GET,
        &format!("/api/projects/{project_a}/self-improvement/reports/{fake_rid}"),
        None,
    )
    .await;
    assert_eq!(st_fake_get, StatusCode::OK, "{fake_got}");
    for idx in 0..3 {
        assert_eq!(fake_got["candidates"][idx]["verdict"], "needs_check");
        assert_eq!(
            fake_got["candidates"][idx]["reasonCode"],
            "evidence_unverified"
        );
    }

    let multi_sample_report = |value: f64| {
        json!({
            "schema": "improvement-report/1",
            "projectId": project_a,
            "commit": commit_a,
            "asOfMs": 1798416000000i64,
            "coverage": [],
            "measurements": [{
                "id": "m-sum-2",
                "projectId": project_a,
                "check": "tests",
                "target": "suite-s",
                "metric": "duration_sum",
                "unit": "ms",
                "lowerIsBetter": true,
                "before": {
                    "commit": commit_a,
                    "environment": "lab-a",
                    "inputDigest": soul_sha,
                    "value": value,
                    "samples": 2,
                    "evidenceRefs": ["deleg-tests-s1", "deleg-tests-s2"]
                },
                "after": null,
                "improvement": null,
                "improvementPct": null,
                "reproduce": ["replay-tests"],
                "rollback": "none",
                "verifiedScope": ["suite-s"],
                "unverifiedScope": []
            }],
            "findings": [{ "check": "tests", "target": "suite-s", "measurementIds": ["m-sum-2"], "reasonCode": "multi_sample_sum" }],
            "gaps": []
        })
    };
    let (st_sum_bad, sum_bad_created) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_a}/self-improvement/reports"),
        Some(json!({
            "botId": "bot-prop",
            "conversationId": "conv-r2",
            "clientMessageId": "cm-r2-sum-100",
            "report": multi_sample_report(100.0)
        })),
    )
    .await;
    assert_eq!(st_sum_bad, StatusCode::CREATED, "{sum_bad_created}");
    let sum_bad_rid = sum_bad_created["reportId"].as_str().unwrap();
    let (st_sum_bad_get, sum_bad_got) = http_req(
        port,
        Method::GET,
        &format!("/api/projects/{project_a}/self-improvement/reports/{sum_bad_rid}"),
        None,
    )
    .await;
    assert_eq!(st_sum_bad_get, StatusCode::OK, "{sum_bad_got}");
    assert_eq!(sum_bad_got["candidates"][0]["verdict"], "needs_check");
    assert_eq!(
        sum_bad_got["candidates"][0]["reasonCode"],
        "evidence_unverified"
    );

    let (st_sum_ok, sum_ok_created) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_a}/self-improvement/reports"),
        Some(json!({
            "botId": "bot-prop",
            "conversationId": "conv-r2",
            "clientMessageId": "cm-r2-sum-200",
            "report": multi_sample_report(200.0)
        })),
    )
    .await;
    assert_eq!(st_sum_ok, StatusCode::CREATED, "{sum_ok_created}");
    let sum_ok_rid = sum_ok_created["reportId"].as_str().unwrap();
    let (st_sum_ok_get, sum_ok_got) = http_req(
        port,
        Method::GET,
        &format!("/api/projects/{project_a}/self-improvement/reports/{sum_ok_rid}"),
        None,
    )
    .await;
    assert_eq!(st_sum_ok_get, StatusCode::OK, "{sum_ok_got}");
    assert_eq!(sum_ok_got["candidates"][0]["verdict"], "needs_check");
    assert_eq!(
        sum_ok_got["candidates"][0]["reasonCode"],
        "refutation_required"
    );

    let r3_metric_report = |id: &str,
                            target: &str,
                            metric: &str,
                            unit: &str,
                            value: f64,
                            refs: &[&str]| {
        json!({
            "schema": "improvement-report/1",
            "projectId": project_a,
            "commit": commit_a,
            "asOfMs": 1798416000000i64,
            "coverage": [],
            "measurements": [{
                "id": id,
                "projectId": project_a,
                "check": "tests",
                "target": target,
                "metric": metric,
                "unit": unit,
                "lowerIsBetter": true,
                "before": {
                    "commit": commit_a,
                    "environment": "lab-a",
                    "inputDigest": soul_sha,
                    "value": value,
                    "samples": refs.len(),
                    "evidenceRefs": refs
                },
                "after": null,
                "improvement": null,
                "improvementPct": null,
                "reproduce": ["replay-tests"],
                "rollback": "none",
                "verifiedScope": [target],
                "unverifiedScope": []
            }],
            "findings": [{ "check": "tests", "target": target, "measurementIds": [id], "reasonCode": "r3_metric_check" }],
            "gaps": []
        })
    };
    for (cm, id, target, metric, unit, value, refs, expected_reason) in [
        (
            "cm-r3-test-total-100",
            "m-tt-100",
            "suite-s",
            "test_total",
            "ms",
            100.0,
            &["deleg-tests-s1", "deleg-tests-s2"][..],
            "refutation_required",
        ),
        (
            "cm-r3-test-total-200",
            "m-tt-200",
            "suite-s",
            "test_total",
            "ms",
            200.0,
            &["deleg-tests-s1", "deleg-tests-s2"][..],
            "evidence_unverified",
        ),
        (
            "cm-r3-passed-count-ms",
            "m-pc-ms",
            "suite-cnt",
            "passed_count",
            "ms",
            5.0,
            &["deleg-cnt-2", "deleg-cnt-3"][..],
            "evidence_unverified",
        ),
        (
            "cm-r3-passed-count-frac",
            "m-pc-frac",
            "suite-cnt",
            "passed_count",
            "count",
            5.5,
            &["deleg-cnt-2", "deleg-cnt-3"][..],
            "evidence_unverified",
        ),
        (
            "cm-r3-passed-count-ok",
            "m-pc-ok",
            "suite-cnt",
            "passed_count",
            "count",
            5.0,
            &["deleg-cnt-2", "deleg-cnt-3"][..],
            "refutation_required",
        ),
    ] {
        let (st_c, created) = http_req(
            port,
            Method::POST,
            &format!("/api/projects/{project_a}/self-improvement/reports"),
            Some(json!({
                "botId": "bot-prop",
                "conversationId": "conv-r2",
                "clientMessageId": cm,
                "report": r3_metric_report(id, target, metric, unit, value, refs)
            })),
        )
        .await;
        assert_eq!(st_c, StatusCode::CREATED, "{cm}: {created}");
        let rid = created["reportId"].as_str().unwrap();
        let (st_g, got) = http_req(
            port,
            Method::GET,
            &format!("/api/projects/{project_a}/self-improvement/reports/{rid}"),
            None,
        )
        .await;
        assert_eq!(st_g, StatusCode::OK, "{cm}: {got}");
        assert_eq!(
            got["candidates"][0]["verdict"], "needs_check",
            "{cm}: {got}"
        );
        assert_eq!(
            got["candidates"][0]["reasonCode"], expected_reason,
            "{cm}: {got}"
        );
    }

    let alias_a = "public-alias-a";
    let alias_b = "public-alias-b";
    let writer = af_desk_db::projection_writer::ProjectionWriter::for_data_dir(&data_dir);
    writer
        .apply_snapshot_value(&json!({
            "schema": "af-board/1",
            "projects": [
                { "id": alias_a, "path": proj_a_dir.display().to_string(), "board": { "runs": [] } },
                { "id": alias_b, "path": proj_b_dir.display().to_string(), "board": { "runs": [] } }
            ]
        }))
        .expect("write projection aliases");

    let alias_report = |meas_pid: &str| {
        json!({
            "schema": "improvement-report/1",
            "projectId": alias_a,
            "commit": commit_a,
            "asOfMs": 1798416000000i64,
            "coverage": [],
            "measurements": [{
                "id": "m-alias-ok",
                "projectId": meas_pid,
                "check": "tests",
                "target": "suite-s",
                "metric": "duration_sum",
                "unit": "ms",
                "lowerIsBetter": true,
                "before": {
                    "commit": commit_a,
                    "environment": "lab-a",
                    "inputDigest": soul_sha,
                    "value": 200.0,
                    "samples": 2,
                    "evidenceRefs": ["deleg-tests-s1", "deleg-tests-s2"]
                },
                "after": null,
                "improvement": null,
                "improvementPct": null,
                "reproduce": ["replay-tests"],
                "rollback": "none",
                "verifiedScope": ["suite-s"],
                "unverifiedScope": []
            }],
            "findings": [{ "check": "tests", "target": "suite-s", "measurementIds": ["m-alias-ok"], "reasonCode": "alias_verified" }],
            "gaps": []
        })
    };
    let (st_alias_ok, alias_ok_created) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{alias_a}/self-improvement/reports"),
        Some(json!({
            "botId": "bot-prop",
            "conversationId": "conv-r2",
            "clientMessageId": "cm-r2-alias-ok",
            "report": alias_report(alias_a)
        })),
    )
    .await;
    assert_eq!(st_alias_ok, StatusCode::CREATED, "{alias_ok_created}");
    let alias_ok_rid = alias_ok_created["reportId"].as_str().unwrap();
    let (st_alias_get, alias_got) = http_req(
        port,
        Method::GET,
        &format!("/api/projects/{alias_a}/self-improvement/reports/{alias_ok_rid}"),
        None,
    )
    .await;
    assert_eq!(st_alias_get, StatusCode::OK, "{alias_got}");
    assert_eq!(alias_got["candidates"][0]["verdict"], "needs_check");
    assert_eq!(
        alias_got["candidates"][0]["reasonCode"],
        "refutation_required"
    );

    let (st_alias_mismatch, alias_mismatch_res) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{alias_a}/self-improvement/reports"),
        Some(json!({
            "botId": "bot-prop",
            "conversationId": "conv-r2",
            "clientMessageId": "cm-r2-alias-mismatch",
            "report": alias_report(alias_b)
        })),
    )
    .await;
    assert_eq!(
        st_alias_mismatch,
        StatusCode::BAD_REQUEST,
        "{alias_mismatch_res}"
    );
    assert_eq!(alias_mismatch_res["error"]["code"], "invalid_request");

    let _ = fs::remove_file(data_dir.join("projection.db"));
    let _ = fs::remove_file(data_dir.join("projection.db-wal"));
    let _ = fs::remove_file(data_dir.join("projection.db-shm"));

    let secret_report = json!({
        "schema": "improvement-report/1",
        "projectId": project_a,
        "commit": null,
        "asOfMs": 1798416000000i64,
        "coverage": [],
        "measurements": [{
            "id": "m-sec",
            "projectId": project_a,
            "check": "tools",
            "target": "read_file",
            "metric": "duration_ms",
            "unit": "ms",
            "lowerIsBetter": true,
            "before": {
                "commit": null,
                "environment": "lab-a",
                "inputDigest": soul_sha,
                "value": 42.0,
                "samples": 1,
                "evidenceRefs": ["call-r2-1"]
            },
            "after": null,
            "improvement": null,
            "improvementPct": null,
            "reproduce": ["OPENAI_API_KEY=sk-proj-1234567890abcdefghijklmnopqrstuvwxyz123456"],
            "rollback": "none",
            "verifiedScope": ["conv-r2"],
            "unverifiedScope": []
        }],
        "findings": [{ "check": "tools", "target": "read_file", "measurementIds": ["m-sec"], "reasonCode": "slow_tool" }],
        "gaps": []
    });
    let (st_sec, sec_res) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_a}/self-improvement/reports"),
        Some(json!({
            "botId": "bot-prop",
            "conversationId": "conv-r2",
            "clientMessageId": "cm-r2-secret",
            "report": secret_report
        })),
    )
    .await;
    assert_eq!(st_sec, StatusCode::BAD_REQUEST, "{sec_res}");
    assert_eq!(sec_res["error"]["code"], "secret_detected");

    let valid_r2_report = json!({
        "schema": "improvement-report/1",
        "projectId": project_a,
        "commit": commit_a,
        "asOfMs": 1798416000000i64,
        "coverage": [],
        "measurements": [
            {
                "id": "m-ok-tool",
                "projectId": project_a,
                "check": "tools",
                "target": "read_file",
                "metric": "duration_ms",
                "unit": "ms",
                "lowerIsBetter": true,
                "before": {
                    "commit": null,
                    "environment": "lab-a",
                    "inputDigest": soul_sha,
                    "value": 42.0,
                    "samples": 1,
                    "evidenceRefs": ["call-r2-1"]
                },
                "after": null,
                "improvement": null,
                "improvementPct": null,
                "reproduce": ["replay-1"],
                "rollback": "none",
                "verifiedScope": ["conv-r2"],
                "unverifiedScope": []
            },
            {
                "id": "m-ok-af-status",
                "projectId": project_a,
                "check": "tests",
                "target": "suite-real",
                "metric": "status",
                "unit": "bool",
                "lowerIsBetter": false,
                "before": {
                    "commit": commit_a,
                    "environment": "lab-a",
                    "inputDigest": soul_sha,
                    "value": 1.0,
                    "samples": 1,
                    "evidenceRefs": ["deleg-real-1"]
                },
                "after": null,
                "improvement": null,
                "improvementPct": null,
                "reproduce": ["af status"],
                "rollback": "revert",
                "verifiedScope": ["suite-real"],
                "unverifiedScope": []
            }
        ],
        "findings": [
            { "check": "tools", "target": "read_file", "measurementIds": ["m-ok-tool"], "reasonCode": "slow_tool" },
            { "check": "tests", "target": "suite-real", "measurementIds": ["m-ok-af-status"], "reasonCode": "real_receipt_verified" }
        ],
        "gaps": []
    });
    let (st_ok_rep, ok_rep) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_a}/self-improvement/reports"),
        Some(json!({
            "botId": "bot-prop",
            "conversationId": "conv-r2",
            "clientMessageId": "cm-r2-valid",
            "report": valid_r2_report
        })),
    )
    .await;
    assert_eq!(st_ok_rep, StatusCode::CREATED, "{ok_rep}");
    let ok_rid = ok_rep["reportId"].as_str().unwrap().to_string();

    let (st_xproj, xproj) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_a}/self-improvement/reports/{ok_rid}/refute"),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-r2-xproject"
        })),
    )
    .await;
    assert_eq!(st_xproj, StatusCode::CONFLICT, "{xproj}");
    assert_eq!(xproj["error"]["code"], "reviewer_unavailable");

    let db_path_rev_a = db_path.clone();
    let pid_a_rev = project_a.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_path_rev_a, None).expect("open db");
        db.with_write_tx(|tx| {
            tx.execute(
                "INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, autonomy_level, exec_tier, binding_id, policy_epoch, state, created_at, updated_at) \
                 VALUES ('bot-rev-a', 'bot-rev-a', 'Reviewer A', 'specialist', 'reviewer', ?1, 0, 1, 'bind-rev-a', 1, 'active', 1002, 1002)",
                [soul_sha],
            )?;
            tx.execute(
                "INSERT INTO desk_flags (key, value, updated_at) VALUES ('bot_project_id:bot-rev-a', ?1, 1002)",
                [&pid_a_rev],
            )?;
            tx.execute(
                "INSERT INTO rate_limit_windows (account_id, provider, auth_generation, window_id, status, used_percent, resets_at, observed_at, observation_source) \
                 VALUES ('default:codex', 'codex', 0, '5h', 'unknown', 10.0, '2099-01-01T00:00:00Z', ?1, 'synthetic')",
                [chrono::Utc::now().to_rfc3339()],
            )?;
            Ok(())
        })
        .expect("seed rev-a unknown quota");
    })
    .await
    .expect("join rev-a seed");

    let (st_unk_q, unk_q) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_a}/self-improvement/reports/{ok_rid}/refute"),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-r2-unk-quota"
        })),
    )
    .await;
    assert_eq!(st_unk_q, StatusCode::CONFLICT, "{unk_q}");
    assert_eq!(unk_q["error"]["code"], "reviewer_unavailable");

    let db_path_qbad = db_path.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_path_qbad, None).expect("open db");
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE rate_limit_windows SET status = 'manual_only' WHERE account_id = 'default:codex'",
                [],
            )?;
            Ok(())
        })
        .expect("set manual_only");
    })
    .await
    .expect("join manual_only");
    let (st_man_q, man_q) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_a}/self-improvement/reports/{ok_rid}/refute"),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-r2-manual-quota"
        })),
    )
    .await;
    assert_eq!(st_man_q, StatusCode::CONFLICT, "{man_q}");
    assert_eq!(man_q["error"]["code"], "reviewer_unavailable");

    let db_path_qinv = db_path.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_path_qinv, None).expect("open db");
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE rate_limit_windows SET status = 'ok', resets_at = 'not-a-valid-date' WHERE account_id = 'default:codex'",
                [],
            )?;
            Ok(())
        })
        .expect("set invalid resets_at");
    })
    .await
    .expect("join invalid resets_at");
    let (st_inv_q, inv_q) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_a}/self-improvement/reports/{ok_rid}/refute"),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-r2-inv-reset"
        })),
    )
    .await;
    assert_eq!(st_inv_q, StatusCode::CONFLICT, "{inv_q}");
    assert_eq!(inv_q["error"]["code"], "reviewer_unavailable");

    let db_path_qnull = db_path.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_path_qnull, None).expect("open db");
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE rate_limit_windows SET status = 'ok', used_percent = NULL, resets_at = '2099-01-01T00:00:00Z', observed_at = ?1 WHERE account_id = 'default:codex'",
                [chrono::Utc::now().to_rfc3339()],
            )?;
            Ok(())
        })
        .expect("set null used_percent");
    })
    .await
    .expect("join null used_percent");
    let (st_null_q, null_q) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_a}/self-improvement/reports/{ok_rid}/refute"),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-r3-null-pct"
        })),
    )
    .await;
    assert_eq!(st_null_q, StatusCode::CONFLICT, "{null_q}");
    assert_eq!(null_q["error"]["code"], "reviewer_unavailable");

    let db_path_qstale = db_path.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_path_qstale, None).expect("open db");
        let stale_obs = (chrono::Utc::now() - chrono::Duration::days(2)).to_rfc3339();
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE rate_limit_windows SET status = 'ok', used_percent = 10.0, resets_at = '2099-01-01T00:00:00Z', observed_at = ?1 WHERE account_id = 'default:codex'",
                [stale_obs],
            )?;
            Ok(())
        })
        .expect("set stale observed_at");
    })
    .await
    .expect("join stale observed_at");
    let (st_stale_q, stale_q) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_a}/self-improvement/reports/{ok_rid}/refute"),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-r3-stale-obs"
        })),
    )
    .await;
    assert_eq!(st_stale_q, StatusCode::CONFLICT, "{stale_q}");
    assert_eq!(stale_q["error"]["code"], "reviewer_unavailable");

    let (st_sec_cm_rep, sec_cm_rep) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_a}/self-improvement/reports"),
        Some(json!({
            "botId": "bot-prop",
            "conversationId": "conv-r2",
            "clientMessageId": "sk-proj-1234567890abcdefghijklmnopqrstuvwxyz123456",
            "report": valid_r2_report
        })),
    )
    .await;
    assert_eq!(st_sec_cm_rep, StatusCode::BAD_REQUEST, "{sec_cm_rep}");
    assert_eq!(sec_cm_rep["error"]["code"], "secret_detected");

    let (st_sec_cm_ref, sec_cm_ref) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_a}/self-improvement/reports/{ok_rid}/refute"),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "sk-proj-1234567890abcdefghijklmnopqrstuvwxyz123456"
        })),
    )
    .await;
    assert_eq!(st_sec_cm_ref, StatusCode::BAD_REQUEST, "{sec_cm_ref}");
    assert_eq!(sec_cm_ref["error"]["code"], "secret_detected");

    let db_path_sec = db_path.clone();
    let pid_sec = project_a.clone();
    let rid_sec = ok_rid.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_path_sec, None).expect("open db");
        let err = db
            .start_improvement_refutation(af_desk_db::write_bots::StartRefutationDbInput {
                project_id: &pid_sec,
                report_id: &rid_sec,
                candidate_id: "cand-1",
                expected_revision: 1,
                client_message_id: "sk-proj-1234567890abcdefghijklmnopqrstuvwxyz123456",
                preferred_reviewer_id: None,
            })
            .expect_err("secret client_message_id must fail");
        assert!(matches!(
            err,
            af_desk_db::migrate::DbError::InvalidInput {
                code: "secret_detected",
                ..
            }
        ));
    })
    .await
    .expect("join db secret test");

    let db_path_qok = db_path.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_path_qok, None).expect("open db");
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE rate_limit_windows SET status = 'ok', used_percent = 10.0, resets_at = '2099-01-01T00:00:00Z', observed_at = ?1 WHERE account_id = 'default:codex'",
                [chrono::Utc::now().to_rfc3339()],
            )?;
            Ok(())
        })
        .expect("set healthy quota");
    })
    .await
    .expect("join healthy quota");

    struct R2ReviewerRunner {
        reply: String,
    }
    impl ImprovementReviewerRunner for R2ReviewerRunner {
        fn run_review<'a>(
            &'a self,
            _project_id: &'a str,
            reviewer_bot_id: &'a str,
            _review_turn_id: &'a str,
            _prompt: &'a str,
            _timeout: Duration,
        ) -> ReviewerTurnFuture<'a> {
            assert_eq!(reviewer_bot_id, "bot-rev-a");
            let reply = self.reply.clone();
            Box::pin(async move { parse_reviewer_verdict_json(&reply) })
        }
    }

    handle.set_test_improvement_reviewer_runner(Some(std::sync::Arc::new(R2ReviewerRunner {
        reply: json!({
            "verdict": "proceed",
            "checks": ["reviewer_only"],
            "evidenceRefs": ["call-r2-1"]
        })
        .to_string(),
    })));
    let (st_miss_chk, miss_chk) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_a}/self-improvement/reports/{ok_rid}/refute"),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-r2-missing-req-checks"
        })),
    )
    .await;
    assert_eq!(st_miss_chk, StatusCode::ACCEPTED, "{miss_chk}");
    let mut miss_settled = Value::Null;
    for _ in 0..80 {
        let (_, polled) = http_req(
            port,
            Method::GET,
            &format!("/api/projects/{project_a}/self-improvement/reports/{ok_rid}"),
            None,
        )
        .await;
        if polled["candidates"][0]["reasonCode"].as_str() != Some("refutation_running") {
            miss_settled = polled;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(miss_settled["candidates"][0]["verdict"], "needs_check");
    assert_eq!(
        miss_settled["candidates"][0]["reasonCode"],
        "incomplete_refutation"
    );
    let db_path_chk = db_path.clone();
    let pid_chk = project_a.clone();
    let rid_chk = ok_rid.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_path_chk, None).expect("open db");
        let rec = db
            .get_improvement_report(&pid_chk, &rid_chk)
            .expect("get report");
        assert_eq!(
            rec.candidates[0].refutation_checks.as_deref(),
            Some(&["reviewer_only".to_string()][..])
        );
    })
    .await
    .expect("join checks assertion");

    handle.set_test_improvement_reviewer_runner(Some(std::sync::Arc::new(R2ReviewerRunner {
        reply: json!({
            "verdict": "proceed",
            "checks": ["evidence_refs", "scope_check", "report_consistency"],
            "evidenceRefs": ["wrong-ref"]
        })
        .to_string(),
    })));
    let (st_bad_ref, bad_ref) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_a}/self-improvement/reports/{ok_rid}/refute"),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-r3-mismatched-refs"
        })),
    )
    .await;
    assert_eq!(st_bad_ref, StatusCode::ACCEPTED, "{bad_ref}");
    let mut bad_ref_settled = Value::Null;
    for _ in 0..80 {
        let (_, polled) = http_req(
            port,
            Method::GET,
            &format!("/api/projects/{project_a}/self-improvement/reports/{ok_rid}"),
            None,
        )
        .await;
        if polled["candidates"][0]["reasonCode"].as_str() != Some("refutation_running") {
            bad_ref_settled = polled;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(bad_ref_settled["candidates"][0]["verdict"], "needs_check");
    assert_eq!(
        bad_ref_settled["candidates"][0]["reasonCode"],
        "incomplete_refutation"
    );

    handle.set_test_improvement_reviewer_runner(Some(std::sync::Arc::new(R2ReviewerRunner {
        reply: json!({
            "verdict": "proceed",
            "checks": ["evidence_refs", "scope_check", "report_consistency"],
            "evidenceRefs": ["call-r2-1"]
        })
        .to_string(),
    })));
    let (st_ok_ref1, ok_ref1) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_a}/self-improvement/reports/{ok_rid}/refute"),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-r2-ok-ref1"
        })),
    )
    .await;
    assert_eq!(st_ok_ref1, StatusCode::ACCEPTED, "{ok_ref1}");

    let mut ref1_settled = Value::Null;
    for _ in 0..80 {
        let (_, polled) = http_req(
            port,
            Method::GET,
            &format!("/api/projects/{project_a}/self-improvement/reports/{ok_rid}"),
            None,
        )
        .await;
        if polled["candidates"][0]["reasonCode"].as_str() != Some("refutation_running") {
            ref1_settled = polled;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(ref1_settled["candidates"][0]["verdict"], "proceed");

    handle.set_test_improvement_reviewer_runner(Some(std::sync::Arc::new(R2ReviewerRunner {
        reply: json!({
            "verdict": "proceed",
            "checks": ["evidence_refs", "scope_check", "report_consistency", "head_commit"],
            "evidenceRefs": ["deleg-real-1"]
        })
        .to_string(),
    })));
    let (st_ok_ref2, ok_ref2) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_a}/self-improvement/reports/{ok_rid}/refute"),
        Some(json!({
            "candidateId": "cand-2",
            "expectedRevision": 1,
            "clientMessageId": "cm-r2-ok-ref2"
        })),
    )
    .await;
    assert_eq!(st_ok_ref2, StatusCode::ACCEPTED, "{ok_ref2}");

    let mut ref2_settled = Value::Null;
    for _ in 0..80 {
        let (_, polled) = http_req(
            port,
            Method::GET,
            &format!("/api/projects/{project_a}/self-improvement/reports/{ok_rid}"),
            None,
        )
        .await;
        if polled["candidates"][1]["reasonCode"].as_str() != Some("refutation_running") {
            ref2_settled = polled;
            break;
        }
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
    assert_eq!(ref2_settled["candidates"][1]["verdict"], "proceed");

    fs::write(proj_a_dir.join("a.txt"), "moved\n").expect("write moved");
    run_git(&proj_a_dir, &["add", "a.txt"]);
    run_git(&proj_a_dir, &["commit", "-m", "move-head-after-proceed"]);

    let db_path_del_ev = db_path.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_path_del_ev, None).expect("open db");
        db.with_write_tx(|tx| {
            tx.execute(
                "DELETE FROM bot_chat_messages WHERE message_id = 'msg-tool-r2'",
                [],
            )?;
            Ok(())
        })
        .expect("delete tool evidence msg");
    })
    .await
    .expect("join delete tool msg");

    let (st_stale_get, stale_get) = http_req(
        port,
        Method::GET,
        &format!("/api/projects/{project_a}/self-improvement/reports/{ok_rid}"),
        None,
    )
    .await;
    assert_eq!(st_stale_get, StatusCode::OK, "{stale_get}");
    assert_eq!(stale_get["candidates"][0]["verdict"], "needs_check");
    assert_eq!(
        stale_get["candidates"][0]["reasonCode"],
        "source_evidence_deleted"
    );
    assert_eq!(stale_get["candidates"][1]["verdict"], "needs_check");
    assert_eq!(stale_get["candidates"][1]["reasonCode"], "stale_base_sha");

    struct ScriptedProposalRunner {
        report: af_protocol::project_improvement::ImprovementReport,
    }
    impl ImprovementProposalRunner for ScriptedProposalRunner {
        fn run_proposal<'a>(
            &'a self,
            _bot_id: &'a str,
            _project_id: &'a str,
            _conversation_id: &'a str,
            proposal_turn_id: &'a str,
            _prompt: &'a str,
            _timeout: Duration,
        ) -> ProposalTurnFuture<'a> {
            let turn_id = proposal_turn_id.to_string();
            let report = self.report.clone();
            Box::pin(async move {
                Ok(ProposalTurnResult {
                    proposal_turn_id: turn_id,
                    report,
                })
            })
        }
    }

    let prop_report: af_protocol::project_improvement::ImprovementReport =
        serde_json::from_value(valid_r2_report.clone()).expect("parse report");
    let (st_http_prop, http_prop_res) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_a}/self-improvement/reports"),
        Some(json!({
            "botId": "bot-prop",
            "conversationId": "conv-r2",
            "clientMessageId": "cm-r3-http-proposal-turn",
            "report": {
                "source": "proposal_turn",
                "prompt": "inspect repo for bottlenecks"
            }
        })),
    )
    .await;
    assert_eq!(st_http_prop, StatusCode::BAD_REQUEST, "{http_prop_res}");
    assert_eq!(http_prop_res["error"]["code"], "invalid_request");

    let prop_db = af_desk_db::DeskDb::open(&db_path, None).expect("open db");
    let prop_db_arc = std::sync::Arc::new(prop_db);
    let prop_state = std::sync::Arc::new(af_desk_server::routes_batch3::Batch3State::default());
    *prop_state
        .test_improvement_proposal_runner
        .lock()
        .unwrap_or_else(|p| p.into_inner()) = Some(std::sync::Arc::new(ScriptedProposalRunner {
        report: prop_report,
    }));
    let prop_rt = std::sync::Arc::new(af_desk_server::event_hub::Batch4State::default());
    let (prop_resp, executed_turn_id) = run_proposal_turn_for_report(RunProposalTurnInput {
        db: std::sync::Arc::clone(&prop_db_arc),
        state: prop_state,
        realtime: prop_rt,
        data_dir: data_dir.clone(),
        project_id: &project_a,
        bot_id: "bot-prop",
        conversation_id: "conv-r2",
        client_message_id: "cm-r2-proposal-turn",
        prompt: "inspect repo",
    })
    .await
    .expect("run proposal turn");
    let db_prop_check = af_desk_db::DeskDb::open(&db_path, None).expect("open db");
    let stored_prop = db_prop_check
        .get_improvement_report(&project_a, &prop_resp.report_id)
        .expect("get proposal report");
    assert_eq!(
        stored_prop.proposal_turn_id.as_deref(),
        Some(executed_turn_id.as_str())
    );
    assert_eq!(
        stored_prop.candidates[0].proposal_turn_id.as_deref(),
        Some(executed_turn_id.as_str())
    );
    let stored_struct = db_prop_check
        .get_improvement_report(&project_a, &ok_rid)
        .expect("get structured report");
    assert_eq!(stored_struct.source_kind, "structured");
    assert_eq!(stored_struct.proposal_turn_id, None);

    handle.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

async fn http_req_full(
    port: u16,
    method: Method,
    path: &str,
    token: Option<&str>,
    body: Option<Value>,
) -> (StatusCode, http::HeaderMap, Value) {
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
    let auth = token.unwrap_or(TEST_TOKEN);
    let bytes = body
        .map(|v| serde_json::to_vec(&v).expect("encode"))
        .unwrap_or_default();
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {auth}"));
    if !bytes.is_empty() {
        builder = builder.header("content-type", "application/json");
    }
    let req = builder
        .body(Full::new(bytes::Bytes::from(bytes)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let headers = resp.headers().clone();
    let raw = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let json_val = serde_json::from_slice(&raw)
        .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&raw) }));
    (status, headers, json_val)
}

fn init_test_git_repo_with_commit(dir: &Path, filename: &str, content: &str) -> String {
    fs::create_dir_all(dir).expect("create repo dir");
    let run = |args: &[&str]| {
        let out = af_desk_server::git_env::git_std_command()
            .arg("-C")
            .arg(dir)
            .args(args)
            .output()
            .expect("git command");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    if !dir.join(".git").exists() {
        run(&["init", "-b", "main"]);
        run(&["config", "user.email", "test@example.com"]);
        run(&["config", "user.name", "Test"]);
    }
    fs::write(dir.join(filename), content).expect("write repo file");
    run(&["add", filename]);
    run(&["commit", "-m", "commit"]);
    run(&["rev-parse", "HEAD"]).to_ascii_lowercase()
}

async fn wait_for_verdict(
    port: u16,
    project_id: &str,
    report_id: &str,
    candidate_idx: usize,
    expected_verdict: &str,
) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(5);
    loop {
        let (st, body) = http_req(
            port,
            Method::GET,
            &format!("/api/projects/{project_id}/self-improvement/reports/{report_id}"),
            None,
        )
        .await;
        assert_eq!(st, StatusCode::OK, "{body}");
        let cand = &body["candidates"][candidate_idx];
        let verdict = cand["verdict"].as_str().unwrap_or("");
        let reason = cand["reasonCode"].as_str().unwrap_or("");
        if verdict == expected_verdict && reason != "refutation_running" {
            return body;
        }
        assert!(
            tokio::time::Instant::now() < deadline,
            "timed out waiting for verdict {expected_verdict}, got {body}"
        );
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[tokio::test]
async fn improvement_select_once_and_handoff_e2e() {
    let root = unique_temp_dir("impr-p0-06-e2e");
    let data_dir = root.join("data");
    let lock_dir = root.join("locks");
    let general_dir = root.join("general-docs");
    let coding_dir = root.join("coding-repo");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&general_dir).expect("general dir");
    fs::write(general_dir.join("notes.md"), "original-notes-content\n").expect("write notes");
    let initial_sha = init_test_git_repo_with_commit(&coding_dir, "lib.rs", "pub fn a() {}\n");

    let af_calls_log = root.join("af-calls.log");
    let fake_af = root.join("fake-af.sh");
    let script = format!(
        "#!/bin/sh\nset -eu\nif [ \"${{1:-}}\" = \"state-root\" ]; then\n  printf '{{\"resolved\":\"{state_root}\",\"source\":\"env\"}}\\n'\n  exit 0\nfi\nif [ \"${{1:-}}\" = \"host\" ] && [ \"${{2:-}}\" = \"id\" ]; then\n  printf '0190a1b2-c3d4-7e5f-8a9b-0000000000aa\\n'\n  exit 0\nfi\nif [ \"${{1:-}}\" = \"status\" ]; then\n  printf '{{\"schema\":\"af-board/1\",\"runs\":[]}}\\n'\n  exit 0\nfi\necho \"$*\" >> \"{log}\"\nif [ \"${{1:-}}\" = \"start\" ]; then\n  printf '{{\"run\":\"afrun-impr-1\",\"branch\":\"af/afrun-impr-1\"}}\\n'\n  exit 0\nfi\necho \"unexpected args: $*\" >&2\nexit 2\n",
        state_root = root.join("state-root").display(),
        log = af_calls_log.display(),
    );
    fs::write(&fake_af, script).expect("write fake af");
    fs::set_permissions(&fake_af, fs::Permissions::from_mode(0o755)).expect("chmod fake af");
    fs::write(
        data_dir.join("tools.lock.json"),
        serde_json::to_string(&json!({
            "schema": 1,
            "af": { "path": fake_af.display().to_string() }
        }))
        .expect("serialize tools lock"),
    )
    .expect("write tools lock");

    fs::write(
        data_dir.join("settings.json"),
        serde_json::to_string(&json!({
            "providers": { "disabled": ["claude", "codex", "cursor", "gemini"] },
            "selfImprovement": { "enabled": false, "proposalMode": "draft_only" }
        }))
        .expect("serialize settings"),
    )
    .expect("write settings");

    let handle = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let port = handle.port();

    let (st_gen, created_gen) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "General Notes",
            "path": general_dir.display().to_string(),
            "projectMode": "general"
        })),
    )
    .await;
    assert_eq!(st_gen, StatusCode::CREATED, "{created_gen}");
    let general_pid = created_gen["project"]["id"].as_str().unwrap().to_string();

    let (st_code, created_code) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "Coding Repo",
            "path": coding_dir.display().to_string(),
            "projectMode": "coding"
        })),
    )
    .await;
    assert_eq!(st_code, StatusCode::CREATED, "{created_code}");
    let coding_pid = created_code["project"]["id"].as_str().unwrap().to_string();

    let (st_snap_off, snap_off) = http_req(port, Method::GET, "/api/snapshot", None).await;
    assert_eq!(st_snap_off, StatusCode::OK);
    assert_eq!(
        snap_off["capabilities"]["items"]["bots.project_improvement_handoff"]["state"],
        "unavailable"
    );

    let (st_sel_off, _, sel_off) = http_req_full(
        port,
        Method::POST,
        &format!("/api/projects/{general_pid}/self-improvement/reports/rep-off/select"),
        None,
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-off"
        })),
    )
    .await;
    assert_eq!(st_sel_off, StatusCode::SERVICE_UNAVAILABLE, "{sel_off}");
    assert_eq!(
        sel_off["error"]["capability"],
        "bots.project_improvement_handoff"
    );

    let (st_enable, _) = http_req(
        port,
        Method::PATCH,
        "/api/settings",
        Some(json!({ "selfImprovement": { "enabled": true, "proposalMode": "draft_only" } })),
    )
    .await;
    assert_eq!(st_enable, StatusCode::OK);

    let (st_snap_on, snap_on) = http_req(port, Method::GET, "/api/snapshot", None).await;
    assert_eq!(st_snap_on, StatusCode::OK);
    assert_eq!(
        snap_on["capabilities"]["items"]["bots.project_improvement_handoff"]["state"],
        "available"
    );

    let (st_mna, mna_headers, _) = http_req_full(
        port,
        Method::GET,
        &format!("/api/projects/{general_pid}/self-improvement/reports/rep-x/select"),
        None,
        None,
    )
    .await;
    assert_eq!(st_mna, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(
        mna_headers.get("allow").and_then(|v| v.to_str().ok()),
        Some("POST")
    );
    assert_eq!(
        mna_headers
            .get("cache-control")
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );

    let (st_pair_ro, pair_ro) = http_req(
        port,
        Method::POST,
        "/api/network/mobile-pair",
        Some(json!({ "scope": "mobile:readonly", "allowLoopback": true })),
    )
    .await;
    assert_eq!(st_pair_ro, StatusCode::OK, "{pair_ro}");
    let (st_ex_ro, ex_ro) = http_req(
        port,
        Method::POST,
        "/api/auth/pair/exchange",
        Some(json!({ "code": pair_ro["code"], "deviceName": "RoPhone" })),
    )
    .await;
    assert_eq!(st_ex_ro, StatusCode::OK, "{ex_ro}");
    let ro_token = ex_ro["sessionToken"].as_str().unwrap().to_string();

    let (st_ro_sel, _, ro_sel) = http_req_full(
        port,
        Method::POST,
        &format!("/api/projects/{general_pid}/self-improvement/reports/rep-x/select"),
        Some(&ro_token),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-ro-sel"
        })),
    )
    .await;
    assert_eq!(st_ro_sel, StatusCode::FORBIDDEN, "{ro_sel}");

    let soul_sha = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    let db_path = data_dir.join("agentflow.db");
    let db_seed = db_path.clone();
    let g_pid_seed = general_pid.clone();
    let c_pid_seed = coding_pid.clone();
    let sha_seed = initial_sha.clone();
    let receipt_tests = json!({
        "headCommitSha": sha_seed,
        "kind": "tests",
        "target": "suite-p06",
        "samples": 1,
        "passed": true,
        "durationMs": 250.0,
        "checks": [{ "kind": "tests", "target": "suite-p06", "samples": 1, "passed": true, "durationMs": 250.0 }]
    })
    .to_string();

    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_seed, None).expect("open db");
        db.with_write_tx(|tx| {
            tx.execute(
                "INSERT INTO provider_bindings (binding_id, harness, model, auth_mode) \
                 VALUES ('bind-p06', 'codex', 'gpt-5', 'host_cli_login')",
                [],
            )?;
            tx.execute(
                "INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, autonomy_level, exec_tier, binding_id, policy_epoch, state, created_at, updated_at) \
                 VALUES ('bot-prop-g', 'bot-prop-g', 'GenProp', 'specialist', 'reviewer', ?1, 0, 1, 'bind-p06', 1, 'active', 1000, 1000)",
                [soul_sha],
            )?;
            tx.execute(
                "INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, autonomy_level, exec_tier, binding_id, policy_epoch, state, created_at, updated_at) \
                 VALUES ('bot-rev-g', 'bot-rev-g', 'GenRev', 'specialist', 'reviewer', ?1, 0, 1, 'bind-p06', 1, 'active', 1001, 1001)",
                [soul_sha],
            )?;
            tx.execute(
                "INSERT INTO desk_flags (key, value, updated_at) VALUES ('bot_project_id:bot-rev-g', ?1, 1001)",
                [&g_pid_seed],
            )?;
            tx.execute(
                "INSERT INTO bot_conversations (conversation_id, bot_id, title, created_at, updated_at) \
                 VALUES ('conv-g', 'bot-prop-g', 'General', 1000, 1000)",
                [],
            )?;
            tx.execute(
                "INSERT INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, linked_project_id, tool_events_json, phase, created_at) \
                 VALUES ('msg-tool-g', 'conv-g', 'bot-prop-g', 1, 'assistant', 'tool output', ?1, '[{\"callId\":\"call-g-1\",\"tool\":\"read_file\",\"status\":\"done\",\"durationMs\":42},{\"callId\":\"call-g-pay\",\"tool\":\"billing_api\",\"status\":\"done\",\"durationMs\":99}]', 'done', 1001)",
                [&g_pid_seed],
            )?;
            tx.execute(
                "INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, autonomy_level, exec_tier, binding_id, policy_epoch, state, created_at, updated_at) \
                 VALUES ('bot-prop-c', 'bot-prop-c', 'CodeProp', 'specialist', 'reviewer', ?1, 0, 1, 'bind-p06', 1, 'active', 1002, 1002)",
                [soul_sha],
            )?;
            tx.execute(
                "INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, autonomy_level, exec_tier, binding_id, policy_epoch, state, created_at, updated_at) \
                 VALUES ('bot-rev-c', 'bot-rev-c', 'CodeRev', 'specialist', 'reviewer', ?1, 0, 1, 'bind-p06', 1, 'active', 1003, 1003)",
                [soul_sha],
            )?;
            tx.execute(
                "INSERT INTO desk_flags (key, value, updated_at) VALUES ('bot_project_id:bot-rev-c', ?1, 1003)",
                [&c_pid_seed],
            )?;
            tx.execute(
                "INSERT INTO bot_conversations (conversation_id, bot_id, title, created_at, updated_at) \
                 VALUES ('conv-c', 'bot-prop-c', 'Coding', 1002, 1002)",
                [],
            )?;
            tx.execute(
                "INSERT INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, linked_project_id, tool_events_json, phase, created_at) \
                 VALUES ('msg-code-ev', 'conv-c', 'bot-prop-c', 1, 'assistant', 'code ev', ?1, '[{\"callId\":\"call-c-1\",\"tool\":\"run_cmd\",\"status\":\"done\",\"durationMs\":10}]', 'done', 1003)",
                [&c_pid_seed],
            )?;
            tx.execute(
                "INSERT INTO af_delegations (delegation_id, request_id, bot_id, run_id, step_id, repo_id, task_sha256, repeat_failed_task_key, taint, af_run_id, status, observed_at, receipt_json) \
                 VALUES ('deleg-p06-tests', 'req-p06-tests', 'bot-prop-c', 'run-p06-tests', 'step-p06-1', ?1, 'cccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccccc', 'k-p06-tests', 0, 'afrun-p06-tests', 'DONE_VERIFIED', 1005, ?2)",
                af_desk_db::rusqlite::params![&c_pid_seed, receipt_tests],
            )?;
            tx.execute(
                "INSERT INTO rate_limit_windows (account_id, provider, auth_generation, window_id, status, used_percent, resets_at, observed_at, observation_source) \
                 VALUES ('default:codex', 'codex', 0, '5h', 'ok', 10.0, '2099-01-01T00:00:00Z', ?1, 'synthetic')",
                [chrono::Utc::now().to_rfc3339()],
            )?;
            Ok(())
        })
        .expect("seed p06 db");
    })
    .await
    .expect("join seed");

    struct ScriptedP06Reviewer {
        verdict_json: std::sync::Mutex<String>,
    }
    impl af_desk_server::self_improvement::project_improvement::ImprovementReviewerRunner
        for ScriptedP06Reviewer
    {
        fn run_review<'a>(
            &'a self,
            _project_id: &'a str,
            _reviewer_bot_id: &'a str,
            _review_turn_id: &'a str,
            _prompt: &'a str,
            _timeout: Duration,
        ) -> af_desk_server::self_improvement::project_improvement::ReviewerTurnFuture<'a> {
            let raw = self.verdict_json.lock().unwrap().clone();
            Box::pin(async move {
                af_desk_server::self_improvement::project_improvement::parse_reviewer_verdict_json(
                    &raw,
                )
            })
        }
    }

    let reviewer = std::sync::Arc::new(ScriptedP06Reviewer {
        verdict_json: std::sync::Mutex::new(
            json!({
                "verdict": "proceed",
                "checks": ["evidence_refs", "scope_check", "report_consistency"],
                "evidenceRefs": ["call-g-1"]
            })
            .to_string(),
        ),
    });
    handle.set_test_improvement_reviewer_runner(Some(reviewer.clone()));

    let gen_report = json!({
        "schema": "improvement-report/1",
        "projectId": general_pid,
        "commit": null,
        "asOfMs": 1798416000000i64,
        "coverage": [],
        "measurements": [
            {
                "id": "m-g-ok",
                "projectId": general_pid,
                "check": "tools",
                "target": "read_file",
                "metric": "duration_sum",
                "unit": "ms",
                "lowerIsBetter": true,
                "before": {
                    "commit": null,
                    "environment": "lab-a",
                    "inputDigest": soul_sha,
                    "value": 42.0,
                    "samples": 1,
                    "evidenceRefs": ["call-g-1"]
                },
                "after": null,
                "improvement": null,
                "improvementPct": null,
                "reproduce": ["replay-g"],
                "rollback": "none",
                "verifiedScope": ["conv-g"],
                "unverifiedScope": []
            },
            {
                "id": "m-g-pay",
                "projectId": general_pid,
                "check": "tools",
                "target": "billing_api",
                "metric": "duration_sum",
                "unit": "ms",
                "lowerIsBetter": true,
                "before": {
                    "commit": null,
                    "environment": "lab-a",
                    "inputDigest": soul_sha,
                    "value": 99.0,
                    "samples": 1,
                    "evidenceRefs": ["call-g-pay"]
                },
                "after": null,
                "improvement": null,
                "improvementPct": null,
                "reproduce": ["replay-pay"],
                "rollback": "none",
                "verifiedScope": ["conv-g"],
                "unverifiedScope": []
            },
            {
                "id": "m-g-unv",
                "projectId": general_pid,
                "check": "tools",
                "target": "unverified_tool",
                "metric": "duration_sum",
                "unit": "ms",
                "lowerIsBetter": true,
                "before": {
                    "commit": null,
                    "environment": "lab-a",
                    "inputDigest": soul_sha,
                    "value": 5.0,
                    "samples": 1,
                    "evidenceRefs": ["call-missing"]
                },
                "after": null,
                "improvement": null,
                "improvementPct": null,
                "reproduce": ["replay-unv"],
                "rollback": "none",
                "verifiedScope": [],
                "unverifiedScope": ["missing"]
            }
        ],
        "findings": [
            { "check": "tools", "target": "read_file", "measurementIds": ["m-g-ok"], "reasonCode": "slow_tool" },
            { "check": "tools", "target": "billing_api", "measurementIds": ["m-g-pay"], "reasonCode": "billing_cost" },
            { "check": "tools", "target": "unverified_tool", "measurementIds": ["m-g-unv"], "reasonCode": "slow_tool" }
        ],
        "gaps": []
    });

    let (st_g_rep, g_rep) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{general_pid}/self-improvement/reports"),
        Some(json!({
            "botId": "bot-prop-g",
            "conversationId": "conv-g",
            "clientMessageId": "cm-g-rep",
            "report": gen_report
        })),
    )
    .await;
    assert_eq!(st_g_rep, StatusCode::CREATED, "{g_rep}");
    let g_rid = g_rep["reportId"].as_str().unwrap().to_string();

    let (st_cross, cross) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{coding_pid}/self-improvement/reports/{g_rid}/select"),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-cross"
        })),
    )
    .await;
    assert_eq!(st_cross, StatusCode::NOT_FOUND, "{cross}");
    assert_eq!(cross["error"]["code"], "report_not_found");

    let (st_stale_rev, stale_rev) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{general_pid}/self-improvement/reports/{g_rid}/select"),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 42,
            "clientMessageId": "cm-stale-rev"
        })),
    )
    .await;
    assert_eq!(st_stale_rev, StatusCode::CONFLICT, "{stale_rev}");
    assert_eq!(stale_rev["error"]["code"], "stale_report");

    let (st_unknown_field, unknown_field) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{general_pid}/self-improvement/reports/{g_rid}/select"),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-unk",
            "verdict": "proceed"
        })),
    )
    .await;
    assert_eq!(st_unknown_field, StatusCode::BAD_REQUEST, "{unknown_field}");
    assert_eq!(unknown_field["error"]["code"], "invalid_request");

    let (st_unv_sel, unv_sel) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{general_pid}/self-improvement/reports/{g_rid}/select"),
        Some(json!({
            "candidateId": "cand-3",
            "expectedRevision": 1,
            "clientMessageId": "cm-unv"
        })),
    )
    .await;
    assert_eq!(st_unv_sel, StatusCode::CONFLICT, "{unv_sel}");
    assert_eq!(unv_sel["error"]["code"], "refutation_required");

    let (st_ro_cand, ro_cand) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{general_pid}/self-improvement/reports/{g_rid}/select"),
        Some(json!({
            "candidateId": "cand-2",
            "expectedRevision": 1,
            "clientMessageId": "cm-ro-cand"
        })),
    )
    .await;
    assert_eq!(st_ro_cand, StatusCode::FORBIDDEN, "{ro_cand}");
    assert_eq!(ro_cand["error"]["code"], "report_only");

    let (st_ref_g, _) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{general_pid}/self-improvement/reports/{g_rid}/refute"),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-ref-g"
        })),
    )
    .await;
    assert_eq!(st_ref_g, StatusCode::ACCEPTED);
    wait_for_verdict(port, &general_pid, &g_rid, 0, "proceed").await;

    let (st_sel_g, sel_g_headers, sel_g) = http_req_full(
        port,
        Method::POST,
        &format!("/api/projects/{general_pid}/self-improvement/reports/{g_rid}/select"),
        None,
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-sel-g1"
        })),
    )
    .await;
    assert_eq!(st_sel_g, StatusCode::CREATED, "{sel_g}");
    assert_eq!(
        sel_g_headers
            .get("cache-control")
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );
    let g_approval_id = sel_g["approvalId"].as_str().unwrap().to_string();
    assert!(
        g_approval_id.starts_with("impr_appr_"),
        "expected impr_appr_ prefix, got {g_approval_id}"
    );
    let g_policy_epoch = sel_g["policyEpoch"].as_i64().unwrap();
    let g_payload_sha = sel_g["payloadSha256"].as_str().unwrap().to_string();

    let (st_get_miss, miss_headers, miss_body) = http_req_full(
        port,
        Method::GET,
        &format!("/api/projects/{general_pid}/self-improvement/reports/rep-does-not-exist"),
        None,
        None,
    )
    .await;
    assert_eq!(st_get_miss, StatusCode::NOT_FOUND, "{miss_body}");
    assert_eq!(
        miss_headers
            .get("cache-control")
            .and_then(|v| v.to_str().ok()),
        Some("no-store")
    );

    let (st_sel_replay, sel_replay) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{general_pid}/self-improvement/reports/{g_rid}/select"),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-sel-g1"
        })),
    )
    .await;
    assert_eq!(st_sel_replay, StatusCode::CREATED, "{sel_replay}");
    assert_eq!(sel_replay["approvalId"], g_approval_id);

    let (st_sel_dup_key, sel_dup_key) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{general_pid}/self-improvement/reports/{g_rid}/select"),
        Some(json!({
            "candidateId": "cand-2",
            "expectedRevision": 1,
            "clientMessageId": "cm-sel-g1"
        })),
    )
    .await;
    assert_eq!(st_sel_dup_key, StatusCode::CONFLICT, "{sel_dup_key}");
    assert_eq!(sel_dup_key["error"]["code"], "request_conflict");

    let (st_sel_other, sel_other) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{general_pid}/self-improvement/reports/{g_rid}/select"),
        Some(json!({
            "candidateId": "cand-2",
            "expectedRevision": 1,
            "clientMessageId": "cm-sel-g2"
        })),
    )
    .await;
    assert_eq!(st_sel_other, StatusCode::CONFLICT, "{sel_other}");
    assert_eq!(sel_other["error"]["code"], "selection_conflict");

    let (st_direct_approve, direct_approve) = http_req(
        port,
        Method::POST,
        &format!("/api/bots/bot-prop-g/approvals/{g_approval_id}/approve"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st_direct_approve, StatusCode::CONFLICT, "{direct_approve}");
    assert_eq!(
        direct_approve["error"]["code"],
        "improvement_requires_execute"
    );

    let (st_missing_bind, missing_bind) = http_req(
        port,
        Method::POST,
        &format!("/api/bots/bot-prop-g/approvals/{g_approval_id}/execute"),
        Some(json!({ "decision": "approve" })),
    )
    .await;
    assert_eq!(st_missing_bind, StatusCode::BAD_REQUEST, "{missing_bind}");
    assert_eq!(missing_bind["error"]["code"], "invalid_request");

    let exec_body = json!({
        "decision": "approve",
        "expectedPayloadSha256": g_payload_sha,
        "expectedPolicyEpoch": g_policy_epoch
    });
    let g_exec_path = format!("/api/bots/bot-prop-g/approvals/{g_approval_id}/execute");
    let ((st_e1, e1), (st_e2, e2)) = tokio::join!(
        http_req(port, Method::POST, &g_exec_path, Some(exec_body.clone()),),
        http_req(port, Method::POST, &g_exec_path, Some(exec_body.clone()),),
    );
    let statuses = [st_e1, st_e2];
    assert_eq!(
        statuses.iter().filter(|s| **s == StatusCode::OK).count(),
        1,
        "expected exactly 1 OK: ({st_e1}, {e1}) / ({st_e2}, {e2})"
    );
    assert_eq!(
        statuses
            .iter()
            .filter(|s| **s == StatusCode::CONFLICT)
            .count(),
        1,
        "expected exactly 1 CONFLICT: ({st_e1}, {e1}) / ({st_e2}, {e2})"
    );
    let ok_exec = if st_e1 == StatusCode::OK { &e1 } else { &e2 };
    assert_eq!(ok_exec["status"], "executed", "{ok_exec}");
    assert_eq!(ok_exec["handoffKind"], "doc_draft", "{ok_exec}");
    assert_eq!(ok_exec["sealedEvent"], true);
    let deliverable_id = ok_exec["deliverableId"].as_str().unwrap().to_string();
    let draft_file = data_dir
        .join("improvement-drafts")
        .join(format!("{deliverable_id}.json"));
    assert!(
        draft_file.is_file(),
        "expected persisted doc draft file outside project dir: {}",
        draft_file.display()
    );
    assert_eq!(
        fs::read_to_string(general_dir.join("notes.md")).unwrap(),
        "original-notes-content\n"
    );

    let (st_g_after, g_after) = http_req(
        port,
        Method::GET,
        &format!("/api/projects/{general_pid}/self-improvement/reports/{g_rid}"),
        None,
    )
    .await;
    assert_eq!(st_g_after, StatusCode::OK, "{g_after}");
    assert_eq!(g_after["selectedCandidateId"], "cand-1");
    assert_eq!(g_after["candidates"][0]["approvalId"], g_approval_id);
    assert_eq!(g_after["candidates"][0]["handoffStatus"], "executed");
    assert_eq!(g_after["candidates"][0]["handoffRef"], deliverable_id);

    let db_check_g = db_path.clone();
    let deliv_check = deliverable_id.clone();
    let g_pid_check = general_pid.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_check_g, None).expect("open db");
        let (state, seal_count, del_count): (String, i64, i64) = db
            .with_write_tx(|tx| {
                let state: String = tx.query_row(
                    "SELECT receipt_state FROM bot_deliverables WHERE deliverable_id = ?1",
                    [&deliv_check],
                    |r| r.get(0),
                )?;
                let seal_count: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM events WHERE type = 'deliverable.sealed'",
                    [],
                    |r| r.get(0),
                )?;
                let del_count: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM af_delegations WHERE repo_id = ?1",
                    [&g_pid_check],
                    |r| r.get(0),
                )?;
                Ok((state, seal_count, del_count))
            })
            .expect("query general handoff");
        assert_eq!(state, "SEALED");
        assert_eq!(seal_count, 1);
        assert_eq!(del_count, 0);
    })
    .await
    .expect("join db check g");

    let deny_report = json!({
        "schema": "improvement-report/1",
        "projectId": general_pid,
        "commit": null,
        "asOfMs": 1798416001000i64,
        "coverage": [],
        "measurements": [
            {
                "id": "m-g-deny",
                "projectId": general_pid,
                "check": "tools",
                "target": "read_file",
                "metric": "duration_sum",
                "unit": "ms",
                "lowerIsBetter": true,
                "before": {
                    "commit": null,
                    "environment": "lab-a",
                    "inputDigest": soul_sha,
                    "value": 42.0,
                    "samples": 1,
                    "evidenceRefs": ["call-g-1"]
                },
                "after": null,
                "improvement": null,
                "improvementPct": null,
                "reproduce": ["replay-deny"],
                "rollback": "none",
                "verifiedScope": ["conv-g"],
                "unverifiedScope": []
            }
        ],
        "findings": [
            { "check": "tools", "target": "read_file", "measurementIds": ["m-g-deny"], "reasonCode": "slow_tool" }
        ],
        "gaps": []
    });
    let (st_d_rep, d_rep) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{general_pid}/self-improvement/reports"),
        Some(json!({
            "botId": "bot-prop-g",
            "conversationId": "conv-g",
            "clientMessageId": "cm-d-rep",
            "report": deny_report
        })),
    )
    .await;
    assert_eq!(st_d_rep, StatusCode::CREATED, "{d_rep}");
    let d_rid = d_rep["reportId"].as_str().unwrap().to_string();
    let (st_ref_d, _) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{general_pid}/self-improvement/reports/{d_rid}/refute"),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-ref-d"
        })),
    )
    .await;
    assert_eq!(st_ref_d, StatusCode::ACCEPTED);
    wait_for_verdict(port, &general_pid, &d_rid, 0, "proceed").await;

    let (st_sel_d, sel_d) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{general_pid}/self-improvement/reports/{d_rid}/select"),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-sel-d"
        })),
    )
    .await;
    assert_eq!(st_sel_d, StatusCode::CREATED, "{sel_d}");
    let d_aid = sel_d["approvalId"].as_str().unwrap().to_string();
    assert!(d_aid.starts_with("impr_appr_"));
    let d_epoch = sel_d["policyEpoch"].as_i64().unwrap();
    let d_sha = sel_d["payloadSha256"].as_str().unwrap().to_string();

    let (st_ticket_issue, ticket_issue) = http_req(
        port,
        Method::POST,
        "/api/bots/tickets/issue",
        Some(json!({
            "approvalId": d_aid,
            "cardId": "card-bypass",
            "action": "approve",
            "payloadSha256": d_sha,
            "policyEpoch": d_epoch
        })),
    )
    .await;
    assert_eq!(st_ticket_issue, StatusCode::CONFLICT, "{ticket_issue}");
    assert_eq!(
        ticket_issue["error"]["code"],
        "improvement_requires_execute"
    );

    let (st_ro_deny, _, ro_deny) = http_req_full(
        port,
        Method::POST,
        &format!("/api/bots/bot-prop-g/approvals/{d_aid}/deny"),
        Some(&ro_token),
        Some(json!({
            "expectedPayloadSha256": d_sha,
            "expectedPolicyEpoch": d_epoch
        })),
    )
    .await;
    assert_eq!(st_ro_deny, StatusCode::FORBIDDEN, "{ro_deny}");

    let (st_pair_std, pair_std) = http_req(
        port,
        Method::POST,
        "/api/network/mobile-pair",
        Some(json!({ "scope": "mobile:standard", "allowLoopback": true })),
    )
    .await;
    assert_eq!(st_pair_std, StatusCode::OK, "{pair_std}");
    let (st_ex_std, ex_std) = http_req(
        port,
        Method::POST,
        "/api/auth/pair/exchange",
        Some(json!({ "code": pair_std["code"], "deviceName": "StdPhone" })),
    )
    .await;
    assert_eq!(st_ex_std, StatusCode::OK, "{ex_std}");
    let std_token = ex_std["sessionToken"].as_str().unwrap().to_string();

    let (st_std_deny, _, std_deny) = http_req_full(
        port,
        Method::POST,
        &format!("/api/bots/bot-prop-g/approvals/{d_aid}/deny"),
        Some(&std_token),
        Some(json!({
            "expectedPayloadSha256": d_sha,
            "expectedPolicyEpoch": d_epoch
        })),
    )
    .await;
    assert_eq!(st_std_deny, StatusCode::FORBIDDEN, "{std_deny}");
    assert_eq!(std_deny["error"]["code"], "owner_required");

    let (st_std_exec, _, std_exec) = http_req_full(
        port,
        Method::POST,
        &format!("/api/bots/bot-prop-g/approvals/{d_aid}/execute"),
        Some(&std_token),
        Some(json!({
            "decision": "approve",
            "expectedPayloadSha256": d_sha,
            "expectedPolicyEpoch": d_epoch
        })),
    )
    .await;
    assert_eq!(st_std_exec, StatusCode::FORBIDDEN, "{std_exec}");
    assert_eq!(std_exec["error"]["code"], "owner_required");

    let (st_std_ticket, _, std_ticket) = http_req_full(
        port,
        Method::POST,
        "/api/bots/tickets/issue",
        Some(&std_token),
        Some(json!({
            "approvalId": d_aid,
            "cardId": "card-bypass-std",
            "action": "approve",
            "payloadSha256": d_sha,
            "policyEpoch": d_epoch
        })),
    )
    .await;
    assert_eq!(st_std_ticket, StatusCode::CONFLICT, "{std_ticket}");
    assert_eq!(std_ticket["error"]["code"], "improvement_requires_execute");

    let (st_missing_decision, missing_decision) = http_req(
        port,
        Method::POST,
        &format!("/api/bots/bot-prop-g/approvals/{d_aid}/execute"),
        Some(json!({
            "expectedPayloadSha256": d_sha,
            "expectedPolicyEpoch": d_epoch
        })),
    )
    .await;
    assert_eq!(
        st_missing_decision,
        StatusCode::BAD_REQUEST,
        "{missing_decision}"
    );
    assert_eq!(missing_decision["error"]["code"], "invalid_request");

    let (st_deny, deny_res) = http_req(
        port,
        Method::POST,
        &format!("/api/bots/bot-prop-g/approvals/{d_aid}/execute"),
        Some(json!({
            "decision": "deny",
            "expectedPayloadSha256": d_sha,
            "expectedPolicyEpoch": d_epoch
        })),
    )
    .await;
    assert_eq!(st_deny, StatusCode::OK, "{deny_res}");
    assert_eq!(deny_res["status"], "denied");

    let (st_d_after, d_after) = http_req(
        port,
        Method::GET,
        &format!("/api/projects/{general_pid}/self-improvement/reports/{d_rid}"),
        None,
    )
    .await;
    assert_eq!(st_d_after, StatusCode::OK, "{d_after}");
    assert_eq!(d_after["candidates"][0]["handoffStatus"], "denied");

    let (st_approve_after_deny, _) = http_req(
        port,
        Method::POST,
        &format!("/api/bots/bot-prop-g/approvals/{d_aid}/execute"),
        Some(json!({
            "decision": "approve",
            "expectedPayloadSha256": d_sha,
            "expectedPolicyEpoch": d_epoch
        })),
    )
    .await;
    assert_eq!(st_approve_after_deny, StatusCode::CONFLICT);

    *reviewer.verdict_json.lock().unwrap() = json!({
        "verdict": "proceed",
        "checks": ["evidence_refs", "scope_check", "report_consistency", "head_commit"],
        "evidenceRefs": ["deleg-p06-tests"]
    })
    .to_string();

    let code_report = json!({
        "schema": "improvement-report/1",
        "projectId": coding_pid,
        "commit": initial_sha,
        "asOfMs": 1798416002000i64,
        "coverage": [],
        "measurements": [
            {
                "id": "m-c-tests",
                "projectId": coding_pid,
                "check": "tests",
                "target": "suite-p06",
                "metric": "test_total",
                "unit": "ms",
                "lowerIsBetter": true,
                "before": {
                    "commit": initial_sha,
                    "environment": "lab-a",
                    "inputDigest": soul_sha,
                    "value": 250.0,
                    "samples": 1,
                    "evidenceRefs": ["deleg-p06-tests"]
                },
                "after": null,
                "improvement": null,
                "improvementPct": null,
                "reproduce": ["replay-c"],
                "rollback": "git revert",
                "verifiedScope": ["conv-c"],
                "unverifiedScope": []
            }
        ],
        "findings": [
            { "check": "tests", "target": "suite-p06", "measurementIds": ["m-c-tests"], "reasonCode": "slow_tests" }
        ],
        "gaps": []
    });

    let (st_c_rep, c_rep) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{coding_pid}/self-improvement/reports"),
        Some(json!({
            "botId": "bot-prop-c",
            "conversationId": "conv-c",
            "clientMessageId": "cm-c-rep",
            "report": code_report
        })),
    )
    .await;
    assert_eq!(st_c_rep, StatusCode::CREATED, "{c_rep}");
    let c_rid = c_rep["reportId"].as_str().unwrap().to_string();

    let (st_ref_c, _) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{coding_pid}/self-improvement/reports/{c_rid}/refute"),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-ref-c"
        })),
    )
    .await;
    assert_eq!(st_ref_c, StatusCode::ACCEPTED);
    wait_for_verdict(port, &coding_pid, &c_rid, 0, "proceed").await;

    let (st_sel_c, sel_c) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{coding_pid}/self-improvement/reports/{c_rid}/select"),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-sel-c"
        })),
    )
    .await;
    assert_eq!(st_sel_c, StatusCode::CREATED, "{sel_c}");
    let c_aid = sel_c["approvalId"].as_str().unwrap().to_string();
    assert!(c_aid.starts_with("impr_appr_"));
    let c_epoch = sel_c["policyEpoch"].as_i64().unwrap();
    let c_sha = sel_c["payloadSha256"].as_str().unwrap().to_string();

    let db_before_projless = db_path.clone();
    let (approvals_before, delegations_before) = tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_before_projless, None).expect("open db");
        db.with_write_tx(|tx| {
            let approvals: i64 = tx.query_row(
                "SELECT COUNT(*) FROM bot_approvals WHERE bot_id = 'bot-prop-c'",
                [],
                |r| r.get(0),
            )?;
            let delegations: i64 =
                tx.query_row("SELECT COUNT(*) FROM af_delegations", [], |r| r.get(0))?;
            Ok((approvals, delegations))
        })
        .expect("count before projectless")
    })
    .await
    .expect("join before projectless");

    let (st_projectless, projectless) = http_req(
        port,
        Method::POST,
        "/api/bots/bot-prop-c/delegate-af",
        Some(json!({
            "task": "Check=tests"
        })),
    )
    .await;
    assert_eq!(st_projectless, StatusCode::BAD_REQUEST, "{projectless}");
    assert_eq!(projectless["error"]["code"], "project_required");

    let db_after_projless = db_path.clone();
    let (approvals_after, delegations_after) = tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_after_projless, None).expect("open db");
        db.with_write_tx(|tx| {
            let approvals: i64 = tx.query_row(
                "SELECT COUNT(*) FROM bot_approvals WHERE bot_id = 'bot-prop-c'",
                [],
                |r| r.get(0),
            )?;
            let delegations: i64 =
                tx.query_row("SELECT COUNT(*) FROM af_delegations", [], |r| r.get(0))?;
            Ok((approvals, delegations))
        })
        .expect("count after projectless")
    })
    .await
    .expect("join after projectless");
    assert_eq!(approvals_after, approvals_before);
    assert_eq!(delegations_after, delegations_before);

    let (st_bypass_del, bypass_del) = http_req(
        port,
        Method::POST,
        "/api/bots/bot-prop-c/delegate-af",
        Some(json!({
            "projectId": coding_pid,
            "task": "Check=tests Target=suite-p06 Reason=slow_tests Measurements=m-c-tests",
            "approvalId": c_aid,
            "runId": "run-bypass",
            "stepId": "step-bypass",
            "policyEpoch": c_epoch,
            "payloadSha256": c_sha
        })),
    )
    .await;
    assert_eq!(st_bypass_del, StatusCode::CONFLICT, "{bypass_del}");
    assert_eq!(bypass_del["error"]["code"], "improvement_requires_execute");

    let db_deny_guard = db_path.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_deny_guard, None).expect("open db");
        db.with_write_tx(|tx| {
            tx.execute(
                "INSERT INTO bot_guards (bot_id, guard, mode, tz) VALUES ('bot-prop-c', 'af_delegate', 'deny', 'UTC')",
                [],
            )?;
            Ok(())
        })
        .expect("insert deny guard");
    })
    .await
    .expect("join deny guard");

    let (st_guard_deny, guard_deny) = http_req(
        port,
        Method::POST,
        &format!("/api/bots/bot-prop-c/approvals/{c_aid}/execute"),
        Some(json!({
            "decision": "approve",
            "expectedPayloadSha256": c_sha,
            "expectedPolicyEpoch": c_epoch
        })),
    )
    .await;
    assert_eq!(st_guard_deny, StatusCode::FORBIDDEN, "{guard_deny}");
    assert_eq!(guard_deny["error"]["code"], "af_delegate_denied");

    let db_clear_guard = db_path.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_clear_guard, None).expect("open db");
        db.with_write_tx(|tx| {
            tx.execute(
                "DELETE FROM bot_guards WHERE bot_id = 'bot-prop-c' AND guard = 'af_delegate'",
                [],
            )?;
            Ok(())
        })
        .expect("clear deny guard");
    })
    .await
    .expect("join clear guard");

    let _drifted_sha = init_test_git_repo_with_commit(&coding_dir, "lib.rs", "pub fn b() {}\n");
    let (st_drifted, drifted) = http_req(
        port,
        Method::POST,
        &format!("/api/bots/bot-prop-c/approvals/{c_aid}/execute"),
        Some(json!({
            "decision": "approve",
            "expectedPayloadSha256": c_sha,
            "expectedPolicyEpoch": c_epoch
        })),
    )
    .await;
    assert_eq!(st_drifted, StatusCode::CONFLICT, "{drifted}");
    assert_eq!(drifted["error"]["code"], "stale_report");

    let reset_out = af_desk_server::git_env::git_std_command()
        .arg("-C")
        .arg(&coding_dir)
        .args(["reset", "--hard", &initial_sha])
        .output()
        .expect("git reset");
    assert!(reset_out.status.success());

    let db_flip = db_path.clone();
    let c_pid_flip = coding_pid.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_flip, None).expect("open db");
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE projects SET project_mode = 'general' WHERE id = ?1",
                [&c_pid_flip],
            )?;
            Ok(())
        })
        .expect("flip mode");
    })
    .await
    .expect("join flip");

    let (st_mode_changed, mode_changed) = http_req(
        port,
        Method::POST,
        &format!("/api/bots/bot-prop-c/approvals/{c_aid}/execute"),
        Some(json!({
            "decision": "approve",
            "expectedPayloadSha256": c_sha,
            "expectedPolicyEpoch": c_epoch
        })),
    )
    .await;
    assert_eq!(st_mode_changed, StatusCode::CONFLICT, "{mode_changed}");
    assert_eq!(mode_changed["error"]["code"], "stale_report");

    let db_restore = db_path.clone();
    let c_pid_restore = coding_pid.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_restore, None).expect("open db");
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE projects SET project_mode = 'coding' WHERE id = ?1",
                [&c_pid_restore],
            )?;
            Ok(())
        })
        .expect("restore mode");
    })
    .await
    .expect("join restore");

    let code_exec_body = json!({
        "decision": "approve",
        "expectedPayloadSha256": c_sha,
        "expectedPolicyEpoch": c_epoch
    });
    let c_exec_path = format!("/api/bots/bot-prop-c/approvals/{c_aid}/execute");
    let ((st_c1, c1), (st_c2, c2)) = tokio::join!(
        http_req(
            port,
            Method::POST,
            &c_exec_path,
            Some(code_exec_body.clone()),
        ),
        http_req(
            port,
            Method::POST,
            &c_exec_path,
            Some(code_exec_body.clone()),
        ),
    );
    let c_statuses = [st_c1, st_c2];
    assert_eq!(
        c_statuses.iter().filter(|s| **s == StatusCode::OK).count(),
        1,
        "expected exactly 1 OK for coding execute: ({st_c1}, {c1}) / ({st_c2}, {c2})"
    );
    assert_eq!(
        c_statuses
            .iter()
            .filter(|s| **s == StatusCode::CONFLICT)
            .count(),
        1,
        "expected exactly 1 CONFLICT for coding execute: ({st_c1}, {c1}) / ({st_c2}, {c2})"
    );
    let ok_c = if st_c1 == StatusCode::OK { &c1 } else { &c2 };
    assert_eq!(ok_c["status"], "submitted", "{ok_c}");
    let delegation_id = ok_c["delegationId"].as_str().unwrap().to_string();

    let (st_c_after, c_after) = http_req(
        port,
        Method::GET,
        &format!("/api/projects/{coding_pid}/self-improvement/reports/{c_rid}"),
        None,
    )
    .await;
    assert_eq!(st_c_after, StatusCode::OK, "{c_after}");
    assert_eq!(c_after["candidates"][0]["handoffStatus"], "submitted");
    assert_eq!(c_after["candidates"][0]["handoffRef"], delegation_id);

    let db_check_c = db_path.clone();
    let del_check_id = delegation_id.clone();
    let c_aid_check = c_aid.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_check_c, None).expect("open db");
        let (status, count, run_state): (String, i64, String) = db
            .with_write_tx(|tx| {
                let status: String = tx.query_row(
                    "SELECT status FROM af_delegations WHERE delegation_id = ?1",
                    [&del_check_id],
                    |r| r.get(0),
                )?;
                let count: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM af_delegations WHERE delegation_id = ?1",
                    [&del_check_id],
                    |r| r.get(0),
                )?;
                let run_state: String = tx.query_row(
                    "SELECT r.state FROM bot_runs r \
                     INNER JOIN improvement_selection_requests s ON s.run_id = r.run_id \
                     WHERE s.approval_id = ?1",
                    [&c_aid_check],
                    |r| r.get(0),
                )?;
                Ok((status, count, run_state))
            })
            .expect("query coding handoff");
        assert_eq!(count, 1);
        assert_ne!(status, "DONE_VERIFIED");
        assert_eq!(run_state, "WAITING_DELEGATION");
    })
    .await
    .expect("join db check c");

    let (st_c_replay, c_replay) = http_req(
        port,
        Method::POST,
        &c_exec_path,
        Some(code_exec_body.clone()),
    )
    .await;
    assert_eq!(st_c_replay, StatusCode::OK, "{c_replay}");
    assert_eq!(c_replay["status"], "submitted");
    assert_eq!(c_replay["delegationId"], delegation_id);
    assert_eq!(c_replay["idempotentReplay"], true);

    let db_mark_failed = db_path.clone();
    let del_fail_id = delegation_id.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_mark_failed, None).expect("open db");
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE af_delegations SET status = 'FAILED' WHERE delegation_id = ?1",
                [&del_fail_id],
            )?;
            Ok(())
        })
        .expect("mark delegation failed");
    })
    .await
    .expect("join mark failed");

    let (st_c_failed_replay, c_failed_replay) = http_req(
        port,
        Method::POST,
        &c_exec_path,
        Some(code_exec_body.clone()),
    )
    .await;
    assert_eq!(st_c_failed_replay, StatusCode::OK, "{c_failed_replay}");
    assert_eq!(c_failed_replay["status"], "submitted");
    assert_eq!(c_failed_replay["delegationId"], delegation_id);
    assert_eq!(c_failed_replay["idempotentReplay"], true);

    let db_count_after_fail = db_path.clone();
    let del_count_id = delegation_id.clone();
    let (total_dels_after_fail, matching_del_count) = tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_count_after_fail, None).expect("open db");
        db.with_write_tx(|tx| {
            let total: i64 =
                tx.query_row("SELECT COUNT(*) FROM af_delegations", [], |r| r.get(0))?;
            let matching: i64 = tx.query_row(
                "SELECT COUNT(*) FROM af_delegations WHERE delegation_id = ?1",
                [&del_count_id],
                |r| r.get(0),
            )?;
            Ok((total, matching))
        })
        .expect("count delegations after failed replay")
    })
    .await
    .expect("join delegation count");
    assert_eq!(total_dels_after_fail, delegations_before + 1);
    assert_eq!(matching_del_count, 1);

    let af_log = fs::read_to_string(&af_calls_log).unwrap_or_default();
    let start_calls = af_log.lines().filter(|l| l.starts_with("start ")).count();
    assert_eq!(start_calls, 1, "expected exactly 1 af start call: {af_log}");

    handle.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn improvement_r2_general_actions_and_guards_e2e() {
    let root = unique_temp_dir("impr-r2-guards-e2e");
    let data_dir = root.join("data");
    let lock_dir = root.join("locks");
    let general_dir = root.join("general-docs");
    let mixed_dir = root.join("mixed-repo");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&general_dir).expect("general dir");
    fs::create_dir_all(mixed_dir.join("docs")).expect("mixed docs dir");
    let mixed_sha = init_test_git_repo_with_commit(&mixed_dir, "docs/guide.md", "hello\n");

    fs::write(
        data_dir.join("settings.json"),
        serde_json::to_string(&json!({
            "providers": { "disabled": ["claude", "codex", "cursor", "gemini"] },
            "selfImprovement": { "enabled": true, "proposalMode": "draft_only" }
        }))
        .expect("serialize settings"),
    )
    .expect("write settings");

    let handle = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let port = handle.port();

    let (st_gen, created_gen) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "General R2",
            "path": general_dir.display().to_string(),
            "projectMode": "general"
        })),
    )
    .await;
    assert_eq!(st_gen, StatusCode::CREATED, "{created_gen}");
    let general_pid = created_gen["project"]["id"].as_str().unwrap().to_string();

    let (st_mix, created_mix) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "Mixed R2",
            "path": mixed_dir.display().to_string(),
            "projectMode": "mixed",
            "codeScopeGlobs": ["src/**"]
        })),
    )
    .await;
    assert_eq!(st_mix, StatusCode::CREATED, "{created_mix}");
    let mixed_pid = created_mix["project"]["id"].as_str().unwrap().to_string();

    let soul_sha = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
    let db_path = data_dir.join("agentflow.db");
    let db_seed = db_path.clone();
    let g_pid_seed = general_pid.clone();
    let m_pid_seed = mixed_pid.clone();
    let m_sha_seed = mixed_sha.clone();
    let receipt_mix = json!({
        "headCommitSha": m_sha_seed,
        "kind": "tests",
        "target": "suite-mix",
        "samples": 1,
        "passed": true,
        "durationMs": 120.0,
        "checks": [{ "kind": "tests", "target": "suite-mix", "samples": 1, "passed": true, "durationMs": 120.0 }]
    })
    .to_string();
    let ev_hist = json!([{
        "kind": "project_improvement_measurement",
        "projectId": g_pid_seed,
        "check": "history",
        "target": "hist-playbook",
        "metric": "latency_ms",
        "unit": "ms",
        "value": 30.0,
        "samples": 1,
        "inputDigest": soul_sha
    }])
    .to_string();
    let ev_rec = json!([{
        "kind": "project_improvement_measurement",
        "projectId": g_pid_seed,
        "check": "recurrence",
        "target": "retry-loop",
        "metric": "count",
        "unit": "runs",
        "value": 3.0,
        "samples": 1,
        "inputDigest": soul_sha
    }])
    .to_string();

    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_seed, None).expect("open db");
        db.with_write_tx(|tx| {
            tx.execute(
                "INSERT INTO provider_bindings (binding_id, harness, model, auth_mode) \
                 VALUES ('bind-r2g', 'codex', 'gpt-5', 'host_cli_login')",
                [],
            )?;
            tx.execute(
                "INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, autonomy_level, exec_tier, binding_id, policy_epoch, state, created_at, updated_at) \
                 VALUES ('bot-r2-prop', 'bot-r2-prop', 'R2Prop', 'specialist', 'reviewer', ?1, 0, 1, 'bind-r2g', 1, 'active', 1000, 1000)",
                [soul_sha],
            )?;
            tx.execute(
                "INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, autonomy_level, exec_tier, binding_id, policy_epoch, state, created_at, updated_at) \
                 VALUES ('bot-r2-rev', 'bot-r2-rev', 'R2Rev', 'specialist', 'reviewer', ?1, 0, 1, 'bind-r2g', 1, 'active', 1001, 1001)",
                [soul_sha],
            )?;
            tx.execute(
                "INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, autonomy_level, exec_tier, binding_id, policy_epoch, state, created_at, updated_at) \
                 VALUES ('bot-r2-mrev', 'bot-r2-mrev', 'R2MRev', 'specialist', 'reviewer', ?1, 0, 1, 'bind-r2g', 1, 'active', 1002, 1002)",
                [soul_sha],
            )?;
            tx.execute(
                "INSERT INTO desk_flags (key, value, updated_at) VALUES ('bot_project_id:bot-r2-rev', ?1, 1001)",
                [&g_pid_seed],
            )?;
            tx.execute(
                "INSERT INTO desk_flags (key, value, updated_at) VALUES ('bot_project_id:bot-r2-mrev', ?1, 1002)",
                [&m_pid_seed],
            )?;
            tx.execute(
                "INSERT INTO bot_conversations (conversation_id, bot_id, title, created_at, updated_at) \
                 VALUES ('conv-r2g', 'bot-r2-prop', 'GenR2', 1000, 1000)",
                [],
            )?;
            tx.execute(
                "INSERT INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, linked_project_id, tool_events_json, phase, created_at) \
                 VALUES ('msg-r2-hist', 'conv-r2g', 'bot-r2-prop', 1, 'assistant', 'hist', ?1, ?2, 'done', 1001)",
                af_desk_db::rusqlite::params![&g_pid_seed, ev_hist],
            )?;
            tx.execute(
                "INSERT INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, linked_project_id, tool_events_json, phase, created_at) \
                 VALUES ('msg-r2-rec', 'conv-r2g', 'bot-r2-prop', 2, 'assistant', 'rec', ?1, ?2, 'done', 1002)",
                af_desk_db::rusqlite::params![&g_pid_seed, ev_rec],
            )?;
            tx.execute(
                "INSERT INTO bot_chat_messages (message_id, conversation_id, bot_id, seq, role, content, linked_project_id, tool_events_json, phase, created_at) \
                 VALUES ('msg-r2-ko', 'conv-r2g', 'bot-r2-prop', 3, 'assistant', 'ko', ?1, '[{\"callId\":\"call-ko-pay\",\"tool\":\"결제흐름\",\"status\":\"done\",\"durationMs\":15}]', 'done', 1003)",
                [&g_pid_seed],
            )?;
            tx.execute(
                "INSERT INTO af_delegations (delegation_id, request_id, bot_id, run_id, step_id, repo_id, task_sha256, repeat_failed_task_key, taint, af_run_id, status, observed_at, receipt_json) \
                 VALUES ('deleg-mix-tests', 'req-mix-tests', 'bot-r2-prop', 'run-mix-tests', 'step-mix-1', ?1, 'dddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddddd', 'k-mix-tests', 0, 'afrun-mix-tests', 'DONE_VERIFIED', 1005, ?2)",
                af_desk_db::rusqlite::params![&m_pid_seed, receipt_mix],
            )?;
            tx.execute(
                "INSERT INTO rate_limit_windows (account_id, provider, auth_generation, window_id, status, used_percent, resets_at, observed_at, observation_source) \
                 VALUES ('default:codex', 'codex', 0, '5h', 'ok', 10.0, '2099-01-01T00:00:00Z', ?1, 'synthetic')",
                [chrono::Utc::now().to_rfc3339()],
            )?;
            Ok(())
        })
        .expect("seed r2 guards db");
    })
    .await
    .expect("join seed r2 guards");

    struct ScriptedR2Reviewer {
        verdict_json: std::sync::Mutex<String>,
    }
    impl af_desk_server::self_improvement::project_improvement::ImprovementReviewerRunner
        for ScriptedR2Reviewer
    {
        fn run_review<'a>(
            &'a self,
            _project_id: &'a str,
            _reviewer_bot_id: &'a str,
            _review_turn_id: &'a str,
            _prompt: &'a str,
            _timeout: Duration,
        ) -> af_desk_server::self_improvement::project_improvement::ReviewerTurnFuture<'a> {
            let raw = self.verdict_json.lock().unwrap().clone();
            Box::pin(async move {
                af_desk_server::self_improvement::project_improvement::parse_reviewer_verdict_json(
                    &raw,
                )
            })
        }
    }

    let reviewer = std::sync::Arc::new(ScriptedR2Reviewer {
        verdict_json: std::sync::Mutex::new(
            json!({
                "verdict": "proceed",
                "checks": ["evidence_refs", "scope_check", "report_consistency"],
                "evidenceRefs": ["msg-r2-hist"]
            })
            .to_string(),
        ),
    });
    handle.set_test_improvement_reviewer_runner(Some(reviewer.clone()));

    let hist_report = json!({
        "schema": "improvement-report/1",
        "projectId": general_pid,
        "commit": null,
        "asOfMs": 1798416010000i64,
        "coverage": [],
        "measurements": [{
            "id": "m-hist",
            "projectId": general_pid,
            "check": "history",
            "target": "hist-playbook",
            "metric": "latency_ms",
            "unit": "ms",
            "lowerIsBetter": true,
            "before": {
                "commit": null,
                "environment": "lab-a",
                "inputDigest": soul_sha,
                "value": 30.0,
                "samples": 1,
                "evidenceRefs": ["msg-r2-hist"]
            },
            "after": null,
            "improvement": null,
            "improvementPct": null,
            "reproduce": ["replay-hist"],
            "rollback": "none",
            "verifiedScope": ["conv-r2g"],
            "unverifiedScope": []
        }],
        "findings": [
            { "check": "history", "target": "hist-playbook", "measurementIds": ["m-hist"], "reasonCode": "slow_step" }
        ],
        "gaps": []
    });
    let (st_h, h_rep) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{general_pid}/self-improvement/reports"),
        Some(json!({
            "botId": "bot-r2-prop",
            "conversationId": "conv-r2g",
            "clientMessageId": "cm-h-rep",
            "report": hist_report
        })),
    )
    .await;
    assert_eq!(st_h, StatusCode::CREATED, "{h_rep}");
    let h_rid = h_rep["reportId"].as_str().unwrap().to_string();
    assert_eq!(
        http_req(
            port,
            Method::POST,
            &format!("/api/projects/{general_pid}/self-improvement/reports/{h_rid}/refute"),
            Some(json!({
                "candidateId": "cand-1",
                "expectedRevision": 1,
                "clientMessageId": "cm-h-ref"
            })),
        )
        .await
        .0,
        StatusCode::ACCEPTED
    );
    wait_for_verdict(port, &general_pid, &h_rid, 0, "proceed").await;
    let (st_h_sel, h_sel) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{general_pid}/self-improvement/reports/{h_rid}/select"),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-h-sel"
        })),
    )
    .await;
    assert_eq!(st_h_sel, StatusCode::CREATED, "{h_sel}");
    let (st_h_exec, h_exec) = http_req(
        port,
        Method::POST,
        &format!(
            "/api/bots/bot-r2-prop/approvals/{}/execute",
            h_sel["approvalId"].as_str().unwrap()
        ),
        Some(json!({
            "decision": "approve",
            "expectedPayloadSha256": h_sel["payloadSha256"],
            "expectedPolicyEpoch": h_sel["policyEpoch"]
        })),
    )
    .await;
    assert_eq!(st_h_exec, StatusCode::OK, "{h_exec}");
    assert_eq!(h_exec["handoffKind"], "bot_instruction_proposal");
    assert_eq!(h_exec["actionClass"], "write_scoped");
    let playbook_id = h_exec["playbookId"].as_str().unwrap().to_string();
    assert_eq!(h_exec["playbookRevision"], 1);

    *reviewer.verdict_json.lock().unwrap() = json!({
        "verdict": "proceed",
        "checks": ["evidence_refs", "scope_check", "report_consistency"],
        "evidenceRefs": ["msg-r2-rec"]
    })
    .to_string();
    let rec_report = json!({
        "schema": "improvement-report/1",
        "projectId": general_pid,
        "commit": null,
        "asOfMs": 1798416011000i64,
        "coverage": [],
        "measurements": [{
            "id": "m-rec",
            "projectId": general_pid,
            "check": "recurrence",
            "target": "retry-loop",
            "metric": "count",
            "unit": "runs",
            "lowerIsBetter": true,
            "before": {
                "commit": null,
                "environment": "lab-a",
                "inputDigest": soul_sha,
                "value": 3.0,
                "samples": 1,
                "evidenceRefs": ["msg-r2-rec"]
            },
            "after": null,
            "improvement": null,
            "improvementPct": null,
            "reproduce": ["replay-rec"],
            "rollback": "none",
            "verifiedScope": ["conv-r2g"],
            "unverifiedScope": []
        }],
        "findings": [
            { "check": "recurrence", "target": "retry-loop", "measurementIds": ["m-rec"], "reasonCode": "repeated_failure" }
        ],
        "gaps": []
    });
    let (st_r, r_rep) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{general_pid}/self-improvement/reports"),
        Some(json!({
            "botId": "bot-r2-prop",
            "conversationId": "conv-r2g",
            "clientMessageId": "cm-r-rep",
            "report": rec_report
        })),
    )
    .await;
    assert_eq!(st_r, StatusCode::CREATED, "{r_rep}");
    let r_rid = r_rep["reportId"].as_str().unwrap().to_string();
    assert_eq!(
        http_req(
            port,
            Method::POST,
            &format!("/api/projects/{general_pid}/self-improvement/reports/{r_rid}/refute"),
            Some(json!({
                "candidateId": "cand-1",
                "expectedRevision": 1,
                "clientMessageId": "cm-r-ref"
            })),
        )
        .await
        .0,
        StatusCode::ACCEPTED
    );
    wait_for_verdict(port, &general_pid, &r_rid, 0, "proceed").await;
    let (st_r_sel, r_sel) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{general_pid}/self-improvement/reports/{r_rid}/select"),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-r-sel"
        })),
    )
    .await;
    assert_eq!(st_r_sel, StatusCode::CREATED, "{r_sel}");
    let (st_r_exec, r_exec) = http_req(
        port,
        Method::POST,
        &format!(
            "/api/bots/bot-r2-prop/approvals/{}/execute",
            r_sel["approvalId"].as_str().unwrap()
        ),
        Some(json!({
            "decision": "approve",
            "expectedPayloadSha256": r_sel["payloadSha256"],
            "expectedPolicyEpoch": r_sel["policyEpoch"]
        })),
    )
    .await;
    assert_eq!(st_r_exec, StatusCode::OK, "{r_exec}");
    assert_eq!(r_exec["handoffKind"], "lesson_add");
    assert_eq!(r_exec["actionClass"], "write_scoped");
    let lesson_id = r_exec["lessonId"].as_str().unwrap().to_string();

    let db_verify = db_path.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_verify, None).expect("open db");
        let (pb_status, les_count): (String, i64) = db
            .with_write_tx(|tx| {
                let pb_status: String = tx.query_row(
                    "SELECT status FROM bot_playbooks WHERE playbook_id = ?1",
                    [&playbook_id],
                    |r| r.get(0),
                )?;
                let les_count: i64 = tx.query_row(
                    "SELECT COUNT(*) FROM self_improvement_lessons WHERE id = ?1",
                    [&lesson_id],
                    |r| r.get(0),
                )?;
                Ok((pb_status, les_count))
            })
            .expect("verify playbook and lesson");
        assert_eq!(pb_status, "draft");
        assert_eq!(les_count, 1);
    })
    .await
    .expect("join db verify");

    let ko_report = json!({
        "schema": "improvement-report/1",
        "projectId": general_pid,
        "commit": null,
        "asOfMs": 1798416012000i64,
        "coverage": [],
        "measurements": [{
            "id": "m-ko",
            "projectId": general_pid,
            "check": "tools",
            "target": "결제흐름",
            "metric": "duration_sum",
            "unit": "ms",
            "lowerIsBetter": true,
            "before": {
                "commit": null,
                "environment": "lab-a",
                "inputDigest": soul_sha,
                "value": 15.0,
                "samples": 1,
                "evidenceRefs": ["call-ko-pay"]
            },
            "after": null,
            "improvement": null,
            "improvementPct": null,
            "reproduce": ["replay-ko"],
            "rollback": "none",
            "verifiedScope": ["conv-r2g"],
            "unverifiedScope": []
        }],
        "findings": [
            { "check": "tools", "target": "결제흐름", "measurementIds": ["m-ko"], "reasonCode": "slow_tool" }
        ],
        "gaps": []
    });
    let (st_ko, ko_rep) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{general_pid}/self-improvement/reports"),
        Some(json!({
            "botId": "bot-r2-prop",
            "conversationId": "conv-r2g",
            "clientMessageId": "cm-ko-rep",
            "report": ko_report
        })),
    )
    .await;
    assert_eq!(st_ko, StatusCode::CREATED, "{ko_rep}");
    let ko_rid = ko_rep["reportId"].as_str().unwrap().to_string();
    let (st_ko_sel, ko_sel) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{general_pid}/self-improvement/reports/{ko_rid}/select"),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-ko-sel"
        })),
    )
    .await;
    assert_eq!(st_ko_sel, StatusCode::FORBIDDEN, "{ko_sel}");
    assert_eq!(ko_sel["error"]["code"], "report_only");

    let (st_gen_code_del, gen_code_del) = http_req(
        port,
        Method::POST,
        "/api/bots/bot-r2-prop/delegate-af",
        Some(json!({
            "projectId": general_pid,
            "task": "edit code"
        })),
    )
    .await;
    assert_eq!(st_gen_code_del, StatusCode::BAD_REQUEST, "{gen_code_del}");
    assert_eq!(
        gen_code_del["error"]["code"],
        "general_project_delegation_forbidden"
    );

    let (st_mix_code_del, mix_code_del) = http_req(
        port,
        Method::POST,
        "/api/bots/bot-r2-prop/delegate-af",
        Some(json!({
            "projectId": mixed_pid,
            "task": "edit outside",
            "targetPaths": ["docs/guide.md"]
        })),
    )
    .await;
    assert_eq!(st_mix_code_del, StatusCode::FORBIDDEN, "{mix_code_del}");

    *reviewer.verdict_json.lock().unwrap() = json!({
        "verdict": "proceed",
        "checks": ["evidence_refs", "scope_check", "report_consistency", "head_commit"],
        "evidenceRefs": ["deleg-mix-tests"]
    })
    .to_string();
    let mix_report = json!({
        "schema": "improvement-report/1",
        "projectId": mixed_pid,
        "commit": mixed_sha,
        "asOfMs": 1798416013000i64,
        "coverage": [],
        "measurements": [{
            "id": "m-mix",
            "projectId": mixed_pid,
            "check": "tests",
            "target": "suite-mix",
            "metric": "test_total",
            "unit": "ms",
            "lowerIsBetter": true,
            "before": {
                "commit": mixed_sha,
                "environment": "lab-a",
                "inputDigest": soul_sha,
                "value": 120.0,
                "samples": 1,
                "evidenceRefs": ["deleg-mix-tests"]
            },
            "after": null,
            "improvement": null,
            "improvementPct": null,
            "reproduce": ["replay-mix"],
            "rollback": "git revert",
            "verifiedScope": ["conv-r2g"],
            "unverifiedScope": []
        }],
        "findings": [
            { "check": "tests", "target": "suite-mix", "measurementIds": ["m-mix"], "reasonCode": "slow_tests" }
        ],
        "gaps": []
    });
    let (st_m_rep, m_rep) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{mixed_pid}/self-improvement/reports"),
        Some(json!({
            "botId": "bot-r2-prop",
            "conversationId": "conv-r2g",
            "clientMessageId": "cm-m-rep",
            "report": mix_report
        })),
    )
    .await;
    assert_eq!(st_m_rep, StatusCode::CREATED, "{m_rep}");
    let m_rid = m_rep["reportId"].as_str().unwrap().to_string();
    assert_eq!(
        http_req(
            port,
            Method::POST,
            &format!("/api/projects/{mixed_pid}/self-improvement/reports/{m_rid}/refute"),
            Some(json!({
                "candidateId": "cand-1",
                "expectedRevision": 1,
                "clientMessageId": "cm-m-ref"
            })),
        )
        .await
        .0,
        StatusCode::ACCEPTED
    );
    wait_for_verdict(port, &mixed_pid, &m_rid, 0, "proceed").await;
    let (st_m_sel, m_sel) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{mixed_pid}/self-improvement/reports/{m_rid}/select"),
        Some(json!({
            "candidateId": "cand-1",
            "expectedRevision": 1,
            "clientMessageId": "cm-m-sel"
        })),
    )
    .await;
    assert_eq!(st_m_sel, StatusCode::CONFLICT, "{m_sel}");
    assert_eq!(m_sel["error"]["code"], "stale_report");

    *reviewer.verdict_json.lock().unwrap() = json!({
        "verdict": "proceed",
        "checks": ["evidence_refs", "scope_check", "report_consistency"],
        "evidenceRefs": ["msg-r2-hist"]
    })
    .to_string();
    let mut g_guard_rids = Vec::new();
    for (idx, suffix) in ["deny", "exp", "pause", "revdel", "repdel"]
        .iter()
        .enumerate()
    {
        let rep = json!({
            "schema": "improvement-report/1",
            "projectId": general_pid,
            "commit": null,
            "asOfMs": 1798416020000i64 + idx as i64,
            "coverage": [],
            "measurements": [{
                "id": format!("m-g-{suffix}"),
                "projectId": general_pid,
                "check": "history",
                "target": "hist-playbook",
                "metric": "latency_ms",
                "unit": "ms",
                "lowerIsBetter": true,
                "before": {
                    "commit": null,
                    "environment": "lab-a",
                    "inputDigest": soul_sha,
                    "value": 30.0,
                    "samples": 1,
                    "evidenceRefs": ["msg-r2-hist"]
                },
                "after": null,
                "improvement": null,
                "improvementPct": null,
                "reproduce": ["replay-hist"],
                "rollback": "none",
                "verifiedScope": ["conv-r2g"],
                "unverifiedScope": []
            }],
            "findings": [
                { "check": "history", "target": "hist-playbook", "measurementIds": [format!("m-g-{suffix}")], "reasonCode": "slow_step" }
            ],
            "gaps": []
        });
        let (st, body) = http_req(
            port,
            Method::POST,
            &format!("/api/projects/{general_pid}/self-improvement/reports"),
            Some(json!({
                "botId": "bot-r2-prop",
                "conversationId": "conv-r2g",
                "clientMessageId": format!("cm-g-{suffix}"),
                "report": rep
            })),
        )
        .await;
        assert_eq!(st, StatusCode::CREATED, "{body}");
        let rid = body["reportId"].as_str().unwrap().to_string();
        assert_eq!(
            http_req(
                port,
                Method::POST,
                &format!("/api/projects/{general_pid}/self-improvement/reports/{rid}/refute"),
                Some(json!({
                    "candidateId": "cand-1",
                    "expectedRevision": 1,
                    "clientMessageId": format!("cm-ref-{suffix}")
                })),
            )
            .await
            .0,
            StatusCode::ACCEPTED
        );
        wait_for_verdict(port, &general_pid, &rid, 0, "proceed").await;
        let (st_s, sel) = http_req(
            port,
            Method::POST,
            &format!("/api/projects/{general_pid}/self-improvement/reports/{rid}/select"),
            Some(json!({
                "candidateId": "cand-1",
                "expectedRevision": 1,
                "clientMessageId": format!("cm-sel-{suffix}")
            })),
        )
        .await;
        assert_eq!(st_s, StatusCode::CREATED, "{sel}");
        g_guard_rids.push((rid, sel));
    }

    let (deny_rid, deny_sel) = &g_guard_rids[0];
    let (st_dd, dd) = http_req(
        port,
        Method::POST,
        &format!(
            "/api/bots/bot-r2-prop/approvals/{}/deny",
            deny_sel["approvalId"].as_str().unwrap()
        ),
        Some(json!({
            "expectedPayloadSha256": deny_sel["payloadSha256"],
            "expectedPolicyEpoch": deny_sel["policyEpoch"]
        })),
    )
    .await;
    assert_eq!(st_dd, StatusCode::OK, "{dd}");
    let (_, deny_after) = http_req(
        port,
        Method::GET,
        &format!("/api/projects/{general_pid}/self-improvement/reports/{deny_rid}"),
        None,
    )
    .await;
    assert_eq!(deny_after["candidates"][0]["handoffStatus"], "denied");

    let (_, exp_sel) = &g_guard_rids[1];
    let exp_aid = exp_sel["approvalId"].as_str().unwrap().to_string();
    let db_exp = db_path.clone();
    let exp_aid_db = exp_aid.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_exp, None).expect("open db");
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE bot_approvals SET expires_at = created_at + 1 WHERE approval_id = ?1",
                [&exp_aid_db],
            )?;
            Ok(())
        })
        .expect("expire approval");
    })
    .await
    .expect("join expire");
    let (st_exp, exp_res) = http_req(
        port,
        Method::POST,
        &format!("/api/bots/bot-r2-prop/approvals/{exp_aid}/execute"),
        Some(json!({
            "decision": "approve",
            "expectedPayloadSha256": exp_sel["payloadSha256"],
            "expectedPolicyEpoch": exp_sel["policyEpoch"]
        })),
    )
    .await;
    assert_eq!(st_exp, StatusCode::CONFLICT, "{exp_res}");

    let (_, pause_sel) = &g_guard_rids[2];
    let db_pause = db_path.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_pause, None).expect("open db");
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE bots SET state = 'paused' WHERE bot_id = 'bot-r2-prop'",
                [],
            )?;
            Ok(())
        })
        .expect("pause bot");
    })
    .await
    .expect("join pause");
    let (st_pause, pause_res) = http_req(
        port,
        Method::POST,
        &format!(
            "/api/bots/bot-r2-prop/approvals/{}/execute",
            pause_sel["approvalId"].as_str().unwrap()
        ),
        Some(json!({
            "decision": "approve",
            "expectedPayloadSha256": pause_sel["payloadSha256"],
            "expectedPolicyEpoch": pause_sel["policyEpoch"]
        })),
    )
    .await;
    assert_eq!(st_pause, StatusCode::CONFLICT, "{pause_res}");
    assert_eq!(pause_res["error"]["code"], "scope_paused");
    let db_unpause = db_path.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_unpause, None).expect("open db");
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE bots SET state = 'active' WHERE bot_id = 'bot-r2-prop'",
                [],
            )?;
            Ok(())
        })
        .expect("unpause bot");
    })
    .await
    .expect("join unpause");

    let pause_aid = pause_sel["approvalId"].as_str().unwrap().to_string();
    let pause_sha = pause_sel["payloadSha256"].as_str().unwrap().to_string();
    let pause_epoch = pause_sel["policyEpoch"].as_i64().unwrap();
    let db_cas_deny = db_path.clone();
    let pause_aid_db = pause_aid.clone();
    let (cas_appr_status, cas_handoff_status) = tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_cas_deny, None).expect("open db");
        let denied = db
            .consume_bot_approval_cas(af_desk_db::write_bots::ConsumeBotApprovalInput {
                bot_id: "bot-r2-prop",
                approval_id: &pause_aid_db,
                decision: "deny",
                run_id: None,
                step_id: None,
                expected_payload_sha256: Some(&pause_sha),
                expected_policy_epoch: Some(pause_epoch),
                channel: Some("http"),
                actor: "owner",
            })
            .expect("consume_bot_approval_cas deny");
        assert_eq!(denied["status"], "denied");
        db.with_write_tx(|tx| {
            let appr: String = tx.query_row(
                "SELECT status FROM bot_approvals WHERE approval_id = ?1",
                [&pause_aid_db],
                |r| r.get(0),
            )?;
            let handoff: String = tx.query_row(
                "SELECT handoff_status FROM improvement_selection_requests WHERE approval_id = ?1",
                [&pause_aid_db],
                |r| r.get(0),
            )?;
            Ok((appr, handoff))
        })
        .expect("query denied selection status")
    })
    .await
    .expect("join cas deny");
    assert_eq!(cas_appr_status, "denied");
    assert_eq!(cas_handoff_status, "denied");

    let (revdel_rid, revdel_sel) = &g_guard_rids[3];
    let db_revdel = db_path.clone();
    let revdel_rid_db = revdel_rid.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_revdel, None).expect("open db");
        db.with_write_tx(|tx| {
            tx.execute(
                "DELETE FROM improvement_refutation_requests WHERE report_id = ?1",
                [&revdel_rid_db],
            )?;
            Ok(())
        })
        .expect("delete refutation request");
    })
    .await
    .expect("join revdel");
    let (st_revdel, revdel_res) = http_req(
        port,
        Method::POST,
        &format!(
            "/api/bots/bot-r2-prop/approvals/{}/execute",
            revdel_sel["approvalId"].as_str().unwrap()
        ),
        Some(json!({
            "decision": "approve",
            "expectedPayloadSha256": revdel_sel["payloadSha256"],
            "expectedPolicyEpoch": revdel_sel["policyEpoch"]
        })),
    )
    .await;
    assert_eq!(st_revdel, StatusCode::CONFLICT, "{revdel_res}");
    assert_eq!(revdel_res["error"]["code"], "stale_report");

    let (repdel_rid, repdel_sel) = &g_guard_rids[4];
    let repdel_aid = repdel_sel["approvalId"].as_str().unwrap().to_string();
    let db_repdel = db_path.clone();
    let repdel_rid_db = repdel_rid.clone();
    let repdel_aid_db = repdel_aid.clone();
    tokio::task::spawn_blocking(move || {
        let db = af_desk_db::DeskDb::open(&db_repdel, None).expect("open db");
        let appr_status: String = db
            .with_write_tx(|tx| {
                tx.execute(
                    "DELETE FROM improvement_reports WHERE report_id = ?1",
                    [&repdel_rid_db],
                )?;
                tx.query_row(
                    "SELECT status FROM bot_approvals WHERE approval_id = ?1",
                    [&repdel_aid_db],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("delete report and inspect approval");
        assert_eq!(appr_status, "void");
    })
    .await
    .expect("join repdel");
    let (st_repdel, repdel_res) = http_req(
        port,
        Method::POST,
        &format!("/api/bots/bot-r2-prop/approvals/{repdel_aid}/execute"),
        Some(json!({
            "decision": "approve",
            "expectedPayloadSha256": repdel_sel["payloadSha256"],
            "expectedPolicyEpoch": repdel_sel["policyEpoch"]
        })),
    )
    .await;
    assert_eq!(st_repdel, StatusCode::CONFLICT, "{repdel_res}");
    assert_eq!(repdel_res["error"]["code"], "stale_report");

    handle.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}

#[tokio::test]
async fn manual_lesson_post_rejects_archived_project() {
    let root = unique_temp_dir("lesson-archived");
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    let project_dir = root.join("proj");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&lock_dir).expect("lock dir");
    fs::create_dir_all(&project_dir).expect("proj dir");
    fs::write(
        data_dir.join("settings.json"),
        serde_json::to_string(&json!({
            "selfImprovement": {
                "enabled": true,
                "captureReviewLessons": true,
                "proposalMode": "draft_only"
            }
        }))
        .expect("serialize settings"),
    )
    .expect("write settings");

    let handle = spawn_server(test_config(&data_dir, &lock_dir), None)
        .await
        .expect("spawn server");
    let port = handle.port();

    let (st_proj, created) = http_req(
        port,
        Method::POST,
        "/api/projects",
        Some(json!({
            "name": "Archived Lesson Guard",
            "path": project_dir.display().to_string(),
            "projectMode": "coding"
        })),
    )
    .await;
    assert_eq!(st_proj, StatusCode::CREATED, "{created}");
    let project_id = created["project"]["id"]
        .as_str()
        .expect("project id")
        .to_string();

    let (st_arch, arch_body) = http_req(
        port,
        Method::DELETE,
        &format!("/api/projects/{project_id}"),
        None,
    )
    .await;
    assert_eq!(st_arch, StatusCode::OK, "{arch_body}");

    let (st_post, post_body) = http_req(
        port,
        Method::POST,
        &format!("/api/projects/{project_id}/self-improvement/lessons"),
        Some(json!({ "text": "Should fail on archived project", "sourceRef": "manual" })),
    )
    .await;
    assert_eq!(st_post, StatusCode::CONFLICT, "{post_body}");
    assert_eq!(post_body["error"]["code"], "project_archived");

    let (st_list, list_body) = http_req(
        port,
        Method::GET,
        &format!("/api/projects/{project_id}/self-improvement/lessons"),
        None,
    )
    .await;
    assert_eq!(st_list, StatusCode::OK, "{list_body}");
    assert_eq!(list_body["lessons"].as_array().expect("lessons").len(), 0);

    handle.shutdown().await;
    fs::remove_dir_all(root).unwrap();
}
