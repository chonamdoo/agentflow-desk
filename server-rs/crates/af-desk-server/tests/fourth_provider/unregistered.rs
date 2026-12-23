use af_desk_server::providers::SupportedProvider;
use http::{Method, StatusCode};
use serde_json::{Value, json};

use super::{Install, by, call};

const UNREGISTERED: &str = "never-registered";
const RETIRED: [&str; 2] = ["cursor", "gemini"];
const NEW: SupportedProvider = SupportedProvider::Synthetic;

async fn create(port: u16, install: &Install, body: Value) -> (StatusCode, Value) {
    let mut input = json!({ "cwd": install.root.join("repo").display().to_string() });
    for (key, value) in body.as_object().expect("object body") {
        input[key] = value.clone();
    }
    call(port, Method::POST, "/api/sessions", input).await
}

fn stored_sessions(install: &Install) -> i64 {
    install
        .open_db()
        .with_conn(
            |conn| Ok(conn.query_row("SELECT COUNT(*) FROM sessions", [], |row| row.get(0))?),
        )
        .expect("count sessions")
}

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

#[tokio::test]
async fn every_registered_provider_starts_a_session_and_no_other_name_leaves_one_behind() {
    let install = Install::existing_before_the_provider_was_registered(NEW, "retired-create");
    let srv = install.boot().await;

    for provider in SupportedProvider::ALL {
        let (status, created) =
            create(srv.port(), &install, json!({ "provider": provider.id() })).await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        assert_eq!(created["session"]["provider"], provider.id(), "{created}");
    }
    let before = stored_sessions(&install);
    for name in RETIRED.into_iter().chain([UNREGISTERED]) {
        assert_eq!(
            install.first_turn(srv.port(), name).await,
            Err((StatusCode::BAD_REQUEST, json!("unknown_provider"))),
            "{name}"
        );
    }
    assert_eq!(stored_sessions(&install), before);
    assert!(!install.root.join("argv").exists());

    srv.shutdown().await;
    let _ = std::fs::remove_dir_all(&install.root);
}

#[tokio::test]
async fn stored_sessions_and_settings_of_a_retired_provider_stay_readable_but_start_nothing_new() {
    let install = Install::existing_before_the_provider_was_registered(NEW, "retired-stored");
    let srv = install.boot().await;
    let mut stored = Vec::new();
    for retired in RETIRED {
        let (status, created) = create(srv.port(), &install, json!({ "provider": NEW.id() })).await;
        assert_eq!(status, StatusCode::CREATED, "{created}");
        let sid = created["sessionId"]
            .as_str()
            .expect("sessionId")
            .to_string();
        stored.push((retired, sid));
    }
    srv.shutdown().await;
    let db = install.open_db();
    db.with_conn(|conn| {
        for (retired, sid) in &stored {
            conn.execute(
                "UPDATE sessions SET provider = ?2 WHERE id = ?1",
                af_desk_db::rusqlite::params![sid, retired],
            )?;
        }
        Ok(())
    })
    .expect("store retired sessions");
    drop(db);

    let srv = install.boot().await;
    let port = srv.port();
    let (status, saved) = call(
        port,
        Method::PATCH,
        "/api/settings",
        json!({ "providers": { "default": RETIRED[0], "disabled": RETIRED } }),
    )
    .await;
    assert_eq!(status, StatusCode::OK, "{saved}");

    for (retired, sid) in &stored {
        let path = format!("/api/sessions/{sid}");
        let (status, renamed) = call(port, Method::PATCH, &path, json!({ "title": "kept" })).await;
        assert_eq!(status, StatusCode::OK, "{renamed}");
        let (status, read) =
            call(port, Method::GET, &format!("{path}/snapshot"), Value::Null).await;
        assert_eq!(status, StatusCode::OK, "{read}");
        assert_eq!(read["session"]["provider"], *retired, "{read}");
        assert_eq!(read["session"]["title"], "kept", "{read}");

        let before = stored_sessions(&install);
        for (action, body) in [
            ("fork", json!({})),
            ("side-chat", json!({})),
            ("side-chat", json!({ "question": "why?" })),
            (
                "switch-account",
                json!({ "accountId": "acc", "model": "default", "startNewSession": true }),
            ),
        ] {
            let (status, refused) =
                call(port, Method::POST, &format!("{path}/{action}"), body).await;
            assert_eq!(status, StatusCode::BAD_REQUEST, "{action}: {refused}");
            assert_eq!(refused["error"]["code"], "unknown_provider", "{refused}");
        }
        assert_eq!(stored_sessions(&install), before);

        let (status, moved) =
            call(port, Method::PATCH, &path, json!({ "provider": NEW.id() })).await;
        assert_eq!(status, StatusCode::OK, "{moved}");
        assert_eq!(moved["provider"], NEW.id(), "{moved}");
        let (status, refused) =
            call(port, Method::PATCH, &path, json!({ "provider": retired })).await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{refused}");
        assert_eq!(refused["error"]["code"], "unknown_provider", "{refused}");
    }

    let (status, created) = create(port, &install, json!({})).await;
    assert_eq!(status, StatusCode::CREATED, "{created}");
    assert_eq!(created["session"]["provider"], "claude", "{created}");
    let (_, settings) = call(port, Method::GET, "/api/settings", Value::Null).await;
    assert_eq!(settings["providers"]["default"], RETIRED[0], "{settings}");
    assert_eq!(
        settings["providers"]["disabled"],
        json!(RETIRED),
        "{settings}"
    );

    srv.shutdown().await;
    let _ = std::fs::remove_dir_all(&install.root);
}
