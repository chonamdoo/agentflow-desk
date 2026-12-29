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
        refresh_token_ttl_ms: 200,
        ..PairedBotConfig::default()
    };
    let mut reg =
        crate::external_paired_bot::PairedBotRegistry::new(cfg.clone()).expect("registry");
    let code = reg
        .issue_pairing_code(vec!["room-1".to_owned()], None, 1_000)
        .expect("issue code");
    let mut pair = reg
        .exchange_pairing_code(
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
            1_000,
        )
        .expect("pair");
    let mut now = 1_000u64;
    for _ in 0..8_250 {
        now += 150;
        let next = reg
            .refresh_token("muse-ai", pair.refresh_token.expose(), now)
            .expect("refresh");
        pair = next;
    }
    let snap = reg.export_snapshot();
    assert!(snap.access_tokens.len() <= 8_192);
    assert!(snap.refresh_tokens.len() <= 8_192);

    let db_snap = af_desk_db::external_paired_bots::ExternalPairedBotSnapshot {
        bots: vec![af_desk_db::external_paired_bots::ExternalPairedBotRow {
            bot_id: "muse-ai".to_owned(),
            display_name: "Muse".to_owned(),
            role: "reviewer".to_owned(),
            avatar: None,
            color: None,
            provider_id: "external_paired".to_owned(),
            endpoint_url: None,
            allowed_room_ids: vec!["room-1".to_owned()],
            pairing_epoch: 1,
            status: "active".to_owned(),
            availability: "ready".to_owned(),
            availability_reason: None,
            retry_after_ms: None,
            revoked_at_ms: None,
            created_at_ms: 1_000,
            updated_at_ms: now,
        }],
        codes: Vec::new(),
        tokens: snap
            .refresh_tokens
            .iter()
            .map(|t| {
                let mut hash = String::with_capacity(64);
                for b in t.token_hash {
                    hash.push_str(&format!("{b:02x}"));
                }
                af_desk_db::external_paired_bots::ExternalPairedBotTokenRow {
                    token_hash: hash,
                    token_kind: "refresh".to_owned(),
                    bot_id: t.bot_id.clone(),
                    pairing_epoch: t.pairing_epoch,
                    token_family_id: t.token_family_id.clone(),
                    expires_at_ms: t.expires_at_ms,
                    consumed: t.consumed,
                    revoked: t.revoked,
                    created_at_ms: now,
                }
            })
            .collect(),
    };
    db.persist_external_paired_bot_snapshot(&db_snap)
        .expect("persist bounded snapshot");

    let runtime = ExternalPairedBotRuntime::new(cfg).expect("runtime");
    runtime
        .reload_from_db_at(&db, now)
        .expect("rehydrate cleanly after >8192 mints");
    let next = runtime
        .refresh_token(&db, "muse-ai", pair.refresh_token.expose(), now + 10)
        .expect("refresh works after rehydrate");
    assert_eq!(next.bot_id, "muse-ai");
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
