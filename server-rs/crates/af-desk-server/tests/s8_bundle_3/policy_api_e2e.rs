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
        cache_write_micro_usd_per_m_by_ttl: None,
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

#[tokio::test]
async fn policy_evaluate_reports_autonomy_source_and_restrictions_without_side_effects() {
    let fx = SandboxHarness::start("policy-source-restrictions").await;
    let (status, settings) = fx
        .request(
            Method::PATCH,
            "/api/settings",
            Some(json!({
                "providers": {
                    "defaultModels": {"codex": "policy-model"},
                    "allowlist": [
                        {"provider": "codex", "model": "policy-model", "account": "default"}
                    ]
                },
                "autonomy": {
                    "default": "auto",
                    "ownerCap": "auto",
                    "unattendedCap": "supervised"
                },
                "automations": {"enabled": true}
            })),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{settings}");
    let (status, proj) = fx
        .request(
            Method::POST,
            "/api/projects",
            Some(json!({
                "name": "Policy Scope Project",
                "path": fx.repo_dir.display().to_string(),
                "autonomy": "supervised"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{proj}");
    let project_id = proj["project"]["id"]
        .as_str()
        .or_else(|| proj["id"].as_str())
        .expect("project id")
        .to_string();
    let (status, pm_parent) = fx
        .request(
            Method::POST,
            "/api/sessions",
            Some(json!({"provider": "codex", "role": "pm"})),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{pm_parent}");
    let pm_parent_id = pm_parent["sessionId"]
        .as_str()
        .expect("parent session id")
        .to_string();
    let (status, auto) = fx
        .request(
            Method::POST,
            "/api/automations",
            Some(json!({
                "name": "Policy Unattended Preview",
                "action": {"provider": "codex", "prompt": "check"},
                "approvedAutonomy": "auto"
            })),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{auto}");
    let auto_id = auto["id"].as_str().expect("automation id").to_string();

    let settings_path = fx.data_dir.join("settings.json");
    let settings_before = std::fs::read(&settings_path).expect("read settings before");
    let (status, snap_before) = fx.request(Method::GET, "/api/snapshot", None).await;
    assert_eq!(status, StatusCode::OK, "{snap_before}");

    let project_override = evaluate(
        &fx,
        json!({"provider": "codex", "surface": "session", "projectId": project_id, "role": "worker"}),
    )
    .await;
    assert_eq!(project_override["allowed"], true);
    assert_eq!(project_override["effectiveAutonomy"], "supervised");
    assert_eq!(project_override["requestedAutonomy"], "supervised");
    assert_eq!(
        project_override["requestedAutonomySource"],
        "project_override"
    );
    assert_eq!(project_override["autonomyRestrictions"], json!([]));

    let owner_capped = evaluate(
        &fx,
        json!({"provider": "codex", "surface": "session", "projectId": project_id, "role": "worker", "autonomy": "full"}),
    )
    .await;
    assert_eq!(owner_capped["allowed"], true);
    assert_eq!(owner_capped["effectiveAutonomy"], "auto");
    assert_eq!(owner_capped["requestedAutonomy"], "full");
    assert_eq!(owner_capped["requestedAutonomySource"], "request");
    assert_eq!(
        owner_capped["autonomyRestrictions"],
        json!([{"reason": "owner_cap", "cap": "auto"}])
    );

    let pm_default = evaluate(
        &fx,
        json!({"provider": "codex", "surface": "session", "projectId": project_id}),
    )
    .await;
    assert_eq!(pm_default["allowed"], true);
    assert_eq!(pm_default["effectiveAutonomy"], "read_only");
    assert_eq!(pm_default["requestedAutonomy"], "read_only");
    assert_eq!(pm_default["requestedAutonomySource"], "role_default");
    assert_eq!(pm_default["autonomyRestrictions"], json!([]));

    let pm_explicit = evaluate(
        &fx,
        json!({"provider": "codex", "surface": "session", "role": "pm", "autonomy": "auto"}),
    )
    .await;
    assert_eq!(pm_explicit["allowed"], true);
    assert_eq!(pm_explicit["effectiveAutonomy"], "read_only");
    assert_eq!(pm_explicit["requestedAutonomy"], "auto");
    assert_eq!(pm_explicit["requestedAutonomySource"], "request");
    assert_eq!(
        pm_explicit["autonomyRestrictions"],
        json!([{"reason": "role_read_only", "cap": "read_only"}])
    );

    let researcher = evaluate(
        &fx,
        json!({"provider": "codex", "surface": "session", "role": "researcher"}),
    )
    .await;
    assert_eq!(researcher["allowed"], true);
    assert_eq!(researcher["effectiveAutonomy"], "read_only");
    assert_eq!(researcher["requestedAutonomy"], "auto");
    assert_eq!(researcher["requestedAutonomySource"], "global_default");
    assert_eq!(
        researcher["autonomyRestrictions"],
        json!([{"reason": "role_read_only", "cap": "read_only"}])
    );

    let plan_and_parent = evaluate(
        &fx,
        json!({"provider": "codex", "surface": "session", "role": "worker", "autonomy": "full", "planMode": true, "parentSessionId": pm_parent_id}),
    )
    .await;
    assert_eq!(plan_and_parent["allowed"], true);
    assert_eq!(plan_and_parent["effectiveAutonomy"], "read_only");
    assert_eq!(plan_and_parent["requestedAutonomy"], "full");
    assert_eq!(plan_and_parent["requestedAutonomySource"], "request");
    assert_eq!(
        plan_and_parent["autonomyRestrictions"],
        json!([
            {"reason": "plan_mode", "cap": "read_only"},
            {"reason": "owner_cap", "cap": "auto"},
            {"reason": "parent_cap", "cap": "read_only"}
        ])
    );

    let blackbox = evaluate(
        &fx,
        json!({"provider": "codex", "surface": "session", "role": "blackbox", "autonomy": "full"}),
    )
    .await;
    assert_eq!(blackbox["allowed"], true);
    assert_eq!(blackbox["effectiveAutonomy"], "auto");
    assert_eq!(blackbox["requestedAutonomy"], "full");
    assert_eq!(blackbox["requestedAutonomySource"], "request");
    assert_eq!(
        blackbox["autonomyRestrictions"],
        json!([
            {"reason": "owner_cap", "cap": "auto"},
            {"reason": "blackbox_cap", "cap": "auto"}
        ])
    );

    let unattended_auto = evaluate(
        &fx,
        json!({"provider": "codex", "surface": "automation", "automationId": auto_id}),
    )
    .await;
    assert_eq!(unattended_auto["allowed"], true);
    assert_eq!(unattended_auto["effectiveAutonomy"], "supervised");
    assert_eq!(unattended_auto["requestedAutonomy"], "auto");
    assert_eq!(
        unattended_auto["requestedAutonomySource"],
        "automation_approved"
    );
    assert_eq!(
        unattended_auto["autonomyRestrictions"],
        json!([{"reason": "unattended_cap", "cap": "supervised"}])
    );

    let unattended_full = evaluate(
        &fx,
        json!({"provider": "codex", "surface": "automation", "autonomy": "full"}),
    )
    .await;
    assert_eq!(unattended_full["allowed"], true);
    assert_eq!(unattended_full["effectiveAutonomy"], "supervised");
    assert_eq!(unattended_full["requestedAutonomy"], "full");
    assert_eq!(unattended_full["requestedAutonomySource"], "request");
    assert_eq!(
        unattended_full["autonomyRestrictions"],
        json!([
            {"reason": "owner_cap", "cap": "auto"},
            {"reason": "unattended_cap", "cap": "supervised"}
        ])
    );

    let (status, snap_after) = fx.request(Method::GET, "/api/snapshot", None).await;
    assert_eq!(status, StatusCode::OK, "{snap_after}");
    assert_eq!(snap_after["seq"], snap_before["seq"]);
    assert_eq!(
        std::fs::read(&settings_path).expect("read settings after"),
        settings_before
    );

    let (status, cleared) = fx
        .request(
            Method::PATCH,
            &format!("/api/projects/{project_id}"),
            Some(json!({"autonomy": null})),
        )
        .await;
    assert_eq!(status, StatusCode::OK, "{cleared}");
    let inherited = evaluate(
        &fx,
        json!({"provider": "codex", "surface": "session", "projectId": project_id, "role": "worker"}),
    )
    .await;
    assert_eq!(inherited["allowed"], true);
    assert_eq!(inherited["effectiveAutonomy"], "auto");
    assert_eq!(inherited["requestedAutonomy"], "auto");
    assert_eq!(inherited["requestedAutonomySource"], "global_default");
    assert_eq!(inherited["autonomyRestrictions"], json!([]));

    fx.shutdown().await;
}
