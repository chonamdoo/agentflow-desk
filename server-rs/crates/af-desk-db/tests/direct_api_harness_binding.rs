#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::{DbError, DeskDb};
use rusqlite::{Connection, params};
use serde_json::json;

const DIRECT_HARNESSES: [&str; 3] = [
    "anthropic-messages",
    "openai-responses",
    "google-generate-content",
];

const LEGACY_HARNESSES: [&str; 10] = [
    "claude-code",
    "codex",
    "agy",
    "gemini",
    "grok",
    "ollama",
    "lmstudio",
    "acp",
    "openai-compat",
    "http-media",
];

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-db-direct-api-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn binding_count(db: &DeskDb) -> i64 {
    db.with_conn(|conn| {
        Ok(conn.query_row("SELECT COUNT(*) FROM provider_bindings", [], |r| r.get(0))?)
    })
    .expect("count bindings")
}

fn insert_binding(conn: &Connection, id: &str, harness: &str) -> rusqlite::Result<usize> {
    let (endpoint, adapter) = match harness {
        "openai-compat" => (Some("http://127.0.0.1:9001"), None),
        "http-media" => (Some("http://127.0.0.1:9002"), Some("fake-media")),
        "ollama" | "lmstudio" | "acp" => (Some("http://127.0.0.1:9003"), None),
        _ => (None, None),
    };
    conn.execute(
        "INSERT INTO provider_bindings (binding_id, harness, model, auth_mode, vault_ref, endpoint, adapter) \
         VALUES (?1, ?2, 'model-x', 'none', NULL, ?3, ?4)",
        params![id, harness, endpoint, adapter],
    )
}

fn copy_migrations_without(skip_suffix: &str, dest: &Path) {
    let src = af_desk_db::test_support::migrations_dir();
    for entry in fs::read_dir(&src).expect("read migrations") {
        let entry = entry.expect("entry");
        let name = entry.file_name().to_string_lossy().to_string();
        if name.ends_with(skip_suffix) || !entry.path().is_dir() {
            continue;
        }
        let target = dest.join(&name);
        fs::create_dir_all(&target).expect("mkdir migration");
        let sql = entry.path().join("migration.sql");
        if sql.is_file() {
            fs::copy(&sql, target.join("migration.sql")).expect("copy migration.sql");
        }
    }
}

#[test]
fn write_function_refuses_direct_api_harness_and_writes_no_row() {
    let db =
        DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("open db");
    for harness in DIRECT_HARNESSES {
        let err = db
            .upsert_provider_binding(
                "bind-direct",
                &json!({
                    "harness": harness,
                    "model": "explicit-model",
                    "authMode": "vault_ref",
                    "vaultRef": "vault:provider.direct.apiKey"
                }),
            )
            .expect_err("direct harness must be refused");
        match err {
            DbError::InvalidInput { code, .. } => assert_eq!(code, "unsupported_harness"),
            other => panic!("unexpected error for {harness}: {other:?}"),
        }
        let err = db
            .upsert_provider_binding_as(
                "bind-direct",
                &json!({"harness": format!(" {harness} "), "model": "explicit-model"}),
                Some("mobile:standard"),
            )
            .expect_err("trimmed direct harness must be refused");
        assert!(matches!(err, DbError::InvalidInput { .. }), "{err:?}");
    }
    assert_eq!(binding_count(&db), 0);

    db.upsert_provider_binding(
        "bind-legacy",
        &json!({"harness": "codex", "model": "gpt-5"}),
    )
    .expect("legacy harness still accepted");
    assert_eq!(binding_count(&db), 1);
}

#[test]
fn check_constraint_accepts_thirteen_harness_ids_and_rejects_others() {
    let db =
        DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("open db");
    db.with_conn(|conn| {
        for harness in LEGACY_HARNESSES.iter().chain(DIRECT_HARNESSES.iter()) {
            insert_binding(conn, &format!("bind-{harness}"), harness)
                .unwrap_or_else(|e| panic!("{harness} must satisfy CHECK: {e}"));
        }
        for rejected in ["opencode", "omp", "pi", "anthropic", "OpenAI-Responses", ""] {
            let err = insert_binding(conn, "bind-rejected", rejected)
                .expect_err("harness outside the 13 ids must violate CHECK");
            assert!(
                err.to_string().contains("provider_bindings_harness_chk"),
                "{rejected}: {err}"
            );
        }
        Ok(())
    })
    .expect("with_conn");
    assert_eq!(binding_count(&db), 13);
}

#[test]
fn check_constraint_keeps_endpoint_adapter_and_vault_rules_for_direct_ids() {
    let db =
        DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("open db");
    db.with_conn(|conn| {
        let with_endpoint = conn.execute(
            "INSERT INTO provider_bindings (binding_id, harness, model, auth_mode, endpoint) \
             VALUES ('b-ep', 'openai-responses', 'm', 'none', 'https://api.example.test')",
            [],
        );
        assert!(with_endpoint.is_err());
        let with_adapter = conn.execute(
            "INSERT INTO provider_bindings (binding_id, harness, model, auth_mode, adapter) \
             VALUES ('b-ad', 'anthropic-messages', 'm', 'none', 'fake')",
            [],
        );
        assert!(with_adapter.is_err());
        let vault_without_ref = conn.execute(
            "INSERT INTO provider_bindings (binding_id, harness, model, auth_mode) \
             VALUES ('b-v', 'google-generate-content', 'm', 'vault_ref')",
            [],
        );
        assert!(vault_without_ref.is_err());
        Ok(())
    })
    .expect("with_conn");
    assert_eq!(binding_count(&db), 0);
}

#[test]
fn migration_preserves_existing_bindings_references_and_account_links() {
    let root = unique_temp_dir("migration");
    let partial = root.join("partial");
    fs::create_dir_all(&partial).expect("mkdir partial");
    copy_migrations_without("_direct_api_harness_ids", &partial);
    let db_path = root.join("agentflow.db");

    {
        let db = DeskDb::open(&db_path, Some(&partial)).expect("open pre-migration db");
        db.with_conn(|conn| {
            let before = insert_binding(conn, "bind-direct-early", "anthropic-messages");
            assert!(before.is_err(), "pre-migration CHECK must reject direct ids");
            for harness in LEGACY_HARNESSES {
                insert_binding(conn, &format!("bind-{harness}"), harness)
                    .unwrap_or_else(|e| panic!("seed {harness}: {e}"));
            }
            conn.execute(
                "INSERT INTO provider_accounts (id, provider_kind, label, auth_mode, profile_isolation, vault_secret_ref, created_at, updated_at) \
                 VALUES ('acc-keep', 'codex', 'Keep', 'api_key', 'host_default', 'vault:acc-keep', 't', 't')",
                [],
            )?;
            conn.execute(
                "UPDATE provider_bindings SET account_id = 'acc-keep', auth_mode = 'vault_ref', \
                 vault_ref = 'vault:keep' WHERE binding_id = 'bind-codex'",
                [],
            )?;
            Ok(())
        })
        .expect("seed legacy rows");
        db.create_bot(&json!({"botId": "keeper", "slug": "keeper", "displayName": "Keeper"}))
            .expect("create bot");
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE bots SET binding_id = 'bind-agy' WHERE bot_id = 'keeper'",
                [],
            )?;
            Ok(())
        })
        .expect("attach binding");
        db.close().expect("close");
    }

    let db = DeskDb::open(&db_path, Some(&af_desk_db::test_support::migrations_dir()))
        .expect("open post-migration db");
    db.with_conn(|conn| {
        let rows: i64 =
            conn.query_row("SELECT COUNT(*) FROM provider_bindings", [], |r| r.get(0))?;
        assert_eq!(rows, LEGACY_HARNESSES.len() as i64);
        for harness in LEGACY_HARNESSES {
            let found: String = conn.query_row(
                "SELECT harness FROM provider_bindings WHERE binding_id = ?1",
                [format!("bind-{harness}")],
                |r| r.get(0),
            )?;
            assert_eq!(found, harness);
        }
        let (account, vault): (String, String) = conn.query_row(
            "SELECT account_id, vault_ref FROM provider_bindings WHERE binding_id = 'bind-codex'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert_eq!(
            (account.as_str(), vault.as_str()),
            ("acc-keep", "vault:keep")
        );
        let (endpoint, adapter): (String, String) = conn.query_row(
            "SELECT endpoint, adapter FROM provider_bindings WHERE binding_id = 'bind-http-media'",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        assert_eq!(
            (endpoint.as_str(), adapter.as_str()),
            ("http://127.0.0.1:9002", "fake-media")
        );
        let bound: String = conn.query_row(
            "SELECT binding_id FROM bots WHERE bot_id = 'keeper'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(bound, "bind-agy");
        let fk_violations: i64 =
            conn.query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |r| {
                r.get(0)
            })?;
        assert_eq!(fk_violations, 0);
        for harness in DIRECT_HARNESSES {
            insert_binding(conn, &format!("bind-{harness}"), harness)
                .unwrap_or_else(|e| panic!("{harness} must be accepted after migration: {e}"));
        }
        let rejected = insert_binding(conn, "bind-opencode", "opencode");
        assert!(rejected.is_err());
        Ok(())
    })
    .expect("verify");
    db.close().expect("close");
    let _ = fs::remove_dir_all(&root);
}

fn stored_account(db: &DeskDb, binding_id: &str) -> Option<String> {
    db.with_conn(|conn| {
        Ok(conn.query_row(
            "SELECT account_id FROM provider_bindings WHERE binding_id = ?1",
            [binding_id],
            |r| r.get(0),
        )?)
    })
    .expect("read account")
}

#[test]
fn binding_resave_keeps_clears_or_replaces_account_by_request_key() {
    let db =
        DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("open db");
    for id in ["acc-one", "acc-two"] {
        db.create_provider_account(&json!({
            "id": id,
            "providerKind": "claude",
            "label": id,
            "authMode": "subscription_cli"
        }))
        .expect("create account");
    }
    let save = |body: serde_json::Value| {
        db.upsert_provider_binding("bind-acc", &body)
            .expect("save binding")
    };
    let saved = save(json!({
        "harness": "claude-code", "model": "m1", "authMode": "host_cli_login", "accountId": "acc-one"
    }));
    assert_eq!(saved["accountId"], "acc-one");

    let kept = save(json!({"harness": "claude-code", "model": "m2", "authMode": "host_cli_login"}));
    assert_eq!(kept["accountId"], "acc-one");
    assert_eq!(stored_account(&db, "bind-acc").as_deref(), Some("acc-one"));

    let replaced = save(json!({
        "harness": "claude-code", "model": "m2", "authMode": "host_cli_login", "accountId": "acc-two"
    }));
    assert_eq!(replaced["accountId"], "acc-two");

    for cleared_value in [json!(null), json!(""), json!("   ")] {
        save(json!({
            "harness": "claude-code", "model": "m2", "authMode": "host_cli_login", "accountId": "acc-two"
        }));
        let cleared = save(json!({
            "harness": "claude-code", "model": "m2", "authMode": "host_cli_login",
            "accountId": cleared_value
        }));
        assert_eq!(cleared["accountId"], json!(null));
        assert_eq!(stored_account(&db, "bind-acc"), None);
    }

    save(json!({
        "harness": "claude-code", "model": "m2", "authMode": "host_cli_login", "accountId": "acc-one"
    }));
    let switched =
        save(json!({"harness": "codex", "model": "gpt-5", "authMode": "host_cli_login"}));
    assert_eq!(switched["accountId"], json!(null));
    assert_eq!(stored_account(&db, "bind-acc"), None);

    let fresh = db
        .upsert_provider_binding(
            "bind-fresh",
            &json!({"harness": "codex", "model": "gpt-5", "authMode": "host_cli_login"}),
        )
        .expect("new binding");
    assert_eq!(fresh["accountId"], json!(null));
}
