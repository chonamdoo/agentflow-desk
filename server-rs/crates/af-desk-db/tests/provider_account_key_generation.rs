#![forbid(unsafe_code)]

use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::DeskDb;
use serde_json::json;

fn open_db(label: &str) -> DeskDb {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-db-key-generation-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    DeskDb::open(
        &dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db")
}

fn direct_input(id: &str) -> serde_json::Value {
    json!({
        "id": id,
        "providerKind": "openai-responses",
        "label": "Direct",
        "authMode": "api_key",
        "vaultSecretRef": format!("vault:provider.{id}.apiKey"),
    })
}

#[test]
fn key_generation_counts_every_key_event_and_survives_account_deletion() {
    let db = open_db("lifecycle");
    assert_eq!(db.provider_account_key_generation("acct").expect("read"), 0);

    db.create_provider_account_with_key(&direct_input("acct"))
        .expect("create");
    assert_eq!(db.provider_account_key_generation("acct").expect("read"), 1);

    db.update_provider_account_for_actor("acct", &json!({"label": "Renamed"}), None)
        .expect("label only");
    assert_eq!(db.provider_account_key_generation("acct").expect("read"), 1);

    db.update_provider_account_with_key_rotation("acct", &json!({"enabled": false}), None)
        .expect("rotate");
    assert_eq!(db.provider_account_key_generation("acct").expect("read"), 2);

    db.delete_provider_account_revoking_key("acct")
        .expect("revoke");
    assert!(db.get_provider_account("acct").is_err());
    assert_eq!(db.provider_account_key_generation("acct").expect("read"), 3);

    db.create_provider_account_with_key(&direct_input("acct"))
        .expect("register again");
    assert_eq!(db.provider_account_key_generation("acct").expect("read"), 4);
}

#[test]
fn plain_account_lifecycle_never_touches_key_generations() {
    let db = open_db("plain");
    let created = db
        .create_provider_account(&json!({"providerKind": "claude", "label": "Plain"}))
        .expect("create");
    let id = created["id"].as_str().expect("id").to_string();
    db.delete_provider_account(&id).expect("delete");
    assert_eq!(db.provider_account_key_generation(&id).expect("read"), 0);
}

#[test]
fn failed_registration_leaves_no_generation_row() {
    let db = open_db("rollback");
    db.create_provider_account_with_key(&direct_input("dup"))
        .expect("create");
    assert!(
        db.create_provider_account_with_key(&direct_input("dup"))
            .is_err()
    );
    assert_eq!(db.provider_account_key_generation("dup").expect("read"), 1);
}
