use std::fs;
use std::time::Duration;

use af_desk_server::bot_chat_runner::resolve_bot_provider;
use af_desk_server::providers::SupportedProvider;
use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Install, call};

const BOT: &str = "/api/bots/bot-answer";
const WITH_LOGIN: (SupportedProvider, &str) = (SupportedProvider::Synthetic, "with-login-model");
const LOCAL: (SupportedProvider, &str) = (SupportedProvider::SyntheticLocal, "local-model");

fn harness(provider: SupportedProvider) -> &'static str {
    provider.provider_id().registration().bot_binding_harness
}

fn binding_id(provider: SupportedProvider) -> String {
    format!("bind-{}", provider.id())
}

async fn expect(port: u16, status: StatusCode, method: Method, path: &str, body: Value) -> Value {
    let (actual, response) = call(port, method, path, body).await;
    assert_eq!(actual, status, "{path}: {response}");
    response
}

async fn save_binding(port: u16, provider: SupportedProvider, model: &str) {
    expect(
        port,
        StatusCode::OK,
        Method::PUT,
        &format!("/api/bots/provider-bindings/{}", binding_id(provider)),
        json!({"harness": harness(provider), "model": model, "authMode": "none"}),
    )
    .await;
}

async fn create_bot(port: u16, extra: Value) -> Value {
    let mut request = json!({
        "botId": "bot-answer",
        "slug": "bot-answer",
        "displayName": "Answer Bot",
        "role": "researcher",
    });
    for (key, value) in extra.as_object().expect("object") {
        request[key] = value.clone();
    }
    expect(
        port,
        StatusCode::CREATED,
        Method::POST,
        "/api/bots",
        request,
    )
    .await;
    stored_bot(port).await
}

async fn stored_bot(port: u16) -> Value {
    expect(port, StatusCode::OK, Method::GET, BOT, Value::Null).await["bot"].clone()
}

async fn allow_both_models(port: u16) {
    let allowlist = [WITH_LOGIN, LOCAL].map(|(provider, model)| {
        json!({"provider": provider.id(), "model": model, "account": "default"})
    });
    expect(
        port,
        StatusCode::OK,
        Method::PATCH,
        "/api/settings",
        json!({"providers": {"allowlist": allowlist}}),
    )
    .await;
}

async fn ask(port: u16, install: &Install, earlier_answers: usize) -> Vec<String> {
    let _ = fs::remove_file(install.root.join("argv"));
    expect(
        port,
        StatusCode::CREATED,
        Method::POST,
        &format!("{BOT}/messages"),
        json!({"content": "hello"}),
    )
    .await;
    let deadline = tokio::time::Instant::now() + Duration::from_secs(10);
    loop {
        let chat = expect(
            port,
            StatusCode::OK,
            Method::GET,
            &format!("{BOT}/messages"),
            Value::Null,
        )
        .await;
        let answers: Vec<&Value> = chat["messages"]
            .as_array()
            .expect("messages")
            .iter()
            .filter(|row| row["role"] == "assistant" && row["isFinal"] == true)
            .collect();
        if answers.len() > earlier_answers {
            assert!(
                answers.iter().all(|row| row["content"] == "first answer"),
                "{chat}"
            );
            return install.turn_args();
        }
        assert!(tokio::time::Instant::now() < deadline, "no answer: {chat}");
        tokio::time::sleep(Duration::from_millis(25)).await;
    }
}

fn assert_model(args: &[String], model: &str) {
    assert!(
        args.windows(2).any(|pair| pair == ["--model", model]),
        "expected {model}: {args:?}"
    );
}

#[tokio::test]
async fn a_message_goes_to_the_bot_model_first_and_to_the_binding_without_one() {
    for ((chosen, chosen_model), (bound, bound_model)) in [(WITH_LOGIN, LOCAL), (LOCAL, WITH_LOGIN)]
    {
        let install = Install::existing_before_the_provider_was_registered(
            chosen,
            &format!("answer-order-{}", chosen.id()),
        );
        let srv = install.boot().await;
        let port = srv.port();
        allow_both_models(port).await;
        save_binding(port, bound, bound_model).await;
        let bot = create_bot(
            port,
            json!({
                "agentHarness": chosen.id(),
                "model": chosen_model,
                "bindingId": binding_id(bound),
            }),
        )
        .await;
        assert_eq!(bot["answeredBy"]["source"], "bot_model", "{bot}");
        assert_eq!(bot["answeredBy"]["provider"], chosen.id(), "{bot}");
        assert_model(&ask(port, &install, 0).await, chosen_model);

        let switched = expect(
            port,
            StatusCode::OK,
            Method::PUT,
            &format!("{BOT}/binding"),
            json!({
                "bindingId": binding_id(bound),
                "expectedBindingGeneration": 1,
                "clearBotModel": true,
            }),
        )
        .await;
        assert_eq!(
            switched["bot"]["answeredBy"],
            json!({
                "source": "binding",
                "provider": bound.id(),
                "providerLabel": bound.descriptor().display_name,
                "model": bound_model,
                "accountId": null,
            }),
            "{switched}"
        );
        assert_model(&ask(port, &install, 1).await, bound_model);

        srv.shutdown().await;
        let _ = fs::remove_dir_all(&install.root);
    }
}

#[tokio::test]
async fn every_registered_provider_is_shown_as_the_one_that_answers_through_its_binding() {
    for provider in SupportedProvider::ALL {
        let install = Install::existing_before_the_provider_was_registered(
            provider,
            &format!("answer-shown-{}", provider.id()),
        );
        let srv = install.boot().await;
        let port = srv.port();
        let bot = create_bot(port, json!({"writeMode": "workspace_write"})).await;
        assert_eq!(bot["answeredBy"]["source"], "default", "{bot}");
        assert_eq!(bot["answeredBy"]["provider"], "codex", "{bot}");

        save_binding(port, provider, "default").await;
        expect(
            port,
            StatusCode::OK,
            Method::PUT,
            &format!("{BOT}/binding"),
            json!({"bindingId": binding_id(provider), "expectedBindingGeneration": 1}),
        )
        .await;
        let answered_by = &stored_bot(port).await["answeredBy"];
        assert_eq!(answered_by["source"], "binding", "{answered_by}");
        assert_eq!(answered_by["provider"], provider.id(), "{answered_by}");
        assert_eq!(
            answered_by["providerLabel"],
            provider.descriptor().display_name,
            "{answered_by}"
        );
        srv.shutdown().await;
        let _ = fs::remove_dir_all(&install.root);
    }
}

#[tokio::test]
async fn a_provider_seen_for_the_first_time_answers_through_a_binding_without_an_account() {
    let install = Install::existing_before_the_provider_was_registered(
        SupportedProvider::Synthetic,
        "no-account",
    );
    let srv = install.boot().await;
    let port = srv.port();
    allow_both_models(port).await;
    create_bot(port, json!({"writeMode": "workspace_write"})).await;

    let mut generation = 1;
    for (provider, model) in [WITH_LOGIN, LOCAL] {
        for auth_mode in ["none", "host_cli_login"] {
            let binding_id = format!("{}-{auth_mode}", binding_id(provider));
            expect(
                port,
                StatusCode::OK,
                Method::PUT,
                &format!("/api/bots/provider-bindings/{binding_id}"),
                json!({"harness": harness(provider), "model": model, "authMode": auth_mode}),
            )
            .await;
            let switch = json!({
                "bindingId": binding_id,
                "expectedBindingGeneration": generation,
            });
            let told = expect(
                port,
                StatusCode::OK,
                Method::POST,
                &format!("{BOT}/binding/preview"),
                switch.clone(),
            )
            .await;
            for change in told["answerChanges"].as_array().expect("changes") {
                assert_eq!(change["blocked"], Value::Null, "{binding_id}: {told}");
            }
            expect(
                port,
                StatusCode::OK,
                Method::PUT,
                &format!("{BOT}/binding"),
                switch,
            )
            .await;
            generation += 1;
            assert_eq!(
                stored_bot(port).await["answeredBy"],
                json!({
                    "source": "binding",
                    "provider": provider.id(),
                    "providerLabel": provider.descriptor().display_name,
                    "model": model,
                    "accountId": null,
                }),
                "{binding_id}"
            );
        }
    }

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&install.root);
}

#[tokio::test]
async fn a_preview_names_the_change_and_the_reason_a_bot_could_not_answer_without_saving() {
    let install =
        Install::existing_before_the_provider_was_registered(SupportedProvider::Synthetic, "tell");
    let srv = install.boot().await;
    let port = srv.port();
    save_binding(port, SupportedProvider::Agy, "default").await;
    save_binding(port, SupportedProvider::Synthetic, "default").await;
    let created = create_bot(port, json!({"writeMode": "read_only"})).await;

    for (provider, blocked) in [
        (SupportedProvider::Agy, json!("read_only_unsupported")),
        (SupportedProvider::Synthetic, Value::Null),
    ] {
        let told = expect(
            port,
            StatusCode::OK,
            Method::POST,
            &format!("{BOT}/binding/preview"),
            json!({"bindingId": binding_id(provider), "expectedBindingGeneration": 1}),
        )
        .await;
        let change = &told["answerChanges"][0];
        assert_eq!(change["botId"], "bot-answer", "{told}");
        assert_eq!(change["displayName"], "Answer Bot", "{told}");
        assert_eq!(change["before"]["provider"], "codex", "{told}");
        assert_eq!(change["after"]["provider"], provider.id(), "{told}");
        assert_eq!(change["blocked"]["code"], blocked, "{told}");
        assert_eq!(stored_bot(port).await, created, "a preview saves nothing");
    }

    let binding_path = format!(
        "/api/bots/provider-bindings/{}",
        binding_id(SupportedProvider::Synthetic)
    );
    expect(
        port,
        StatusCode::OK,
        Method::PUT,
        &format!("{BOT}/binding"),
        json!({
            "bindingId": binding_id(SupportedProvider::Synthetic),
            "expectedBindingGeneration": 1,
        }),
    )
    .await;
    let bound = stored_bot(port).await;
    let next = json!({
        "harness": harness(SupportedProvider::Synthetic),
        "model": "not-in-the-allowlist",
        "authMode": "none",
    });
    let told = expect(
        port,
        StatusCode::OK,
        Method::POST,
        &format!("{binding_path}/preview"),
        next.clone(),
    )
    .await;
    assert_eq!(
        told["answerChanges"][0]["blocked"]["code"], "model_not_allowed",
        "{told}"
    );
    assert_eq!(stored_bot(port).await, bound, "a preview saves nothing");
    expect(port, StatusCode::OK, Method::PUT, &binding_path, next).await;
    let mut expected = told["answerChanges"][0]["after"].clone();
    expected["error"] = told["answerChanges"][0]["blocked"].clone();
    assert_eq!(stored_bot(port).await["answeredBy"], expected);

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&install.root);
}

#[tokio::test]
async fn a_bot_is_told_that_the_account_of_its_binding_is_off_before_and_after_the_switch() {
    for provider in SupportedProvider::ALL {
        let install = Install::existing_before_the_provider_was_registered(
            provider,
            &format!("answer-account-{}", provider.id()),
        );
        let account_id = format!("acc-answer-{}", provider.id());
        let db = install.open_db();
        db.create_provider_account(&json!({
            "id": account_id,
            "providerKind": provider.id(),
            "label": "Answer Account",
            "authMode": "api_key",
        }))
        .expect("create account");
        db.close().expect("close db");
        let srv = install.boot().await;
        let port = srv.port();
        expect(
            port,
            StatusCode::OK,
            Method::PUT,
            &format!("/api/bots/provider-bindings/{}", binding_id(provider)),
            json!({
                "harness": harness(provider),
                "model": "default",
                "authMode": "vault_ref",
                "vaultRef": format!("vault:provider_account_{account_id}"),
                "accountId": account_id,
            }),
        )
        .await;
        create_bot(port, json!({"writeMode": "workspace_write"})).await;
        let switch = json!({
            "bindingId": binding_id(provider),
            "expectedBindingGeneration": 1,
            "clearBotModel": true,
        });

        for (enabled, off) in [(true, false), (false, true)] {
            expect(
                port,
                StatusCode::OK,
                Method::PATCH,
                &format!("/api/provider-accounts/{account_id}"),
                json!({"enabled": enabled}),
            )
            .await;
            let told = expect(
                port,
                StatusCode::OK,
                Method::POST,
                &format!("{BOT}/binding/preview"),
                switch.clone(),
            )
            .await;
            let change = &told["answerChanges"][0];
            assert_eq!(change["after"]["accountId"], account_id, "{told}");
            assert_eq!(
                change["blocked"]["code"] == "account_unavailable",
                off,
                "{} enabled={enabled}: {told}",
                provider.id()
            );
        }

        expect(
            port,
            StatusCode::OK,
            Method::PUT,
            &format!("{BOT}/binding"),
            switch,
        )
        .await;
        let answered_by = &stored_bot(port).await["answeredBy"];
        assert_eq!(answered_by["provider"], provider.id(), "{answered_by}");
        assert_eq!(
            answered_by["error"]["code"], "account_unavailable",
            "{answered_by}"
        );
        srv.shutdown().await;
        let _ = fs::remove_dir_all(&install.root);
    }
}

#[tokio::test]
async fn a_binding_nobody_can_answer_with_is_refused_with_its_reason() {
    let install = Install::existing_before_the_provider_was_registered(
        SupportedProvider::Synthetic,
        "refuse",
    );
    let srv = install.boot().await;
    let port = srv.port();
    expect(
        port,
        StatusCode::OK,
        Method::PUT,
        "/api/bots/provider-bindings/bind-ollama",
        json!({"harness": "ollama", "model": "llama-3", "authMode": "none"}),
    )
    .await;
    let created = create_bot(port, json!({})).await;

    for (method, path) in [
        (Method::POST, format!("{BOT}/binding/preview")),
        (Method::PUT, format!("{BOT}/binding")),
    ] {
        let refused = expect(
            port,
            StatusCode::CONFLICT,
            method,
            &path,
            json!({"bindingId": "bind-ollama", "expectedBindingGeneration": 1}),
        )
        .await;
        assert_eq!(refused["error"]["code"], "binding_has_no_chat", "{refused}");
        let message = refused["error"]["message"].as_str().expect("message");
        assert!(message.contains("ollama"), "{message}");
        assert_eq!(stored_bot(port).await, created, "{path} saved something");
    }

    srv.shutdown().await;
    let _ = fs::remove_dir_all(&install.root);
}

#[test]
fn an_upgraded_bot_is_answered_by_the_model_that_answered_it_before() {
    let migration = fs::read_to_string(
        af_desk_db::test_support::migrations_dir()
            .join("20261223060000_bot_model_before_binding_answers/migration.sql"),
    )
    .expect("read migration");
    for provider in SupportedProvider::ALL {
        let install = Install::existing_before_the_provider_was_registered(
            provider,
            &format!("answer-upgrade-{}", provider.id()),
        );
        let db = install.open_db();
        for bot_id in ["unbound", "bound"] {
            db.create_bot(&json!({"botId": bot_id, "slug": bot_id, "displayName": bot_id}))
                .expect("create bot");
        }
        db.upsert_provider_binding(
            &binding_id(provider),
            &json!({"harness": harness(provider), "model": "m1", "authMode": "none"}),
        )
        .expect("save binding");
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE bots SET binding_id = ?1 WHERE bot_id = 'bound'",
                [binding_id(provider)],
            )?;
            Ok(())
        })
        .expect("attach the binding as an older server did");
        let answered_before = resolve_bot_provider(&db, "unbound").expect("default");
        assert_ne!(
            resolve_bot_provider(&db, "bound").expect("binding"),
            answered_before,
            "{}: the binding would change the answer",
            provider.id()
        );

        db.with_conn(|conn| Ok(conn.execute_batch(&migration)?))
            .expect("run the migration");
        assert_eq!(
            resolve_bot_provider(&db, "bound").expect("bot model"),
            answered_before,
            "{}",
            provider.id()
        );
        drop(db);
        let _ = fs::remove_dir_all(&install.root);
    }
}

#[tokio::test]
async fn a_bot_whose_model_cannot_be_read_is_told_so_until_a_binding_replaces_it() {
    let (provider, model) = LOCAL;
    let install = Install::existing_before_the_provider_was_registered(provider, "answer-unread");
    let srv = install.boot().await;
    let port = srv.port();
    allow_both_models(port).await;
    save_binding(port, provider, model).await;
    create_bot(
        port,
        json!({"bindingId": binding_id(provider), "writeMode": "workspace_write"}),
    )
    .await;
    srv.shutdown().await;
    let db = install.open_db();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT OR REPLACE INTO desk_flags (key, value, updated_at) \
             VALUES ('bot_provider_pref:bot-answer', 'not json', 1)",
            [],
        )?;
        Ok(())
    })
    .expect("damage the stored bot model");
    db.close().expect("close db");

    let srv = install.boot().await;
    let port = srv.port();
    let answered_by = stored_bot(port).await["answeredBy"].clone();
    assert_eq!(answered_by["source"], "bot_model", "{answered_by}");
    assert_eq!(answered_by["provider"], Value::Null, "{answered_by}");
    assert_eq!(
        answered_by["error"]["code"], "bot_model_unreadable",
        "{answered_by}"
    );

    expect(
        port,
        StatusCode::OK,
        Method::PUT,
        &format!("{BOT}/binding"),
        json!({
            "bindingId": binding_id(provider),
            "expectedBindingGeneration": 1,
            "clearBotModel": true,
        }),
    )
    .await;
    let answered_by = stored_bot(port).await["answeredBy"].clone();
    assert_eq!(answered_by["source"], "binding", "{answered_by}");
    assert_eq!(answered_by["provider"], provider.id(), "{answered_by}");
    assert!(answered_by["error"].is_null(), "{answered_by}");
    srv.shutdown().await;
    let _ = fs::remove_dir_all(&install.root);
}
