use std::fs;
use std::time::Duration;

use af_desk_server::providers::SupportedProvider;
use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Install, by, call};

const NEWLY_REGISTERED: [SupportedProvider; 2] = [
    SupportedProvider::Synthetic,
    SupportedProvider::SyntheticLocal,
];

async fn create_bot(port: u16, provider: SupportedProvider, binding_id: Option<&str>) {
    let mut request = json!({
        "botId": "bot-new",
        "slug": "bot-new",
        "displayName": "New Bot",
        "role": "researcher",
        "agentHarness": provider.id(),
    });
    if let Some(binding_id) = binding_id {
        request["bindingId"] = json!(binding_id);
    }
    let (status, bot) = call(port, Method::POST, "/api/bots", request).await;
    assert_eq!(status, StatusCode::CREATED, "{}: {bot}", provider.id());
}

async fn bot_answer(port: u16) -> Value {
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let (status, chat) =
            call(port, Method::GET, "/api/bots/bot-new/messages", Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{chat}");
        if let Some(answer) = by(&chat["messages"], |row| {
            row["role"] == "assistant" && row["isFinal"] == true
        }) {
            return answer.clone();
        }
        assert!(tokio::time::Instant::now() < deadline, "no answer: {chat}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

#[tokio::test]
async fn a_binding_of_a_newly_registered_provider_is_saved_and_kept_after_a_restart() {
    for provider in NEWLY_REGISTERED {
        let harness = provider.provider_id().registration().bot_binding_harness;
        let install = Install::existing_before_the_provider_was_registered(
            provider,
            &format!("binding-{}", provider.id()),
        );
        let srv = install.boot().await;
        let (status, saved) = call(
            srv.port(),
            Method::PUT,
            "/api/bots/provider-bindings/bind-new",
            json!({"harness": harness, "model": "default", "authMode": "none"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{harness}: {saved}");
        create_bot(srv.port(), provider, Some("bind-new")).await;
        srv.shutdown().await;

        let srv = install.boot().await;
        let (_, listed) = call(
            srv.port(),
            Method::GET,
            "/api/bots/provider-bindings",
            Value::Null,
        )
        .await;
        let binding = by(&listed["bindings"], |row| row["bindingId"] == "bind-new");
        assert_eq!(
            binding.map(|row| &row["harness"]),
            Some(&json!(harness)),
            "{listed}"
        );
        let (status, prepared) = call(
            srv.port(),
            Method::POST,
            "/api/bots/bot-new/turns/prepare",
            json!({"turnKey": "turn-after-restart"}),
        )
        .await;
        assert_eq!(status, StatusCode::OK, "{harness}: {prepared}");
        assert_eq!(
            prepared["binding"]["harness"], harness,
            "{harness}: {prepared}"
        );
        srv.shutdown().await;
        let _ = fs::remove_dir_all(&install.root);
    }
}

#[tokio::test]
async fn a_bot_set_to_a_newly_registered_provider_answers_without_a_binding() {
    for provider in NEWLY_REGISTERED {
        let install = Install::existing_before_the_provider_was_registered(
            provider,
            &format!("bot-{}", provider.id()),
        );
        let srv = install.boot().await;
        create_bot(srv.port(), provider, None).await;
        let (status, sent) = call(
            srv.port(),
            Method::POST,
            "/api/bots/bot-new/messages",
            json!({"content": "hello"}),
        )
        .await;
        assert_eq!(status, StatusCode::CREATED, "{}: {sent}", provider.id());
        let answer = bot_answer(srv.port()).await;
        assert_eq!(
            answer["content"],
            "first answer",
            "{}: {answer}",
            provider.id()
        );
        assert!(!install.turn_args().is_empty(), "{}", provider.id());
        srv.shutdown().await;
        let _ = fs::remove_dir_all(&install.root);
    }
}
