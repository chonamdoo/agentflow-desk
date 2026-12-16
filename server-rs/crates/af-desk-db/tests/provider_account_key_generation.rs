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

    db.create_provider_account_with_key(&direct_input("acct"), "reg-1")
        .expect("create");
    assert_eq!(db.provider_account_key_generation("acct").expect("read"), 1);

    db.update_provider_account_for_actor("acct", &json!({"label": "Renamed"}), None)
        .expect("label only");
    assert_eq!(db.provider_account_key_generation("acct").expect("read"), 1);

    db.update_provider_account_with_key_rotation("acct", &json!({"enabled": false}), None, "reg-2")
        .expect("rotate");
    assert_eq!(db.provider_account_key_generation("acct").expect("read"), 2);

    db.delete_provider_account_revoking_key("acct")
        .expect("revoke");
    assert!(db.get_provider_account("acct").is_err());
    assert_eq!(db.provider_account_key_generation("acct").expect("read"), 3);

    db.create_provider_account_with_key(&direct_input("acct"), "reg-1")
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
    db.create_provider_account_with_key(&direct_input("dup"), "reg-d")
        .expect("create");
    assert!(
        db.create_provider_account_with_key(&direct_input("dup"), "reg-d")
            .is_err()
    );
    assert_eq!(db.provider_account_key_generation("dup").expect("read"), 1);
}

#[test]
fn registration_ids_follow_create_and_rotation_and_only_live_accounts_are_listed() {
    let db = open_db("registrations");
    db.create_provider_account_with_key(&direct_input("acct"), "reg-1")
        .expect("create");
    assert_eq!(
        db.provider_account_key_registrations()
            .expect("registrations")
            .get("acct")
            .map(String::as_str),
        Some("reg-1")
    );
    db.update_provider_account_with_key_rotation(
        "acct",
        &json!({"label": "Renamed"}),
        None,
        "reg-2",
    )
    .expect("rotate");
    assert_eq!(
        db.provider_account_key_registrations()
            .expect("registrations")
            .get("acct")
            .map(String::as_str),
        Some("reg-2")
    );
    db.delete_provider_account_revoking_key("acct")
        .expect("revoke");
    db.create_provider_account(&json!({"id": "acct", "providerKind": "claude", "label": "Plain"}))
        .expect("plain account reuses the id");
    assert!(
        db.provider_account_key_registrations()
            .expect("registrations")
            .is_empty()
    );
    assert_eq!(db.provider_account_key_generation("acct").expect("read"), 3);
    db.delete_provider_account("acct").expect("delete plain");
    db.create_provider_account_with_key(&direct_input("acct"), "reg-3")
        .expect("register again");
    assert_eq!(
        db.provider_account_key_registrations()
            .expect("registrations")
            .get("acct")
            .map(String::as_str),
        Some("reg-3")
    );
}

#[test]
fn database_with_the_generation_table_from_the_first_release_gets_the_registration_column() {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let root = std::env::temp_dir().join(format!(
        "af-desk-db-key-registration-upgrade-{}-{nanos}",
        std::process::id()
    ));
    let migrations = root.join("migrations");
    fs::create_dir_all(&migrations).expect("mkdir");
    for entry in fs::read_dir(af_desk_db::test_support::migrations_dir()).expect("read") {
        let entry = entry.expect("entry");
        let name = entry.file_name().to_string_lossy().to_string();
        if name.ends_with("_provider_account_key_registration_ids") || !entry.path().is_dir() {
            continue;
        }
        let target = migrations.join(&name);
        fs::create_dir_all(&target).expect("mkdir migration");
        fs::copy(
            entry.path().join("migration.sql"),
            target.join("migration.sql"),
        )
        .expect("copy");
    }
    let db_path = root.join("agentflow.db");
    drop(DeskDb::open(&db_path, Some(&migrations)).expect("open with the first release schema"));

    let db = DeskDb::open(&db_path, Some(&af_desk_db::test_support::migrations_dir()))
        .expect("reopen with current migrations");
    db.create_provider_account_with_key(&direct_input("upgraded"), "reg-up")
        .expect("create after upgrade");
    assert_eq!(
        db.provider_account_key_registrations()
            .expect("registrations")
            .get("upgraded")
            .map(String::as_str),
        Some("reg-up")
    );
}
