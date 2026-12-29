use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::Arc;

use af_desk_db::DeskDb;
use af_protocol::{
    PAIRED_BOT_TOOL_POLICY_NO_TOOLS, PAIRED_BOT_WRITE_MODE_READ_ONLY, PairedBotAvailability,
    PairedBotMessage, PairedBotToolPolicy, PairedBotTurnRequest, PairedBotTurnResponse,
    PairedBotUsageReport, PairedBotUsageTrust, PairedBotWriteMode,
};
use bytes::Bytes;
use http::header::CACHE_CONTROL;
use http::{Method, StatusCode};
use http_body_util::{BodyExt, Full};
use hyper::Response;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::auth::IngressMode;
use crate::batch2_state::Batch2State;
use crate::event_hub::Batch4State;
use crate::external_paired_bot::{
    ExternalPairedBotRuntime, PairedBotBridgeInput, PairedBotChatScope, PairedBotConfig,
    PairedBotError, PairedBotFaultReason, PairedBotTransport, PairedBotTurnBridge,
    PairedBotTurnOutcome, dispatch_group_room_paired_bot_turns, dispatch_paired_bot_turn,
};
use crate::model_discovery::ModelDiscoveryCache;
use crate::routes_batch3::{Batch3Context, Batch3State, try_handle_batch3};
use crate::routes_wave0::HostRuntimeState;

const LOCAL_OWNER: &str = "desktop_owner:local-human";

struct TestDir(PathBuf);

impl TestDir {
    fn new(label: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "af-ext-bot-{label}-{}-{}",
            std::process::id(),
            uuid::Uuid::new_v4()
        ));
        std::fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }
}

impl Drop for TestDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct TestHarness {
    _root: TestDir,
    db_path: PathBuf,
    data_dir: PathBuf,
    db: Arc<DeskDb>,
    b2: Arc<Batch2State>,
    b3: Arc<Batch3State>,
    realtime: Arc<Batch4State>,
    host_state: HostRuntimeState,
    model_discovery: ModelDiscoveryCache,
}

impl TestHarness {
    fn new(label: &str, enabled: bool) -> Self {
        let root = TestDir::new(label);
        let db_path = root.0.join("desk.sqlite");
        let data_dir = root.0.join("data");
        std::fs::create_dir_all(&data_dir).expect("create data dir");
        let db = Arc::new(
            DeskDb::open(&db_path, Some(&af_desk_db::test_support::migrations_dir()))
                .expect("open db"),
        );
        let b3 = Arc::new(Batch3State::default());
        if enabled {
            b3.external_paired_bots
                .set_config(PairedBotConfig {
                    enabled: true,
                    ..PairedBotConfig::default()
                })
                .expect("enable paired bots");
        }
        Self {
            _root: root,
            db_path,
            data_dir,
            db,
            b2: Arc::new(Batch2State::default()),
            b3,
            realtime: Arc::new(Batch4State::default()),
            host_state: HostRuntimeState::new(crate::config::HostMode::Normal),
            model_discovery: ModelDiscoveryCache::new_with_env(None, None, None),
        }
    }

    fn restart(&mut self, enabled: bool) {
        let fresh_db = Arc::new(
            DeskDb::open(
                &self.db_path,
                Some(&af_desk_db::test_support::migrations_dir()),
            )
            .expect("reopen db"),
        );
        let fresh_b3 = Arc::new(Batch3State::default());
        if enabled {
            fresh_b3
                .external_paired_bots
                .set_config(PairedBotConfig {
                    enabled: true,
                    ..PairedBotConfig::default()
                })
                .expect("enable paired bots after restart");
        }
        self.db = fresh_db;
        self.b3 = fresh_b3;
    }

    async fn call(
        &self,
        method: Method,
        path: &str,
        ingress_mode: IngressMode,
        actor: &str,
        body: &Value,
    ) -> (StatusCode, Value, Option<String>) {
        let bytes = if body.is_null() {
            Vec::new()
        } else {
            serde_json::to_vec(body).expect("encode body")
        };
        let ctx = Batch3Context {
            model_discovery: &self.model_discovery,
            db: &self.db,
            b2: &self.b2,
            state: &self.b3,
            realtime: &self.realtime,
            data_dir: &self.data_dir,
            host_state: &self.host_state,
            ingress_mode: &ingress_mode,
            actor,
            install_token: "test-install-token-0123456789abcdef",
            version: "0.0.0-test",
            port: 0,
            csp_host: None,
            skip_csp: true,
            bearer_token: None,
            raw_query: None,
            body: &bytes,
        };
        let resp: Response<Full<Bytes>> = try_handle_batch3(&method, path, &ctx)
            .await
            .expect("route must match");
        let status = resp.status();
        let cache_control = resp
            .headers()
            .get(CACHE_CONTROL)
            .and_then(|v| v.to_str().ok())
            .map(ToOwned::to_owned);
        let raw = resp.into_body().collect().await.expect("body").to_bytes();
        let json: Value = serde_json::from_slice(&raw).expect("json body");
        (status, json, cache_control)
    }
}

fn b64url_no_pad(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity((input.len() * 4).div_ceil(3));
    let mut i = 0usize;
    while i < input.len() {
        let b0 = input[i];
        let b1 = if i + 1 < input.len() { input[i + 1] } else { 0 };
        let b2 = if i + 2 < input.len() { input[i + 2] } else { 0 };
        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if i + 1 < input.len() {
            out.push(TABLE[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
        }
        if i + 2 < input.len() {
            out.push(TABLE[(b2 & 0x3f) as usize] as char);
        }
        i += 3;
    }
    out
}

fn pkce_challenge_s256(verifier: &str) -> String {
    let digest = Sha256::digest(verifier.as_bytes());
    b64url_no_pad(&digest)
}

struct MapTransport {
    outcomes: BTreeMap<String, Result<PairedBotTurnResponse, PairedBotError>>,
    calls: BTreeMap<String, usize>,
}

impl MapTransport {
    fn new() -> Self {
        Self {
            outcomes: BTreeMap::new(),
            calls: BTreeMap::new(),
        }
    }

    fn set_ok(&mut self, bot_id: &str, resp: PairedBotTurnResponse) {
        self.outcomes.insert(bot_id.to_owned(), Ok(resp));
    }

    fn set_err(&mut self, bot_id: &str, err: PairedBotError) {
        self.outcomes.insert(bot_id.to_owned(), Err(err));
    }
}

impl PairedBotTransport for MapTransport {
    fn send_turn(
        &mut self,
        request: &PairedBotTurnRequest,
    ) -> Result<PairedBotTurnResponse, PairedBotError> {
        *self.calls.entry(request.bot_id.clone()).or_insert(0) += 1;
        self.outcomes
            .remove(&request.bot_id)
            .unwrap_or(Err(PairedBotError::BotUnavailable(
                PairedBotAvailability::AuthExpired,
            )))
    }
}

fn sample_turn_response(
    turn_id: &str,
    bot_id: &str,
    room_id: &str,
    pairing_epoch: u64,
    text: &str,
) -> PairedBotTurnResponse {
    PairedBotTurnResponse {
        turn_id: turn_id.to_owned(),
        bot_id: bot_id.to_owned(),
        room_id: room_id.to_owned(),
        pairing_epoch,
        write_mode: PAIRED_BOT_WRITE_MODE_READ_ONLY.to_owned(),
        tool_policy: PAIRED_BOT_TOOL_POLICY_NO_TOOLS.to_owned(),
        text: text.to_owned(),
        model: Some("external-chat-v1".to_owned()),
        usage: Some(PairedBotUsageReport {
            trust: PairedBotUsageTrust::Unverified,
            input_tokens: Some(12),
            output_tokens: Some(8),
            total_tokens: Some(20),
            reported_model: Some("external-chat-v1".to_owned()),
        }),
        requested_host_access: None,
        handoff_bot_id: None,
    }
}

#[tokio::test]
async fn external_paired_bot_default_off_and_owner_gate() {
    let harness = TestHarness::new("default-off", false);

    for (method, path, body) in [
        (Method::GET, "/api/external-bots", Value::Null),
        (
            Method::POST,
            "/api/external-bots/pairing-codes",
            json!({ "allowedRoomIds": ["room-1"] }),
        ),
        (
            Method::POST,
            "/api/external-bots/pair",
            json!({
                "grantType": "urn:nara:bot-pairing",
                "code": "pb_code_dummy",
                "botId": "muse-ai",
                "displayName": "Muse External",
                "role": "reviewer"
            }),
        ),
        (
            Method::POST,
            "/api/external-bots/token/refresh",
            json!({
                "botId": "muse-ai",
                "refreshToken": "pb_rt_dummy"
            }),
        ),
        (Method::POST, "/api/external-bots/muse-ai/revoke", json!({})),
    ] {
        let (st, resp, cc) = harness
            .call(method.clone(), path, IngressMode::Local, LOCAL_OWNER, &body)
            .await;
        assert_eq!(st, StatusCode::FORBIDDEN, "{method} {path}: {resp}");
        assert_eq!(resp["error"]["code"], "feature_disabled", "{path}: {resp}");
        assert_eq!(cc.as_deref(), Some("no-store"));

        let (remote_st, remote_resp, _) = harness
            .call(
                method,
                path,
                IngressMode::TailscaleServe {
                    host: "phone.example.ts.net".to_owned(),
                },
                "remote_device:phone-1",
                &body,
            )
            .await;
        assert_eq!(remote_st, StatusCode::FORBIDDEN);
        assert_eq!(remote_resp["error"]["code"], "local_confirmation_required");
    }

    assert!(
        harness
            .db
            .list_external_paired_bots()
            .expect("list bots")
            .is_empty()
    );
}

#[tokio::test]
async fn external_paired_bot_http_lifecycle_pkce_replay_revoke_and_restart() {
    let mut harness = TestHarness::new("lifecycle", true);

    let (st, code_resp, cc) = harness
        .call(
            Method::POST,
            "/api/external-bots/pairing-codes",
            IngressMode::Local,
            LOCAL_OWNER,
            &json!({ "allowedRoomIds": ["room-1"] }),
        )
        .await;
    assert_eq!(st, StatusCode::CREATED, "{code_resp}");
    assert_eq!(cc.as_deref(), Some("no-store"));
    let pairing_code = code_resp["code"].as_str().expect("code").to_owned();
    assert!(pairing_code.starts_with("pb_code_"));

    let (loop_st, loop_resp, _) = harness
        .call(
            Method::POST,
            "/api/external-bots/pair",
            IngressMode::Local,
            LOCAL_OWNER,
            &json!({
                "grantType": "urn:nara:bot-pairing",
                "code": pairing_code,
                "botId": "muse-ai",
                "displayName": "Muse External",
                "role": "reviewer",
                "endpointUrl": "https://127.0.0.1:8443/hook"
            }),
        )
        .await;
    assert_eq!(loop_st, StatusCode::FORBIDDEN, "{loop_resp}");
    assert_eq!(loop_resp["error"]["code"], "secret_leak_detected");

    let (unk_st, unk_resp, _) = harness
        .call(
            Method::POST,
            "/api/external-bots/pair",
            IngressMode::Local,
            LOCAL_OWNER,
            &json!({
                "grantType": "urn:nara:bot-pairing",
                "code": pairing_code,
                "botId": "muse-ai",
                "displayName": "Muse External",
                "role": "reviewer",
                "installToken": "must-reject"
            }),
        )
        .await;
    assert_eq!(unk_st, StatusCode::BAD_REQUEST, "{unk_resp}");

    let (pair_st, pair_resp, cc) = harness
        .call(
            Method::POST,
            "/api/external-bots/pair",
            IngressMode::Local,
            LOCAL_OWNER,
            &json!({
                "grantType": "urn:nara:bot-pairing",
                "code": pairing_code,
                "botId": "muse-ai",
                "displayName": "Muse External",
                "role": "reviewer",
                "avatar": "muse",
                "color": "#3B82F6",
                "providerId": "external_paired",
                "endpointUrl": "https://external.example.invalid/muse"
            }),
        )
        .await;
    assert_eq!(pair_st, StatusCode::OK, "{pair_resp}");
    assert_eq!(cc.as_deref(), Some("no-store"));
    assert_eq!(pair_resp["pairingEpoch"], 1);
    assert_eq!(pair_resp["writeMode"], "read_only");
    assert_eq!(pair_resp["toolPolicy"], "no_tools");
    assert_eq!(pair_resp["hostAccess"], "no_host_access");
    let rt1 = pair_resp["refreshToken"].as_str().expect("rt1").to_owned();

    let (replay_code_st, replay_code_resp, _) = harness
        .call(
            Method::POST,
            "/api/external-bots/pair",
            IngressMode::Local,
            LOCAL_OWNER,
            &json!({
                "grantType": "urn:nara:bot-pairing",
                "code": pairing_code,
                "botId": "other-bot",
                "displayName": "Other",
                "role": "reviewer"
            }),
        )
        .await;
    assert_eq!(replay_code_st, StatusCode::GONE, "{replay_code_resp}");
    assert_eq!(replay_code_resp["error"]["code"], "pairing_code_consumed");

    let (list_st, list_resp, cc) = harness
        .call(
            Method::GET,
            "/api/external-bots",
            IngressMode::Local,
            LOCAL_OWNER,
            &Value::Null,
        )
        .await;
    assert_eq!(list_st, StatusCode::OK, "{list_resp}");
    assert_eq!(cc.as_deref(), Some("no-store"));
    let list_text = list_resp.to_string();
    assert!(!list_text.contains(&pairing_code));
    assert!(!list_text.contains(&rt1));
    assert!(!list_text.contains("tokenHash"));
    assert!(!list_text.contains("codeHash"));
    let bot_item = &list_resp["bots"][0];
    assert_eq!(bot_item["botId"], "muse-ai");
    assert_eq!(bot_item["status"], "active");
    assert_eq!(bot_item["statusCode"], "ready");
    assert_eq!(bot_item["securityLocks"]["readOnly"], true);
    assert_eq!(bot_item["securityLocks"]["noTools"], true);
    assert_eq!(bot_item["securityLocks"]["noHostAccess"], true);

    harness.restart(true);

    let (ref_st, ref_resp, _) = harness
        .call(
            Method::POST,
            "/api/external-bots/token/refresh",
            IngressMode::Local,
            LOCAL_OWNER,
            &json!({
                "botId": "muse-ai",
                "refreshToken": rt1
            }),
        )
        .await;
    assert_eq!(ref_st, StatusCode::OK, "{ref_resp}");
    let rt2 = ref_resp["refreshToken"].as_str().expect("rt2").to_owned();
    assert_ne!(rt1, rt2);

    let (replay_rt_st, replay_rt_resp, _) = harness
        .call(
            Method::POST,
            "/api/external-bots/token/refresh",
            IngressMode::Local,
            LOCAL_OWNER,
            &json!({
                "botId": "muse-ai",
                "refreshToken": rt1
            }),
        )
        .await;
    assert_eq!(replay_rt_st, StatusCode::UNAUTHORIZED, "{replay_rt_resp}");
    assert_eq!(replay_rt_resp["error"]["code"], "refresh_token_replayed");

    harness.restart(true);

    let (rt2_st, rt2_resp, _) = harness
        .call(
            Method::POST,
            "/api/external-bots/token/refresh",
            IngressMode::Local,
            LOCAL_OWNER,
            &json!({
                "botId": "muse-ai",
                "refreshToken": rt2
            }),
        )
        .await;
    assert_eq!(rt2_st, StatusCode::UNAUTHORIZED, "{rt2_resp}");

    let (rev_st, rev_resp, _) = harness
        .call(
            Method::POST,
            "/api/external-bots/muse-ai/revoke",
            IngressMode::Local,
            LOCAL_OWNER,
            &json!({}),
        )
        .await;
    assert_eq!(rev_st, StatusCode::OK, "{rev_resp}");
    assert_eq!(rev_resp["bot"]["status"], "revoked");
    assert_eq!(rev_resp["bot"]["removed"], true);
    assert_eq!(rev_resp["bot"]["pairingEpoch"], 2);
    assert!(rev_resp["bot"]["revokedAtMs"].as_u64().is_some());

    tokio::time::sleep(std::time::Duration::from_millis(2)).await;

    let verifier = "v".repeat(64);
    let challenge = pkce_challenge_s256(&verifier);
    let (pkce_code_st, pkce_code_resp, _) = harness
        .call(
            Method::POST,
            "/api/external-bots/pairing-codes",
            IngressMode::Local,
            LOCAL_OWNER,
            &json!({
                "botId": "muse-ai",
                "allowedRoomIds": ["room-1"],
                "codeChallengeS256": challenge
            }),
        )
        .await;
    assert_eq!(pkce_code_st, StatusCode::CREATED, "{pkce_code_resp}");
    let auth_code = pkce_code_resp["code"]
        .as_str()
        .expect("auth code")
        .to_owned();

    let (bad_pkce_st, bad_pkce_resp, _) = harness
        .call(
            Method::POST,
            "/api/external-bots/pair",
            IngressMode::Local,
            LOCAL_OWNER,
            &json!({
                "grantType": "authorization_code",
                "code": auth_code,
                "botId": "muse-ai",
                "displayName": "Muse External",
                "role": "reviewer",
                "codeVerifier": "w".repeat(64)
            }),
        )
        .await;
    assert_eq!(bad_pkce_st, StatusCode::BAD_REQUEST, "{bad_pkce_resp}");
    assert_eq!(bad_pkce_resp["error"]["code"], "pkce_invalid");

    harness.restart(true);

    let (ok_pkce_st, ok_pkce_resp, _) = harness
        .call(
            Method::POST,
            "/api/external-bots/pair",
            IngressMode::Local,
            LOCAL_OWNER,
            &json!({
                "grantType": "authorization_code",
                "code": auth_code,
                "botId": "muse-ai",
                "displayName": "Muse External",
                "role": "reviewer",
                "codeVerifier": verifier
            }),
        )
        .await;
    assert_eq!(ok_pkce_st, StatusCode::OK, "{ok_pkce_resp}");
    assert_eq!(ok_pkce_resp["pairingEpoch"], 3);
}

#[test]
fn external_paired_bot_turn_bridge_direct_and_group_room_faults() {
    let root = TestDir::new("bridge");
    let db = DeskDb::open(
        &root.0.join("desk.sqlite"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db");
    let runtime = ExternalPairedBotRuntime::new(PairedBotConfig {
        enabled: true,
        ..PairedBotConfig::default()
    })
    .expect("runtime");

    let c1 = runtime
        .issue_code(&db, vec!["room-1".to_owned()], None, None, None, 1_000)
        .expect("code 1");
    let c2 = runtime
        .issue_code(&db, vec!["room-1".to_owned()], None, None, None, 1_001)
        .expect("code 2");
    let c3 = runtime
        .issue_code(&db, vec!["room-1".to_owned()], None, None, None, 1_002)
        .expect("code 3");

    let p_a = runtime
        .pair_bot(
            &db,
            &af_protocol::PairedBotPairingRequest {
                grant_type: af_protocol::PairedBotGrantType::Pairing,
                code: Some(c1.code.expose().to_owned()),
                refresh_token: None,
                bot_id: "bot-alpha".to_owned(),
                display_name: Some("Alpha".to_owned()),
                role: Some("reviewer".to_owned()),
                avatar: None,
                color: None,
                code_verifier: None,
                code_challenge_s256: None,
            },
            None,
            None,
            1_010,
        )
        .expect("pair alpha");
    let p_b = runtime
        .pair_bot(
            &db,
            &af_protocol::PairedBotPairingRequest {
                grant_type: af_protocol::PairedBotGrantType::Pairing,
                code: Some(c2.code.expose().to_owned()),
                refresh_token: None,
                bot_id: "bot-beta".to_owned(),
                display_name: Some("Beta".to_owned()),
                role: Some("reviewer".to_owned()),
                avatar: None,
                color: None,
                code_verifier: None,
                code_challenge_s256: None,
            },
            None,
            None,
            1_011,
        )
        .expect("pair beta");
    let p_c = runtime
        .pair_bot(
            &db,
            &af_protocol::PairedBotPairingRequest {
                grant_type: af_protocol::PairedBotGrantType::Pairing,
                code: Some(c3.code.expose().to_owned()),
                refresh_token: None,
                bot_id: "bot-gamma".to_owned(),
                display_name: Some("Gamma".to_owned()),
                role: Some("reviewer".to_owned()),
                avatar: None,
                color: None,
                code_verifier: None,
                code_challenge_s256: None,
            },
            None,
            None,
            1_012,
        )
        .expect("pair gamma");

    let mut transport = MapTransport::new();
    transport.set_ok(
        "bot-alpha",
        sample_turn_response("turn-a", "bot-alpha", "room-1", 1, "alpha answer"),
    );
    transport.set_err(
        "bot-beta",
        PairedBotError::BotUnavailable(PairedBotAvailability::QuotaCooldown {
            resets_at_ms: Some(11_000),
        }),
    );
    transport.set_ok(
        "bot-gamma",
        sample_turn_response("turn-c", "bot-gamma", "room-1", 1, "gamma answer"),
    );

    let msg = vec![PairedBotMessage {
        message_id: "msg-1".to_owned(),
        sender_id: "owner".to_owned(),
        text: "hello room".to_owned(),
        sent_at_ms: 1_050,
    }];
    let group_inputs = vec![
        PairedBotBridgeInput {
            bot_id: "bot-alpha".to_owned(),
            turn_id: "turn-a".to_owned(),
            room_id: "room-1".to_owned(),
            scope: PairedBotChatScope::GroupRoom,
            access_token: p_a.access_token.expose().to_owned(),
            allowed_messages: msg.clone(),
            expected_pairing_epoch: Some(1),
        },
        PairedBotBridgeInput {
            bot_id: "bot-beta".to_owned(),
            turn_id: "turn-b".to_owned(),
            room_id: "room-1".to_owned(),
            scope: PairedBotChatScope::GroupRoom,
            access_token: p_b.access_token.expose().to_owned(),
            allowed_messages: msg.clone(),
            expected_pairing_epoch: Some(1),
        },
        PairedBotBridgeInput {
            bot_id: "bot-gamma".to_owned(),
            turn_id: "turn-c".to_owned(),
            room_id: "room-1".to_owned(),
            scope: PairedBotChatScope::GroupRoom,
            access_token: p_c.access_token.expose().to_owned(),
            allowed_messages: msg.clone(),
            expected_pairing_epoch: Some(1),
        },
    ];

    let outcomes = dispatch_group_room_paired_bot_turns(
        &runtime,
        Some(&db),
        &mut transport,
        &group_inputs,
        || 1_100,
    );
    assert_eq!(outcomes.len(), 3);
    assert!(matches!(
        &outcomes[0],
        PairedBotTurnOutcome::Executed {
            executed: true,
            write_mode: PairedBotWriteMode::ReadOnly,
            tool_policy: PairedBotToolPolicy::NoTools,
            no_host_access: true,
            usage: Some(PairedBotUsageReport {
                trust: PairedBotUsageTrust::Unverified,
                ..
            }),
            ..
        }
    ));
    assert!(matches!(
        &outcomes[1],
        PairedBotTurnOutcome::Skipped {
            executed: false,
            scope: PairedBotChatScope::GroupRoom,
            reason: PairedBotFaultReason::RateLimited,
            outcome_code: "skipped_quota",
            retry_after_ms: Some(9_900),
            auto_fallback: false,
            stop_conversation: false,
            ..
        }
    ));
    assert!(matches!(
        &outcomes[2],
        PairedBotTurnOutcome::Executed { executed: true, .. }
    ));

    let beta_row = db
        .get_external_paired_bot("bot-beta")
        .expect("get beta")
        .expect("beta exists");
    assert_eq!(beta_row.availability, "quota_cooldown");
    assert_eq!(beta_row.retry_after_ms, Some(11_000));

    let direct_fault = dispatch_paired_bot_turn(
        &runtime,
        Some(&db),
        &mut transport,
        &PairedBotBridgeInput {
            bot_id: "bot-beta".to_owned(),
            turn_id: "turn-direct-b".to_owned(),
            room_id: "room-1".to_owned(),
            scope: PairedBotChatScope::Direct,
            access_token: p_b.access_token.expose().to_owned(),
            allowed_messages: msg.clone(),
            expected_pairing_epoch: Some(1),
        },
        || 1_200,
    );
    assert!(matches!(
        direct_fault,
        PairedBotTurnOutcome::Skipped {
            executed: false,
            scope: PairedBotChatScope::Direct,
            reason: PairedBotFaultReason::RateLimited,
            retry_after_ms: Some(9_800),
            auto_fallback: false,
            stop_conversation: true,
            ..
        }
    ));
    assert_eq!(transport.calls.get("bot-beta").copied(), Some(1));

    let bridge = PairedBotTurnBridge::new(&runtime, Some(&db));
    let leak_input = PairedBotBridgeInput {
        bot_id: "bot-alpha".to_owned(),
        turn_id: "turn-leak".to_owned(),
        room_id: "room-1".to_owned(),
        scope: PairedBotChatScope::Direct,
        access_token: p_a.access_token.expose().to_owned(),
        allowed_messages: vec![PairedBotMessage {
            message_id: "msg-leak".to_owned(),
            sender_id: "owner".to_owned(),
            text: "connect to http://127.0.0.1:4327/secret".to_owned(),
            sent_at_ms: 1_250,
        }],
        expected_pairing_epoch: Some(1),
    };
    let leak_outcome = bridge.dispatch(&mut transport, &leak_input, || 1_250);
    assert!(matches!(
        leak_outcome,
        PairedBotTurnOutcome::Skipped {
            executed: false,
            reason: PairedBotFaultReason::SecretLeakDetected,
            stop_conversation: true,
            auto_fallback: false,
            ..
        }
    ));

    let mut verified_resp =
        sample_turn_response("turn-ver", "bot-alpha", "room-1", 1, "spoofed usage");
    verified_resp.usage = Some(PairedBotUsageReport {
        trust: PairedBotUsageTrust::Verified,
        input_tokens: Some(1),
        output_tokens: Some(1),
        total_tokens: Some(2),
        reported_model: Some("external-chat-v1".to_owned()),
    });
    transport.set_ok("bot-alpha", verified_resp);
    let verified_outcome = bridge.dispatch(
        &mut transport,
        &PairedBotBridgeInput {
            bot_id: "bot-alpha".to_owned(),
            turn_id: "turn-ver".to_owned(),
            room_id: "room-1".to_owned(),
            scope: PairedBotChatScope::Direct,
            access_token: p_a.access_token.expose().to_owned(),
            allowed_messages: msg.clone(),
            expected_pairing_epoch: Some(1),
        },
        || 1_300,
    );
    assert!(matches!(
        verified_outcome,
        PairedBotTurnOutcome::Skipped {
            executed: false,
            reason: PairedBotFaultReason::PolicyViolation,
            ..
        }
    ));

    let mut esc_resp = sample_turn_response("turn-esc", "bot-alpha", "room-1", 1, "esc");
    esc_resp.requested_host_access = Some("loopback".to_owned());
    transport.set_ok("bot-alpha", esc_resp);
    let esc_outcome = bridge.dispatch(
        &mut transport,
        &PairedBotBridgeInput {
            bot_id: "bot-alpha".to_owned(),
            turn_id: "turn-esc".to_owned(),
            room_id: "room-1".to_owned(),
            scope: PairedBotChatScope::GroupRoom,
            access_token: p_a.access_token.expose().to_owned(),
            allowed_messages: msg.clone(),
            expected_pairing_epoch: Some(1),
        },
        || 1_350,
    );
    assert!(matches!(
        esc_outcome,
        PairedBotTurnOutcome::Skipped {
            executed: false,
            reason: PairedBotFaultReason::PolicyViolation,
            stop_conversation: false,
            auto_fallback: false,
            ..
        }
    ));

    let room_deny = bridge.dispatch(
        &mut transport,
        &PairedBotBridgeInput {
            bot_id: "bot-alpha".to_owned(),
            turn_id: "turn-room".to_owned(),
            room_id: "room-forbidden".to_owned(),
            scope: PairedBotChatScope::GroupRoom,
            access_token: p_a.access_token.expose().to_owned(),
            allowed_messages: msg.clone(),
            expected_pairing_epoch: Some(1),
        },
        || 1_400,
    );
    assert!(matches!(
        room_deny,
        PairedBotTurnOutcome::Skipped {
            executed: false,
            reason: PairedBotFaultReason::RoomNotAllowed,
            ..
        }
    ));

    runtime
        .update_availability(
            &db,
            "bot-gamma",
            PairedBotAvailability::SubscriptionSuspended {
                reason: "billing_inactive".to_owned(),
            },
            1_450,
        )
        .expect("suspend gamma");
    let sub_outcome = bridge.dispatch(
        &mut transport,
        &PairedBotBridgeInput {
            bot_id: "bot-gamma".to_owned(),
            turn_id: "turn-sub".to_owned(),
            room_id: "room-1".to_owned(),
            scope: PairedBotChatScope::GroupRoom,
            access_token: p_c.access_token.expose().to_owned(),
            allowed_messages: msg.clone(),
            expected_pairing_epoch: Some(1),
        },
        || 1_460,
    );
    assert!(matches!(
        sub_outcome,
        PairedBotTurnOutcome::Skipped {
            executed: false,
            reason: PairedBotFaultReason::SubscriptionSuspended,
            outcome_code: "skipped_subscription",
            stop_conversation: false,
            auto_fallback: false,
            ..
        }
    ));

    runtime
        .revoke_bot(&db, "bot-alpha", 1_500)
        .expect("revoke alpha");
    let rev_outcome = bridge.dispatch(
        &mut transport,
        &PairedBotBridgeInput {
            bot_id: "bot-alpha".to_owned(),
            turn_id: "turn-rev".to_owned(),
            room_id: "room-1".to_owned(),
            scope: PairedBotChatScope::Direct,
            access_token: p_a.access_token.expose().to_owned(),
            allowed_messages: msg,
            expected_pairing_epoch: Some(1),
        },
        || 1_510,
    );
    assert!(matches!(
        rev_outcome,
        PairedBotTurnOutcome::Skipped {
            executed: false,
            reason: PairedBotFaultReason::Revoked,
            outcome_code: "skipped_revoked",
            stop_conversation: true,
            auto_fallback: false,
            ..
        }
    ));
}

#[test]
fn external_paired_bot_concurrent_revoke_during_inflight_turn_does_not_block_and_rejects_stale() {
    let root = TestDir::new("concurrent-revoke");
    let db = Arc::new(
        DeskDb::open(
            &root.0.join("desk.sqlite"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("open db"),
    );
    let runtime = Arc::new(
        ExternalPairedBotRuntime::new(PairedBotConfig {
            enabled: true,
            ..PairedBotConfig::default()
        })
        .expect("runtime"),
    );
    let code = runtime
        .issue_code(&db, vec!["room-1".to_owned()], None, None, None, 1_000)
        .expect("issue code");
    let pair = runtime
        .pair_bot(
            &db,
            &af_protocol::PairedBotPairingRequest {
                grant_type: af_protocol::PairedBotGrantType::Pairing,
                code: Some(code.code.expose().to_owned()),
                refresh_token: None,
                bot_id: "muse-ai".to_owned(),
                display_name: Some("Muse External".to_owned()),
                role: Some("reviewer".to_owned()),
                avatar: None,
                color: None,
                code_verifier: None,
                code_challenge_s256: None,
            },
            None,
            None,
            1_100,
        )
        .expect("pair");

    struct BlockingTransport {
        entered_tx: std::sync::mpsc::Sender<()>,
        release_rx: std::sync::mpsc::Receiver<()>,
    }
    impl PairedBotTransport for BlockingTransport {
        fn send_turn(
            &mut self,
            request: &PairedBotTurnRequest,
        ) -> Result<PairedBotTurnResponse, PairedBotError> {
            self.entered_tx.send(()).expect("signal entered");
            self.release_rx
                .recv_timeout(std::time::Duration::from_secs(5))
                .expect("wait for revoke release");
            Ok(sample_turn_response(
                &request.turn_id,
                &request.bot_id,
                &request.room_id,
                request.pairing_epoch,
                "stale ok",
            ))
        }
    }

    let (entered_tx, entered_rx) = std::sync::mpsc::channel();
    let (release_tx, release_rx) = std::sync::mpsc::channel();
    let runtime_bg = Arc::clone(&runtime);
    let db_bg = Arc::clone(&db);
    let token = pair.access_token.expose().to_owned();
    let handle = std::thread::spawn(move || {
        let mut transport = BlockingTransport {
            entered_tx,
            release_rx,
        };
        let input = PairedBotBridgeInput {
            bot_id: "muse-ai".to_owned(),
            turn_id: "turn-inflight".to_owned(),
            room_id: "room-1".to_owned(),
            scope: PairedBotChatScope::Direct,
            access_token: token,
            allowed_messages: Vec::new(),
            expected_pairing_epoch: Some(1),
        };
        runtime_bg.dispatch_turn(Some(&db_bg), &mut transport, &input, || 1_200)
    });

    entered_rx
        .recv_timeout(std::time::Duration::from_secs(5))
        .expect("turn entered send_turn");
    let revoked = runtime
        .revoke_bot(&db, "muse-ai", 2_000)
        .expect("concurrent revoke must not block on in-flight turn");
    assert_eq!(revoked["status"], "revoked");
    assert_eq!(revoked["pairingEpoch"], 2);
    assert_eq!(revoked["revokedAtMs"], 2_000);
    release_tx.send(()).expect("release transport");

    let outcome = handle.join().expect("join turn thread");
    assert!(
        matches!(
            outcome,
            PairedBotTurnOutcome::Skipped {
                executed: false,
                reason: PairedBotFaultReason::StalePairingEpoch | PairedBotFaultReason::Revoked,
                ..
            }
        ),
        "unexpected outcome: {outcome:?}"
    );
}

#[test]
fn external_paired_bot_prunes_past_8192_mints_and_rehydrates_cleanly() {
    let root = TestDir::new("prune-8192");
    let db = DeskDb::open(
        &root.0.join("desk.sqlite"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db");
    let cfg = PairedBotConfig {
        enabled: true,
        access_token_ttl_ms: 100,
        refresh_token_ttl_ms: 2_000_000,
        ..PairedBotConfig::default()
    };
    let runtime = ExternalPairedBotRuntime::new(cfg.clone()).expect("runtime");
    let code = runtime
        .issue_code(&db, vec!["room-1".to_owned()], None, None, Some(500), 1_000)
        .expect("issue code");
    let mut pair = runtime
        .pair_bot(
            &db,
            &af_protocol::PairedBotPairingRequest {
                grant_type: af_protocol::PairedBotGrantType::Pairing,
                code: Some(code.code.expose().to_owned()),
                refresh_token: None,
                bot_id: "muse-ai".to_owned(),
                display_name: Some("Muse".to_owned()),
                role: Some("reviewer".to_owned()),
                avatar: None,
                color: None,
                code_verifier: None,
                code_challenge_s256: None,
            },
            None,
            None,
            1_000,
        )
        .expect("pair");
    let mut now = 1_000u64;
    for _ in 0..8_250 {
        now += 150;
        let next = runtime
            .refresh_token(&db, "muse-ai", pair.refresh_token.expose(), now)
            .expect("refresh");
        pair = next;
    }

    let (code_rows, token_rows): (i64, i64) = db
        .with_read_conn(|conn| {
            let codes: i64 =
                conn.query_row("SELECT COUNT(*) FROM external_paired_bot_codes", [], |r| {
                    r.get(0)
                })?;
            let tokens: i64 =
                conn.query_row("SELECT COUNT(*) FROM external_paired_bot_tokens", [], |r| {
                    r.get(0)
                })?;
            Ok((codes, tokens))
        })
        .expect("count db rows");
    assert_eq!(code_rows, 0);
    assert!(token_rows <= 34, "unexpected token row count: {token_rows}");

    let (code_ids_len, bot_meta_len, bot_created_len, token_created_len) =
        runtime.debug_aux_map_sizes();
    assert_eq!(code_ids_len, 0);
    assert_eq!(bot_meta_len, 1);
    assert_eq!(bot_created_len, 1);
    assert!(
        token_created_len <= 34,
        "unexpected token_created_at_ms len: {token_created_len}"
    );

    let fresh_runtime = ExternalPairedBotRuntime::new(cfg).expect("fresh runtime");
    let next = fresh_runtime
        .refresh_token(&db, "muse-ai", pair.refresh_token.expose(), now + 10)
        .expect("refresh works via production ensure_hydrated_locked after >8192 mints");
    assert_eq!(next.bot_id, "muse-ai");
    let (fresh_codes, fresh_meta, fresh_created, fresh_tokens) =
        fresh_runtime.debug_aux_map_sizes();
    assert_eq!(fresh_codes, 0);
    assert_eq!(fresh_meta, 1);
    assert_eq!(fresh_created, 1);
    assert!(
        fresh_tokens <= 34,
        "unexpected fresh token_created_at_ms len: {fresh_tokens}"
    );
}

#[test]
fn external_paired_bot_stale_runtime_fails_closed_without_clobbering_newer_tokens() {
    let root = TestDir::new("stale-runtime");
    let db = DeskDb::open(
        &root.0.join("desk.sqlite"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db");
    let cfg = PairedBotConfig {
        enabled: true,
        ..PairedBotConfig::default()
    };
    let runtime_a = ExternalPairedBotRuntime::new(cfg.clone()).expect("runtime a");
    let runtime_b = ExternalPairedBotRuntime::new(cfg).expect("runtime b");

    let code = runtime_a
        .issue_code(&db, vec!["room-1".to_owned()], None, None, None, 1_000)
        .expect("code");
    let pair1 = runtime_a
        .pair_bot(
            &db,
            &af_protocol::PairedBotPairingRequest {
                grant_type: af_protocol::PairedBotGrantType::Pairing,
                code: Some(code.code.expose().to_owned()),
                refresh_token: None,
                bot_id: "muse-ai".to_owned(),
                display_name: Some("Muse".to_owned()),
                role: Some("reviewer".to_owned()),
                avatar: None,
                color: None,
                code_verifier: None,
                code_challenge_s256: None,
            },
            None,
            None,
            1_100,
        )
        .expect("pair");

    let pair2 = runtime_b
        .refresh_token(&db, "muse-ai", pair1.refresh_token.expose(), 1_200)
        .expect("runtime b refreshes token");

    let stale_err = runtime_a
        .update_availability(&db, "muse-ai", PairedBotAvailability::AuthExpired, 1_300)
        .expect_err("stale runtime a must fail closed");
    assert_eq!(stale_err, PairedBotError::InternalState);

    let bot_row = db
        .get_external_paired_bot("muse-ai")
        .expect("get bot")
        .expect("exists");
    assert_eq!(bot_row.status, "active");
    assert_eq!(bot_row.availability, "ready");

    let mut transport = MapTransport::new();
    transport.set_ok(
        "muse-ai",
        sample_turn_response("turn-fresh", "muse-ai", "room-1", 1, "ok with t2"),
    );
    let outcome = runtime_a.dispatch_turn(
        Some(&db),
        &mut transport,
        &PairedBotBridgeInput {
            bot_id: "muse-ai".to_owned(),
            turn_id: "turn-fresh".to_owned(),
            room_id: "room-1".to_owned(),
            scope: PairedBotChatScope::Direct,
            access_token: pair2.access_token.expose().to_owned(),
            allowed_messages: Vec::new(),
            expected_pairing_epoch: Some(1),
        },
        || 1_400,
    );
    assert!(matches!(
        outcome,
        PairedBotTurnOutcome::Executed {
            executed: true,
            ref text,
            ..
        } if text == "ok with t2"
    ));

    let pair3 = runtime_b
        .refresh_token(&db, "muse-ai", pair2.refresh_token.expose(), 1_500)
        .expect("b refreshes to t3");
    let stale_refresh = runtime_a
        .refresh_token(&db, "muse-ai", pair1.refresh_token.expose(), 1_600)
        .expect_err("stale runtime a refresh persist must fail closed");
    assert_eq!(stale_refresh, PairedBotError::InternalState);

    let after_stale_refresh = db
        .get_external_paired_bot("muse-ai")
        .expect("get bot after stale refresh")
        .expect("exists");
    assert_eq!(after_stale_refresh.status, "active");
    assert_eq!(after_stale_refresh.availability, "ready");
    transport.set_ok(
        "muse-ai",
        sample_turn_response("turn-t3-ok", "muse-ai", "room-1", 1, "ok with t3"),
    );
    let t3_still_valid = runtime_b.dispatch_turn(
        Some(&db),
        &mut transport,
        &PairedBotBridgeInput {
            bot_id: "muse-ai".to_owned(),
            turn_id: "turn-t3-ok".to_owned(),
            room_id: "room-1".to_owned(),
            scope: PairedBotChatScope::Direct,
            access_token: pair3.access_token.expose().to_owned(),
            allowed_messages: Vec::new(),
            expected_pairing_epoch: Some(1),
        },
        || 1_650,
    );
    assert!(matches!(
        t3_still_valid,
        PairedBotTurnOutcome::Executed { executed: true, .. }
    ));

    let _ = runtime_a.list_bots_at(&db, 1_660).expect("rehydrate a");
    let revoked = runtime_b
        .revoke_bot(&db, "muse-ai", 1_700)
        .expect("b revokes");
    assert_eq!(revoked["status"], "revoked");
    let stale_err2 = runtime_a
        .update_availability(&db, "muse-ai", PairedBotAvailability::Ready, 1_800)
        .expect_err("stale runtime a cannot resurrect revoked bot");
    assert_eq!(stale_err2, PairedBotError::InternalState);

    let final_row = db
        .get_external_paired_bot("muse-ai")
        .expect("get final bot")
        .expect("exists");
    assert_eq!(final_row.status, "revoked");
    assert_eq!(final_row.pairing_epoch, 2);

    let outcome_after_revoke = runtime_a.dispatch_turn(
        Some(&db),
        &mut transport,
        &PairedBotBridgeInput {
            bot_id: "muse-ai".to_owned(),
            turn_id: "turn-after-revoke".to_owned(),
            room_id: "room-1".to_owned(),
            scope: PairedBotChatScope::Direct,
            access_token: pair3.access_token.expose().to_owned(),
            allowed_messages: Vec::new(),
            expected_pairing_epoch: Some(2),
        },
        || 1_900,
    );
    assert!(matches!(
        outcome_after_revoke,
        PairedBotTurnOutcome::Skipped {
            reason: PairedBotFaultReason::Revoked,
            ..
        }
    ));
}

#[test]
fn external_paired_bot_rotated_token_ignores_stale_bot_unavailable_mutation() {
    for err_to_return in [
        PairedBotError::BotUnavailable(PairedBotAvailability::Revoked),
        PairedBotError::BotUnavailable(PairedBotAvailability::SubscriptionSuspended {
            reason: "billing_suspended".to_owned(),
        }),
    ] {
        let root = TestDir::new("stale-unavailable-token");
        let db = Arc::new(
            DeskDb::open(
                &root.0.join("desk.sqlite"),
                Some(&af_desk_db::test_support::migrations_dir()),
            )
            .expect("open db"),
        );
        let runtime = Arc::new(
            ExternalPairedBotRuntime::new(PairedBotConfig {
                enabled: true,
                ..PairedBotConfig::default()
            })
            .expect("runtime"),
        );
        let code = runtime
            .issue_code(&db, vec!["room-1".to_owned()], None, None, None, 1_000)
            .expect("code");
        let pair1 = runtime
            .pair_bot(
                &db,
                &af_protocol::PairedBotPairingRequest {
                    grant_type: af_protocol::PairedBotGrantType::Pairing,
                    code: Some(code.code.expose().to_owned()),
                    refresh_token: None,
                    bot_id: "muse-ai".to_owned(),
                    display_name: Some("Muse".to_owned()),
                    role: Some("reviewer".to_owned()),
                    avatar: None,
                    color: None,
                    code_verifier: None,
                    code_challenge_s256: None,
                },
                None,
                None,
                1_100,
            )
            .expect("pair");

        struct RotatingErrTransport {
            entered_tx: std::sync::mpsc::Sender<()>,
            release_rx: std::sync::mpsc::Receiver<()>,
            err: PairedBotError,
        }
        impl PairedBotTransport for RotatingErrTransport {
            fn send_turn(
                &mut self,
                _request: &PairedBotTurnRequest,
            ) -> Result<PairedBotTurnResponse, PairedBotError> {
                self.entered_tx.send(()).expect("signal entered");
                self.release_rx
                    .recv_timeout(std::time::Duration::from_secs(5))
                    .expect("wait for rotate release");
                Err(self.err.clone())
            }
        }

        let (entered_tx, entered_rx) = std::sync::mpsc::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let runtime_bg = Arc::clone(&runtime);
        let db_bg = Arc::clone(&db);
        let t1 = pair1.access_token.expose().to_owned();
        let handle = std::thread::spawn(move || {
            let mut transport = RotatingErrTransport {
                entered_tx,
                release_rx,
                err: err_to_return,
            };
            let input = PairedBotBridgeInput {
                bot_id: "muse-ai".to_owned(),
                turn_id: "turn-stale-t1".to_owned(),
                room_id: "room-1".to_owned(),
                scope: PairedBotChatScope::Direct,
                access_token: t1,
                allowed_messages: Vec::new(),
                expected_pairing_epoch: Some(1),
            };
            runtime_bg.dispatch_turn(Some(&db_bg), &mut transport, &input, || 1_200)
        });

        entered_rx
            .recv_timeout(std::time::Duration::from_secs(5))
            .expect("turn entered send_turn");
        let pair2 = runtime
            .refresh_token(&db, "muse-ai", pair1.refresh_token.expose(), 1_300)
            .expect("rotate to t2 while t1 in flight");
        release_tx.send(()).expect("release transport");

        let outcome = handle.join().expect("join turn thread");
        assert!(
            matches!(
                outcome,
                PairedBotTurnOutcome::Skipped {
                    executed: false,
                    reason: PairedBotFaultReason::TokenInvalid,
                    ..
                }
            ),
            "unexpected outcome: {outcome:?}"
        );

        let row = db
            .get_external_paired_bot("muse-ai")
            .expect("get bot")
            .expect("exists");
        assert_eq!(row.status, "active");
        assert_eq!(row.availability, "ready");
        assert_eq!(row.pairing_epoch, 1);

        let mut transport = MapTransport::new();
        transport.set_ok(
            "muse-ai",
            sample_turn_response("turn-t2", "muse-ai", "room-1", 1, "t2 still valid"),
        );
        let t2_outcome = runtime.dispatch_turn(
            Some(&db),
            &mut transport,
            &PairedBotBridgeInput {
                bot_id: "muse-ai".to_owned(),
                turn_id: "turn-t2".to_owned(),
                room_id: "room-1".to_owned(),
                scope: PairedBotChatScope::Direct,
                access_token: pair2.access_token.expose().to_owned(),
                allowed_messages: Vec::new(),
                expected_pairing_epoch: Some(1),
            },
            || 1_400,
        );
        assert!(matches!(
            t2_outcome,
            PairedBotTurnOutcome::Executed {
                executed: true,
                ref text,
                ..
            } if text == "t2 still valid"
        ));
    }
}

#[test]
fn external_paired_bot_db_failure_clears_cache_and_unsafe_reason_not_persisted() {
    let root = TestDir::new("cache-clear");
    let db = DeskDb::open(
        &root.0.join("desk.sqlite"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db");
    let runtime = ExternalPairedBotRuntime::new(PairedBotConfig {
        enabled: true,
        ..PairedBotConfig::default()
    })
    .expect("runtime");
    let code = runtime
        .issue_code(&db, vec!["room-1".to_owned()], None, None, None, 1_000)
        .expect("code");
    let pair = runtime
        .pair_bot(
            &db,
            &af_protocol::PairedBotPairingRequest {
                grant_type: af_protocol::PairedBotGrantType::Pairing,
                code: Some(code.code.expose().to_owned()),
                refresh_token: None,
                bot_id: "muse-ai".to_owned(),
                display_name: Some("Muse".to_owned()),
                role: Some("reviewer".to_owned()),
                avatar: None,
                color: None,
                code_verifier: None,
                code_challenge_s256: None,
            },
            None,
            None,
            1_100,
        )
        .expect("pair");

    let mut transport = MapTransport::new();
    transport.set_err(
        "muse-ai",
        PairedBotError::BotUnavailable(PairedBotAvailability::SubscriptionSuspended {
            reason: format!("leaked {}", pair.access_token.expose()),
        }),
    );
    let outcome = runtime.dispatch_turn(
        Some(&db),
        &mut transport,
        &PairedBotBridgeInput {
            bot_id: "muse-ai".to_owned(),
            turn_id: "turn-unsafe".to_owned(),
            room_id: "room-1".to_owned(),
            scope: PairedBotChatScope::Direct,
            access_token: pair.access_token.expose().to_owned(),
            allowed_messages: Vec::new(),
            expected_pairing_epoch: Some(1),
        },
        || 1_200,
    );
    assert!(matches!(
        outcome,
        PairedBotTurnOutcome::Skipped {
            reason: PairedBotFaultReason::SecretLeakDetected,
            ..
        }
    ));
    let row = db
        .get_external_paired_bot("muse-ai")
        .expect("get bot")
        .expect("exists");
    assert_eq!(row.availability, "ready");
    assert!(row.availability_reason.is_none());

    db.with_conn(|conn| {
        Ok(conn.execute_batch(
            "CREATE TRIGGER block_ext_bot_update BEFORE UPDATE ON external_paired_bots
             BEGIN SELECT RAISE(ABORT, 'simulated failure'); END;",
        )?)
    })
    .expect("install trigger");
    let err = runtime
        .revoke_bot(&db, "muse-ai", 1_500)
        .expect_err("revoke fails when db fails");
    assert_eq!(err, PairedBotError::InternalState);
    db.with_conn(|conn| Ok(conn.execute_batch("DROP TRIGGER block_ext_bot_update;")?))
        .expect("drop trigger");

    let row_after = db
        .get_external_paired_bot("muse-ai")
        .expect("get bot")
        .expect("exists");
    assert_eq!(row_after.status, "active");
    let bots = runtime.list_bots(&db).expect("rehydrates from db");
    assert_eq!(bots[0]["status"], "active");
}

#[tokio::test]
async fn external_paired_bot_http_405_404_413_redaction_retry_after_and_b3_bridge() {
    let harness = TestHarness::new("http-guards", true);

    let (st_405_list, _, cc_405_list) = harness
        .call(
            Method::POST,
            "/api/external-bots",
            IngressMode::Local,
            LOCAL_OWNER,
            &json!({}),
        )
        .await;
    assert_eq!(st_405_list, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(cc_405_list.as_deref(), Some("no-store"));

    let (st_405_pair, _, cc_405_pair) = harness
        .call(
            Method::GET,
            "/api/external-bots/pair",
            IngressMode::Local,
            LOCAL_OWNER,
            &Value::Null,
        )
        .await;
    assert_eq!(st_405_pair, StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(cc_405_pair.as_deref(), Some("no-store"));

    let (st_404, _, cc_404) = harness
        .call(
            Method::GET,
            "/api/external-bots/unknown/subpath",
            IngressMode::Local,
            LOCAL_OWNER,
            &Value::Null,
        )
        .await;
    assert_eq!(st_404, StatusCode::NOT_FOUND);
    assert_eq!(cc_404.as_deref(), Some("no-store"));

    let oversized = json!({ "padding": "x".repeat(70 * 1024) });
    let (st_413, _, cc_413) = harness
        .call(
            Method::POST,
            "/api/external-bots/pair",
            IngressMode::Local,
            LOCAL_OWNER,
            &oversized,
        )
        .await;
    assert_eq!(st_413, StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(cc_413.as_deref(), Some("no-store"));

    let raw_unhydrated = ExternalPairedBotRuntime::new(PairedBotConfig {
        enabled: true,
        ..PairedBotConfig::default()
    })
    .expect("runtime");
    assert_eq!(
        raw_unhydrated.sanitize_error_message_many("err pb_at_secret123", &[]),
        "redacted sensitive paired bot error"
    );
    assert_eq!(
        raw_unhydrated
            .sanitize_error_message_many("err my_verifier_val", &["code", "my_verifier_val"]),
        "redacted sensitive paired bot error"
    );

    let input = PairedBotBridgeInput {
        bot_id: "muse-ai".to_owned(),
        turn_id: "t1".to_owned(),
        room_id: "room-1".to_owned(),
        scope: PairedBotChatScope::Direct,
        access_token: "pb_at_super_secret_token".to_owned(),
        allowed_messages: Vec::new(),
        expected_pairing_epoch: Some(1),
    };
    let dbg = format!("{input:?}");
    assert!(!dbg.contains("pb_at_super_secret_token"));
    assert!(dbg.contains("[REDACTED]"));

    let (st_code, code_resp, _) = harness
        .call(
            Method::POST,
            "/api/external-bots/pairing-codes",
            IngressMode::Local,
            LOCAL_OWNER,
            &json!({ "allowedRoomIds": ["room-1"] }),
        )
        .await;
    assert_eq!(st_code, StatusCode::CREATED);
    let code = code_resp["code"].as_str().expect("code");
    let (st_pair, pair_resp, _) = harness
        .call(
            Method::POST,
            "/api/external-bots/pair",
            IngressMode::Local,
            LOCAL_OWNER,
            &json!({
                "grantType": "urn:nara:bot-pairing",
                "code": code,
                "botId": "muse-ai",
                "displayName": "Muse",
                "role": "reviewer"
            }),
        )
        .await;
    assert_eq!(st_pair, StatusCode::OK);
    let access_token = pair_resp["accessToken"].as_str().expect("accessToken");

    harness
        .b3
        .external_paired_bots()
        .update_availability(
            &harness.db,
            "muse-ai",
            PairedBotAvailability::QuotaCooldown {
                resets_at_ms: Some(10_500),
            },
            1_000,
        )
        .expect("set cooldown");
    let bots = harness
        .b3
        .external_paired_bots()
        .list_bots_at(&harness.db, 2_000)
        .expect("list");
    assert_eq!(bots[0]["resetsAtMs"], 10_500);
    assert_eq!(bots[0]["retryAfterMs"], 8_500);

    harness
        .b3
        .external_paired_bots()
        .update_availability(&harness.db, "muse-ai", PairedBotAvailability::Ready, 2_100)
        .expect("restore ready");
    let mut transport = MapTransport::new();
    transport.set_ok(
        "muse-ai",
        sample_turn_response("t-b3", "muse-ai", "room-1", 1, "hello from b3"),
    );
    let bridge = harness.b3.paired_bot_turn_bridge(Some(&harness.db));
    let outcome = bridge.dispatch(
        &mut transport,
        &PairedBotBridgeInput {
            bot_id: "muse-ai".to_owned(),
            turn_id: "t-b3".to_owned(),
            room_id: "room-1".to_owned(),
            scope: PairedBotChatScope::Direct,
            access_token: access_token.to_owned(),
            allowed_messages: Vec::new(),
            expected_pairing_epoch: Some(1),
        },
        || 2_200,
    );
    assert!(matches!(
        outcome,
        PairedBotTurnOutcome::Executed {
            executed: true,
            ref text,
            ..
        } if text == "hello from b3"
    ));
}

#[tokio::test]
async fn external_paired_bot_wire_http_413_includes_no_store_header() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let root = TestDir::new("wire-413");
    let token = "test-wire-413-token-0123456789abcdef";
    let server = crate::server::spawn_server(
        crate::config::Config {
            host: "127.0.0.1".to_string(),
            port: 0,
            attach_port: None,
            token: token.to_string(),
            version: "0.0.0-ext-bot-wire".to_string(),
            host_mode: crate::config::HostMode::Normal,
            headless_host: true,
            enable_ssh_attach: false,
            instance_id: "ext-bot-wire".to_string(),
            legacy_upstream: None,
            shadow_log: None,
            allowed_origins: Vec::new(),
            resume_cmd: None,
            lock_home: root.0.join("lock"),
            data_dir: Some(root.0.join("data")),
            web_dir: None,
            migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        },
        None,
    )
    .await
    .expect("spawn server");
    server
        .set_test_external_paired_bots_config(PairedBotConfig {
            enabled: true,
            ..PairedBotConfig::default()
        })
        .expect("enable paired bots");
    let port = server.port();
    let oversized =
        serde_json::to_vec(&json!({ "padding": "x".repeat(70 * 1024) })).expect("encode oversized");

    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let req_head = format!(
        "POST /api/external-bots/pair HTTP/1.1\r\n\
         Host: 127.0.0.1:{port}\r\n\
         Authorization: Bearer {token}\r\n\
         Content-Type: application/json\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\r\n",
        oversized.len()
    );
    stream
        .write_all(req_head.as_bytes())
        .await
        .expect("write head");
    let _ = stream.write_all(&oversized).await;
    let mut raw_resp = Vec::new();
    stream.read_to_end(&mut raw_resp).await.expect("read resp");
    let resp_text = String::from_utf8_lossy(&raw_resp);
    let head = resp_text.split("\r\n\r\n").next().unwrap_or("");
    let status_line = head.lines().next().unwrap_or("");
    assert!(
        status_line.contains("413"),
        "expected 413 status line, got: {status_line:?}"
    );
    let has_no_store = head.lines().any(|line| {
        line.split_once(':').is_some_and(|(k, v)| {
            k.trim().eq_ignore_ascii_case("cache-control")
                && v.trim().eq_ignore_ascii_case("no-store")
        })
    });
    assert!(
        has_no_store,
        "expected Cache-Control: no-store in headers:\n{head}"
    );

    let mut chunk_stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect chunked");
    let chunk_head = format!(
        "POST /api/external-bots/pair HTTP/1.1\r\n\
         Host: 127.0.0.1:{port}\r\n\
         Authorization: Bearer {token}\r\n\
         Content-Type: application/json\r\n\
         Transfer-Encoding: chunked\r\n\
         Connection: close\r\n\r\n{:x}\r\n",
        oversized.len()
    );
    chunk_stream
        .write_all(chunk_head.as_bytes())
        .await
        .expect("write chunk head");
    let _ = chunk_stream.write_all(&oversized).await;
    let _ = chunk_stream.write_all(b"\r\n0\r\n\r\n").await;
    let mut chunk_resp = Vec::new();
    chunk_stream
        .read_to_end(&mut chunk_resp)
        .await
        .expect("read chunk resp");
    let chunk_text = String::from_utf8_lossy(&chunk_resp);
    let chunk_resp_head = chunk_text.split("\r\n\r\n").next().unwrap_or("");
    let chunk_status = chunk_resp_head.lines().next().unwrap_or("");
    assert!(
        chunk_status.contains("413"),
        "expected 413 chunked status line, got: {chunk_status:?}"
    );
    let chunk_no_store = chunk_resp_head.lines().any(|line| {
        line.split_once(':').is_some_and(|(k, v)| {
            k.trim().eq_ignore_ascii_case("cache-control")
                && v.trim().eq_ignore_ascii_case("no-store")
        })
    });
    assert!(
        chunk_no_store,
        "expected Cache-Control: no-store in chunked headers:\n{chunk_resp_head}"
    );

    server.shutdown().await;
}
