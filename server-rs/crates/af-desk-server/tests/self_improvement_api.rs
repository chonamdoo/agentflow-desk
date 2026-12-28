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
