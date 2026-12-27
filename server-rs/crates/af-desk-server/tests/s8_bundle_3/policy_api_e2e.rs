#![forbid(unsafe_code)]

use super::sandbox_env::SandboxHarness;
use af_desk_server::config::HostMode;
use http::{Method, StatusCode};
use serde_json::{Value, json};

async fn evaluate(fx: &SandboxHarness, target: Value) -> Value {
    let (status, decision) = fx
        .request(Method::POST, "/api/policy/evaluate", Some(target))
        .await;
    assert_eq!(status, StatusCode::OK, "{decision}");
    decision
}

#[tokio::test]
async fn preflight_resolves_target_permissions_before_checking_write_paths_and_host_locks() {
    let fx = SandboxHarness::start("policy-target").await;
    let (status, settings) = fx
        .request(
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "providers": {
                    "defaultModels": {"agy":"policy-model","codex":"policy-model"},
                    "allowlist": [
                        {"provider":"agy","model":"policy-model","account":"default"},
                        {"provider":"codex","model":"policy-model","account":"default"}
                    ]
                },
                "autonomy":{"default":"auto","ownerCap":"full","unattendedCap":"full"}
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{settings}");
    let (status, parent) = fx
        .request(
            Method::POST,
            "/api/sessions",
            Some(json!({"provider":"codex","role":"pm"})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{parent}");
    let parent_id = parent["sessionId"].as_str().expect("parent session id");

    for surface in ["bot", "room", "workflow", "swarm", "automation"] {
        let target = json!({"provider":"agy","surface":surface,"autonomy":"auto"});
        assert_eq!(
            evaluate(&fx, target).await["effectiveAutonomy"],
            "auto",
            "{surface}"
        );
        let protected =
            json!({"provider":"codex","surface":surface,"autonomy":"auto","cwd":"/repo/.git"});
        assert_eq!(
            evaluate(&fx, protected).await["code"],
            "protected_path",
            "{surface}"
        );
        for (field, value, expected) in [
            ("parentSessionId", json!(parent_id), "read_only"),
            ("planMode", json!(true), "read_only"),
            ("role", json!(" researcher "), "read_only"),
            ("role", json!("blackbox"), "auto"),
        ] {
            let mut target = json!({"provider":"codex","surface":surface,"autonomy":"full"});
            target[field] = value;
            assert_eq!(
                evaluate(&fx, target).await["effectiveAutonomy"],
                expected,
                "{surface}/{field}"
            );
        }
    }
    let (status, auto) = fx.request(Method::POST, "/api/automations", Some(json!({
        "name":"Policy preview", "action":{"provider":"agy","prompt":"check"}, "approvedAutonomy":"auto"
    }))).await;
    assert_eq!(status, StatusCode::CREATED, "{auto}");
    let target = json!({"provider":"agy","surface":"automation","automationId": auto["id"].as_str().expect("automation id"), "autonomy":"supervised"});
    assert_eq!(
        evaluate(&fx, target).await["effectiveAutonomy"],
        "supervised"
    );

    let blank_project = json!({"provider":"agy","surface":"session","projectId":"  ","role":"  "});
    assert_eq!(
        evaluate(&fx, blank_project).await["effectiveAutonomy"],
        "auto"
    );
    for opt_in in [false, true] {
        let (status, body) = fx
            .request(
                Method::PATCH,
                "/api/settings",
                Some(json!({"providers":{"agyReadOnlySandbox":opt_in}})),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        let (status, snapshot) = fx.request(Method::GET, "/api/snapshot", None).await;
        assert_eq!(status, StatusCode::OK, "{snapshot}");
        let base = evaluate(&fx, json!({"provider":"agy","surface":"automation"})).await;
        assert_eq!(snapshot["executionMatrix"]["agy"]["automation"], base);
        assert_eq!(base["effectiveAutonomy"], "supervised", "{base}");
        let pm = json!({"provider":"agy","surface":"session","projectId":"p1","role":""});
        let decision = evaluate(&fx, pm).await;
        let capability = &snapshot["capabilities"]["items"]["providers.agy_read_only"];
        if capability["state"] == "available" {
            assert_eq!(decision["effectiveAutonomy"], "read_only");
        } else {
            assert_eq!(decision["code"], "capability_unavailable");
            let (status, denied) = fx
                .request(
                    Method::POST,
                    "/api/sessions",
                    Some(json!({"provider":"agy","projectId":"p1","role":""})),
                )
                .await;
            assert!(
                status.is_client_error() || status == StatusCode::SERVICE_UNAVAILABLE,
                "{denied}"
            );
            assert_eq!(denied["error"]["code"], decision["code"]);
            assert_eq!(denied["error"]["reason"], capability["reason"], "{denied}");
        }
    }
    fx.shutdown().await;
}

const DIRECT_API_RUNTIMES: [(&str, &str); 3] = [
    ("anthropic-messages", "providers.anthropic_messages"),
    ("openai-responses", "providers.openai_responses"),
    (
        "google-generate-content",
        "providers.google_generate_content",
    ),
];

async fn evaluate_raw(fx: &SandboxHarness, provider: &str, surface: &str) -> (StatusCode, Value) {
    fx.request(
        Method::POST,
        "/api/policy/evaluate",
        Some(json!({"provider": provider, "surface": surface})),
    )
    .await
}

#[tokio::test]
async fn direct_api_runtimes_close_at_capability_after_stop_and_provider_disabled() {
    let fx = SandboxHarness::start("policy-direct-api").await;
    for runtime in [
        af_desk_server::direct_api::DirectApiRuntime::AnthropicMessages,
        af_desk_server::direct_api::DirectApiRuntime::OpenaiResponses,
        af_desk_server::direct_api::DirectApiRuntime::GoogleGenerateContent,
    ] {
        fx.server()
            .set_test_direct_api_runtime_enabled(runtime, false);
    }
    for (runtime, capability) in DIRECT_API_RUNTIMES {
        for surface in ["session", "bot", "automation", "workflow", "room", "swarm"] {
            let (status, body) = evaluate_raw(&fx, runtime, surface).await;
            assert_eq!(
                status,
                StatusCode::SERVICE_UNAVAILABLE,
                "{runtime}/{surface}: {body}"
            );
            assert_eq!(
                body["error"]["code"], "capability_unavailable",
                "{runtime}/{surface}: {body}"
            );
            assert_eq!(
                body["error"]["capability"], capability,
                "{runtime}/{surface}: {body}"
            );
            assert_eq!(
                body["error"]["reason"], "disabled",
                "{runtime}/{surface}: {body}"
            );
        }
    }
    for runtime in [
        af_desk_server::direct_api::DirectApiRuntime::AnthropicMessages,
        af_desk_server::direct_api::DirectApiRuntime::OpenaiResponses,
        af_desk_server::direct_api::DirectApiRuntime::GoogleGenerateContent,
    ] {
        fx.server()
            .set_test_direct_api_runtime_enabled(runtime, true);
    }
    let test_rates = af_desk_db::DirectApiTokenRates {
        rate_revision: 1,
        input_micro_usd_per_m: 1_000_000,
        cache_read_micro_usd_per_m: 100_000,
        cache_write_micro_usd_per_m: 1_000_000,
        output_micro_usd_per_m: 2_000_000,
        reasoning_micro_usd_per_m: 2_000_000,
    };
    let catalog: af_desk_server::direct_api::StaticDirectApiPricingCatalog = [
        (
            af_desk_server::direct_api::DirectApiRuntime::AnthropicMessages,
            "claude-test-model".to_string(),
            test_rates,
        ),
        (
            af_desk_server::direct_api::DirectApiRuntime::OpenaiResponses,
            "gpt-5".to_string(),
            test_rates,
        ),
        (
            af_desk_server::direct_api::DirectApiRuntime::GoogleGenerateContent,
            "gemini-2.5-flash".to_string(),
            test_rates,
        ),
    ]
    .into_iter()
    .collect();
    fx.server()
        .set_test_direct_api_pricing(std::sync::Arc::new(catalog));
    for (runtime, _) in DIRECT_API_RUNTIMES {
        for surface in ["session", "automation", "workflow", "room", "swarm"] {
            let (status, body) = evaluate_raw(&fx, runtime, surface).await;
            assert_eq!(status, StatusCode::OK, "{runtime}/{surface}: {body}");
            assert_eq!(body["allowed"], false, "{runtime}/{surface}: {body}");
            assert_eq!(
                body["code"], "direct_api_owner_only_required",
                "{runtime}/{surface}: {body}"
            );
        }
        let (status, body) = evaluate_raw(&fx, runtime, "bot").await;
        assert_eq!(status, StatusCode::OK, "{runtime}: {body}");
        assert_eq!(body["allowed"], false, "{runtime}: {body}");
        assert_eq!(body["code"], "direct_api_host_not_allowed", "{body}");
    }
    let (status, unknown) = evaluate_raw(&fx, "mystery-runtime", "session").await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{unknown}");
    assert_eq!(unknown["error"]["code"], "unknown_provider");

    let (status, body) = fx
        .request(
            Method::PATCH,
            "/api/settings",
            Some(json!({"providers": {
                "httpEndpointHosts": ["api.anthropic.com", "api.openai.com"],
                "disabled": ["openai-responses"],
                "allowlist": [{
                    "provider": "anthropic-messages",
                    "model": "claude-test-model",
                    "account": "acc-missing"
                }]
            }})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    let (status, disabled) = evaluate_raw(&fx, "openai-responses", "bot").await;
    assert_eq!(status, StatusCode::OK, "{disabled}");
    assert_eq!(disabled["allowed"], false);
    assert_eq!(disabled["code"], "provider_disabled", "{disabled}");
    let (status, missing_model) = evaluate_raw(&fx, "anthropic-messages", "bot").await;
    assert_eq!(status, StatusCode::OK, "{missing_model}");
    assert_eq!(missing_model["allowed"], false, "{missing_model}");
    assert_eq!(
        missing_model["code"], "direct_model_required",
        "{missing_model}"
    );
    let (status, unready_account) = fx
        .request(
            Method::POST,
            "/api/policy/evaluate",
            Some(json!({
                "provider": "anthropic-messages",
                "surface": "bot",
                "model": "claude-test-model",
                "accountId": "acc-missing"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{unready_account}");
    assert_eq!(unready_account["allowed"], false, "{unready_account}");
    assert_eq!(
        unready_account["code"], "account_unavailable",
        "{unready_account}"
    );

    let (status, snapshot) = fx.request(Method::GET, "/api/snapshot", None).await;
    assert_eq!(status, StatusCode::OK, "{snapshot}");
    for (runtime, _) in DIRECT_API_RUNTIMES {
        assert!(
            snapshot["executionMatrix"].get(runtime).is_none(),
            "{runtime}"
        );
    }

    let (status, body) = fx
        .request(
            Method::POST,
            "/api/bots/estop",
            Some(json!({"active": true})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{body}");
    for (runtime, _) in DIRECT_API_RUNTIMES {
        let (status, stopped) = evaluate_raw(&fx, runtime, "session").await;
        assert_eq!(status, StatusCode::OK, "{runtime}: {stopped}");
        assert_eq!(stopped["code"], "estop_active", "{runtime}: {stopped}");
    }
    fx.shutdown().await;
}

#[tokio::test]
async fn direct_api_runtimes_report_boot_hold_before_capability() {
    let fx = SandboxHarness::start_with_mode("policy-direct-api-hold", HostMode::BootHold).await;
    for (runtime, _) in DIRECT_API_RUNTIMES {
        let (status, held) = evaluate_raw(&fx, runtime, "session").await;
        assert_eq!(status, StatusCode::OK, "{runtime}: {held}");
        assert_eq!(held["code"], "host_boot_hold", "{runtime}: {held}");
    }
    fx.shutdown().await;
}
