#![forbid(unsafe_code)]

pub mod common {
    pub mod fake_provider;
    pub mod sandbox_env;
}

use common::sandbox_env::SandboxHarness;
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
            Some(json!({"provider":"codex","role":"explorer"})),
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
