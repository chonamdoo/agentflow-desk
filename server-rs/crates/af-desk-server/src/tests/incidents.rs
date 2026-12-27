use std::fs;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use http::StatusCode;
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

use crate::config::{Config, HostMode};
use crate::features::af_cli::incidents::execute_incident_action;
use crate::server::{ServerState, ShutdownSignals, serve_with_signals};

const TEST_TOKEN: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
const BUILD_SHA256: &str = "1111111111111111111111111111111111111111111111111111111111111111";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-incident-reopen-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

async fn send_request(
    port: u16,
    method: &str,
    path: &str,
    bearer: Option<&str>,
    body: Option<&Value>,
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
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"));
    if let Some(tok) = bearer {
        builder = builder.header("authorization", format!("Bearer {tok}"));
    }
    let payload = match body {
        Some(v) => {
            builder = builder.header("content-type", "application/json");
            serde_json::to_vec(v).expect("serialize body")
        }
        None => Vec::new(),
    };
    let req = builder
        .body(Full::new(bytes::Bytes::from(payload)))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("collect body")
        .to_bytes();
    let parsed = serde_json::from_slice(&bytes).unwrap_or(Value::Null);
    (status, parsed)
}

async fn spawn_server(
    label: &str,
    host_mode: HostMode,
) -> (PathBuf, u16, Arc<ServerState>, tokio::task::JoinHandle<()>) {
    let root = temp_dir(label);
    let data_dir = root.join("data");
    let lock_dir = root.join("lock");
    fs::create_dir_all(&data_dir).expect("mkdir data");
    fs::create_dir_all(&lock_dir).expect("mkdir lock");

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .expect("bind");
    let port = listener.local_addr().expect("addr").port();
    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port,
        token: TEST_TOKEN.to_string(),
        version: "0.7.10-incident-e2e".to_string(),
        host_mode,
        attach_port: None,
        headless_host: true,
        enable_ssh_attach: false,
        instance_id: format!("inst-incident-{label}"),
        legacy_upstream: None,
        shadow_log: None,
        allowed_origins: Vec::new(),
        resume_cmd: None,
        lock_home: lock_dir,
        data_dir: Some(data_dir),
        web_dir: None,
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
    };
    let state = Arc::new(
        ServerState::from_config(cfg, port, None)
            .await
            .expect("from_config"),
    );
    let signals = ShutdownSignals::register().expect("signals");
    let srv_state = Arc::clone(&state);
    let task = tokio::spawn(async move {
        let _ = serve_with_signals(listener, srv_state, signals).await;
    });
    (root, port, state, task)
}

async fn pair_session(port: u16, scope: &str, device_name: &str) -> String {
    let (st, issued) = send_request(
        port,
        "POST",
        "/api/network/mobile-pair",
        Some(TEST_TOKEN),
        Some(&json!({ "scope": scope, "allowLoopback": true })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "pair issuance failed: {issued}");
    let code = issued["code"].as_str().expect("pair code").to_string();

    let (st, exchanged) = send_request(
        port,
        "POST",
        "/api/auth/pair/exchange",
        None,
        Some(&json!({
            "code": code,
            "deviceName": device_name,
            "scope": scope,
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "pair exchange failed: {exchanged}");
    exchanged["sessionToken"]
        .as_str()
        .expect("sessionToken")
        .to_string()
}

#[tokio::test]
async fn c36_repro_to_fix_pr_merge_main_replay_and_recurrence_reopen_chain() {
    let (root, port, _state, task) = spawn_server("c36-chain", HostMode::Normal).await;

    let (st, reported) = send_request(
        port,
        "POST",
        "/api/af/incidents/report",
        Some(TEST_TOKEN),
        Some(&json!({
            "title": "Stale review carryover on updated PR HEAD",
            "summary": "Review from old SHA was reused after new commit pushed",
            "reproKey": "c36:stale-review-head-carryover",
            "minimalInput": {
                "route": "/api/af/incidents/tracking",
                "headSha": "bbbb222",
                "reviewedSha": "aaaa111"
            },
            "failedSha": "e8decd1b5",
            "expectedEffect": "Stale review must never carry over to a new HEAD",
            "platform": "web",
            "provider": "codex"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "report failed: {reported}");
    let draft_id = reported["id"].as_str().expect("draft id").to_string();
    assert_eq!(reported["planAuthoredOnly"], true);
    assert_eq!(reported["reproExecuted"], false);
    assert_eq!(reported["realWorkCreated"], false);
    assert_eq!(reported["external_requests_sent"], 0);
    assert_eq!(
        reported["tracking"]["reproduction"]["reproKey"],
        "c36:stale-review-head-carryover"
    );
    assert_eq!(
        reported["tracking"]["reproduction"]["failedSha"],
        "e8decd1b5"
    );
    assert_eq!(
        reported["tracking"]["reproduction"]["expectedEffect"],
        "Stale review must never carry over to a new HEAD"
    );
    assert_eq!(reported["tracking"]["reproduction"]["platform"], "web");
    assert_eq!(reported["tracking"]["reproduction"]["provider"], "codex");

    let (st, linked) = send_request(
        port,
        "POST",
        "/api/af/incidents/link",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "issueRef": "chonamdoo/agentflow-desk#844",
            "prUrl": "https://github.com/chonamdoo/agentflow-desk/pull/999"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "link failed: {linked}");
    assert_eq!(linked["connectionOnlySuccess"], false);
    assert_eq!(
        linked["tracking"]["lifecycleSummary"]["issueReferenced"],
        true
    );
    assert_eq!(linked["tracking"]["lifecycleSummary"]["issueClosed"], false);
    assert_eq!(linked["tracking"]["lifecycleSummary"]["prLinked"], true);
    assert_eq!(linked["tracking"]["lifecycleSummary"]["prMerged"], false);
    assert_eq!(linked["tracking"]["lifecycleSummary"]["deployed"], false);
    assert_eq!(
        linked["tracking"]["lifecycleSummary"]["rolloutVerified"],
        false
    );
    assert_eq!(
        linked["tracking"]["lifecycleSummary"]["finalShaReviewValid"],
        false
    );

    let (st, cross) = send_request(
        port,
        "POST",
        "/api/af/incidents/tracking",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "reproduction": {
                "crossScreenReplay": {
                    "screen": "factory-incidents-pane",
                    "platform": "gpui",
                    "provider": "agy",
                    "reproKey": "c36:stale-review-head-carryover",
                    "minimalInput": { "headSha": "bbbb222", "reviewedSha": "aaaa111" },
                    "reproduced": true,
                    "sideEffectCount": 0
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "cross-screen replay failed: {cross}");
    let replays = cross["tracking"]["reproduction"]["crossScreenReplays"]
        .as_array()
        .expect("replays");
    assert_eq!(replays.len(), 1);
    assert_eq!(replays[0]["platform"], "gpui");
    assert_eq!(replays[0]["provider"], "agy");

    let (st, mismatch_key) = send_request(
        port,
        "POST",
        "/api/af/incidents/tracking",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "reproduction": {
                "crossScreenReplay": {
                    "screen": "mobile-incidents",
                    "platform": "ios",
                    "provider": "claude",
                    "reproKey": "c36:other-key",
                    "reproduced": true
                }
            }
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::CONFLICT,
        "mismatched reproKey must conflict: {mismatch_key}"
    );
    assert_eq!(mismatch_key["error"]["code"], "repro_key_mismatch");

    let (st, self_rev) = send_request(
        port,
        "POST",
        "/api/af/incidents/tracking",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "pullRequest": {
                "url": "https://github.com/chonamdoo/agentflow-desk/pull/999",
                "author": "worker-a",
                "headSha": "aaaa111",
                "creationApprovedByHuman": true
            },
            "independentReview": {
                "reviewer": "worker-a",
                "verdict": "approved",
                "reviewedSha": "aaaa111"
            }
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::CONFLICT,
        "self-review must be rejected: {self_rev}"
    );
    assert_eq!(self_rev["error"]["code"], "self_review_forbidden");

    let (st, head1) = send_request(
        port,
        "POST",
        "/api/af/incidents/tracking",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "fixVerification": {
                "fixSha": "aaaa111",
                "reproKey": "c36:stale-review-head-carryover",
                "sameTestPassed": true,
                "normalControlPassed": true,
                "normalControlNote": "clean baseline"
            },
            "pullRequest": {
                "url": "https://github.com/chonamdoo/agentflow-desk/pull/999",
                "author": "worker-a",
                "headSha": "aaaa111",
                "creationApprovedByHuman": true
            },
            "independentReview": {
                "reviewer": "neon",
                "verdict": "approved",
                "reviewedSha": "aaaa111"
            }
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "initial final-sha review failed: {head1}"
    );
    assert_eq!(
        head1["tracking"]["lifecycleSummary"]["finalShaReviewValid"],
        true
    );
    assert_eq!(head1["tracking"]["lifecycleSummary"]["reviewStale"], false);

    let (st, head2) = send_request(
        port,
        "POST",
        "/api/af/incidents/tracking",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "fixVerification": { "fixSha": "bbbb222" },
            "pullRequest": { "headSha": "bbbb222" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "advancing HEAD failed: {head2}");
    assert_eq!(head2["tracking"]["independentReview"]["verdict"], "pending");
    assert_eq!(head2["tracking"]["independentReview"]["stale"], true);
    assert_eq!(
        head2["tracking"]["lifecycleSummary"]["finalShaReviewValid"],
        false
    );
    assert_eq!(head2["tracking"]["lifecycleSummary"]["reviewStale"], true);
    let stale_hist = head2["tracking"]["independentReview"]["staleReviewHistory"]
        .as_array()
        .expect("staleReviewHistory");
    assert_eq!(stale_hist.len(), 1);
    assert_eq!(stale_hist[0]["reviewedSha"], "aaaa111");
    assert_eq!(stale_hist[0]["invalidatedByHeadSha"], "bbbb222");

    let (st, stale_attach) = send_request(
        port,
        "POST",
        "/api/af/incidents/tracking",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "independentReview": {
                "reviewer": "neon",
                "verdict": "approved",
                "reviewedSha": "aaaa111"
            }
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::CONFLICT,
        "attaching old SHA review to new HEAD must be rejected: {stale_attach}"
    );
    assert_eq!(stale_attach["error"]["code"], "stale_review_head_mismatch");
    assert_eq!(stale_attach["sideEffectCount"], 0);

    let (st, head2_reviewed) = send_request(
        port,
        "POST",
        "/api/af/incidents/tracking",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "independentReview": {
                "reviewer": "astra",
                "verdict": "approved",
                "reviewedSha": "bbbb222"
            }
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "new HEAD review failed: {head2_reviewed}"
    );
    assert_eq!(
        head2_reviewed["tracking"]["lifecycleSummary"]["finalShaReviewValid"],
        true
    );
    assert_eq!(
        head2_reviewed["tracking"]["lifecycleSummary"]["reviewStale"],
        false
    );

    let (st, bad_merge) = send_request(
        port,
        "POST",
        "/api/af/incidents/tracking",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "pullRequest": { "merged": true }
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::BAD_REQUEST,
        "merge without mergeSha must fail: {bad_merge}"
    );
    assert_eq!(bad_merge["error"]["code"], "merge_sha_required");

    let (st, merged) = send_request(
        port,
        "POST",
        "/api/af/incidents/tracking",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "pullRequest": { "merged": true, "mergeSha": "cccc333" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "merge tracking failed: {merged}");
    assert_eq!(merged["tracking"]["lifecycleSummary"]["prMerged"], true);
    assert_eq!(merged["tracking"]["lifecycleSummary"]["deployed"], false);
    assert_eq!(
        merged["tracking"]["lifecycleSummary"]["rolloutVerified"],
        false
    );
    assert_eq!(merged["tracking"]["lifecycleSummary"]["issueClosed"], false);
    assert_eq!(
        merged["tracking"]["lifecycleSummary"]["stage"],
        "awaiting_rollout_verification"
    );

    let (st, rolled_out) = send_request(
        port,
        "POST",
        "/api/af/incidents/tracking",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "rollout": {
                "deployed": true,
                "buildVersion": "0.7.11",
                "buildSha256": BUILD_SHA256,
                "provenanceVerified": true,
                "sampleId": "sample-main-1",
                "observedBuildRef": BUILD_SHA256,
                "contractPremiseObserved": true,
                "normalResultConfirmed": true
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "rollout update failed: {rolled_out}");
    assert_eq!(rolled_out["tracking"]["lifecycleSummary"]["deployed"], true);
    assert_eq!(
        rolled_out["tracking"]["lifecycleSummary"]["rolloutVerified"],
        true
    );
    assert_eq!(
        rolled_out["tracking"]["lifecycleSummary"]["issueClosed"],
        false
    );
    assert_eq!(
        rolled_out["tracking"]["lifecycleSummary"]["stage"],
        "rollout_verified"
    );

    let (st, bad_close) = send_request(
        port,
        "POST",
        "/api/af/incidents/tracking",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "issueClosure": { "closed": true }
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::BAD_REQUEST,
        "closure without evidence must fail: {bad_close}"
    );
    assert_eq!(bad_close["error"]["code"], "closure_evidence_required");

    let (st, closed) = send_request(
        port,
        "POST",
        "/api/af/incidents/tracking",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "issueClosure": {
                "closed": true,
                "closedBy": "chonamdoo",
                "closureEvidence": "post-merge main verification passed on cccc333"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "explicit closure failed: {closed}");
    assert_eq!(closed["tracking"]["lifecycleSummary"]["issueClosed"], true);

    let (st, replayed_recurrence) = send_request(
        port,
        "POST",
        "/api/af/incidents/tracking",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "postMergeReplay": {
                "mainSha": "dddd444",
                "reproKey": "c36:stale-review-head-carryover",
                "minimalInput": { "headSha": "eeee555", "reviewedSha": "cccc333" },
                "reproduced": true,
                "platform": "web",
                "provider": "codex",
                "sideEffectCount": 0
            }
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "post-merge main replay recording failed: {replayed_recurrence}"
    );
    let proposal = &replayed_recurrence["tracking"]["reopenProposal"];
    assert_eq!(proposal["proposed"], true);
    assert_eq!(proposal["decision"], "reopen_with_approval");
    assert_eq!(proposal["requiresExplicitApproval"], true);
    assert_eq!(proposal["autoReopened"], false);
    assert_eq!(proposal["externalRequestsSent"], 0);
    assert_eq!(proposal["originalIssueRef"], "chonamdoo/agentflow-desk#844");
    assert_eq!(
        proposal["originalPrUrl"],
        "https://github.com/chonamdoo/agentflow-desk/pull/999"
    );
    assert_eq!(proposal["mergeSha"], "cccc333");
    assert_eq!(proposal["reproKey"], "c36:stale-review-head-carryover");
    assert_eq!(proposal["failedSha"], "e8decd1b5");
    assert_eq!(proposal["recurrenceSha"], "dddd444");
    assert_eq!(
        proposal["expectedEffect"],
        "Stale review must never carry over to a new HEAD"
    );

    let (st, eval_unverified) = send_request(
        port,
        "POST",
        "/api/af/incidents/evaluate-reopen",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "binaryVersion": "0.7.11",
            "provenanceVerified": false,
            "binaryFixIncluded": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        eval_unverified["evaluation"]["decision"],
        "needs_human_triage"
    );
    assert_eq!(eval_unverified["external_requests_sent"], 0);

    let (st, eval_diff_key) = send_request(
        port,
        "POST",
        "/api/af/incidents/evaluate-reopen",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "binaryVersion": "0.7.11",
            "provenanceVerified": true,
            "binaryFixIncluded": true,
            "reproKey": "c36:different-defect"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(eval_diff_key["evaluation"]["decision"], "link_new_issue");

    let (st, eval_old_build) = send_request(
        port,
        "POST",
        "/api/af/incidents/evaluate-reopen",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "binaryVersion": "0.7.9",
            "provenanceVerified": true,
            "binaryFixIncluded": false,
            "sameContractViolation": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(eval_old_build["evaluation"]["decision"], "aggregate_only");
    assert_eq!(eval_old_build["tracking"]["lateOldKitReports"], 1);

    let (st, eval_reopen) = send_request(
        port,
        "POST",
        "/api/af/incidents/evaluate-reopen",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "binaryVersion": "0.7.12",
            "binarySha256": BUILD_SHA256,
            "provenanceVerified": true,
            "binaryFixIncluded": true,
            "sameContractViolation": true,
            "reproKey": "c36:stale-review-head-carryover",
            "recurrenceSha": "ffff666"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        eval_reopen["evaluation"]["decision"],
        "reopen_with_approval"
    );
    assert_eq!(eval_reopen["external_requests_sent"], 0);
    assert_eq!(
        eval_reopen["evaluation"]["reopenProposal"]["originalIssueRef"],
        "chonamdoo/agentflow-desk#844"
    );
    assert_eq!(
        eval_reopen["evaluation"]["reopenProposal"]["originalPrUrl"],
        "https://github.com/chonamdoo/agentflow-desk/pull/999"
    );
    assert_eq!(
        eval_reopen["evaluation"]["reopenProposal"]["recurrenceSha"],
        "ffff666"
    );

    let (st, retro_incidents) = send_request(
        port,
        "GET",
        "/api/af/retro/incidents",
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        retro_incidents["tracking"][&draft_id]["reproduction"]["reproKey"],
        "c36:stale-review-head-carryover"
    );

    task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn c44_plan_authoring_separated_from_repro_execution_and_inactive_duplicate_unapproved_signals_create_zero_work()
 {
    let (root, port, _state, task) = spawn_server("c44-sep", HostMode::Normal).await;

    for inactive_payload in [
        json!({ "summary": "inactive 1", "inactive": true }),
        json!({ "summary": "inactive 2", "signalActive": false }),
        json!({ "summary": "inactive 3", "connectorState": "paused" }),
    ] {
        let (st, resp) = send_request(
            port,
            "POST",
            "/api/af/incidents/report",
            Some(TEST_TOKEN),
            Some(&inactive_payload),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::CONFLICT,
            "inactive signal must be blocked: {resp}"
        );
        assert_eq!(resp["error"]["code"], "inactive_signal_ignored");
        assert_eq!(resp["realWorkCreated"], false);
        assert_eq!(resp["sideEffectCount"], 0);
    }

    let (st, auto_exec) = send_request(
        port,
        "POST",
        "/api/af/incidents/report",
        Some(TEST_TOKEN),
        Some(&json!({
            "summary": "must not execute on plan authoring",
            "executeRepro": true
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::FORBIDDEN,
        "auto execution during report must fail: {auto_exec}"
    );
    assert_eq!(
        auto_exec["error"]["code"],
        "repro_execution_requires_separate_approval"
    );
    assert_eq!(auto_exec["realWorkCreated"], false);
    assert_eq!(auto_exec["sideEffectCount"], 0);

    let (st, store_empty) =
        send_request(port, "GET", "/api/af/incidents", Some(TEST_TOKEN), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        store_empty["incidents"]
            .as_array()
            .expect("incidents")
            .len(),
        0
    );

    let signal_payload = json!({
        "summary": "Alert webhook triage signal",
        "webhookDeliveryId": "wh-c44-signal-1",
        "reproKey": "c44:duplicate-signal-guard",
        "failedSha": "39579b3c2"
    });
    let (st, first) = send_request(
        port,
        "POST",
        "/api/af/incidents/report",
        Some(TEST_TOKEN),
        Some(&signal_payload),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(first["duplicate"], false);
    assert_eq!(first["planAuthoredOnly"], true);
    assert_eq!(first["reproExecuted"], false);
    let draft_id = first["id"].as_str().expect("draft_id").to_string();

    for expected_seen in [2u64, 3u64] {
        let (st, dup) = send_request(
            port,
            "POST",
            "/api/af/incidents/report",
            Some(TEST_TOKEN),
            Some(&signal_payload),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
        assert_eq!(dup["duplicate"], true);
        assert_eq!(dup["id"], draft_id);
        assert_eq!(dup["seenCount"], expected_seen);
        assert_eq!(dup["realWorkCreated"], false);
        assert_eq!(dup["sideEffectCount"], 0);
    }

    let (st, store_after_dup) =
        send_request(port, "GET", "/api/af/incidents", Some(TEST_TOKEN), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        store_after_dup["incidents"]
            .as_array()
            .expect("incidents")
            .len(),
        1
    );

    let (st, plan_resp) = send_request(
        port,
        "POST",
        "/api/oncall/repro-plan",
        Some(TEST_TOKEN),
        Some(&json!({
            "title": "On-call repro plan for C44 separation",
            "incidentSummary": "503 error on /incidents near testid:incident-tracking-panel",
            "surface": "web"
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::CREATED,
        "create repro plan failed: {plan_resp}"
    );
    let plan_id = plan_resp["plan"]["planId"]
        .as_str()
        .expect("planId")
        .to_string();
    assert_eq!(
        plan_resp["plan"]["approvalStatus"],
        "awaiting_owner_approval"
    );

    let (st, linked_plan) = send_request(
        port,
        "POST",
        "/api/af/incidents/tracking",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "reproduction": { "reproPlanId": plan_id }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        linked_plan["tracking"]["reproduction"]["reproPlanId"],
        plan_id
    );
    assert_eq!(
        linked_plan["tracking"]["reproduction"]["planAuthoredOnly"],
        true
    );
    assert_eq!(
        linked_plan["tracking"]["reproduction"]["reproExecuted"],
        false
    );

    let (st, blocked_exec) = send_request(
        port,
        "POST",
        "/api/af/incidents/tracking",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "reproduction": { "reproExecuted": true }
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::FORBIDDEN,
        "unapproved repro execution must be blocked: {blocked_exec}"
    );
    assert_eq!(
        blocked_exec["error"]["code"],
        "repro_execution_requires_approval"
    );
    assert_eq!(blocked_exec["realWorkCreated"], false);
    assert_eq!(blocked_exec["sideEffectCount"], 0);

    let (st, decided) = send_request(
        port,
        "POST",
        &format!("/api/oncall/repro-runs/{plan_id}/decision"),
        Some(TEST_TOKEN),
        Some(&json!({ "decision": "approve", "reason": "owner approved sandbox repro" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "plan approval failed: {decided}");
    assert_eq!(decided["plan"]["approvalStatus"], "approved_for_sandbox");

    let (st, executed) = send_request(
        port,
        "POST",
        "/api/af/incidents/tracking",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "reproduction": {
                "reproExecuted": true,
                "status": "reproduced",
                "sideEffectCount": 0
            }
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "approved repro execution failed: {executed}"
    );
    assert_eq!(
        executed["tracking"]["reproduction"]["reproExecutionApproved"],
        true
    );
    assert_eq!(executed["tracking"]["reproduction"]["reproExecuted"], true);
    assert_eq!(
        executed["tracking"]["reproduction"]["planAuthoredOnly"],
        false
    );
    assert_eq!(
        executed["tracking"]["reproduction"]["reproExecutionCount"],
        1
    );

    task.abort();
    let _ = fs::remove_dir_all(&root);
}

fn seed_historical_delivery(root: &std::path::Path, aid: &str, key: &str) {
    let dir = root.join("data");
    let mut snapshot = crate::features::af_cli::incidents::read_incidents_store(&dir);
    let approval = &mut snapshot["approvals"][aid];
    assert_eq!(approval["used"], false);
    approval["used"] = json!(true);
    let delivery_key = format!("webhook:{key}");
    snapshot["dispatchLedger"] = json!({
        "delivery_keys": { (delivery_key.clone()): "prior-request" },
        "total_external_requests_sent": 1,
        "records": [{
            "request_marker": "prior-request", "delivery_key": delivery_key,
            "target_repo": approval["target_repo"], "draft_id": approval["draft_id"],
            "approval_id": aid, "action": approval["action"],
            "issue_number": approval["existing_issue_number"], "state": "confirmed",
            "body_sha256": approval["body_sha256"], "external_requests_sent": 1,
            "created_at": approval["approved_at"], "updated_at": approval["approved_at"]
        }]
    });
    crate::features::af_cli::incidents::persist_store(&dir, &snapshot).unwrap();
}

#[tokio::test]
async fn explicit_approval_gate_and_historical_webhook_dedup_on_publish() {
    let (root, port, _state, task) = spawn_server("publish-gate", HostMode::Normal).await;

    let (st, rep) = send_request(
        port,
        "POST",
        "/api/af/incidents/report",
        Some(TEST_TOKEN),
        Some(&json!({
            "title": "Recurrence publish gate test",
            "summary": "Must require explicit approval and publish webhook once",
            "reproKey": "c36:publish-once",
            "failedSha": "39579b3c2"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let draft_id = rep["id"].as_str().expect("id").to_string();

    let (st, _) = send_request(
        port,
        "POST",
        "/api/af/incidents/link",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "issueRef": "chonamdoo/agentflow-desk#844"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, disabled) = send_request(
        port,
        "POST",
        "/api/af/incidents/publish",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "targetRepo": "chonamdoo/agentflow-desk",
            "action": "reopen",
            "issueNumber": 844
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::CONFLICT,
        "publish while disabled must fail: {disabled}"
    );
    assert_eq!(disabled["error"]["code"], "publish_disabled");
    assert_eq!(disabled["external_requests_sent"], 0);

    let (st, cfg_resp) = send_request(
        port,
        "POST",
        "/api/af/incidents/publish-config",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "targetRepo": "chonamdoo/agentflow-desk",
            "writerId": "desk-local-writer",
            "enable": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "publish-config failed: {cfg_resp}");
    assert_eq!(cfg_resp["publishConfig"]["enabled"], true);

    let create = json!({
        "draftId": draft_id,
        "targetRepo": "chonamdoo/agentflow-desk",
        "action": "create",
        "issueNumber": null
    });
    let (st, approved) = send_request(
        port,
        "POST",
        "/api/af/incidents/approve",
        Some(TEST_TOKEN),
        Some(&create),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(approved["existing_issue_number"], Value::Null);
    let mut retry = create;
    retry["approvalId"] = approved["approvalId"].clone();
    retry["offline"] = json!(true);
    let (st, blocked) = send_request(
        port,
        "POST",
        "/api/af/incidents/publish",
        Some(TEST_TOKEN),
        Some(&retry),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(blocked["error"]["code"], "publish_offline");
    assert_eq!(blocked["issue_number"], Value::Null);

    let (st, no_appr) = send_request(
        port,
        "POST",
        "/api/af/incidents/publish",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "targetRepo": "chonamdoo/agentflow-desk",
            "action": "reopen",
            "issueNumber": 844
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::FORBIDDEN,
        "publish without approvalId must be blocked: {no_appr}"
    );
    assert_eq!(no_appr["error"]["code"], "explicit_approval_required");
    assert_eq!(no_appr["external_requests_sent"], 0);

    let (st, bad_appr) = send_request(
        port,
        "POST",
        "/api/af/incidents/publish",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "targetRepo": "chonamdoo/agentflow-desk",
            "action": "reopen",
            "issueNumber": 844,
            "approvalId": "appr-0123456789abcdef"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(bad_appr["error"]["code"], "approval_not_found");
    assert_eq!(bad_appr["external_requests_sent"], 0);

    let (st, appr1) = send_request(
        port,
        "POST",
        "/api/af/incidents/approve",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "targetRepo": "chonamdoo/agentflow-desk",
            "action": "reopen",
            "issueNumber": 844
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "approve failed: {appr1}");
    assert_eq!(appr1["external_requests_sent"], 0);
    let approval_id_1 = appr1["approvalId"]
        .as_str()
        .expect("approvalId")
        .to_string();

    let (st, mismatch) = send_request(
        port,
        "POST",
        "/api/af/incidents/publish",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "targetRepo": "chonamdoo/agentflow-desk",
            "action": "update",
            "issueNumber": 844,
            "approvalId": approval_id_1
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(mismatch["error"]["code"], "approval_mismatch");
    assert_eq!(mismatch["external_requests_sent"], 0);

    let (st, _) = send_request(
        port,
        "POST",
        "/api/af/incidents/tracking",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "reproduction": { "expectedEffect": "Changed after initial approval" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, stale_body) = send_request(
        port,
        "POST",
        "/api/af/incidents/publish",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "targetRepo": "chonamdoo/agentflow-desk",
            "action": "reopen",
            "issueNumber": 844,
            "approvalId": approval_id_1
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::CONFLICT,
        "stale body approval must be blocked: {stale_body}"
    );
    assert_eq!(stale_body["error"]["code"], "approval_stale_body_changed");
    assert_eq!(stale_body["external_requests_sent"], 0);

    let (st, appr2) = send_request(
        port,
        "POST",
        "/api/af/incidents/approve",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "targetRepo": "chonamdoo/agentflow-desk",
            "action": "reopen",
            "issueNumber": 844
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let approval_id_2 = appr2["approvalId"]
        .as_str()
        .expect("approvalId2")
        .to_string();

    let (st, inactive_pub) = send_request(
        port,
        "POST",
        "/api/af/incidents/publish",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "targetRepo": "chonamdoo/agentflow-desk",
            "action": "reopen",
            "issueNumber": 844,
            "approvalId": approval_id_2,
            "inactive": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(inactive_pub["error"]["code"], "publish_disabled");
    assert_eq!(inactive_pub["external_requests_sent"], 0);

    let (st, pub1) = send_request(
        port,
        "POST",
        "/api/af/incidents/publish",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "targetRepo": "chonamdoo/agentflow-desk",
            "action": "reopen",
            "issueNumber": 844,
            "approvalId": approval_id_2,
            "webhookDeliveryId": "wh-reopen-844-once"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_IMPLEMENTED);
    assert_eq!(pub1["error"]["code"], "publish_unsupported");
    assert_eq!(pub1["external_requests_sent"], 0);
    assert_eq!(pub1["sideEffectCount"], 0);
    seed_historical_delivery(&root, &approval_id_2, "wh-reopen-844-once");

    let (st, pub_dup_same_appr) = send_request(
        port,
        "POST",
        "/api/af/incidents/publish",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "targetRepo": "chonamdoo/agentflow-desk",
            "action": "reopen",
            "issueNumber": 844,
            "approvalId": approval_id_2,
            "webhookDeliveryId": "wh-reopen-844-once"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(pub_dup_same_appr["duplicate"], true);
    assert_eq!(pub_dup_same_appr["outcome"], "duplicate_suppressed");
    assert_eq!(pub_dup_same_appr["external_requests_sent"], 0);
    assert_eq!(pub_dup_same_appr["deliveriesForKey"], 1);
    assert_eq!(pub_dup_same_appr["totalExternalRequestsSent"], 1);

    let (st, appr3) = send_request(
        port,
        "POST",
        "/api/af/incidents/approve",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "targetRepo": "chonamdoo/agentflow-desk",
            "action": "reopen",
            "issueNumber": 844
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let approval_id_3 = appr3["approvalId"]
        .as_str()
        .expect("approvalId3")
        .to_string();

    let (st, pub_dup_new_appr) = send_request(
        port,
        "POST",
        "/api/af/incidents/publish",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "targetRepo": "chonamdoo/agentflow-desk",
            "action": "reopen",
            "issueNumber": 844,
            "approvalId": approval_id_3,
            "webhookDeliveryId": "wh-reopen-844-once"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(pub_dup_new_appr["duplicate"], true);
    assert_eq!(pub_dup_new_appr["outcome"], "duplicate_suppressed");
    assert_eq!(pub_dup_new_appr["external_requests_sent"], 0);
    assert_eq!(pub_dup_new_appr["totalExternalRequestsSent"], 1);

    let (st, reuse_used) = send_request(
        port,
        "POST",
        "/api/af/incidents/publish",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "targetRepo": "chonamdoo/agentflow-desk",
            "action": "reopen",
            "issueNumber": 844,
            "approvalId": approval_id_2,
            "webhookDeliveryId": "wh-different-delivery"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(reuse_used["error"]["code"], "approval_already_used");
    assert_eq!(reuse_used["external_requests_sent"], 0);

    let (st, store) = send_request(port, "GET", "/api/af/incidents", Some(TEST_TOKEN), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(store["dispatchLedger"]["total_external_requests_sent"], 1);

    task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn readonly_revoked_nonowner_offline_and_retry_counterexamples_produce_zero_side_effects() {
    let (root, port, _state, task) = spawn_server("counterexamples", HostMode::Normal).await;

    let (st, rep) = send_request(
        port,
        "POST",
        "/api/af/incidents/report",
        Some(TEST_TOKEN),
        Some(&json!({
            "title": "Side-effect zero counterexample incident",
            "summary": "Verify readonly, revoked, offline, and retry keep side effects at zero",
            "reproKey": "c36:zero-side-effects",
            "failedSha": "39579b3c2"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let draft_id = rep["id"].as_str().expect("draft_id").to_string();

    let (st, _) = send_request(
        port,
        "POST",
        "/api/af/incidents/publish-config",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "targetRepo": "chonamdoo/agentflow-desk",
            "writerId": "desk-local-writer",
            "enable": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, appr) = send_request(
        port,
        "POST",
        "/api/af/incidents/approve",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "targetRepo": "chonamdoo/agentflow-desk",
            "action": "create"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let approval_id = appr["approvalId"].as_str().expect("approvalId").to_string();

    let ro_token = pair_session(port, "mobile:readonly", "ReadOnlyPhone").await;
    let std_token = pair_session(port, "mobile:standard", "StandardPhone").await;

    let (st, ro_get) = send_request(port, "GET", "/api/af/incidents", Some(&ro_token), None).await;
    assert_eq!(
        st,
        StatusCode::OK,
        "readonly GET should be allowed: {ro_get}"
    );

    for (action, payload) in [
        ("report", json!({ "summary": "ro must fail" })),
        ("tracking", json!({ "draftId": draft_id, "assigned": true })),
        (
            "publish-config",
            json!({ "targetRepo": "chonamdoo/agentflow-desk", "enable": false }),
        ),
        (
            "approve",
            json!({ "draftId": draft_id, "targetRepo": "chonamdoo/agentflow-desk", "action": "create" }),
        ),
        (
            "publish",
            json!({ "draftId": draft_id, "targetRepo": "chonamdoo/agentflow-desk", "action": "create", "approvalId": approval_id }),
        ),
    ] {
        let (st, resp) = send_request(
            port,
            "POST",
            &format!("/api/af/incidents/{action}"),
            Some(&ro_token),
            Some(&payload),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "mobile:readonly POST /api/af/incidents/{action} must be forbidden: {resp}"
        );
    }

    for (action, payload) in [
        (
            "publish-config",
            json!({ "targetRepo": "chonamdoo/agentflow-desk", "enable": false }),
        ),
        (
            "approve",
            json!({ "draftId": draft_id, "targetRepo": "chonamdoo/agentflow-desk", "action": "create" }),
        ),
        (
            "publish",
            json!({ "draftId": draft_id, "targetRepo": "chonamdoo/agentflow-desk", "action": "create", "approvalId": approval_id }),
        ),
        (
            "tracking",
            json!({ "draftId": draft_id, "issueClosure": { "closed": true, "closedBy": "std", "closureEvidence": "unprivileged" } }),
        ),
        (
            "tracking",
            json!({ "draftId": draft_id, "reproduction": { "reproExecuted": true } }),
        ),
    ] {
        let (st, resp) = send_request(
            port,
            "POST",
            &format!("/api/af/incidents/{action}"),
            Some(&std_token),
            Some(&payload),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "mobile:standard privileged action {action} must require owner: {resp}"
        );
        assert_eq!(resp["error"]["code"], "owner_approval_required");
    }

    let (st, revoke_resp) = send_request(
        port,
        "DELETE",
        "/api/mobile/devices/current",
        Some(&std_token),
        None,
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "device revocation failed: {revoke_resp}"
    );

    let (st, revoked_post) = send_request(
        port,
        "POST",
        "/api/af/incidents/report",
        Some(&std_token),
        Some(&json!({ "summary": "revoked token must fail" })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::UNAUTHORIZED,
        "revoked mobile session must be rejected: {revoked_post}"
    );

    for retry_attempt in 1..=3 {
        let (st, offline_resp) = send_request(
            port,
            "POST",
            "/api/af/incidents/publish",
            Some(TEST_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "targetRepo": "chonamdoo/agentflow-desk",
                "action": "create",
                "approvalId": approval_id,
                "webhookDeliveryId": "wh-offline-retry-1",
                "offline": true
            })),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::SERVICE_UNAVAILABLE,
            "offline publish retry #{retry_attempt} must fail cleanly: {offline_resp}"
        );
        assert_eq!(offline_resp["error"]["code"], "publish_offline");
        assert_eq!(offline_resp["external_requests_sent"], 0);
        assert_eq!(offline_resp["sideEffectCount"], 0);
        assert_eq!(offline_resp["outcome"], "blocked_offline");
        assert_eq!(offline_resp["state"]["failed"], "offline");
    }

    let (st, snapshot) = send_request(port, "GET", "/api/snapshot", Some(TEST_TOKEN), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(snapshot["capabilities"]["schema"], 1);
    assert_eq!(
        snapshot["capabilities"]["items"]["af.incident_publish"],
        json!({
            "state": "unavailable",
            "reason": "disabled"
        })
    );

    let (st, store_before_online) =
        send_request(port, "GET", "/api/af/incidents", Some(TEST_TOKEN), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(store_before_online["publishSupported"], false);
    assert_eq!(
        store_before_online["dispatchLedger"]["total_external_requests_sent"],
        0
    );
    assert_eq!(
        store_before_online["incidents"]
            .as_array()
            .expect("incidents")
            .len(),
        1
    );
    assert_eq!(
        store_before_online["approvals"][&draft_id]["approval_id"],
        approval_id
    );
    assert_eq!(store_before_online["approvals"][&draft_id]["used"], false);
    assert_eq!(
        store_before_online["approvalsById"][&approval_id]["approval_id"],
        approval_id
    );

    let (st, online_pub) = send_request(
        port,
        "POST",
        "/api/af/incidents/publish",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "targetRepo": "chonamdoo/agentflow-desk",
            "action": "create",
            "approvalId": approval_id,
            "webhookDeliveryId": "wh-offline-retry-1",
            "offline": false
        })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_IMPLEMENTED);
    assert_eq!(online_pub["error"]["code"], "publish_unsupported");
    assert_eq!(online_pub["external_requests_sent"], 0);
    assert_eq!(online_pub["sideEffectCount"], 0);
    assert_eq!(online_pub["realWorkCreated"], false);
    let (st, after_retry) =
        send_request(port, "GET", "/api/af/incidents", Some(TEST_TOKEN), None).await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(after_retry["publishSupported"], false);
    assert_eq!(after_retry["approvals"][&draft_id]["used"], false);
    assert_eq!(
        after_retry["approvals"][&draft_id],
        store_before_online["approvals"][&draft_id]
    );
    assert_eq!(
        after_retry["approvalsById"][&approval_id],
        store_before_online["approvalsById"][&approval_id]
    );
    assert_eq!(
        after_retry["dispatchLedger"],
        store_before_online["dispatchLedger"]
    );

    let (hold_root, hold_port, _hold_state, hold_task) =
        spawn_server("boot-hold", HostMode::BootHold).await;
    let (st, hold_resp) = send_request(
        hold_port,
        "POST",
        "/api/af/incidents/publish-config",
        Some(TEST_TOKEN),
        Some(&json!({ "targetRepo": "chonamdoo/agentflow-desk", "enable": true })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::CONFLICT,
        "boot hold must block publish-config: {hold_resp}"
    );
    assert_eq!(hold_resp["error"]["code"], "host_boot_hold");

    hold_task.abort();
    task.abort();
    let _ = fs::remove_dir_all(&hold_root);
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn web_and_android_contract_parity_for_incidents_overview_and_actions() {
    let (root, port, _state, task) = spawn_server("contract-parity", HostMode::Normal).await;

    let (st, empty_overview) =
        send_request(port, "GET", "/api/af/incidents", Some(TEST_TOKEN), None).await;
    assert_eq!(st, StatusCode::OK);
    assert!(
        empty_overview["drafts"].is_array(),
        "drafts must be array: {empty_overview}"
    );
    assert!(empty_overview["privateDrafts"].is_array());
    assert!(empty_overview["unobserved"].is_array());
    assert!(empty_overview["envOnly"].is_array());
    assert!(empty_overview["diagnosticDrafts"].is_array());
    assert_eq!(empty_overview["publishSupported"], false);
    assert_eq!(empty_overview["publishConfig"]["schema"], 1);
    assert_eq!(empty_overview["publishConfig"]["enabled"], false);
    assert_eq!(
        empty_overview["publishConfig"]["unattended_updates_enabled"],
        false
    );
    assert!(empty_overview["publishConfig"]["targets"].is_object());
    assert_eq!(empty_overview["dispatchLedger"]["schema"], 1);
    assert!(empty_overview["dispatchLedger"]["records"].is_array());
    assert_eq!(empty_overview["dispatchLedger"]["dropped_count"], 0);
    assert!(empty_overview["dispatchLedger"]["error_counts"].is_object());
    assert!(empty_overview["approvals"].is_object());
    assert!(empty_overview["tracking"].is_object());

    let (st, rep_share) = send_request(
        port,
        "POST",
        "/api/af/incidents/report",
        Some(TEST_TOKEN),
        Some(&json!({
            "title": "Shareable parity defect",
            "summary": "Web & Android contract check",
            "contractId": "desk_projection_parity",
            "reasonCode": "desk_surface_mismatch",
            "ownerRepo": "desk",
            "reproKey": "ew889:overview-array",
            "failedSha": "39579b3c2"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let share_id = rep_share["id"].as_str().expect("share_id").to_string();

    let (st, rep_priv) = send_request(
        port,
        "POST",
        "/api/af/incidents/report",
        Some(TEST_TOKEN),
        Some(&json!({
            "id": "priv-ew889-1",
            "title": "Private parity defect",
            "summary": "Sensitive report",
            "sensitive": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(rep_priv["id"], "priv-ew889-1");

    let (st, trk_resp) = send_request(
        port,
        "POST",
        "/api/af/incidents/tracking",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": share_id,
            "assigned": true,
            "assignedBy": "human",
            "reproduction": {
                "status": "unreproduced",
                "condition": "open /incidents on fresh server",
                "baseSha": "39579b3c2",
                "baseFailedTest": "incident_reopen_tracking"
            },
            "pullRequest": {
                "url": null,
                "author": null,
                "approvalPolicyRef": "chonamdoo/agentflow-core#153",
                "creationApprovedByHuman": false,
                "merged": false,
                "mergeSha": null
            },
            "independentReview": {
                "reviewer": null,
                "verdict": "pending",
                "reviewedSha": null
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "tracking failed: {trk_resp}");
    assert_eq!(trk_resp["draftId"], share_id);
    assert_eq!(trk_resp["assigned"], true);
    assert_eq!(trk_resp["assignedBy"], "human");
    assert_eq!(trk_resp["reproduction"]["status"], "unreproduced");
    assert_eq!(trk_resp["reproduction"]["baseSha"], "39579b3c2");
    assert_eq!(
        trk_resp["pullRequest"]["approvalPolicyRef"],
        "chonamdoo/agentflow-core#153"
    );
    assert!(trk_resp["coreTrack"].is_null());
    assert!(trk_resp["deskTrack"].is_null());
    assert_eq!(trk_resp["lateOldKitReports"], 0);
    assert!(trk_resp["updatedAt"].is_string());

    let (st, link_resp) = send_request(
        port,
        "POST",
        "/api/af/incidents/link",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": share_id,
            "issueRef": "chonamdoo/agentflow-desk#844"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "link failed: {link_resp}");
    assert_eq!(link_resp["draft_id"], share_id);
    assert_eq!(link_resp["linked_issue"], "chonamdoo/agentflow-desk#844");
    assert_eq!(link_resp["visibility"], "shareable");
    assert!(link_resp["body"].is_string());

    let (st, cfg_resp) = send_request(
        port,
        "POST",
        "/api/af/incidents/publish-config",
        Some(TEST_TOKEN),
        Some(&json!({
            "targetRepo": "chonamdoo/agentflow-desk",
            "writerId": "desk-local-writer",
            "enable": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(cfg_resp["schema"], 1);
    assert_eq!(cfg_resp["enabled"], true);
    assert_eq!(cfg_resp["unattended_updates_enabled"], false);
    assert_eq!(
        cfg_resp["targets"]["chonamdoo/agentflow-desk"]["enabled"],
        true
    );

    let (st, repro_appr) = send_request(
        port,
        "POST",
        "/api/af/incidents/approve",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": share_id,
            "targetRepo": "chonamdoo/agentflow-desk",
            "action": "repro_execute"
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "repro_execute approve failed: {repro_appr}"
    );

    let (st, pub_appr) = send_request(
        port,
        "POST",
        "/api/af/incidents/approve",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": share_id,
            "targetRepo": "chonamdoo/agentflow-desk",
            "action": "reopen",
            "issueNumber": 844
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "publish approve failed: {pub_appr}");
    assert_eq!(pub_appr["schema"], 1);
    assert_eq!(pub_appr["draft_id"], share_id);
    assert_eq!(pub_appr["target_repo"], "chonamdoo/agentflow-desk");
    assert_eq!(pub_appr["action"], "reopen");
    assert_eq!(pub_appr["existing_issue_number"], 844);
    assert_eq!(pub_appr["visibility"], "shareable");
    assert_eq!(pub_appr["used"], false);
    let approval_id = pub_appr["approval_id"]
        .as_str()
        .expect("approval_id")
        .to_string();

    let (st, pub_resp) = send_request(
        port,
        "POST",
        "/api/af/incidents/publish",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": share_id,
            "targetRepo": "chonamdoo/agentflow-desk",
            "action": "reopen",
            "issueNumber": 844,
            "approvalId": approval_id
        })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_IMPLEMENTED);
    assert_eq!(pub_resp["outcome"], "unsupported");
    assert_eq!(pub_resp["target_repo"], "chonamdoo/agentflow-desk");
    assert_eq!(pub_resp["draft_id"], share_id);
    assert_eq!(pub_resp["issue_number"], 844);
    assert!(pub_resp.get("state").is_none());
    assert_eq!(pub_resp["external_requests_sent"], 0);

    let (st, full_overview) =
        send_request(port, "GET", "/api/af/incidents", Some(TEST_TOKEN), None).await;
    assert_eq!(st, StatusCode::OK);
    let drafts = full_overview["drafts"].as_array().expect("drafts array");
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0]["draft_id"], share_id);
    assert_eq!(drafts[0]["contract_id"], "desk_projection_parity");
    assert_eq!(drafts[0]["reason_code"], "desk_surface_mismatch");
    assert_eq!(drafts[0]["owner_repo"], "desk");
    assert_eq!(drafts[0]["status"], "confirmed");
    assert_eq!(drafts[0]["visibility"], "shareable");
    assert_eq!(drafts[0]["unique_occurrence_count"], 1);
    assert_eq!(drafts[0]["linked_issue"], "chonamdoo/agentflow-desk#844");
    assert!(drafts[0]["fingerprint"].is_string());
    assert!(drafts[0]["body"].is_string());

    let priv_drafts = full_overview["privateDrafts"]
        .as_array()
        .expect("privateDrafts array");
    assert_eq!(priv_drafts.len(), 1);
    assert_eq!(priv_drafts[0]["draft_id"], "priv-ew889-1");
    assert_eq!(priv_drafts[0]["visibility"], "private");

    assert_eq!(full_overview["approvals"][&share_id]["action"], "reopen");
    assert_eq!(full_overview["approvals"][&share_id]["used"], false);
    assert_eq!(full_overview["tracking"][&share_id]["draftId"], share_id);
    let ledger_records = full_overview["dispatchLedger"]["records"]
        .as_array()
        .expect("dispatch records");
    assert!(ledger_records.is_empty());
    assert_eq!(full_overview["dispatchLedger"]["delivery_keys"], json!({}));

    let (st, single_draft) = send_request(
        port,
        "GET",
        &format!("/api/af/incidents/drafts/{share_id}"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(single_draft["draft_id"], share_id);
    assert_eq!(single_draft["owner_repo"], "desk");
    assert_eq!(single_draft["visibility"], "shareable");

    task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn negative_rejection_codes_cover_all_guardrails_with_zero_side_effects() {
    let (root, port, _state, task) = spawn_server("neg-codes", HostMode::Normal).await;

    let ro_err = execute_incident_action(
        &root.join("data"),
        "mobile:readonly",
        HostMode::Normal,
        "report",
        &json!({ "summary": "blocked" }),
    )
    .expect_err("readonly actor must be rejected");
    assert_eq!(ro_err.status, StatusCode::FORBIDDEN);
    assert_eq!(ro_err.code, "readonly_forbidden");

    let (st, bad_platform) = send_request(
        port,
        "POST",
        "/api/af/incidents/report",
        Some(TEST_TOKEN),
        Some(&json!({ "summary": "bad platform", "platform": "unknown_os" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_platform["error"]["code"], "invalid_platform");

    let (st, bad_provider) = send_request(
        port,
        "POST",
        "/api/af/incidents/report",
        Some(TEST_TOKEN),
        Some(&json!({ "summary": "bad provider", "provider": "nonexistent_vendor" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_provider["error"]["code"], "invalid_provider");

    let (st, bad_id) = send_request(
        port,
        "GET",
        "/api/af/incidents/drafts/-bad..id",
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_id["error"]["code"], "invalid_request");

    let (st, missing) = send_request(
        port,
        "GET",
        "/api/af/incidents/drafts/missing-draft-id",
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    assert_eq!(missing["error"]["code"], "draft_not_found");

    let (st, rep) = send_request(
        port,
        "POST",
        "/api/af/incidents/report",
        Some(TEST_TOKEN),
        Some(&json!({ "summary": "validation base draft" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let draft_id = rep["id"].as_str().expect("id").to_string();

    let (st, missing_rev_sha) = send_request(
        port,
        "POST",
        "/api/af/incidents/tracking",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "independentReview": { "reviewer": "neon", "verdict": "approved" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(missing_rev_sha["error"]["code"], "review_sha_required");

    let (st, inactive_exec) = send_request(
        port,
        "POST",
        "/api/af/incidents/tracking",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "inactive": true,
            "reproduction": { "reproExecuted": true }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(inactive_exec["error"]["code"], "repro_execution_inactive");

    let (st, reopen_no_num) = send_request(
        port,
        "POST",
        "/api/af/incidents/approve",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "targetRepo": "chonamdoo/agentflow-desk",
            "action": "reopen"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(
        reopen_no_num["error"]["code"],
        "issue_number_required_for_reopen"
    );

    let (st, _) = send_request(
        port,
        "POST",
        "/api/af/incidents/publish-config",
        Some(TEST_TOKEN),
        Some(&json!({
            "targetRepo": "chonamdoo/agentflow-desk",
            "writerId": "desk-local-writer",
            "enable": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, bad_appr_fmt) = send_request(
        port,
        "POST",
        "/api/af/incidents/publish",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_id,
            "targetRepo": "chonamdoo/agentflow-desk",
            "action": "create",
            "approvalId": "not-an-approval-id"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(bad_appr_fmt["error"]["code"], "invalid_approval_id");

    let (st, _) = send_request(
        port,
        "POST",
        "/api/af/incidents/report",
        Some(TEST_TOKEN),
        Some(&json!({
            "id": "priv-neg-1",
            "summary": "private secret report",
            "sensitive": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, priv_appr) = send_request(
        port,
        "POST",
        "/api/af/incidents/approve",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": "priv-neg-1",
            "targetRepo": "chonamdoo/agentflow-desk",
            "action": "create"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(
        priv_appr["error"]["code"],
        "private_draft_publish_forbidden"
    );

    task.abort();
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn r2_security_immutability_review_tracks_split_merge_corrupt_and_caps() {
    let (root, port, _state, task) = spawn_server("r2-reg", HostMode::Normal).await;

    let (st, nested_exec) = send_request(
        port,
        "POST",
        "/api/af/incidents/report",
        Some(TEST_TOKEN),
        Some(&json!({
            "summary": "nested reproExecuted bypass attempt",
            "reproduction": { "reproExecuted": true }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(
        nested_exec["error"]["code"],
        "repro_execution_requires_separate_approval"
    );
    assert_eq!(nested_exec["realWorkCreated"], false);

    let (st, nested_repro) = send_request(
        port,
        "POST",
        "/api/af/incidents/report",
        Some(TEST_TOKEN),
        Some(&json!({
            "summary": "nested status reproduced bypass attempt",
            "reproduction": { "status": "reproduced" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(
        nested_repro["error"]["code"],
        "repro_execution_requires_separate_approval"
    );

    let (st, rep_a) = send_request(
        port,
        "POST",
        "/api/af/incidents/report",
        Some(TEST_TOKEN),
        Some(&json!({
            "summary": "R2 primary draft A",
            "reproKey": "r2:primary",
            "failedSha": "39579b3c2"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let draft_a = rep_a["id"].as_str().expect("draft_a").to_string();

    let (st, bypass_status) = send_request(
        port,
        "POST",
        "/api/af/incidents/tracking",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_a,
            "reproduction": { "status": "reproduced" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN);
    assert_eq!(
        bypass_status["error"]["code"],
        "repro_execution_requires_approval"
    );

    let (st, no_reviewer) = send_request(
        port,
        "POST",
        "/api/af/incidents/tracking",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_a,
            "pullRequest": { "headSha": "aaaa111" },
            "independentReview": { "verdict": "approved", "reviewedSha": "aaaa111" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(no_reviewer["error"]["code"], "reviewer_required");

    let (st, approved_before_author) = send_request(
        port,
        "POST",
        "/api/af/incidents/tracking",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_a,
            "pullRequest": { "headSha": "aaaa111" },
            "independentReview": {
                "reviewer": "alice",
                "verdict": "approved",
                "reviewedSha": "aaaa111"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        approved_before_author["tracking"]["lifecycleSummary"]["finalShaReviewValid"],
        true
    );

    let (st, backfill_self) = send_request(
        port,
        "POST",
        "/api/af/incidents/tracking",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_a,
            "pullRequest": { "author": "alice" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(backfill_self["error"]["code"], "self_review_forbidden");

    let (st, head_move_with_pending) = send_request(
        port,
        "POST",
        "/api/af/incidents/tracking",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_a,
            "pullRequest": { "author": "bob", "headSha": "bbbb222" },
            "independentReview": { "reviewer": null, "verdict": "pending", "reviewedSha": null }
        })),
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "head move with pending failed: {head_move_with_pending}"
    );
    assert_eq!(
        head_move_with_pending["tracking"]["independentReview"]["stale"],
        true
    );
    assert_eq!(
        head_move_with_pending["tracking"]["independentReview"]["staleReviewHistory"]
            .as_array()
            .expect("stale history")
            .len(),
        1
    );
    assert_eq!(
        head_move_with_pending["tracking"]["lifecycleSummary"]["finalShaReviewValid"],
        false
    );

    let (st, _) = send_request(
        port,
        "POST",
        "/api/af/incidents/tracking",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_a,
            "pullRequest": { "merged": true, "mergeSha": "cccc333" },
            "issueClosure": {
                "closed": true,
                "closedBy": "chonamdoo",
                "closureEvidence": "verified on cccc333"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, unmerge) = send_request(
        port,
        "POST",
        "/api/af/incidents/tracking",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_a,
            "pullRequest": { "merged": false }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(unmerge["error"]["code"], "immutable_merge_history");

    let (st, rewrite_merge_sha) = send_request(
        port,
        "POST",
        "/api/af/incidents/tracking",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_a,
            "pullRequest": { "mergeSha": "dddd444" }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(
        rewrite_merge_sha["error"]["code"],
        "immutable_merge_history"
    );

    let (st, unclose) = send_request(
        port,
        "POST",
        "/api/af/incidents/tracking",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_a,
            "issueClosure": { "closed": false }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(unclose["error"]["code"], "immutable_closure_history");

    let std_token = pair_session(port, "mobile:standard", "StdR2Phone").await;
    for payload in [
        json!({ "draftId": draft_a, "issueClosure": { "closed": false } }),
        json!({ "draftId": draft_a, "pullRequest": { "headSha": "eeee555" } }),
        json!({ "draftId": draft_a, "independentReview": { "reviewer": "neon", "verdict": "approved", "reviewedSha": "bbbb222" } }),
        json!({ "draftId": draft_a, "rollout": { "deployed": true } }),
        json!({ "draftId": draft_a, "coreTrack": { "issueRef": "chonamdoo/agentflow-core#1" } }),
        json!({ "draftId": draft_a, "coreTrack": Value::Null }),
        json!({ "draftId": draft_a, "deskTrack": Value::Null }),
        json!({ "draftId": draft_a, "fixVerification": { "sameTestPassed": true } }),
        json!({ "draftId": draft_a, "postMergeReplay": { "mainSha": "eeee555", "reproduced": false } }),
    ] {
        let (st, resp) = send_request(
            port,
            "POST",
            "/api/af/incidents/tracking",
            Some(&std_token),
            Some(&payload),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "non-owner must be blocked: {resp}"
        );
        assert_eq!(resp["error"]["code"], "owner_approval_required");
    }

    let (st, bad_policy) = send_request(
        port,
        "POST",
        "/api/af/incidents/tracking",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_a,
            "coreTrack": {
                "issueRef": "chonamdoo/agentflow-core#10",
                "pullRequest": { "approvalPolicyRef": "evil/repo#1" }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_policy["error"]["code"], "invalid_request");

    let (st, ok_track) = send_request(
        port,
        "POST",
        "/api/af/incidents/tracking",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_a,
            "coreTrack": {
                "issueRef": "chonamdoo/agentflow-core#10",
                "pullRequest": {
                    "url": "https://github.com/chonamdoo/agentflow-core/pull/11",
                    "author": "worker-core"
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(
        ok_track["tracking"]["coreTrack"]["pullRequest"]["approvalPolicyRef"],
        crate::features::af_cli::incidents::DEFAULT_APPROVAL_POLICY_REF
    );

    let (st, merged_tracks) = send_request(
        port,
        "POST",
        "/api/af/incidents/tracking",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_a,
            "coreTrack": {
                "issueRef": "chonamdoo/agentflow-core#10",
                "pullRequest": {
                    "url": "https://github.com/chonamdoo/agentflow-core/pull/11",
                    "author": "worker-core",
                    "headSha": "cccc111",
                    "merged": true,
                    "mergeSha": "cccc999"
                }
            },
            "deskTrack": {
                "issueRef": "chonamdoo/agentflow-desk#20",
                "pullRequest": {
                    "url": "https://github.com/chonamdoo/agentflow-desk/pull/21",
                    "author": "worker-desk",
                    "headSha": "dddd111",
                    "merged": true,
                    "mergeSha": "dddd999"
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "merged tracks setup: {merged_tracks}");

    for null_track in [
        json!({ "draftId": draft_a, "coreTrack": Value::Null }),
        json!({ "draftId": draft_a, "deskTrack": Value::Null }),
    ] {
        let (st, blocked) = send_request(
            port,
            "POST",
            "/api/af/incidents/tracking",
            Some(TEST_TOKEN),
            Some(&null_track),
        )
        .await;
        assert_eq!(
            st,
            StatusCode::CONFLICT,
            "clearing merged track must fail: {blocked}"
        );
        assert_eq!(blocked["error"]["code"], "immutable_merge_history");
    }

    let long_id = format!("inc-{}", "a".repeat(120));
    let (st, _) = send_request(
        port,
        "POST",
        "/api/af/incidents/report",
        Some(TEST_TOKEN),
        Some(&json!({ "id": long_id, "summary": "long id split test" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, split_resp) = send_request(
        port,
        "POST",
        "/api/af/incidents/split",
        Some(TEST_TOKEN),
        Some(&json!({ "draftId": long_id, "occurrences": ["occ-1"] })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let split_id = split_resp["split"]["draft_id"]
        .as_str()
        .expect("split draft_id")
        .to_string();
    assert!(split_id.len() <= 128);
    assert!(crate::features::af_cli::incidents::is_valid_incident_id(
        &split_id
    ));

    let (st, fetched_split) = send_request(
        port,
        "GET",
        &format!("/api/af/incidents/drafts/{split_id}"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "split draft must be persisted: {fetched_split}"
    );

    let (st, bad_merge_missing) = send_request(
        port,
        "POST",
        "/api/af/incidents/merge",
        Some(TEST_TOKEN),
        Some(&json!({ "targetId": long_id, "sourceId": "nonexistent-source" })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_FOUND);
    assert_eq!(bad_merge_missing["error"]["code"], "draft_not_found");

    let (st, merged_resp) = send_request(
        port,
        "POST",
        "/api/af/incidents/merge",
        Some(TEST_TOKEN),
        Some(&json!({ "targetId": long_id, "sourceId": split_id })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "merge failed: {merged_resp}");
    assert!(
        merged_resp["aliases"]
            .as_array()
            .expect("aliases")
            .iter()
            .any(|a| a == &json!(split_id))
    );
    assert_eq!(merged_resp["unique_occurrence_count"], 2);
    let (st, merged_src_gone) = send_request(
        port,
        "GET",
        &format!("/api/af/incidents/drafts/{split_id}"),
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(
        st,
        StatusCode::NOT_FOUND,
        "merged source must be removed: {merged_src_gone}"
    );

    let (st, bad_cfg_id) = send_request(
        port,
        "POST",
        "/api/af/incidents/publish-config",
        Some(TEST_TOKEN),
        Some(
            &json!({ "id": "-bad..id", "targetRepo": "chonamdoo/agentflow-desk", "enable": true }),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_cfg_id["error"]["code"], "invalid_request");

    let (st, bad_diag_id) = send_request(
        port,
        "POST",
        "/api/af/incidents/forward-diagnostic",
        Some(TEST_TOKEN),
        Some(&json!({ "diagnosticDraftId": "-bad..id" })),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_REQUEST);
    assert_eq!(bad_diag_id["error"]["code"], "invalid_request");

    let (st, _) = send_request(
        port,
        "POST",
        "/api/af/incidents/publish-config",
        Some(TEST_TOKEN),
        Some(
            &json!({ "targetRepo": "chonamdoo/agentflow-desk", "writerId": "w1", "enable": true }),
        ),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, rep_b) = send_request(
        port,
        "POST",
        "/api/af/incidents/report",
        Some(TEST_TOKEN),
        Some(&json!({ "summary": "R2 second draft B" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let draft_b = rep_b["id"].as_str().expect("draft_b").to_string();

    let (st, appr_a) = send_request(
        port,
        "POST",
        "/api/af/incidents/approve",
        Some(TEST_TOKEN),
        Some(&json!({ "draftId": draft_a, "targetRepo": "chonamdoo/agentflow-desk", "action": "create" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let aid_a = appr_a["approvalId"].as_str().expect("aid_a").to_string();

    let (st, pub_a) = send_request(
        port,
        "POST",
        "/api/af/incidents/publish",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_a,
            "targetRepo": "chonamdoo/agentflow-desk",
            "action": "create",
            "approvalId": aid_a,
            "webhookDeliveryId": "wh-cross-draft-collision"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::NOT_IMPLEMENTED);
    assert_eq!(pub_a["external_requests_sent"], 0);
    seed_historical_delivery(&root, &aid_a, "wh-cross-draft-collision");

    let (st, appr_b) = send_request(
        port,
        "POST",
        "/api/af/incidents/approve",
        Some(TEST_TOKEN),
        Some(&json!({ "draftId": draft_b, "targetRepo": "chonamdoo/agentflow-desk", "action": "create" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let aid_b = appr_b["approvalId"].as_str().expect("aid_b").to_string();

    let (st, collision) = send_request(
        port,
        "POST",
        "/api/af/incidents/publish",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": draft_b,
            "targetRepo": "chonamdoo/agentflow-desk",
            "action": "create",
            "approvalId": aid_b,
            "webhookDeliveryId": "wh-cross-draft-collision"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(collision["error"]["code"], "delivery_key_conflict");
    assert_eq!(collision["external_requests_sent"], 0);

    let (hold_root, hold_port, _hold_state, hold_task) =
        spawn_server("boot-hold-repro", HostMode::BootHold).await;
    let (st, hold_rep) = send_request(
        hold_port,
        "POST",
        "/api/af/incidents/report",
        Some(TEST_TOKEN),
        Some(&json!({ "summary": "boot hold repro exec test" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let hold_id = hold_rep["id"].as_str().expect("hold_id").to_string();
    let (st, hold_exec) = send_request(
        hold_port,
        "POST",
        "/api/af/incidents/tracking",
        Some(TEST_TOKEN),
        Some(&json!({
            "draftId": hold_id,
            "reproduction": { "reproExecuted": true }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(hold_exec["error"]["code"], "host_boot_hold");

    let corrupt_path = hold_root.join("data").join("af-incidents.json");
    fs::write(&corrupt_path, "{not-valid-json").expect("write corrupt store");
    let (st, corrupt_get) = send_request(
        hold_port,
        "GET",
        "/api/af/incidents",
        Some(TEST_TOKEN),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(corrupt_get["error"]["code"], "incidents_store_corrupt");
    let (st, corrupt_post) = send_request(
        hold_port,
        "POST",
        "/api/af/incidents/report",
        Some(TEST_TOKEN),
        Some(&json!({ "summary": "must not wipe corrupt store" })),
    )
    .await;
    assert_eq!(st, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(corrupt_post["error"]["code"], "incidents_store_corrupt");
    assert_eq!(
        fs::read_to_string(&corrupt_path).expect("read corrupt file"),
        "{not-valid-json"
    );

    let mut cap_store = crate::features::af_cli::incidents::empty_incidents_store();
    for idx in 0..(crate::features::af_cli::incidents::MAX_APPROVALS + 10) {
        let rec = crate::features::af_cli::incidents::IncidentApprovalRecord {
            schema: 1,
            approval_id: format!("appr-{idx:016x}"),
            draft_id: "d1".to_string(),
            target_repo: "chonamdoo/agentflow-desk".to_string(),
            action: "create".to_string(),
            existing_issue_number: None,
            visibility: "shareable".to_string(),
            body_sha256: BUILD_SHA256.to_string(),
            approved_by: "desktop_owner:local".to_string(),
            approved_at: format!("2026-12-13T00:00:{:02}Z", idx % 60),
            used: idx % 2 == 0,
            draft_body_snapshot: None,
        };
        crate::features::af_cli::incidents::store_approval(&mut cap_store, &rec);
    }
    assert_eq!(
        cap_store["approvals"].as_object().expect("approvals").len(),
        crate::features::af_cli::incidents::MAX_APPROVALS
    );
    for idx in 0..(crate::features::af_cli::incidents::MAX_SIGNALS_LEDGER + 10) {
        crate::features::af_cli::incidents::store_signal_entry(
            &mut cap_store,
            &format!("sig:{idx}"),
            &crate::features::af_cli::incidents::SignalDedupEntry {
                draft_id: "d1".to_string(),
                recorded_at: format!("2026-12-13T00:{:02}:00Z", idx % 60),
                seen_count: 1,
            },
        );
    }
    assert_eq!(
        cap_store["signalsLedger"]
            .as_object()
            .expect("signals")
            .len(),
        crate::features::af_cli::incidents::MAX_SIGNALS_LEDGER
    );
    let mut cap_ledger = crate::features::af_cli::incidents::IncidentDispatchLedger::default();
    for idx in 0..(crate::features::af_cli::incidents::MAX_DELIVERY_KEYS + 10) {
        let k = format!("webhook:k-{idx:04}");
        cap_ledger
            .delivery_keys
            .insert(k.clone(), format!("req-{idx:04}"));
        crate::features::af_cli::incidents::prune_delivery_keys(&mut cap_ledger, &k);
    }
    assert_eq!(
        cap_ledger.delivery_keys.len(),
        crate::features::af_cli::incidents::MAX_DELIVERY_KEYS
    );

    hold_task.abort();
    task.abort();
    let _ = fs::remove_dir_all(&hold_root);
    let _ = fs::remove_dir_all(&root);
}
