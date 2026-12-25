#![forbid(unsafe_code)]

#[path = "../support/child_server.rs"]
mod child_server;

use child_server::ChildServer;
use http::{Method, StatusCode};
use serde_json::{Value, json};

const NODE_ID: &str = "node-boff";
const PROJECT_ID: &str = "proj-boff";
const PLAN_ID: &str = "plan-boff";

async fn pair_and_register_node(server: &ChildServer) -> String {
    let code = server.issue_pair_code(NODE_ID, PROJECT_ID).await;
    let (st, exchanged) = server
        .send(
            Method::POST,
            "/api/auth/pair/exchange",
            None,
            Some(json!({
                "code": code,
                "deviceName": NODE_ID,
                "scope": "qa:node"
            })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "qa:node exchange: {exchanged}");
    let token = exchanged["sessionToken"]
        .as_str()
        .expect("qa node token")
        .to_string();
    let (st, registered) = server
        .send(
            Method::POST,
            "/api/qa-node/register",
            Some(&token),
            Some(json!({ "simulators": [{ "platform": "android", "udidOrAvd": "emu-boff" }] })),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "qa:node register: {registered}");
    token
}

async fn claim_once(class_b_off: bool) -> Value {
    let tag = if class_b_off { "off" } else { "on" };
    let server = ChildServer::start(tag, class_b_off).await;
    let token = pair_and_register_node(&server).await;
    server.dispatch_oncall_repro(PLAN_ID, PROJECT_ID, NODE_ID);
    let (st, claimed) = server
        .send(
            Method::POST,
            "/api/qa-node/claim",
            Some(&token),
            Some(json!({})),
        )
        .await;
    assert_eq!(st, StatusCode::OK, "claim ({tag}): {claimed}");
    claimed
}

#[tokio::test]
async fn class_b_off_claim_route_hides_oncall_repro_jobs_from_the_target_node() {
    let enabled = claim_once(false).await;
    assert_eq!(
        enabled["job"]["requestId"],
        format!("oncall-{PLAN_ID}"),
        "with Class B on, the target node claims the oncall repro job: {enabled}"
    );

    let disabled = claim_once(true).await;
    assert!(
        disabled["job"].is_null(),
        "AFDESK_B_OFF=1 must add excludeOncallRepro on /api/qa-node/claim: {disabled}"
    );
}
