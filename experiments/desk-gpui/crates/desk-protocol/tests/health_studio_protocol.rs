use std::collections::HashMap;
use std::sync::Arc;

use desk_protocol::health_studio::{
    StartHillClimbRequest, StartHillClimbResponse, normalize_hill_climb_verdict,
};
use desk_protocol::{
    BotHealthStatusDto, CreateOncallReproPlanRequest, DeskClient, DeskConfig, DeskError,
    HillClimbRunSummaryDto, HillClimbRunsResponseDto, IncidentSeverityDto, ReproApprovalStatusDto,
    ReproSurfaceDto,
};
use serde_json::{Value, json};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::Mutex;

const TEST_TOKEN: &str = "install-token-health-studio-test";

#[derive(Debug, Clone)]
struct RecordedRequest {
    method: String,
    target: String,
    auth: Option<String>,
    body: Option<Value>,
}

#[derive(Default)]
struct MockHealthStudioState {
    requests: Vec<RecordedRequest>,
    force_status: Option<(u16, Value)>,
}

async fn spawn_mock_server(state: Arc<Mutex<MockHealthStudioState>>) -> String {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind loopback");
    let addr = listener.local_addr().expect("local addr");
    let url = format!("http://127.0.0.1:{}", addr.port());

    tokio::spawn(async move {
        loop {
            let Ok((stream, _)) = listener.accept().await else {
                break;
            };
            let st = state.clone();
            tokio::spawn(async move {
                handle_http(stream, st).await;
            });
        }
    });

    url
}

async fn handle_http(stream: TcpStream, state: Arc<Mutex<MockHealthStudioState>>) {
    let mut reader = BufReader::new(stream);
    let mut request_line = String::new();
    if reader.read_line(&mut request_line).await.unwrap_or(0) == 0 {
        return;
    }
    let parts: Vec<&str> = request_line.split_whitespace().collect();
    if parts.len() < 2 {
        return;
    }
    let method = parts[0].to_string();
    let target = parts[1].to_string();

    let mut headers = HashMap::new();
    let mut content_length = 0usize;
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line).await.unwrap_or(0) == 0 {
            return;
        }
        let trimmed = line.trim_end_matches(['\r', '\n']);
        if trimmed.is_empty() {
            break;
        }
        if let Some((k, v)) = trimmed.split_once(':') {
            let key = k.trim().to_ascii_lowercase();
            let val = v.trim().to_string();
            if key == "content-length" {
                content_length = val.parse().unwrap_or(0);
            }
            headers.insert(key, val);
        }
    }

    let body = if content_length > 0 {
        let mut buf = vec![0u8; content_length];
        if reader.read_exact(&mut buf).await.is_err() {
            return;
        }
        serde_json::from_slice::<Value>(&buf).ok()
    } else {
        None
    };

    let (status, payload) = {
        let mut st = state.lock().await;
        st.requests.push(RecordedRequest {
            method: method.clone(),
            target: target.clone(),
            auth: headers.get("authorization").cloned(),
            body: body.clone(),
        });
        if let Some((code, val)) = st.force_status.take() {
            (code, val)
        } else {
            route_fixture(&method, &target, body.as_ref())
        }
    };

    let body_bytes = serde_json::to_vec(&payload).expect("serialize fixture");
    let reason = match status {
        200 => "OK",
        201 => "Created",
        403 => "Forbidden",
        404 => "Not Found",
        _ => "Error",
    };
    let response = format!(
        "HTTP/1.1 {status} {reason}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body_bytes.len()
    );
    let mut stream = reader.into_inner();
    let _ = stream.write_all(response.as_bytes()).await;
    let _ = stream.write_all(&body_bytes).await;
}

fn sample_plan_json(approval_status: &str) -> Value {
    json!({
        "schemaVersion": "af.oncall_repro.v1",
        "planId": "repro-20261203-abc123",
        "createdAt": "2026-12-03T06:00:00Z",
        "updatedAt": "2026-12-03T06:05:00Z",
        "title": "결제 화면 502 장애 재현",
        "incidentSummary": "결제 버튼 클릭 후 502 응답 발생",
        "surface": "web",
        "severity": "high",
        "baselineRef": "main",
        "targetRef": "HEAD",
        "affectedRoute": "/checkout",
        "targetUrl": null,
        "executionMode": "read_only_sandbox",
        "approvalStatus": approval_status,
        "decisionActor": if approval_status == "awaiting_owner_approval" { Value::Null } else { json!("desktop_owner:local") },
        "decisionReason": if approval_status == "awaiting_owner_approval" { Value::Null } else { json!("소유자 검토 완료") },
        "decidedAt": if approval_status == "awaiting_owner_approval" { Value::Null } else { json!("2026-12-03T06:05:00Z") },
        "signals": {
            "httpStatuses": [502],
            "errorClasses": ["BadGateway"],
            "routes": ["/checkout"],
            "selectors": ["checkout-submit"],
            "candidateRefs": [],
            "featureMapJourneys": ["J-CHECKOUT"]
        },
        "steps": [
            {
                "stepIndex": 0,
                "id": "step-1-baseline",
                "title": "기준 커밋 정적 점검",
                "tool": "readonly_static_check",
                "targetRef": "main",
                "actionSummary": "읽기 전용 점검",
                "readOnly": true,
                "requiresApproval": true,
                "maxDurationSec": 30
            }
        ],
        "evidenceReceipt": {
            "specSha256": "deadbeef0123456789abcdef01234567",
            "redactionApplied": true,
            "redactedFieldCount": 1,
            "paidLlmCalls": 0,
            "autoMutate": false,
            "notAfRunDone": true,
            "verifiedScope": ["readonly_plan_spec_generated"],
            "unverifiedScope": ["sandbox_execution_pending_owner_approval"]
        }
    })
}

fn route_fixture(method: &str, target: &str, body: Option<&Value>) -> (u16, Value) {
    if method == "POST" && target == "/api/bots/hill-climb-runs" {
        let skill_id = body
            .and_then(|v| v.get("skillId"))
            .and_then(Value::as_str)
            .unwrap_or("ops-audit");
        let max_rounds = body
            .and_then(|v| v.get("maxRounds"))
            .and_then(Value::as_u64)
            .unwrap_or(3);
        return (
            200,
            json!({
                "exitCode": 0,
                "run": {
                    "runId": "hc-start-1",
                    "skillId": skill_id,
                    "skillVersion": "1.0.1",
                    "verdict": "PASS",
                    "baselineScore": 0.70,
                    "bestScore": 0.92,
                    "skillLift": 0.22,
                    "roundsExecuted": 1,
                    "maxRounds": max_rounds,
                    "hardMaxRoundsCap": 3,
                    "cumulativeRoundsUsed": 1,
                    "paidLlmCalls": 0,
                    "benchmarkSha256": "deadbeef1234",
                    "blindAbWinner": "candidate",
                    "requiresOwnerApprovalToSwapPin": true,
                    "updatedAt": "2026-12-07T00:00:00Z",
                    "rounds": [{
                        "roundNumber": 1,
                        "candidateLabel": "candidate_revision_round_1",
                        "incumbentScore": 0.70,
                        "candidateScore": 0.92,
                        "scoreDelta": 0.22,
                        "accepted": true,
                        "reason": "strict_improvement:0.7000->0.9200",
                        "estimatedCostUsd": 0.0
                    }]
                }
            }),
        );
    }
    if method == "GET" && target.starts_with("/api/bots/health-summary") {
        return (
            200,
            json!({
                "schemaVersion": "af.bot_skill_health.v1",
                "generatedAt": "2026-12-03T06:00:00Z",
                "windowDays": 14,
                "bundledSkillCount": 76,
                "summary": {
                    "windowDays": 14,
                    "totalBots": 1,
                    "healthyBots": 1,
                    "degradedBots": 0,
                    "failingBots": 0,
                    "idleBots": 0,
                    "totalPinnedSkills": 1,
                    "openOrphanedMessages": 0,
                    "overallCacheHitRatio": 0.85
                },
                "bots": [
                    {
                        "botId": "bot-1",
                        "slug": "oncall-repro",
                        "displayName": "온콜 재현 봇",
                        "state": "idle",
                        "pinnedSkillCount": 1,
                        "totalAssistantMessages": 10,
                        "doneCount": 10,
                        "failedCount": 0,
                        "openCount": 0,
                        "successRate": 1.0,
                        "usageTurns": 5,
                        "inputTokens": 1000,
                        "cacheReadTokens": 850,
                        "cacheWriteTokens": 150,
                        "cacheHitRatio": 0.85,
                        "estimatedCostUsd": 0.04,
                        "healthStatus": "healthy"
                    }
                ],
                "skills": [
                    {
                        "skillId": "oncall-repro",
                        "pinnedBotCount": 1,
                        "bundledPresent": true,
                        "activeBots": ["oncall-repro"],
                        "healthyBots": 1,
                        "failingBots": 0
                    }
                ]
            }),
        );
    }
    if method == "GET" && target.starts_with("/api/oncall/repro-runs") {
        return (
            200,
            json!({
                "schemaVersion": "af.oncall_repro_runs.v1",
                "generatedAt": "2026-12-03T06:00:00Z",
                "total": 1,
                "awaitingApproval": 1,
                "approved": 0,
                "rejected": 0,
                "runs": [sample_plan_json("awaiting_owner_approval")]
            }),
        );
    }
    if method == "POST" && target == "/api/oncall/repro-plan" {
        return (
            201,
            json!({
                "plan": sample_plan_json("awaiting_owner_approval")
            }),
        );
    }
    if method == "POST" && target == "/api/oncall/repro-runs/repro-20261203-abc123/decision" {
        let decision = body
            .and_then(|v| v.get("decision"))
            .and_then(|v| v.as_str())
            .unwrap_or("approve");
        let next = if decision == "reject" {
            "rejected"
        } else {
            "approved_for_sandbox"
        };
        return (200, json!({ "plan": sample_plan_json(next) }));
    }
    if method == "GET" && target.starts_with("/api/bots/hill-climb-runs") {
        return (
            200,
            json!({
                "schemaVersion": "af.hill_climb_runs.v1",
                "generatedAt": "2026-12-03T06:00:00Z",
                "hardMaxRoundsCap": 3,
                "offlineLayerZeroDefault": true,
                "totalRuns": 1,
                "passingRuns": 1,
                "escalatedRuns": 0,
                "runs": [
                    {
                        "runId": "hc-001",
                        "skillId": "oncall-repro",
                        "skillVersion": "1.0.0",
                        "verdict": "improved",
                        "baselineScore": 0.72,
                        "bestScore": 0.91,
                        "skillLift": 0.19,
                        "roundsExecuted": 2,
                        "maxRounds": 3,
                        "hardMaxRoundsCap": 3,
                        "cumulativeRoundsUsed": 2,
                        "paidLlmCalls": 0,
                        "benchmarkSha256": "abc123",
                        "blindAbWinner": "candidate",
                        "requiresOwnerApprovalToSwapPin": true,
                        "updatedAt": "2026-12-03T06:00:00Z",
                        "rounds": [
                            {
                                "roundNumber": 1,
                                "candidateLabel": "cand-1",
                                "incumbentScore": 0.72,
                                "candidateScore": 0.91,
                                "scoreDelta": 0.19,
                                "accepted": true,
                                "reason": "정확도 상승",
                                "estimatedCostUsd": 0.0
                            }
                        ]
                    }
                ]
            }),
        );
    }
    (404, json!({ "error": "not_found" }))
}

#[tokio::test]
async fn health_studio_client_roundtrips_all_five_endpoints_and_clamps_window_days() {
    let state = Arc::new(Mutex::new(MockHealthStudioState::default()));
    let base_url = spawn_mock_server(state.clone()).await;
    let config = DeskConfig::new(base_url, TEST_TOKEN).expect("config");
    let client = DeskClient::new(config).expect("client");

    let health = client
        .get_bot_skill_health_summary(999)
        .await
        .expect("health summary");
    assert_eq!(health.summary.total_bots, 1);
    assert_eq!(health.bots[0].health_status, BotHealthStatusDto::Healthy);
    assert_eq!(health.skills[0].sample_count, None);

    let runs = client.get_oncall_repro_runs(500).await.expect("repro runs");
    assert_eq!(runs.awaiting_approval, 1);
    assert_eq!(runs.runs[0].surface, ReproSurfaceDto::Web);
    assert_eq!(runs.runs[0].severity, IncidentSeverityDto::High);

    let created = client
        .create_oncall_repro_plan(&CreateOncallReproPlanRequest {
            title: "결제 화면 502 장애 재현".to_string(),
            incident_summary: "결제 버튼 클릭 후 502 응답 발생".to_string(),
            error_log: None,
            surface: Some(ReproSurfaceDto::Web),
            baseline_ref: Some("main".to_string()),
            target_ref: Some("HEAD".to_string()),
            affected_route: Some("/checkout".to_string()),
        })
        .await
        .expect("create repro plan");
    assert_eq!(
        created.approval_status,
        ReproApprovalStatusDto::AwaitingOwnerApproval
    );
    assert_eq!(created.evidence_receipt.paid_llm_calls, 0);
    assert!(!created.evidence_receipt.auto_mutate);

    let approved = client
        .decide_oncall_repro_run("repro-20261203-abc123", "approve", Some("소유자 검토 완료"))
        .await
        .expect("approve repro plan");
    assert_eq!(
        approved.approval_status,
        ReproApprovalStatusDto::ApprovedForSandbox
    );

    let hill = client
        .get_hill_climb_runs(999)
        .await
        .expect("hill climb runs");
    assert_eq!(hill.hard_max_rounds_cap, 3);
    assert_eq!(hill.runs[0].paid_llm_calls, 0);
    assert!(hill.runs[0].requires_owner_approval_to_swap_pin);

    let st = state.lock().await;
    assert_eq!(st.requests.len(), 5);
    assert_eq!(st.requests[0].method, "GET");
    assert_eq!(st.requests[0].target, "/api/bots/health-summary?days=90");
    assert_eq!(
        st.requests[0].auth.as_deref(),
        Some("Bearer install-token-health-studio-test")
    );
    assert_eq!(st.requests[1].method, "GET");
    assert_eq!(st.requests[1].target, "/api/oncall/repro-runs?limit=100");
    assert_eq!(st.requests[2].method, "POST");
    assert_eq!(st.requests[2].target, "/api/oncall/repro-plan");
    assert_eq!(
        st.requests[2]
            .body
            .as_ref()
            .and_then(|v| v.get("surface"))
            .and_then(Value::as_str),
        Some("web")
    );
    assert_eq!(st.requests[3].method, "POST");
    assert_eq!(
        st.requests[3].target,
        "/api/oncall/repro-runs/repro-20261203-abc123/decision"
    );
    assert_eq!(
        st.requests[3]
            .body
            .as_ref()
            .and_then(|v| v.get("decision"))
            .and_then(Value::as_str),
        Some("approve")
    );
    assert_eq!(st.requests[4].method, "GET");
    assert_eq!(st.requests[4].target, "/api/bots/hill-climb-runs?limit=50");
}

#[tokio::test]
async fn health_studio_client_rejects_unsafe_plan_id_and_maps_owner_only_403() {
    let state = Arc::new(Mutex::new(MockHealthStudioState::default()));
    let base_url = spawn_mock_server(state.clone()).await;
    let config = DeskConfig::new(base_url, TEST_TOKEN).expect("config");
    let client = DeskClient::new(config).expect("client");

    let traversal_err = client
        .decide_oncall_repro_run("../admin", "approve", None)
        .await
        .expect_err("path traversal must be rejected client-side");
    assert!(matches!(traversal_err, DeskError::InvalidConfig(_)));
    assert_eq!(state.lock().await.requests.len(), 0);

    let empty_err = client
        .decide_oncall_repro_run("   ", "reject", None)
        .await
        .expect_err("empty plan id must be rejected");
    assert!(matches!(empty_err, DeskError::InvalidConfig(_)));

    state.lock().await.force_status = Some((
        403,
        json!({ "error": "owner_approval_required", "message": "owner only" }),
    ));
    let forbidden = client
        .decide_oncall_repro_run("repro-20261203-abc123", "approve", None)
        .await
        .expect_err("403 must map to DeskError::HttpStatus");
    assert!(matches!(
        forbidden,
        DeskError::HttpStatus { status: 403, .. }
    ));
}

#[test]
fn skill_health_entry_deserializes_absent_zero_and_measured_sample_counts() {
    let legacy: desk_protocol::SkillHealthEntryDto = serde_json::from_value(json!({
        "skillId": "tdd",
        "pinnedBotCount": 1,
        "bundledPresent": true,
        "activeBots": ["bot-coord"],
        "healthyBots": 1,
        "failingBots": 0
    }))
    .expect("legacy payload");
    assert_eq!(legacy.sample_count, None);

    let zero_samples: desk_protocol::SkillHealthEntryDto = serde_json::from_value(json!({
        "skillId": "tdd",
        "pinnedBotCount": 1,
        "bundledPresent": true,
        "activeBots": ["bot-coord"],
        "healthyBots": 1,
        "failingBots": 0,
        "sampleCount": 0
    }))
    .expect("zero sampleCount");
    assert_eq!(zero_samples.sample_count, Some(0));

    let zero_activations: desk_protocol::SkillHealthEntryDto = serde_json::from_value(json!({
        "skillId": "tdd",
        "pinnedBotCount": 1,
        "bundledPresent": true,
        "activeBots": ["bot-coord"],
        "healthyBots": 1,
        "failingBots": 0,
        "activationCount": 0
    }))
    .expect("zero activationCount");
    assert_eq!(zero_activations.sample_count, Some(0));

    let measured: desk_protocol::SkillHealthEntryDto = serde_json::from_value(json!({
        "skillId": "tdd",
        "pinnedBotCount": 1,
        "bundledPresent": true,
        "activeBots": ["bot-coord"],
        "healthyBots": 1,
        "failingBots": 0,
        "activationCount": 7
    }))
    .expect("measured activationCount");
    assert_eq!(measured.sample_count, Some(7));
}

#[test]
fn hill_climb_verdicts_and_trigger_dtos_normalize_and_roundtrip() {
    assert_eq!(normalize_hill_climb_verdict("pass"), "PASS");
    assert_eq!(normalize_hill_climb_verdict("PASS"), "PASS");
    assert_eq!(
        normalize_hill_climb_verdict("escalate_step_back"),
        "ESCALATE_STEP_BACK"
    );
    assert_eq!(
        normalize_hill_climb_verdict("blocked_arch_or_ci_gap"),
        "BLOCKED_ARCH_GAP"
    );
    assert_eq!(
        normalize_hill_climb_verdict("benchmark_tampered"),
        "BENCHMARK_TAMPERED"
    );
    assert_eq!(
        normalize_hill_climb_verdict("budget_exceeded"),
        "BUDGET_EXCEEDED"
    );
    assert_eq!(normalize_hill_climb_verdict("improved"), "IMPROVED");
    assert_eq!(
        normalize_hill_climb_verdict("UNKNOWN_RAW_ENUM"),
        "UNKNOWN_RAW_ENUM"
    );

    let req = StartHillClimbRequest {
        skill_id: Some("ops-audit".to_string()),
        skill_path: Some("skill-eval-loop/inputs/base/SKILL.md".to_string()),
        benchmark_path: Some("skill-eval-loop/inputs/bench.json".to_string()),
        seal_path: Some("skill-eval-loop/inputs/bench.json.sha256".to_string()),
        traces_path: Some("skill-eval-loop/inputs/traces.json".to_string()),
        candidate_paths: vec!["skill-eval-loop/inputs/cand1/SKILL.md".to_string()],
        max_rounds: Some(3),
    };
    let req_val = serde_json::to_value(&req).expect("serialize request");
    assert_eq!(req_val["skillId"], "ops-audit");
    assert_eq!(
        req_val["sealPath"],
        "skill-eval-loop/inputs/bench.json.sha256"
    );
    assert_eq!(req_val["tracesPath"], "skill-eval-loop/inputs/traces.json");
    assert_eq!(req_val["maxRounds"], 3);
    let roundtrip_req: StartHillClimbRequest =
        serde_json::from_value(req_val).expect("roundtrip StartHillClimbRequest");
    assert_eq!(roundtrip_req, req);

    let resp: StartHillClimbResponse = serde_json::from_value(json!({
        "exitCode": 0,
        "run": {
            "runId": "hc-pass-1",
            "skillId": "ops-audit",
            "skillVersion": "1.0.1",
            "verdict": "PASS",
            "baselineScore": 0.75,
            "bestScore": 1.0,
            "skillLift": 0.25,
            "roundsExecuted": 1,
            "maxRounds": 3,
            "hardMaxRoundsCap": 3,
            "cumulativeRoundsUsed": 1,
            "paidLlmCalls": 0,
            "benchmarkSha256": "abc123",
            "blindAbWinner": "candidate",
            "requiresOwnerApprovalToSwapPin": true,
            "updatedAt": null,
            "rounds": [{
                "roundNumber": 1,
                "candidateLabel": "candidate_revision_round_1",
                "incumbentScore": 0.75,
                "candidateScore": 1.0,
                "scoreDelta": 0.25,
                "accepted": true,
                "reason": "strict_improvement:0.7500->1.0000",
                "estimatedCostUsd": 0.0
            }]
        }
    }))
    .expect("deserialize start response");
    assert_eq!(resp.exit_code, 0);
    assert_eq!(resp.run.normalized_verdict(), "PASS");
    assert!(resp.run.has_positive_lift());
    assert!(resp.run.rounds[0].accepted);

    let raw_cli_summary: HillClimbRunSummaryDto = serde_json::from_value(json!({
        "runId": "hc-cli-raw",
        "skillId": "ops-audit",
        "skillVersion": "1.0.0",
        "verdict": "escalate_step_back",
        "baselineScore": 0.5,
        "bestScore": 0.5,
        "skillLift": 0.0,
        "roundsExecuted": 3,
        "maxRounds": 3,
        "hardMaxRoundsCap": 3,
        "cumulativeRoundsUsed": 3,
        "paidLlmCalls": 0,
        "benchmarkSha256": null,
        "blindAbWinner": "incumbent",
        "requiresOwnerApprovalToSwapPin": true,
        "updatedAt": null,
        "rounds": []
    }))
    .expect("deserialize raw verdict summary");
    assert_eq!(raw_cli_summary.normalized_verdict(), "ESCALATE_STEP_BACK");
    assert!(!raw_cli_summary.has_positive_lift());

    let runs_resp: HillClimbRunsResponseDto = serde_json::from_value(json!({
        "schemaVersion": "hill-climb-summary/1",
        "generatedAt": "2026-12-06T00:00:00Z",
        "hardMaxRoundsCap": 3,
        "offlineLayerZeroDefault": true,
        "totalRuns": 2,
        "passingRuns": 1,
        "escalatedRuns": 1,
        "runs": [resp.run]
    }))
    .expect("deserialize runs response");
    assert_eq!(runs_resp.total_runs, 2);
    assert_eq!(runs_resp.passing_runs, 1);
    assert_eq!(runs_resp.escalated_runs, 1);
    assert_eq!(runs_resp.runs.len(), 1);
}

#[tokio::test]
async fn client_start_hill_climb_run_posts_payload_and_surfaces_errors() {
    let state = Arc::new(Mutex::new(MockHealthStudioState::default()));
    let base_url = spawn_mock_server(state.clone()).await;
    let client =
        DeskClient::new(DeskConfig::new(&base_url, TEST_TOKEN).expect("config")).expect("client");

    let req = StartHillClimbRequest {
        skill_id: Some("ops-audit".to_string()),
        skill_path: Some("skill-eval-loop/inputs/base/SKILL.md".to_string()),
        benchmark_path: Some("skill-eval-loop/inputs/bench.json".to_string()),
        seal_path: Some("skill-eval-loop/inputs/bench.seal.json".to_string()),
        traces_path: Some("skill-eval-loop/inputs/traces.json".to_string()),
        candidate_paths: vec!["skill-eval-loop/inputs/cand1/SKILL.md".to_string()],
        max_rounds: Some(2),
    };
    let started = client
        .start_hill_climb_run(&req)
        .await
        .expect("start hill climb run");
    assert_eq!(started.exit_code, 0);
    assert_eq!(started.run.skill_id, "ops-audit");
    assert_eq!(started.run.normalized_verdict(), "PASS");
    assert_eq!(started.run.max_rounds, 2);
    assert_eq!(started.run.paid_llm_calls, 0);
    assert!(started.run.requires_owner_approval_to_swap_pin);

    {
        let st = state.lock().await;
        let last = st.requests.last().expect("recorded request");
        assert_eq!(last.method, "POST");
        assert_eq!(last.target, "/api/bots/hill-climb-runs");
        assert_eq!(
            last.auth.as_deref(),
            Some("Bearer install-token-health-studio-test")
        );
        let body = last.body.as_ref().expect("json body");
        assert_eq!(body["skillId"], "ops-audit");
        assert_eq!(body["skillPath"], "skill-eval-loop/inputs/base/SKILL.md");
        assert_eq!(body["benchmarkPath"], "skill-eval-loop/inputs/bench.json");
        assert_eq!(body["sealPath"], "skill-eval-loop/inputs/bench.seal.json");
        assert_eq!(body["tracesPath"], "skill-eval-loop/inputs/traces.json");
        assert_eq!(
            body["candidatePaths"],
            json!(["skill-eval-loop/inputs/cand1/SKILL.md"])
        );
        assert_eq!(body["maxRounds"], 2);
    }

    {
        let mut st = state.lock().await;
        st.force_status = Some((
            403,
            json!({ "error": { "code": "owner_approval_required", "message": "desktop owner required" } }),
        ));
    }
    let err = client
        .start_hill_climb_run(&req)
        .await
        .expect_err("non-owner must fail");
    match err {
        DeskError::HttpStatus { status, message } => {
            assert_eq!(status, 403);
            assert!(message.contains("owner_approval_required"));
        }
        other => panic!("expected Http 403 error, got {other:?}"),
    }

    {
        let mut st = state.lock().await;
        st.force_status = Some((
            400,
            json!({ "error": { "code": "missing_hill_climb_inputs", "message": "missing inputs" } }),
        ));
    }
    let err = client
        .start_hill_climb_run(&req)
        .await
        .expect_err("missing inputs must fail");
    match err {
        DeskError::HttpStatus { status, message } => {
            assert_eq!(status, 400);
            assert!(message.contains("missing_hill_climb_inputs"));
        }
        other => panic!("expected Http 400 error, got {other:?}"),
    }
}
