#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::server::{RunningServer, spawn_server};
use bytes::Bytes;
use http::{Method, Request, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

const OWNER_TOKEN: &str = "c36-incidents-e2e-owner-token-0123456789abcdef0123456789abcdef";
const BUILD_SHA256: &str = "2222222222222222222222222222222222222222222222222222222222222222";
static SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let seq = SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-c36-e2e-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

struct IncidentServer {
    server: RunningServer,
    root: PathBuf,
}

impl IncidentServer {
    async fn start(label: &str) -> Self {
        let root = temp_dir(label);
        let data_dir = root.join("data");
        let lock_dir = root.join("lock");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        fs::create_dir_all(&lock_dir).expect("mkdir lock");
        let server = spawn_server(
            Config {
                port: 0,
                host: "127.0.0.1".to_string(),
                token: OWNER_TOKEN.to_string(),
                allowed_origins: Vec::new(),
                legacy_upstream: None,
                shadow_log: None,
                lock_home: lock_dir,
                data_dir: Some(data_dir),
                web_dir: None,
                migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
                version: "0.7.11-c36-e2e".to_string(),
                instance_id: format!("inst-c36-{label}"),
                attach_port: None,
                headless_host: true,
                enable_ssh_attach: false,
                host_mode: HostMode::Normal,
                resume_cmd: None,
            },
            None,
        )
        .await
        .expect("spawn server");
        Self { server, root }
    }

    async fn send(
        &self,
        method: Method,
        path: &str,
        bearer: Option<&str>,
        body: Option<&Value>,
    ) -> (StatusCode, Value) {
        let port = self.server.port();
        let stream = TcpStream::connect(("127.0.0.1", port))
            .await
            .expect("connect");
        let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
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
                serde_json::to_vec(v).expect("encode json")
            }
            None => Vec::new(),
        };
        let req = builder
            .body(Full::new(Bytes::from(payload)))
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

    async fn pair_session(&self, scope: &str, device_name: &str) -> String {
        let (st, issued) = self
            .send(
                Method::POST,
                "/api/network/mobile-pair",
                Some(OWNER_TOKEN),
                Some(&json!({ "scope": scope, "allowLoopback": true })),
            )
            .await;
        assert_eq!(st, StatusCode::OK, "pair issuance failed: {issued}");
        let code = issued["code"].as_str().expect("pair code").to_string();
        let (st, exchanged) = self
            .send(
                Method::POST,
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

    async fn stop(self) {
        self.server.shutdown().await;
        let _ = fs::remove_dir_all(&self.root);
    }
}

#[tokio::test]
async fn c36_repro_to_reopen_chain_and_null_track_guards_hold_over_real_http() {
    let srv = IncidentServer::start("chain-and-guards").await;

    let (st, reported) = srv
        .send(
            Method::POST,
            "/api/af/incidents/report",
            Some(OWNER_TOKEN),
            Some(&json!({
                "summary": format!("C36 chain report with secret {OWNER_TOKEN}"),
                "title": "Stale review carryover",
                "userInput": "PRIVATE_USER_PROMPT_MUST_NOT_PERSIST",
                "reproduction": {
                    "condition": "head moves after review approval",
                    "reproKey": "c36:e2e-repro-to-reopen",
                    "expectedEffect": "stale review blocks merge",
                    "baseFailedTest": "incidents_c36_e2e",
                    "planAuthoredOnly": true
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "report failed: {reported}");
    let draft_id = reported["id"].as_str().expect("draft id").to_string();
    assert_ne!(draft_id, "[REDACTED]");
    let report_text = serde_json::to_string(&reported).expect("serialize report");
    assert!(!report_text.contains(OWNER_TOKEN));
    assert!(!report_text.contains("PRIVATE_USER_PROMPT_MUST_NOT_PERSIST"));

    let (st, linked) = srv
        .send(
            Method::POST,
            "/api/af/incidents/link",
            Some(OWNER_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "issueRef": "chonamdoo/agentflow-desk#844"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "link failed: {linked}");

    let (st, repro_appr) = srv
        .send(
            Method::POST,
            "/api/af/incidents/approve",
            Some(OWNER_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "action": "repro_execute",
                "targetRepo": "chonamdoo/agentflow-desk"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "repro approve failed: {repro_appr}");
    let approval_id = repro_appr["approvalId"]
        .as_str()
        .expect("approvalId")
        .to_string();

    let (st, repro_done) = srv
        .send(
            Method::POST,
            "/api/af/incidents/tracking",
            Some(OWNER_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "approvalId": approval_id,
                "reproduction": {
                    "reproKey": "c36:e2e-repro-to-reopen",
                    "reproExecuted": true,
                    "planAuthoredOnly": false,
                    "status": "reproduced",
                    "failedSha": "aaaa111"
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "repro execution failed: {repro_done}");

    let (st, fixed) = srv
        .send(
            Method::POST,
            "/api/af/incidents/tracking",
            Some(OWNER_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "fixVerification": {
                    "fixSha": "bbbb222",
                    "reproKey": "c36:e2e-repro-to-reopen",
                    "sameTestPassed": true,
                    "normalControlPassed": true,
                    "normalControlNote": "clean baseline"
                },
                "pullRequest": {
                    "url": "https://github.com/chonamdoo/agentflow-desk/pull/1113",
                    "author": "worker-a3",
                    "headSha": "bbbb222",
                    "creationApprovedByHuman": true
                },
                "independentReview": {
                    "reviewer": "neon-reviewer",
                    "verdict": "approved",
                    "reviewedSha": "bbbb222"
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "fix+review failed: {fixed}");

    let (st, merged_and_closed) = srv
        .send(
            Method::POST,
            "/api/af/incidents/tracking",
            Some(OWNER_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "pullRequest": {
                    "merged": true,
                    "mergeSha": "cccc333"
                },
                "rollout": {
                    "deployed": true,
                    "buildVersion": "0.7.11",
                    "buildSha256": BUILD_SHA256,
                    "provenanceVerified": true,
                    "sampleId": "sample-e2e-1",
                    "observedBuildRef": BUILD_SHA256,
                    "contractPremiseObserved": true,
                    "normalResultConfirmed": true
                },
                "issueClosure": {
                    "closed": true,
                    "closedBy": "chonamdoo",
                    "closureEvidence": "verified on cccc333"
                }
            })),
        )
        .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "merge+rollout+close failed: {merged_and_closed}"
    );
    assert_eq!(
        merged_and_closed["tracking"]["lifecycleSummary"]["issueClosed"],
        true
    );

    let (st, reopened) = srv
        .send(
            Method::POST,
            "/api/af/incidents/tracking",
            Some(OWNER_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "postMergeReplay": {
                    "mainSha": "dddd444",
                    "reproKey": "c36:e2e-repro-to-reopen",
                    "minimalInput": { "headSha": "eeee555" },
                    "reproduced": true,
                    "platform": "web",
                    "provider": "codex",
                    "sideEffectCount": 0
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "post-merge replay failed: {reopened}");
    assert_eq!(reopened["tracking"]["reopenProposal"]["proposed"], true);
    assert_eq!(
        reopened["tracking"]["reopenProposal"]["decision"],
        "reopen_with_approval"
    );
    assert_eq!(
        reopened["tracking"]["reopenProposal"]["autoReopened"],
        false
    );
    assert_eq!(reopened["external_requests_sent"], 0);

    let (st, unmerged_track) = srv
        .send(
            Method::POST,
            "/api/af/incidents/tracking",
            Some(OWNER_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "coreTrack": {
                    "issueRef": "chonamdoo/agentflow-core#153",
                    "pullRequest": {
                        "url": "https://github.com/chonamdoo/agentflow-core/pull/154",
                        "author": "worker-core",
                        "headSha": "eee1111"
                    }
                },
                "deskTrack": {
                    "issueRef": "chonamdoo/agentflow-desk#844",
                    "pullRequest": {
                        "url": "https://github.com/chonamdoo/agentflow-desk/pull/1113",
                        "author": "worker-desk",
                        "headSha": "fff1111"
                    }
                }
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "track setup failed: {unmerged_track}");

    let std_token = srv.pair_session("mobile:standard", "E2EStdPhone").await;
    for null_payload in [
        json!({ "draftId": draft_id, "coreTrack": Value::Null }),
        json!({ "draftId": draft_id, "deskTrack": Value::Null }),
    ] {
        let (st, denied) = srv
            .send(
                Method::POST,
                "/api/af/incidents/tracking",
                Some(&std_token),
                Some(&null_payload),
            )
            .await;
        assert_eq!(
            st,
            StatusCode::FORBIDDEN,
            "non-owner null track mutation must be rejected: {denied}"
        );
        assert_eq!(denied["error"]["code"], "owner_approval_required");
    }

    let (st, cleared_unmerged) = srv
        .send(
            Method::POST,
            "/api/af/incidents/tracking",
            Some(OWNER_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "coreTrack": Value::Null
            })),
        )
        .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "owner clearing unmerged coreTrack must succeed: {cleared_unmerged}"
    );
    assert!(cleared_unmerged["tracking"]["coreTrack"].is_null());

    let (st, merged_tracks) = srv
        .send(
            Method::POST,
            "/api/af/incidents/tracking",
            Some(OWNER_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "coreTrack": {
                    "issueRef": "chonamdoo/agentflow-core#153",
                    "pullRequest": {
                        "url": "https://github.com/chonamdoo/agentflow-core/pull/154",
                        "author": "worker-core",
                        "headSha": "eee1111",
                        "merged": true,
                        "mergeSha": "eee9999"
                    }
                },
                "deskTrack": {
                    "issueRef": "chonamdoo/agentflow-desk#844",
                    "pullRequest": {
                        "url": "https://github.com/chonamdoo/agentflow-desk/pull/1113",
                        "author": "worker-desk",
                        "headSha": "fff1111",
                        "merged": true,
                        "mergeSha": "fff9999"
                    }
                }
            })),
        )
        .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "merged tracks setup failed: {merged_tracks}"
    );

    for null_payload in [
        json!({ "draftId": draft_id, "coreTrack": Value::Null }),
        json!({ "draftId": draft_id, "deskTrack": Value::Null }),
    ] {
        let (st, conflict) = srv
            .send(
                Method::POST,
                "/api/af/incidents/tracking",
                Some(OWNER_TOKEN),
                Some(&null_payload),
            )
            .await;
        assert_eq!(
            st,
            StatusCode::CONFLICT,
            "clearing merged track must conflict: {conflict}"
        );
        assert_eq!(conflict["error"]["code"], "immutable_merge_history");
    }

    let (st, overview) = srv
        .send(Method::GET, "/api/af/incidents", Some(OWNER_TOKEN), None)
        .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "GET /api/af/incidents failed: {overview}"
    );
    assert_eq!(overview["publishSupported"], false);
    assert!(overview["drafts"].is_array());
    assert!(overview["incidents"].is_array());
    assert!(
        !serde_json::to_string(&overview)
            .expect("encode overview")
            .contains(OWNER_TOKEN)
    );

    let (st, draft_detail) = srv
        .send(
            Method::GET,
            &format!("/api/af/incidents/drafts/{draft_id}"),
            Some(OWNER_TOKEN),
            None,
        )
        .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "GET /api/af/incidents/drafts/:id failed: {draft_detail}"
    );
    assert_eq!(draft_detail["draft_id"], draft_id);
    assert_eq!(
        draft_detail["tracking"]["coreTrack"]["pullRequest"]["merged"],
        true
    );
    assert_eq!(
        draft_detail["tracking"]["deskTrack"]["pullRequest"]["merged"],
        true
    );
    assert!(
        !serde_json::to_string(&draft_detail)
            .expect("encode detail")
            .contains(OWNER_TOKEN)
    );

    srv.stop().await;
}

#[tokio::test]
async fn af_incident_publish_unavailable_and_501_contract_hold_over_real_http() {
    let srv = IncidentServer::start("publish-unavailable").await;

    let (st, snapshot) = srv
        .send(Method::GET, "/api/snapshot", Some(OWNER_TOKEN), None)
        .await;
    assert_eq!(st, StatusCode::OK, "GET /api/snapshot failed");
    assert_eq!(snapshot["capabilities"]["schema"], 1);
    assert_eq!(
        snapshot["capabilities"]["items"]["af.incident_publish"],
        json!({ "state": "unavailable", "reason": "disabled" })
    );

    let (st, reported) = srv
        .send(
            Method::POST,
            "/api/af/incidents/report",
            Some(OWNER_TOKEN),
            Some(&json!({
                "title": "Publish unavailable capability contract",
                "summary": "Verify af.incident_publish stays unavailable and publish returns 501",
                "reproKey": "c36:publish-unsupported-e2e",
                "failedSha": "39579b3c2"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "report failed: {reported}");
    let draft_id = reported["id"].as_str().expect("draft id").to_string();

    let (st, cfg) = srv
        .send(
            Method::POST,
            "/api/af/incidents/publish-config",
            Some(OWNER_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "targetRepo": "chonamdoo/agentflow-desk",
                "writerId": "desk-local-writer",
                "enable": true
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "publish-config failed: {cfg}");

    let (st, approved) = srv
        .send(
            Method::POST,
            "/api/af/incidents/approve",
            Some(OWNER_TOKEN),
            Some(&json!({
                "draftId": draft_id,
                "targetRepo": "chonamdoo/agentflow-desk",
                "action": "create"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "approve failed: {approved}");
    let approval_id = approved["approvalId"]
        .as_str()
        .expect("approvalId")
        .to_string();
    assert_eq!(approved["approval_id"], approval_id);
    assert_eq!(approved["action"], "create");
    assert_eq!(approved["used"], false);

    let (st, overview_before) = srv
        .send(Method::GET, "/api/af/incidents", Some(OWNER_TOKEN), None)
        .await;
    assert_eq!(
        st,
        StatusCode::OK,
        "GET /api/af/incidents failed: {overview_before}"
    );
    assert_eq!(overview_before["publishSupported"], false);
    assert!(
        overview_before["drafts"]
            .as_array()
            .expect("drafts")
            .iter()
            .any(|draft| draft["id"] == draft_id)
    );
    assert_eq!(
        overview_before["approvals"][&draft_id]["approval_id"],
        approval_id
    );
    assert_eq!(overview_before["approvals"][&draft_id]["action"], "create");
    assert_eq!(overview_before["approvals"][&draft_id]["used"], false);
    assert!(
        overview_before["dispatchLedger"]["records"]
            .as_array()
            .expect("dispatch records")
            .is_empty()
    );
    assert_eq!(
        overview_before["dispatchLedger"]["delivery_keys"],
        json!({})
    );
    assert_eq!(
        overview_before["dispatchLedger"]["total_external_requests_sent"],
        0
    );

    let publish_payload = json!({
        "draftId": draft_id,
        "targetRepo": "chonamdoo/agentflow-desk",
        "action": "create",
        "approvalId": approval_id,
        "webhookDeliveryId": "wh-c36-publish-unsupported-once",
        "offline": false
    });

    for attempt in 1..=2 {
        let (st, published) = srv
            .send(
                Method::POST,
                "/api/af/incidents/publish",
                Some(OWNER_TOKEN),
                Some(&publish_payload),
            )
            .await;
        assert_eq!(
            st,
            StatusCode::NOT_IMPLEMENTED,
            "publish attempt {attempt} must return 501: {published}"
        );
        assert_eq!(published["error"]["code"], "publish_unsupported");
        assert_eq!(published["outcome"], "unsupported");
        assert_eq!(published["realWorkCreated"], false);
        assert_eq!(published["sideEffectCount"], 0);
        assert_eq!(published["external_requests_sent"], 0);
        assert!(published.get("duplicate").is_none());

        let (st, overview_after) = srv
            .send(Method::GET, "/api/af/incidents", Some(OWNER_TOKEN), None)
            .await;
        assert_eq!(
            st,
            StatusCode::OK,
            "GET /api/af/incidents after publish attempt {attempt} failed: {overview_after}"
        );
        assert_eq!(overview_after["publishSupported"], false);
        assert_eq!(overview_after["drafts"], overview_before["drafts"]);
        assert_eq!(
            overview_after["approvals"][&draft_id],
            overview_before["approvals"][&draft_id]
        );
        assert_eq!(
            overview_after["dispatchLedger"],
            overview_before["dispatchLedger"]
        );
    }

    srv.stop().await;
}

async fn report_draft(srv: &IncidentServer, title: &str) -> String {
    let (st, reported) = srv
        .send(
            Method::POST,
            "/api/af/incidents/report",
            Some(OWNER_TOKEN),
            Some(&json!({ "title": title, "summary": title })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "report failed: {reported}");
    reported["id"].as_str().expect("draft id").to_string()
}

async fn act(srv: &IncidentServer, action: &str, body: &Value) -> (StatusCode, Value) {
    srv.send(
        Method::POST,
        &format!("/api/af/incidents/{action}"),
        Some(OWNER_TOKEN),
        Some(body),
    )
    .await
}

async fn draft_of(srv: &IncidentServer, id: &str) -> (StatusCode, Value) {
    srv.send(
        Method::GET,
        &format!("/api/af/incidents/drafts/{id}"),
        Some(OWNER_TOKEN),
        None,
    )
    .await
}

fn stored_files(srv: &IncidentServer) -> Vec<Option<String>> {
    ["af-incidents.json", "af-incidents-tracking.json"]
        .iter()
        .map(|name| fs::read_to_string(srv.root.join("data").join(name)).ok())
        .collect()
}

#[tokio::test]
async fn incident_actions_without_their_values_store_nothing_over_real_http() {
    let srv = IncidentServer::start("required-values").await;
    let first = report_draft(&srv, "First incident").await;
    let second = report_draft(&srv, "Second incident").await;
    let before = stored_files(&srv);

    let refused = [
        ("link", json!({ "draftId": first, "target": "o/r#12" })),
        (
            "link",
            json!({ "draftId": first, "issueRef": "  ", "prUrl": "" }),
        ),
        ("merge", json!({ "draftId": first, "target": second })),
        ("reassign", json!({ "draftId": first })),
        ("reassign", json!({ "draftId": first, "target": "core" })),
        ("reassign", json!({ "draftId": first, "ownerRepo": "kim" })),
        ("reassign", json!({ "draftId": first, "owner_repo": "kim" })),
        ("tracking", json!({ "draftId": first, "summary": "only" })),
        ("tracking", json!({ "draftId": first, "assigned": "kim" })),
        ("tracking", json!({ "draftId": first, "assignedBy": "kim" })),
        (
            "tracking",
            json!({ "draftId": first, "issueReference": {} }),
        ),
        (
            "tracking",
            json!({ "draftId": first, "reproduction": { "platform": " " } }),
        ),
        ("merge", json!({ "draftId": first, "sourceId": first })),
        ("merge", json!({ "draftId": first, "mergedWith": first })),
    ];
    for (action, body) in refused {
        let (st, answer) = act(&srv, action, &body).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "{action} {body}: {answer}");
        assert_eq!(
            answer["error"]["code"], "invalid_request",
            "{action}: {answer}"
        );
        assert_eq!(stored_files(&srv), before, "{action} {body} stored");
    }

    let absent = [
        ("merge", json!({ "draftId": "nope-1", "sourceId": second })),
        ("merge", json!({ "draftId": first, "sourceId": "nope-1" })),
        ("approve", json!({ "draftId": "nope-1" })),
        ("publish", json!({ "draftId": "nope-1" })),
    ];
    for (action, body) in absent {
        let (st, answer) = act(&srv, action, &body).await;
        assert_eq!(st, StatusCode::NOT_FOUND, "{action} {body}: {answer}");
        assert_eq!(
            answer["error"]["code"], "draft_not_found",
            "{action}: {answer}"
        );
        assert_eq!(stored_files(&srv), before, "{action} {body} stored");
    }

    let standard = srv.pair_session("mobile:standard", "StandardPhone").await;
    let (st, forbidden) = srv
        .send(
            Method::POST,
            "/api/af/incidents/tracking",
            Some(&standard),
            Some(&json!({ "draftId": first, "pullRequest": null })),
        )
        .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{forbidden}");
    assert_eq!(forbidden["error"]["code"], "owner_approval_required");
    assert_eq!(stored_files(&srv), before);

    srv.stop().await;
}

#[tokio::test]
async fn incident_actions_with_current_and_legacy_names_persist_over_real_http() {
    let srv = IncidentServer::start("stored-values").await;
    let first = report_draft(&srv, "First incident").await;
    let pr_url = "https://github.com/o/r/pull/7";

    let linked = [
        (json!({ "issueRef": "o/r#12" }), "/linked_issue", "o/r#12"),
        (
            json!({ "linkedIssue": "o/r#13" }),
            "/linked_issue",
            "o/r#13",
        ),
        (
            json!({ "linked_issue": "o/r#14" }),
            "/linked_issue",
            "o/r#14",
        ),
        (
            json!({ "prUrl": pr_url }),
            "/tracking/pullRequest/url",
            pr_url,
        ),
        (
            json!({ "pullRequestUrl": "https://github.com/o/r/pull/8" }),
            "/tracking/pullRequest/url",
            "https://github.com/o/r/pull/8",
        ),
    ];
    for (mut body, pointer, expected) in linked {
        body["draftId"] = json!(first);
        let (st, answer) = act(&srv, "link", &body).await;
        assert_eq!(st, StatusCode::OK, "link {body}: {answer}");
        let (_, read) = draft_of(&srv, &first).await;
        assert_eq!(
            read.pointer(pointer),
            Some(&json!(expected)),
            "{body}: {read}"
        );
    }

    for (name, owner) in [
        ("ownerRepo", "core"),
        ("owner_repo", "both"),
        ("ownerRepo", "desk"),
    ] {
        let mut body = json!({ "draftId": first });
        body[name] = json!(owner);
        let (st, answer) = act(&srv, "reassign", &body).await;
        assert_eq!(st, StatusCode::OK, "reassign {body}: {answer}");
        let (_, read) = draft_of(&srv, &first).await;
        assert_eq!(read["owner_repo"], owner, "{name}: {read}");
    }

    for name in ["sourceId", "source_id", "mergedWith"] {
        let source = report_draft(&srv, name).await;
        let mut body = json!({ "targetId": first });
        body[name] = json!(source);
        let (st, answer) = act(&srv, "merge", &body).await;
        assert_eq!(st, StatusCode::OK, "{name}: {answer}");
        let (st, gone) = draft_of(&srv, &source).await;
        assert_eq!(st, StatusCode::NOT_FOUND, "{name}: {gone}");
        let (_, read) = draft_of(&srv, &first).await;
        assert!(
            read["aliases"]
                .as_array()
                .expect("aliases")
                .contains(&json!(source)),
            "{read}"
        );
    }

    srv.stop().await;
}

#[tokio::test]
async fn incident_tracking_accepts_null_and_false_as_clearing_over_real_http() {
    let srv = IncidentServer::start("clearing-values").await;
    let id = report_draft(&srv, "Clearing incident").await;

    let accepted = [
        json!({ "assigned": true }),
        json!({ "assigned": false }),
        json!({ "coreTrack": null }),
        json!({ "deskTrack": null }),
        json!({ "independentReview": { "reviewer": null } }),
        json!({ "reproduction": { "condition": "" } }),
        json!({ "fixVerification": { "sameTestPassed": false } }),
        json!({ "independentReview": { "reviewedSha": null } }),
        json!({ "coreTrack": { "issueRef": null } }),
        json!({ "issueClosure": { "closed": false } }),
        json!({ "rollout": { "deployed": false } }),
        json!({ "reproKey": "c36:flat-repro-key" }),
    ];
    for mut body in accepted {
        body["draftId"] = json!(id);
        let (st, answer) = act(&srv, "tracking", &body).await;
        assert_eq!(st, StatusCode::OK, "tracking {body}: {answer}");
    }
    let (_, read) = draft_of(&srv, &id).await;
    assert_eq!(read["tracking"]["assigned"], false, "{read}");

    srv.stop().await;
}

#[tokio::test]
async fn incident_tracking_with_nothing_it_can_store_is_refused_over_real_http() {
    let srv = IncidentServer::start("unstored-values").await;
    let id = report_draft(&srv, "Unstored incident").await;
    let before = stored_files(&srv);

    let unstored = [
        json!({ "pullRequest": { "prUrl": "https://github.com/o/r/pull/1" } }),
        json!({ "pullRequest": { "approvalPolicyRef": "chonamdoo/agentflow-core#153" } }),
        json!({ "issueReference": { "target": "o/r#12" } }),
        json!({ "reproKey": 123 }),
        json!({ "fixVerification": { "sameTestPassed": "true" } }),
        json!({ "rollout": { "deployed": "yes" } }),
        json!({ "reproduction": { "reproExecuted": false } }),
        json!({ "independentReview": { "reviewer": 7 } }),
        json!({ "coreTrack": {} }),
        json!({ "coreTrack": { "target": "o/r#1" } }),
        json!({ "deskTrack": { "pullRequest": { "prUrl": "o/r#1" } } }),
    ];
    for mut body in unstored {
        body["draftId"] = json!(id);
        let (st, answer) = act(&srv, "tracking", &body).await;
        assert_eq!(st, StatusCode::BAD_REQUEST, "tracking {body}: {answer}");
        assert_eq!(answer["error"]["code"], "invalid_request", "{answer}");
        assert_eq!(stored_files(&srv), before, "tracking {body} stored");
    }

    srv.stop().await;
}

#[tokio::test]
async fn incident_publish_refuses_an_approval_made_before_the_draft_changed() {
    let srv = IncidentServer::start("stale-approval").await;
    let id = report_draft(&srv, "Stale approval").await;
    let repo = "chonamdoo/agentflow-desk";
    let (st, config) = act(
        &srv,
        "publish-config",
        &json!({ "draftId": id, "targetRepo": repo, "writerId": "desk-local-writer", "enable": true }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{config}");
    let (st, approved) = act(
        &srv,
        "approve",
        &json!({ "draftId": id, "targetRepo": repo, "action": "create" }),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{approved}");
    let (st, linked) = act(&srv, "link", &json!({ "draftId": id, "issueRef": "o/r#9" })).await;
    assert_eq!(st, StatusCode::OK, "{linked}");

    let (st, refused) = act(
        &srv,
        "publish",
        &json!({ "draftId": id, "targetRepo": repo, "approvalId": approved["approvalId"] }),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{refused}");
    assert_eq!(
        refused["error"]["code"], "approval_stale_body_changed",
        "{refused}"
    );

    srv.stop().await;
}
