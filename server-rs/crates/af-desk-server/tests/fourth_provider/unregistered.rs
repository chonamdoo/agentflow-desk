use af_desk_server::providers::SupportedProvider;
use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Install, by, call};

const UNREGISTERED: &str = "never-registered";

#[tokio::test]
async fn an_unregistered_provider_is_refused_by_name_and_never_replaced_by_a_registered_one() {
    let install = Install::existing_before_the_provider_was_registered(
        SupportedProvider::Synthetic,
        "unregistered",
    );
    let srv = install.boot().await;

    let (_, snapshot) = call(srv.port(), Method::GET, "/api/snapshot", Value::Null).await;
    assert!(by(&snapshot["providers"], |row| row["id"] == UNREGISTERED).is_none());
    assert_eq!(
        install.first_turn(srv.port(), UNREGISTERED).await,
        Err((StatusCode::BAD_REQUEST, json!("unknown_provider")))
    );
    let (status, refused) = call(
        srv.port(),
        Method::POST,
        &format!("/api/setup/login/{UNREGISTERED}"),
        json!({}),
    )
    .await;
    assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
    assert_eq!(refused["error"]["code"], "unknown_tool", "{refused}");
    assert_eq!(refused["error"]["message"], "Unknown tool", "{refused}");
    assert!(!install.root.join("argv").exists());

    srv.shutdown().await;
    let _ = std::fs::remove_dir_all(&install.root);
}
