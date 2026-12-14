#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_server::config::{Config, HostMode};
use af_desk_server::providers::contract::{
    ContractFeature, ProviderClass, ProviderContractAction, ProviderContractRejection,
    all_registered_provider_contracts, contract_invariants_valid,
    evaluate_provider_contract_action, lookup_provider_contract, normalize_usage_metric,
    validate_http_endpoint_credential_policy,
};
use af_desk_server::providers::{
    DeliveredResponseStyle, ResolvedPermission, ResponseStyleDelivery, ResponseStyleTurnInput,
    SkillTransport, SupportedProvider,
};
use af_desk_server::routes_batch2::providers_secrets::probe_http_endpoint_auth_state;
use af_desk_server::server::{RunningServer, spawn_server};
use af_desk_server::session_runner::{ToolProfile, TurnPermissionPolicy};
use http::StatusCode;
use http_body_util::{BodyExt, Full};
use hyper::Request;
use hyper_util::rt::TokioIo;
use serde_json::Value;
use tokio::net::{TcpListener, TcpStream};

const TEST_TOKEN: &str = "11223344556677889900aabbccddeeff11223344556677889900aabbccddeeff";
static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-n02-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

async fn spawn_test_server(root: &Path) -> RunningServer {
    let data_dir = root.join("data");
    let lock_home = root.join("lock");
    fs::create_dir_all(&data_dir).expect("data dir");
    fs::create_dir_all(&lock_home).expect("lock dir");

    let cfg = Config {
        host: "127.0.0.1".to_string(),
        port: 0,
        attach_port: None,
        token: TEST_TOKEN.to_string(),
        host_mode: HostMode::Normal,
        headless_host: true,
        instance_id: "inst-n02".to_string(),
        allowed_origins: Vec::new(),
        legacy_upstream: None,
        shadow_log: None,
        resume_cmd: None,
        lock_home,
        data_dir: Some(data_dir),
        migrations_dir: Some(af_desk_db::test_support::migrations_dir()),
        web_dir: None,
        version: "0.1.0-test".to_string(),
    };
    spawn_server(cfg, None).await.expect("spawn server")
}

async fn get_json(port: u16, path: &str) -> (StatusCode, Value) {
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
    let req = Request::builder()
        .method("GET")
        .uri(path)
        .header("host", format!("127.0.0.1:{port}"))
        .header("authorization", format!("Bearer {TEST_TOKEN}"))
        .body(Full::new(bytes::Bytes::new()))
        .expect("build request");
    let resp = sender.send_request(req).await.expect("send request");
    let status = resp.status();
    let body = resp.into_body().collect().await.expect("read body");
    let val = serde_json::from_slice(&body.to_bytes()).unwrap_or(Value::Null);
    (status, val)
}

#[test]
fn n02_registry_enforces_uniform_contract_invariants_across_official_local_and_external_providers()
{
    let contracts = all_registered_provider_contracts();
    assert!(contracts.len() >= 8);

    let read_only = ResolvedPermission::from_parts(
        ToolProfile::ReadOnlyExplorer,
        TurnPermissionPolicy::ReadOnly,
        false,
    );
    let full_auto = ResolvedPermission::from_parts(
        ToolProfile::WriteWorker,
        TurnPermissionPolicy::FullBypass,
        false,
    );

    for spec in &contracts {
        assert!(
            contract_invariants_valid(spec),
            "contract invariants broken for {}",
            spec.id
        );

        let disabled = vec![spec.id.to_string()];
        for feature in [
            ContractFeature::ChatTurn,
            ContractFeature::ResumeTurn,
            ContractFeature::SkillDelivery,
        ] {
            let err = evaluate_provider_contract_action(
                None,
                &disabled,
                &ProviderContractAction {
                    provider_id: spec.id,
                    feature,
                    requested_permission: None,
                    parent_permission_ceiling: None,
                    requested_owner_id: None,
                    actual_parent_owner_id: None,
                    forwards_credentials: false,
                    claims_coding_done_from_provider_signal: false,
                },
            )
            .expect_err("disabled provider must reject start and resume without fallback");
            assert_eq!(err.code(), "provider_disabled");
        }

        let fwd_err = evaluate_provider_contract_action(
            None,
            &[],
            &ProviderContractAction {
                provider_id: spec.id,
                feature: ContractFeature::ChatTurn,
                requested_permission: None,
                parent_permission_ceiling: None,
                requested_owner_id: None,
                actual_parent_owner_id: None,
                forwards_credentials: true,
                claims_coding_done_from_provider_signal: false,
            },
        )
        .expect_err("credential forwarding must be forbidden");
        assert_eq!(fwd_err.code(), "credential_forwarding_forbidden");

        let spoof_err = evaluate_provider_contract_action(
            None,
            &[],
            &ProviderContractAction {
                provider_id: spec.id,
                feature: ContractFeature::ChatTurn,
                requested_permission: None,
                parent_permission_ceiling: None,
                requested_owner_id: None,
                actual_parent_owner_id: None,
                forwards_credentials: false,
                claims_coding_done_from_provider_signal: true,
            },
        )
        .expect_err("provider signal must not spoof af run.done");
        assert_eq!(spoof_err.code(), "completion_spoofing_forbidden");

        let esc_err = evaluate_provider_contract_action(
            None,
            &[],
            &ProviderContractAction {
                provider_id: spec.id,
                feature: ContractFeature::ChatTurn,
                requested_permission: Some(full_auto),
                parent_permission_ceiling: Some(read_only),
                requested_owner_id: Some("parent-a"),
                actual_parent_owner_id: Some("parent-a"),
                forwards_credentials: false,
                claims_coding_done_from_provider_signal: false,
            },
        )
        .expect_err("permission escalation above parent ceiling must fail closed");
        assert_eq!(esc_err.code(), "permission_escalation_denied");

        let cross_parent_err = evaluate_provider_contract_action(
            None,
            &[],
            &ProviderContractAction {
                provider_id: spec.id,
                feature: ContractFeature::ChatTurn,
                requested_permission: Some(read_only),
                parent_permission_ceiling: Some(read_only),
                requested_owner_id: Some("parent-b"),
                actual_parent_owner_id: Some("parent-a"),
                forwards_credentials: false,
                claims_coding_done_from_provider_signal: false,
            },
        )
        .expect_err("cross-parent child control must fail closed");
        assert_eq!(cross_parent_err.code(), "permission_escalation_denied");

        let chat_res = evaluate_provider_contract_action(
            None,
            &[],
            &ProviderContractAction {
                provider_id: spec.id,
                feature: ContractFeature::ChatTurn,
                requested_permission: Some(read_only),
                parent_permission_ceiling: Some(read_only),
                requested_owner_id: Some("parent-a"),
                actual_parent_owner_id: Some("parent-a"),
                forwards_credentials: false,
                claims_coding_done_from_provider_signal: false,
            },
        );
        if spec.class == ProviderClass::OfficialCli {
            assert!(
                chat_res.is_ok(),
                "official CLI {} should support chat",
                spec.id
            );
        } else {
            assert_eq!(
                chat_res
                    .expect_err("non-chat provider must reject chat")
                    .code(),
                "capability_unavailable"
            );
        }

        let af_res = evaluate_provider_contract_action(
            None,
            &[],
            &ProviderContractAction {
                provider_id: spec.id,
                feature: ContractFeature::AfCodingDelegation,
                requested_permission: None,
                parent_permission_ceiling: None,
                requested_owner_id: None,
                actual_parent_owner_id: None,
                forwards_credentials: false,
                claims_coding_done_from_provider_signal: false,
            },
        );
        if spec.delegation.af_coding_delegation {
            assert!(af_res.is_ok());
        } else {
            assert_eq!(
                af_res
                    .expect_err("unsupported af delegation must reject")
                    .code(),
                "capability_unavailable"
            );
        }

        let skill_res = evaluate_provider_contract_action(
            None,
            &[],
            &ProviderContractAction {
                provider_id: spec.id,
                feature: ContractFeature::SkillDelivery,
                requested_permission: None,
                parent_permission_ceiling: None,
                requested_owner_id: None,
                actual_parent_owner_id: None,
                forwards_credentials: false,
                claims_coding_done_from_provider_signal: false,
            },
        );
        if spec.class == ProviderClass::OfficialCli {
            let official = SupportedProvider::from_id(spec.id).expect("official provider");
            assert_eq!(spec.skill_delivery.transport, official.skill_transport());
            assert!(spec.skill_delivery.host_body_and_event_verified);
            assert!(skill_res.is_ok());
        } else {
            assert_eq!(spec.skill_delivery.transport, SkillTransport::Host);
            assert!(!spec.skill_delivery.host_body_and_event_verified);
            assert_eq!(
                skill_res
                    .expect_err("unverified host skill delivery must reject")
                    .code(),
                "capability_unavailable"
            );
        }
    }

    let unknown_err = evaluate_provider_contract_action(
        None,
        &[],
        &ProviderContractAction {
            provider_id: "unregistered-vendor-x",
            feature: ContractFeature::ChatTurn,
            requested_permission: None,
            parent_permission_ceiling: None,
            requested_owner_id: None,
            actual_parent_owner_id: None,
            forwards_credentials: false,
            claims_coding_done_from_provider_signal: false,
        },
    )
    .expect_err("unknown provider must fail closed without implicit substitution");
    assert_eq!(unknown_err.code(), "unknown_provider");

    assert!(lookup_provider_contract("openai_compat").is_some());
    assert!(lookup_provider_contract("ollama").is_some());
    assert!(lookup_provider_contract("lmstudio").is_some());
    assert!(lookup_provider_contract("http-media").is_some());
}

#[test]
fn n02_response_style_and_usage_unknown_vs_zero_contract_holds_for_all_official_providers() {
    let presets = [
        Some("sha-preset-1"),
        Some("sha-preset-2"),
        Some("sha-preset-3"),
        Some("sha-preset-4"),
        Some("sha-preset-5"),
        None,
    ];
    for provider in SupportedProvider::ALL {
        let policy = provider.descriptor().instructions;
        for preset in presets {
            let fresh = policy.response_style_delivery(ResponseStyleTurnInput {
                has_resume: false,
                compacted: false,
                delivered: DeliveredResponseStyle::Absent,
                current_sha256: preset,
            });
            assert_eq!(fresh, ResponseStyleDelivery::CarriedByInstructions);

            let after_clear = policy.response_style_delivery(ResponseStyleTurnInput {
                has_resume: true,
                compacted: true,
                delivered: DeliveredResponseStyle::Sha256("sha-old-style"),
                current_sha256: None,
            });
            assert!(
                matches!(
                    after_clear,
                    ResponseStyleDelivery::CarriedByInstructions | ResponseStyleDelivery::Clear
                ),
                "cleared style must not resurrect previous style on {provider:?}: {after_clear:?}"
            );
        }
    }

    let unknown = normalize_usage_metric(None);
    assert!(unknown["value"].is_null());
    assert_eq!(unknown["state"], "unknown");
    assert_eq!(unknown["isZero"], false);

    let zero = normalize_usage_metric(Some(0.0));
    assert_eq!(zero["value"], 0.0);
    assert_eq!(zero["state"], "known");
    assert_eq!(zero["isZero"], true);

    let remote_http_cred = validate_http_endpoint_credential_policy(
        "openai_compat",
        "http",
        "remote.example.invalid",
        true,
    );
    assert!(matches!(
        remote_http_cred,
        Err(ProviderContractRejection::CredentialForwardingForbidden { .. })
    ));
    assert!(validate_http_endpoint_credential_policy("ollama", "http", "127.0.0.1", true).is_ok());
    assert!(
        validate_http_endpoint_credential_policy(
            "openai_compat",
            "https",
            "remote.example.invalid",
            true
        )
        .is_ok()
    );
}

#[tokio::test]
async fn n02_https_probe_never_succeeds_on_raw_tcp_connect_and_contracts_endpoint_matches_ssot() {
    let raw_tcp = TcpListener::bind("127.0.0.1:0").await.expect("bind tcp");
    let tcp_port = raw_tcp.local_addr().expect("addr").port();
    let accept_task = tokio::spawn(async move {
        if let Ok((_stream, _)) = raw_tcp.accept().await {
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
        }
    });

    let (tcp_only_state, _) = probe_http_endpoint_auth_state(
        "openai_compat",
        "api_key",
        Some(&format!("https://127.0.0.1:{tcp_port}")),
        Some("sk-test-token"),
    )
    .await;
    assert_ne!(
        tcp_only_state, "ready",
        "raw TCP accept without TLS+HTTP must never report ready"
    );
    assert_eq!(tcp_only_state, "error");
    accept_task.abort();

    let (missing_key_state, _) = probe_http_endpoint_auth_state(
        "openai_compat",
        "api_key",
        Some("https://127.0.0.1:443"),
        None,
    )
    .await;
    assert_eq!(missing_key_state, "missing_key");

    let (plaintext_remote_state, _) = probe_http_endpoint_auth_state(
        "openai_compat",
        "api_key",
        Some("http://remote.example.invalid:8080"),
        Some("sk-secret-must-not-leave"),
    )
    .await;
    assert_eq!(plaintext_remote_state, "error");

    let (userinfo_http_state, _) = probe_http_endpoint_auth_state(
        "openai_compat",
        "api_key",
        Some("http://user:pass@remote.example.invalid:8080"),
        None,
    )
    .await;
    assert_eq!(userinfo_http_state, "error");

    let (userinfo_https_state, _) = probe_http_endpoint_auth_state(
        "openai_compat",
        "api_key",
        Some("https://user:pass@127.0.0.1:443"),
        Some("sk-valid-token"),
    )
    .await;
    assert_eq!(userinfo_https_state, "error");

    let root = temp_dir("contracts-api");
    let injected_trace = root.join("curl-injected-trace.txt");
    let injected_key = format!("sk-bad\"\ntrace = \"{}\"\n", injected_trace.display());
    let (injected_state, _) = probe_http_endpoint_auth_state(
        "openai_compat",
        "api_key",
        Some("https://127.0.0.1:1"),
        Some(&injected_key),
    )
    .await;
    assert_eq!(injected_state, "error");
    assert!(
        !injected_trace.exists(),
        "newline/quote in API key must never inject curl -K directives"
    );

    let (crlf_state, _) = probe_http_endpoint_auth_state(
        "openai_compat",
        "api_key",
        Some("https://127.0.0.1:1"),
        Some("sk-bad\r\nX-Injected: 1"),
    )
    .await;
    assert_eq!(crlf_state, "error");

    let server = spawn_test_server(&root).await;
    let (st, body) = get_json(server.port(), "/api/providers/contracts").await;
    assert_eq!(st, StatusCode::OK, "{body}");
    let items = body["contracts"].as_array().expect("contracts array");
    assert!(body["knownProviderIds"].is_array());
    assert_eq!(body["defaultSkillTransport"], "host");
    assert!(items.iter().any(|c| c["id"] == "claude"
        && c["class"] == "official_cli"
        && c["skillDelivery"]["transport"] == "stdio_config"
        && c["skillDelivery"]["hostBodyAndEventVerified"] == true
        && c["skillDelivery"]["supported"] == true));
    assert!(items.iter().any(|c| c["id"] == "codex"
        && c["class"] == "official_cli"
        && c["skillDelivery"]["transport"] == "stdio"
        && c["skillDelivery"]["hostBodyAndEventVerified"] == true
        && c["skillDelivery"]["supported"] == true));
    assert!(items.iter().any(|c| c["id"] == "agy"
        && c["class"] == "official_cli"
        && c["skillDelivery"]["transport"] == "sandboxed_stdio"
        && c["skillDelivery"]["hostBodyAndEventVerified"] == true
        && c["skillDelivery"]["supported"] == true));
    assert!(items.iter().any(|c| c["id"] == "ollama"
        && c["class"] == "local_http"
        && c["skillDelivery"]["transport"] == "host"
        && c["skillDelivery"]["hostBodyAndEventVerified"] == false
        && c["skillDelivery"]["supported"] == false));
    assert!(items.iter().any(|c| c["id"] == "lmstudio"
        && c["class"] == "local_http"
        && c["skillDelivery"]["transport"] == "host"
        && c["skillDelivery"]["hostBodyAndEventVerified"] == false
        && c["skillDelivery"]["supported"] == false));
    assert!(items.iter().any(|c| c["id"] == "openai-compat"
        && c["class"] == "external_http"
        && c["skillDelivery"]["transport"] == "host"
        && c["skillDelivery"]["hostBodyAndEventVerified"] == false
        && c["skillDelivery"]["supported"] == false));
    assert!(items.iter().any(|c| c["id"] == "http-media"
        && c["class"] == "external_http"
        && c["skillDelivery"]["transport"] == "host"
        && c["skillDelivery"]["hostBodyAndEventVerified"] == false
        && c["skillDelivery"]["supported"] == false));
    assert!(items.iter().any(|c| c["id"] == "acp"
        && c["class"] == "external_bridge"
        && c["skillDelivery"]["transport"] == "host"
        && c["skillDelivery"]["hostBodyAndEventVerified"] == false
        && c["skillDelivery"]["supported"] == false));
    for c in items {
        assert_eq!(c["invariantsValid"], true);
        assert_eq!(c["auth"]["allowsCredentialForwarding"], false);
        assert_eq!(c["auth"]["forbidsTcpOnlyProbe"], true);
        assert_eq!(c["modelEffort"]["forbidsImplicitSubstitution"], true);
        assert_eq!(c["events"]["forbidsCompletionSpoofing"], true);
        assert_eq!(c["usage"]["unknownDistinctFromZero"], true);
    }

    let (prov_st, prov_body) = get_json(server.port(), "/api/providers").await;
    assert_eq!(prov_st, StatusCode::OK, "{prov_body}");
    let prov_items = prov_body["providers"].as_array().expect("providers array");
    assert!(
        prov_items
            .iter()
            .any(|p| p["id"] == "claude" && p["contractRegistered"] == true)
    );
    assert!(
        prov_items
            .iter()
            .any(|p| p["id"] == "cursor" && p["contractRegistered"] == false)
    );
    assert!(
        prov_items
            .iter()
            .any(|p| p["id"] == "gemini" && p["contractRegistered"] == false)
    );

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}
