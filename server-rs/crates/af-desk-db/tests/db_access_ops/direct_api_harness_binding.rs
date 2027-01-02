#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::direct_api_binding::{BotRuntimeSelection, DirectApiSelection};
use af_desk_db::{DbError, DeskDb};
use rusqlite::{Connection, params};
use serde_json::{Value, json};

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

const REGISTRY_MIGRATION: &str = "_bot_binding_harness_registry";

const MALFORMED_HARNESSES: [&str; 5] = ["OpenAI-Responses", "", "-codex", "code x", "codex_2"];

struct TempDir(PathBuf);

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl std::ops::Deref for TempDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

fn unique_temp_dir(label: &str) -> TempDir {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-db-direct-api-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    TempDir(dir)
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

fn copy_migrations_without(skip_suffixes: &[&str], dest: &Path) {
    let src = af_desk_db::test_support::migrations_dir();
    for entry in fs::read_dir(&src).expect("read migrations") {
        let entry = entry.expect("entry");
        let name = entry.file_name().to_string_lossy().to_string();
        if skip_suffixes.iter().any(|suffix| name.ends_with(suffix)) || !entry.path().is_dir() {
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
fn check_constraint_checks_only_the_shape_and_the_write_function_checks_the_name() {
    let db =
        DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("open db");
    db.with_conn(|conn| {
        for harness in LEGACY_HARNESSES.iter().chain(DIRECT_HARNESSES.iter()) {
            insert_binding(conn, &format!("bind-{harness}"), harness)
                .unwrap_or_else(|e| panic!("{harness} must satisfy CHECK: {e}"));
        }
        let too_long = "a".repeat(64);
        for rejected in MALFORMED_HARNESSES.into_iter().chain([too_long.as_str()]) {
            let err = insert_binding(conn, "bind-rejected", rejected)
                .expect_err("a malformed harness name must violate CHECK");
            assert!(
                err.to_string().contains("provider_bindings_harness_chk"),
                "{rejected}: {err}"
            );
        }
        Ok(())
    })
    .expect("with_conn");
    for unlisted in ["opencode", "omp", "pi", "anthropic", "never-registered"]
        .into_iter()
        .chain(MALFORMED_HARNESSES)
    {
        let err = db
            .upsert_provider_binding(
                "bind-unlisted",
                &json!({"harness": unlisted, "model": "m", "authMode": "none"}),
            )
            .expect_err("a name outside the registry and the fixed lists must be refused");
        assert!(
            matches!(
                err,
                DbError::InvalidInput {
                    code: "unsupported_harness",
                    ..
                }
            ),
            "{unlisted}: {err:?}"
        );
    }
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
    copy_migrations_without(&["_direct_api_harness_ids", REGISTRY_MIGRATION], &partial);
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
        for malformed in MALFORMED_HARNESSES {
            let rejected = insert_binding(conn, "bind-malformed", malformed);
            assert!(rejected.is_err(), "{malformed}");
        }
        Ok(())
    })
    .expect("verify");
    db.close().expect("close");
}

type BindingRow = Vec<Option<String>>;

fn binding_rows(db: &DeskDb) -> Vec<BindingRow> {
    db.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT binding_id, harness, model, auth_mode, vault_ref, endpoint, adapter, account_id \
             FROM provider_bindings ORDER BY binding_id",
        )?;
        let rows = stmt
            .query_map([], |r| (0..8).map(|i| r.get(i)).collect())?
            .collect::<Result<Vec<BindingRow>, _>>()?;
        Ok(rows)
    })
    .expect("read bindings")
}

fn bot_links(db: &DeskDb) -> (Option<String>, String, i64) {
    db.with_conn(|conn| {
        let bound = conn.query_row(
            "SELECT binding_id FROM bots WHERE bot_id = 'keeper'",
            [],
            |r| r.get(0),
        )?;
        let step = conn.query_row(
            "SELECT binding_id FROM bot_route_steps WHERE bot_id = 'keeper'",
            [],
            |r| r.get(0),
        )?;
        let broken = conn.query_row("SELECT COUNT(*) FROM pragma_foreign_key_check", [], |r| {
            r.get(0)
        })?;
        Ok((bound, step, broken))
    })
    .expect("read bot links")
}

fn old_install_with_every_fixed_name(root: &Path) -> (PathBuf, PathBuf) {
    let old_migrations = root.join("old-migrations");
    fs::create_dir_all(&old_migrations).expect("mkdir old migrations");
    copy_migrations_without(&[REGISTRY_MIGRATION], &old_migrations);
    let old_path = root.join("old.db");
    let db = DeskDb::open(&old_path, Some(&old_migrations)).expect("open old install");
    db.create_bot(&json!({"botId": "keeper", "slug": "keeper", "displayName": "Keeper"}))
        .expect("create bot");
    db.with_conn(|conn| {
        for harness in LEGACY_HARNESSES.iter().chain(DIRECT_HARNESSES.iter()) {
            insert_binding(conn, &format!("bind-{harness}"), harness)
                .unwrap_or_else(|e| panic!("seed {harness}: {e}"));
        }
        let early = insert_binding(conn, "bind-brand-new", "brand-new")
            .expect_err("the old install only knows the fixed names");
        assert!(
            early.to_string().contains("provider_bindings_harness_chk"),
            "{early}"
        );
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
        conn.execute(
            "UPDATE bots SET binding_id = 'bind-agy' WHERE bot_id = 'keeper'",
            [],
        )?;
        conn.execute(
            "INSERT INTO bot_route_steps (bot_id, seq, step_key, slot, binding_id, created_at, updated_at) \
             VALUES ('keeper', 1, 'draft', 'bot_draft', 'bind-codex', 1, 1)",
            [],
        )?;
        Ok(())
    })
    .expect("seed old install");
    db.close().expect("close old install");
    (old_path, old_migrations)
}

#[test]
fn a_copy_of_an_old_database_keeps_every_binding_and_the_old_copy_still_opens() {
    let root = unique_temp_dir("registry-upgrade");
    let (old_path, old_migrations) = old_install_with_every_fixed_name(&root);
    let copy_path = root.join("copy.db");
    fs::copy(&old_path, &copy_path).expect("copy old database");

    let old = DeskDb::open(&old_path, Some(&old_migrations)).expect("reopen old install");
    let rows_before = binding_rows(&old);
    let links_before = bot_links(&old);
    old.close().expect("close old install");
    assert_eq!(rows_before.len(), 13);
    assert_eq!(
        links_before,
        (Some("bind-agy".to_string()), "bind-codex".to_string(), 0)
    );

    for opened in ["upgrade", "reopen"] {
        let db = DeskDb::open(
            &copy_path,
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .unwrap_or_else(|e| panic!("{opened}: {e:?}"));
        assert_eq!(binding_rows(&db), rows_before, "{opened}");
        assert_eq!(bot_links(&db), links_before, "{opened}");
        db.close().expect("close copy");
    }

    let upgraded = DeskDb::open(
        &copy_path,
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open upgraded copy");
    upgraded
        .with_conn(|conn| {
            insert_binding(conn, "bind-brand-new", "brand-new")?;
            Ok(())
        })
        .expect("the database accepts a new name without another migration");
    upgraded.close().expect("close upgraded copy");

    let refused = DeskDb::open(&copy_path, Some(&old_migrations));
    assert!(
        matches!(refused, Err(DbError::UnknownMigrations { .. })),
        "an old build must not open the upgraded copy"
    );
    let old = DeskDb::open(&old_path, Some(&old_migrations)).expect("old build opens the old copy");
    assert_eq!(binding_rows(&old), rows_before);
    old.close().expect("close old copy");
}

#[test]
fn restoring_the_fixed_names_stops_while_a_new_name_is_stored_and_loses_nothing() {
    let root = unique_temp_dir("registry-rollback");
    let (db_path, _) = old_install_with_every_fixed_name(&root);
    let current = af_desk_db::test_support::migrations_dir();
    let db = DeskDb::open(&db_path, Some(&current)).expect("upgrade");
    db.with_conn(|conn| {
        insert_binding(conn, "bind-brand-new", "brand-new")?;
        Ok(())
    })
    .expect("store a new name");
    let rows_with_new_name = binding_rows(&db);
    db.close().expect("close upgraded");

    let restoring = root.join("restoring-migrations");
    fs::create_dir_all(&restoring).expect("mkdir restoring migrations");
    copy_migrations_without(&[], &restoring);
    let fixed_names =
        fs::read_to_string(current.join("20261215090000_direct_api_harness_ids/migration.sql"))
            .expect("read fixed-name migration");
    let restore_dir = restoring.join("20991231000000_restore_fixed_harness_names");
    fs::create_dir_all(&restore_dir).expect("mkdir restore migration");
    fs::write(
        restore_dir.join("migration.sql"),
        format!("-- restore the fixed harness names\n{fixed_names}"),
    )
    .expect("write restore migration");

    assert!(
        DeskDb::open(&db_path, Some(&restoring)).is_err(),
        "a stored new name must stop the restore"
    );
    let db = DeskDb::open(&db_path, Some(&current)).expect("reopen after the stopped restore");
    assert_eq!(binding_rows(&db), rows_with_new_name);
    db.with_conn(|conn| {
        conn.execute(
            "DELETE FROM provider_bindings WHERE binding_id = 'bind-brand-new'",
            [],
        )?;
        Ok(())
    })
    .expect("remove the new name");
    let rows_without_new_name = binding_rows(&db);
    let links = bot_links(&db);
    db.close().expect("close before restore");

    let db = DeskDb::open(&db_path, Some(&restoring)).expect("restore the fixed names");
    assert_eq!(binding_rows(&db), rows_without_new_name);
    assert_eq!(bot_links(&db), links);
    db.with_conn(|conn| {
        let refused = insert_binding(conn, "bind-brand-new", "brand-new")
            .expect_err("the fixed list is back");
        assert!(
            refused
                .to_string()
                .contains("provider_bindings_harness_chk"),
            "{refused}"
        );
        Ok(())
    })
    .expect("verify restore");
    db.close().expect("close restored");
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

fn open_with_dir(label: &str) -> (TempDir, DeskDb) {
    let dir = unique_temp_dir(label);
    let db = DeskDb::open(
        &dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db");
    (dir, db)
}

fn write_hosts(dir: &Path, hosts: &[&str]) {
    fs::write(
        dir.join("settings.json"),
        serde_json::to_vec(&json!({"providers": {"httpEndpointHosts": hosts}})).expect("encode"),
    )
    .expect("write settings");
}

fn create_direct_account(db: &DeskDb, id: &str, kind: &str) {
    db.create_provider_account(&json!({
        "id": id,
        "providerKind": kind,
        "label": id,
        "authMode": "api_key",
        "vaultSecretRef": format!("vault:provider.{id}.apiKey")
    }))
    .expect("create direct account");
}

fn insert_direct_binding(db: &DeskDb, id: &str, harness: &str, model: &str, account: &str) {
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO provider_bindings \
             (binding_id, harness, model, auth_mode, vault_ref, endpoint, adapter, account_id) \
             VALUES (?1, ?2, ?3, 'vault_ref', ?4, NULL, NULL, ?5)",
            params![
                id,
                harness,
                model,
                format!("vault:provider.{account}.apiKey"),
                account
            ],
        )?;
        Ok(())
    })
    .expect("insert direct binding");
}

fn direct_request(account: &str, model: &str) -> Value {
    json!({
        "harness": "openai-responses",
        "accountId": account,
        "model": model,
        "authMode": "vault_ref"
    })
}

fn expect_invalid(result: Result<Value, DbError>, code: &str, what: &str) {
    match result {
        Err(DbError::InvalidInput { code: got, .. }) => assert_eq!(got, code, "{what}"),
        other => panic!("{what}: expected 400 {code}, got {other:?}"),
    }
}

#[test]
fn direct_binding_rule_3_rejects_shape_violations_before_model_checks() {
    let (_dir, db) = open_with_dir("rule3-shape");
    create_direct_account(&db, "acc-direct", "openai-responses");
    let malformed = [
        json!([]),
        json!({"harness": "openai-responses", "model": "m1", "authMode": "vault_ref"}),
        json!({"harness": "openai-responses", "model": "m1", "authMode": "vault_ref", "accountId": "  "}),
        json!({"harness": "openai-responses", "model": "m1", "authMode": "vault_ref", "accountId": 7}),
        json!({"harness": "openai-responses", "model": "m1", "accountId": "acc-direct"}),
        json!({"harness": "openai-responses", "model": "m1", "authMode": "host_cli_login", "accountId": "acc-direct"}),
        json!({"harness": "openai-responses", "model": "m1", "authMode": "none", "accountId": "acc-direct"}),
        json!({"harness": "openai-responses", "model": "m1", "authMode": "vault_ref", "accountId": "acc-direct", "vaultRef": "vault:provider.acc-direct.apiKey"}),
        json!({"harness": "openai-responses", "model": "m1", "authMode": "vault_ref", "accountId": "acc-direct", "vaultRef": null}),
        json!({"harness": "openai-responses", "model": "m1", "authMode": "vault_ref", "accountId": "acc-direct", "vault_ref": "vault:x"}),
        json!({"harness": "openai-responses", "model": "m1", "authMode": "vault_ref", "accountId": "acc-direct", "endpoint": null}),
        json!({"harness": "openai-responses", "model": "m1", "authMode": "vault_ref", "accountId": "acc-direct", "adapter": "fake"}),
        json!({"harness": "openai-responses", "model": "m1", "authMode": "vault_ref", "accountId": "acc-direct", "extra": true}),
        json!({"harness": "openai-responses", "model": "m1", "authMode": "vault_ref", "accountId": "acc-direct", "bindingId": "other"}),
        json!({"harness": "openai-responses", "model": 5, "authMode": "vault_ref", "accountId": "acc-direct"}),
        json!({"harness": "codex", "model": "m1", "authMode": "vault_ref", "accountId": "acc-direct"}),
        json!({"harness": "openai-responses", "model": "default", "authMode": "host_cli_login", "accountId": "acc-direct"}),
    ];
    for body in malformed {
        expect_invalid(
            db.check_direct_api_binding("bind-new", &body),
            "direct_api_binding_invalid",
            &body.to_string(),
        );
    }
    assert_eq!(binding_count(&db), 0);
}

#[test]
fn direct_binding_rule_3_requires_an_explicit_model() {
    let (_dir, db) = open_with_dir("rule3-model");
    create_direct_account(&db, "acc-direct", "openai-responses");
    for model in [
        json!(null),
        json!(""),
        json!("   "),
        json!("default"),
        json!(" DEFAULT "),
    ] {
        let mut body = direct_request("acc-direct", "placeholder");
        body["model"] = model.clone();
        expect_invalid(
            db.check_direct_api_binding("bind-new", &body),
            "direct_model_required",
            &model.to_string(),
        );
    }
    let missing = json!({
        "harness": "openai-responses",
        "accountId": "acc-direct",
        "authMode": "vault_ref"
    });
    expect_invalid(
        db.check_direct_api_binding("bind-new", &missing),
        "direct_model_required",
        "missing model",
    );
    assert_eq!(binding_count(&db), 0);
}

#[test]
fn direct_binding_rule_4_checks_the_account_after_the_shape() {
    let (dir, db) = open_with_dir("rule4-account");
    write_hosts(&dir, &["api.openai.com"]);
    match db.check_direct_api_binding("bind-new", &direct_request("acc-missing", "m1")) {
        Err(DbError::NotFound { code, .. }) => assert_eq!(code, "provider_account_not_found"),
        other => panic!("missing account must be 404, got {other:?}"),
    }
    create_direct_account(&db, "acc-anth", "anthropic-messages");
    create_direct_account(&db, "acc-off", "openai-responses");
    create_direct_account(&db, "acc-archived", "openai-responses");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE provider_accounts SET enabled = 0 WHERE id = 'acc-off'",
            [],
        )?;
        conn.execute(
            "UPDATE provider_accounts SET archived_at = '2026-12-01T00:00:00Z' WHERE id = 'acc-archived'",
            [],
        )?;
        Ok(())
    })
    .expect("disable and archive accounts");
    db.create_provider_account(&json!({
        "id": "acc-legacy",
        "providerKind": "openai-responses",
        "label": "Legacy",
        "authMode": "api_key"
    }))
    .expect("legacy key reference account");
    db.create_provider_account(&json!({
        "id": "acc-codex",
        "providerKind": "codex",
        "label": "Codex",
        "authMode": "api_key",
        "vaultSecretRef": "vault:provider.acc-codex.apiKey"
    }))
    .expect("installed api key account");
    for account in [
        "acc-anth",
        "acc-off",
        "acc-archived",
        "acc-legacy",
        "acc-codex",
    ] {
        expect_invalid(
            db.check_direct_api_binding("bind-new", &direct_request(account, "m1")),
            "direct_api_binding_invalid",
            account,
        );
    }
    assert_eq!(binding_count(&db), 0);
}

#[test]
fn direct_binding_rule_5_requires_the_fixed_host_in_owner_hosts() {
    let (dir, db) = open_with_dir("rule5-host");
    create_direct_account(&db, "acc-direct", "openai-responses");
    let host_conflict = |db: &DeskDb, what: &str| match db
        .check_direct_api_binding("bind-new", &direct_request("acc-direct", "m1"))
    {
        Err(DbError::Conflict { code, .. }) => {
            assert_eq!(code, "direct_api_host_not_allowed", "{what}")
        }
        other => panic!("{what}: expected 409 direct_api_host_not_allowed, got {other:?}"),
    };
    host_conflict(&db, "no settings file");
    write_hosts(&dir, &[]);
    host_conflict(&db, "empty host list");
    write_hosts(
        &dir,
        &["api.anthropic.com", "generativelanguage.googleapis.com"],
    );
    host_conflict(&db, "other runtime hosts only");
    fs::write(dir.join("settings.json"), b"{not json").expect("corrupt settings");
    host_conflict(&db, "unreadable settings");

    write_hosts(&dir, &["api.openai.com"]);
    let checked = db
        .check_direct_api_binding("bind-new", &direct_request("acc-direct", " m1 "))
        .expect("all rules pass");
    assert_eq!(
        checked,
        json!({
            "bindingId": "bind-new",
            "harness": "openai-responses",
            "model": "m1",
            "authMode": "vault_ref",
            "vaultRef": "vault:provider.acc-direct.apiKey",
            "endpoint": null,
            "adapter": null,
            "accountId": "acc-direct"
        })
    );
    let mut with_id = direct_request("acc-direct", "m1");
    with_id["bindingId"] = json!("bind-new");
    db.check_direct_api_binding("bind-new", &with_id)
        .expect("matching bindingId in the body is accepted");
    assert_eq!(binding_count(&db), 0);
}

fn seed_channel_binding(db: &DeskDb, bot_id: &str, owner_only: bool) {
    let allowlist = json!({"ownerOnlyChat": owner_only}).to_string();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_channel_bindings \
             (bot_id, connector_id, mode, owner_only_chat, allowlist_json, created_at, updated_at) \
             VALUES (?1, 'conn-direct', 'owner_chat', ?2, ?3, 1, 1) \
             ON CONFLICT(bot_id, connector_id) DO UPDATE SET \
             owner_only_chat = excluded.owner_only_chat, allowlist_json = excluded.allowlist_json",
            params![bot_id, i64::from(owner_only), allowlist],
        )?;
        Ok(())
    })
    .expect("seed channel binding");
}

#[test]
fn direct_binding_rule_6_checks_every_linked_bot_and_route_step() {
    let (dir, db) = open_with_dir("rule6-linked");
    create_direct_account(&db, "acc-direct", "openai-responses");
    db.upsert_connector(&json!({"id": "conn-direct", "kind": "slack", "label": "Slack"}))
        .expect("connector");
    db.upsert_provider_binding(
        "bind-shared",
        &json!({"harness": "codex", "model": "gpt-5", "authMode": "none"}),
    )
    .expect("shared binding");
    db.upsert_provider_binding(
        "bind-other",
        &json!({"harness": "codex", "model": "gpt-5", "authMode": "none"}),
    )
    .expect("other binding");
    db.create_bot(&json!({
        "botId": "b-linked",
        "slug": "b-linked",
        "displayName": "Linked",
        "bindingId": "bind-shared"
    }))
    .expect("linked bot");
    db.create_bot(&json!({
        "botId": "b-step",
        "slug": "b-step",
        "displayName": "Step",
        "bindingId": "bind-other"
    }))
    .expect("step bot");
    db.replace_bot_route_steps(
        "b-step",
        "default",
        &[json!({"seq": 1, "stepKey": "draft", "slot": "bot_draft", "bindingId": "bind-shared"})],
    )
    .expect("route step");
    seed_channel_binding(&db, "b-linked", false);
    seed_channel_binding(&db, "b-step", false);

    match db.check_direct_api_binding("bind-shared", &direct_request("acc-direct", "m1")) {
        Err(DbError::Conflict { code, .. }) => assert_eq!(code, "direct_api_host_not_allowed"),
        other => panic!("rule 5 must come before rule 6, got {other:?}"),
    }
    write_hosts(&dir, &["api.openai.com"]);

    let expect_owner_only = |db: &DeskDb, bot: &str| match db
        .check_direct_api_binding("bind-shared", &direct_request("acc-direct", "m1"))
    {
        Err(DbError::ForbiddenForBot { code, bot_id, .. }) => {
            assert_eq!(code, "direct_api_owner_only_chat_required");
            assert_eq!(bot_id, bot);
        }
        other => panic!("expected 403 for {bot}, got {other:?}"),
    };
    expect_owner_only(&db, "b-linked");
    seed_channel_binding(&db, "b-linked", true);
    expect_owner_only(&db, "b-step");
    seed_channel_binding(&db, "b-step", true);
    db.check_direct_api_binding("bind-shared", &direct_request("acc-direct", "m1"))
        .expect("all linked bots are owner-only");
    db.check_direct_api_binding("bind-unlinked", &direct_request("acc-direct", "m1"))
        .expect("a new binding has no linked bots");

    let stored: (String, String) = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT harness, model FROM provider_bindings WHERE binding_id = 'bind-shared'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )?)
        })
        .expect("read shared binding");
    assert_eq!(stored, ("codex".to_string(), "gpt-5".to_string()));
    assert_eq!(binding_count(&db), 2);
}

fn selection_fixture(label: &str) -> (TempDir, DeskDb) {
    let (dir, db) = open_with_dir(label);
    create_direct_account(&db, "acc-direct", "openai-responses");
    create_direct_account(&db, "acc-direct-b", "openai-responses");
    create_direct_account(&db, "acc-anth", "anthropic-messages");
    insert_direct_binding(&db, "bind-direct", "openai-responses", "m1", "acc-direct");
    db.upsert_provider_binding(
        "bind-codex",
        &json!({"harness": "codex", "model": "gpt-5", "authMode": "none"}),
    )
    .expect("installed binding");
    (dir, db)
}

fn bot_with(db: &DeskDb, bot_id: &str, extra: Value) {
    let mut body = json!({"botId": bot_id, "slug": bot_id, "displayName": bot_id});
    for (k, v) in extra.as_object().expect("object") {
        body[k] = v.clone();
    }
    db.create_bot(&body).expect("create bot");
}

fn direct_selection(
    model: Option<&str>,
    account: Option<&str>,
    conflict: bool,
) -> BotRuntimeSelection {
    BotRuntimeSelection::DirectApi(DirectApiSelection {
        harness: "openai-responses".to_string(),
        model: model.map(ToString::to_string),
        account_id: account.map(ToString::to_string),
        conflict,
    })
}

#[test]
fn p18_empty_preference_runs_the_direct_binding_not_the_default_cli() {
    let (_dir, db) = selection_fixture("p18-empty");
    bot_with(&db, "b-empty", json!({"bindingId": "bind-direct"}));
    assert_eq!(
        db.bot_runtime_selection("b-empty").expect("selection"),
        direct_selection(Some("m1"), Some("acc-direct"), false)
    );
    bot_with(
        &db,
        "b-model-same",
        json!({"bindingId": "bind-direct", "model": "m1"}),
    );
    assert_eq!(
        db.bot_runtime_selection("b-model-same").expect("selection"),
        direct_selection(Some("m1"), Some("acc-direct"), false)
    );
    bot_with(
        &db,
        "b-agree",
        json!({
            "bindingId": "bind-direct",
            "agentHarness": "openai-responses",
            "accountId": "acc-direct",
            "model": "m1"
        }),
    );
    assert_eq!(
        db.bot_runtime_selection("b-agree").expect("selection"),
        direct_selection(Some("m1"), Some("acc-direct"), false)
    );
}

#[test]
fn p15_conflicting_preference_and_binding_never_start() {
    let (_dir, db) = selection_fixture("p15-conflict");
    bot_with(
        &db,
        "b-installed-pref",
        json!({"bindingId": "bind-direct", "agentHarness": "codex"}),
    );
    assert_eq!(
        db.bot_runtime_selection("b-installed-pref")
            .expect("selection"),
        BotRuntimeSelection::InstalledConflict
    );
    bot_with(
        &db,
        "b-model-differs",
        json!({
            "bindingId": "bind-direct",
            "agentHarness": "openai-responses",
            "accountId": "acc-direct",
            "model": "m2"
        }),
    );
    assert_eq!(
        db.bot_runtime_selection("b-model-differs")
            .expect("selection"),
        direct_selection(Some("m2"), Some("acc-direct"), true)
    );
    bot_with(
        &db,
        "b-account-differs",
        json!({
            "bindingId": "bind-direct",
            "agentHarness": "openai-responses",
            "accountId": "acc-direct-b",
            "model": "m1"
        }),
    );
    assert_eq!(
        db.bot_runtime_selection("b-account-differs")
            .expect("selection"),
        direct_selection(Some("m1"), Some("acc-direct-b"), true)
    );
    bot_with(
        &db,
        "b-other-direct",
        json!({
            "bindingId": "bind-direct",
            "agentHarness": "anthropic-messages",
            "accountId": "acc-anth",
            "model": "m1"
        }),
    );
    assert_eq!(
        db.bot_runtime_selection("b-other-direct")
            .expect("selection"),
        BotRuntimeSelection::DirectApi(DirectApiSelection {
            harness: "anthropic-messages".to_string(),
            model: Some("m1".to_string()),
            account_id: Some("acc-anth".to_string()),
            conflict: true,
        })
    );
    bot_with(
        &db,
        "b-direct-no-binding",
        json!({"agentHarness": "openai-responses", "accountId": "acc-direct", "model": "m1"}),
    );
    assert_eq!(
        db.bot_runtime_selection("b-direct-no-binding")
            .expect("selection"),
        direct_selection(Some("m1"), Some("acc-direct"), true)
    );
    bot_with(
        &db,
        "b-direct-installed-binding",
        json!({
            "bindingId": "bind-codex",
            "agentHarness": "openai-responses",
            "accountId": "acc-direct",
            "model": "m1"
        }),
    );
    assert_eq!(
        db.bot_runtime_selection("b-direct-installed-binding")
            .expect("selection"),
        direct_selection(Some("m1"), Some("acc-direct"), true)
    );
    bot_with(
        &db,
        "b-model-only-differs",
        json!({"bindingId": "bind-direct", "model": "m9"}),
    );
    assert_eq!(
        db.bot_runtime_selection("b-model-only-differs")
            .expect("selection"),
        direct_selection(Some("m1"), Some("acc-direct"), true)
    );
}

#[test]
fn p17_installed_selections_stay_unchanged() {
    let (_dir, db) = selection_fixture("p17-installed");
    bot_with(&db, "b-codex-binding", json!({"bindingId": "bind-codex"}));
    bot_with(
        &db,
        "b-codex-both",
        json!({"bindingId": "bind-codex", "agentHarness": "claude"}),
    );
    bot_with(&db, "b-pref-only", json!({"agentHarness": "codex"}));
    bot_with(&db, "b-nothing", json!({}));
    for bot in [
        "b-codex-binding",
        "b-codex-both",
        "b-pref-only",
        "b-nothing",
    ] {
        assert_eq!(
            db.bot_runtime_selection(bot).expect("selection"),
            BotRuntimeSelection::Unchanged,
            "{bot}"
        );
    }
    assert_eq!(
        db.bot_runtime_selection("b-missing").expect("missing bot"),
        BotRuntimeSelection::Unchanged
    );
}

#[test]
fn direct_binding_rule_3_requires_the_canonical_runtime_id() {
    let (dir, db) = open_with_dir("rule3-canonical");
    write_hosts(&dir, &["api.openai.com", "api.anthropic.com"]);
    create_direct_account(&db, "acc-direct", "openai-responses");
    for harness in [
        "OpenAI-Responses",
        "openai_responses",
        "OPENAI_RESPONSES",
        "Anthropic-Messages",
        "anthropic_messages",
        "google_generate_content",
    ] {
        let mut body = direct_request("acc-direct", "m1");
        body["harness"] = json!(harness);
        expect_invalid(
            db.check_direct_api_binding("bind-new", &body),
            "direct_api_binding_invalid",
            harness,
        );
    }
    let mut padded = direct_request("acc-direct", "m1");
    padded["harness"] = json!("  openai-responses  ");
    let checked = db
        .check_direct_api_binding("bind-new", &padded)
        .expect("trimmed canonical id passes");
    assert_eq!(checked["harness"], "openai-responses");
    assert_eq!(binding_count(&db), 0);
}

#[test]
fn direct_binding_unknown_field_message_omits_the_raw_key() {
    let (_dir, db) = open_with_dir("rule3-unknown-key");
    create_direct_account(&db, "acc-direct", "openai-responses");
    let secret_key = "sk-live-not-a-real-key-0000";
    let mut body = direct_request("acc-direct", "m1");
    body[secret_key] = json!(true);
    match db.check_direct_api_binding("bind-new", &body) {
        Err(DbError::InvalidInput { code, message }) => {
            assert_eq!(code, "direct_api_binding_invalid");
            assert!(!message.contains(secret_key), "{message}");
        }
        other => panic!("unknown field must be 400, got {other:?}"),
    }
}

#[test]
fn direct_binding_rule_4_comes_before_rule_5_without_owner_hosts() {
    let (_dir, db) = open_with_dir("rule4-before-5");
    match db.check_direct_api_binding("bind-new", &direct_request("acc-missing", "m1")) {
        Err(DbError::NotFound { code, .. }) => assert_eq!(code, "provider_account_not_found"),
        other => panic!("missing account must be 404 before the host check, got {other:?}"),
    }
    create_direct_account(&db, "acc-anth", "anthropic-messages");
    expect_invalid(
        db.check_direct_api_binding("bind-new", &direct_request("acc-anth", "m1")),
        "direct_api_binding_invalid",
        "wrong-runtime account before the host check",
    );
    create_direct_account(&db, "acc-direct", "openai-responses");
    match db.check_direct_api_binding("bind-new", &direct_request("acc-direct", "m1")) {
        Err(DbError::Conflict { code, .. }) => assert_eq!(code, "direct_api_host_not_allowed"),
        other => panic!("valid account must reach the host check, got {other:?}"),
    }
}

fn store_raw_preference(db: &DeskDb, bot_id: &str, raw: &str) {
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, 1) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![format!("bot_provider_pref:{bot_id}"), raw],
        )?;
        Ok(())
    })
    .expect("store raw preference");
}

#[test]
fn selection_canonicalizes_mixed_case_and_underscore_runtime_ids() {
    let (_dir, db) = selection_fixture("selection-canonical");
    db.create_provider_account(&json!({
        "id": "acc-mixed",
        "providerKind": "OpenAI_Responses",
        "label": "Mixed",
        "authMode": "api_key",
        "vaultSecretRef": "vault:provider.acc-mixed.apiKey"
    }))
    .expect("mixed-kind account");
    let cases = [
        (
            "b-mixed-case",
            json!({"harness": "OpenAI-Responses", "accountId": "acc-direct", "model": "m1"}),
            direct_selection(Some("m1"), Some("acc-direct"), false),
        ),
        (
            "b-underscore",
            json!({"harness": "openai_responses", "accountId": "acc-direct", "model": "m1"}),
            direct_selection(Some("m1"), Some("acc-direct"), false),
        ),
        (
            "b-upper-underscore",
            json!({"harness": " OPENAI_RESPONSES ", "accountId": "acc-direct", "model": "m1"}),
            direct_selection(Some("m1"), Some("acc-direct"), false),
        ),
        (
            "b-account-kind",
            json!({"accountId": "acc-mixed", "model": "m1"}),
            direct_selection(Some("m1"), Some("acc-mixed"), true),
        ),
        (
            "b-other-runtime-underscore",
            json!({"harness": "Anthropic_Messages", "accountId": "acc-direct", "model": "m1"}),
            BotRuntimeSelection::DirectApi(DirectApiSelection {
                harness: "anthropic-messages".to_string(),
                model: Some("m1".to_string()),
                account_id: Some("acc-direct".to_string()),
                conflict: true,
            }),
        ),
    ];
    for (bot, pref, expected) in cases {
        bot_with(&db, bot, json!({"bindingId": "bind-direct"}));
        store_raw_preference(&db, bot, &pref.to_string());
        assert_eq!(
            db.bot_runtime_selection(bot).expect("selection"),
            expected,
            "{bot}"
        );
    }
}

#[test]
fn corrupt_preference_with_a_direct_binding_fails_closed() {
    let (_dir, db) = selection_fixture("selection-corrupt");
    bot_with(&db, "b-corrupt", json!({"bindingId": "bind-direct"}));
    bot_with(&db, "b-corrupt-codex", json!({"bindingId": "bind-codex"}));
    store_raw_preference(&db, "b-corrupt", "{not json");
    store_raw_preference(&db, "b-corrupt-codex", "{not json");
    assert_eq!(
        db.bot_runtime_selection("b-corrupt").expect("selection"),
        direct_selection(None, None, true)
    );
    assert_eq!(
        db.bot_runtime_selection("b-corrupt-codex")
            .expect("selection"),
        BotRuntimeSelection::Unchanged
    );
}

#[test]
fn p15_installed_preference_harness_with_direct_account_conflicts() {
    let (_dir, db) = selection_fixture("p15-installed-harness-direct-account");
    bot_with(
        &db,
        "b-codex-direct-bind",
        json!({"bindingId": "bind-direct"}),
    );
    store_raw_preference(
        &db,
        "b-codex-direct-bind",
        &json!({"harness": "codex", "accountId": "acc-direct", "model": "m1"}).to_string(),
    );
    bot_with(&db, "b-codex-no-bind", json!({}));
    store_raw_preference(
        &db,
        "b-codex-no-bind",
        &json!({"harness": "codex", "accountId": "acc-direct"}).to_string(),
    );
    bot_with(
        &db,
        "b-codex-installed-bind",
        json!({"bindingId": "bind-codex"}),
    );
    store_raw_preference(
        &db,
        "b-codex-installed-bind",
        &json!({"harness": "codex", "accountId": "acc-direct"}).to_string(),
    );
    for bot in [
        "b-codex-direct-bind",
        "b-codex-no-bind",
        "b-codex-installed-bind",
    ] {
        assert_eq!(
            db.bot_runtime_selection(bot).expect("selection"),
            BotRuntimeSelection::InstalledConflict,
            "{bot}"
        );
    }
}

mod direct_api_call_ledger_tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::{Arc, Barrier};
    use std::thread;
    use std::time::{SystemTime, UNIX_EPOCH};

    use af_desk_db::direct_api_binding::{DIRECT_API_HOST_NOT_ALLOWED, DirectApiBindingStore};
    use af_desk_db::direct_api_ledger::{
        DIRECT_API_BINDING_CHANGED, DIRECT_API_BUDGET_EXCEEDED, DIRECT_API_BUDGET_UNAVAILABLE,
        DIRECT_API_CALL_CONFLICT, DIRECT_API_INVALID_BUDGET, DIRECT_API_PRICING_UNAVAILABLE,
        DIRECT_API_RELEASE_FORBIDDEN, DIRECT_API_SETTLEMENT_CONFLICT, DirectApiCallId,
        DirectApiCallLedger, DirectApiCallStatus, DirectApiReleaseReason, DirectApiReservation,
        DirectApiReserveOutcome, DirectApiSettleOutcome, DirectApiSettlement, DirectApiTokenRates,
        DirectApiTokenUsage,
    };
    use af_desk_db::test_support::migrations_dir;
    use af_desk_db::{
        DbError, DeskDb, SettingsWriter, UsageInitiatorKind, read_provider_allowlist,
        read_settings_json,
    };
    use serde_json::{Value, json};

    struct TempDir(PathBuf);

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    impl std::ops::Deref for TempDir {
        type Target = Path;

        fn deref(&self) -> &Path {
            &self.0
        }
    }

    fn unique_temp_dir(label: &str) -> TempDir {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "af-desk-db-direct-ledger-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        TempDir(dir)
    }

    fn open_file_db(dir: &Path) -> DeskDb {
        DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db")
    }

    fn open_mem_db() -> DeskDb {
        DeskDb::open_in_memory(Some(&migrations_dir())).expect("open mem db")
    }

    fn seed_bot(db: &DeskDb, bot_id: &str) {
        db.create_bot(&json!({
            "botId": bot_id,
            "slug": bot_id,
            "displayName": bot_id
        }))
        .expect("create bot");
    }

    fn sample_usage(input: i64, output: i64) -> DirectApiTokenUsage {
        DirectApiTokenUsage {
            input_tokens: input,
            cache_read_tokens: 0,
            cache_write_tokens: 0,
            cache_write_tokens_by_ttl: None,
            output_tokens: output,
            reasoning_tokens: 0,
        }
    }

    fn unit_rates(rate_revision: i64) -> DirectApiTokenRates {
        DirectApiTokenRates {
            rate_revision,
            input_micro_usd_per_m: 1_000_000,
            cache_read_micro_usd_per_m: 1_000_000,
            cache_write_micro_usd_per_m: 1_000_000,
            cache_write_micro_usd_per_m_by_ttl: None,
            output_micro_usd_per_m: 1_000_000,
            reasoning_micro_usd_per_m: 1_000_000,
        }
    }

    fn sample_reservation(
        bot_id: &str,
        turn_id: &str,
        call_index: u32,
        reserved_micro_usd: i64,
    ) -> DirectApiReservation {
        DirectApiReservation {
            id: DirectApiCallId {
                bot_id: bot_id.to_string(),
                turn_id: turn_id.to_string(),
                call_index,
            },
            runtime: "anthropic-messages".to_string(),
            model: "claude-sonnet-4-5".to_string(),
            account_id: "acct-synth-1".to_string(),
            binding_generation: 1,
            key_generation: 1,
            estop_epoch: 0,
            rate_revision: 1,
            reserved_micro_usd,
        }
    }

    fn sample_settlement(input: i64, output: i64) -> DirectApiSettlement {
        DirectApiSettlement {
            usage: sample_usage(input, output),
            rates: unit_rates(1),
            thread_id: Some("thread-1".to_string()),
            project_id: None,
            initiator_kind: UsageInitiatorKind::Owner,
        }
    }

    fn assert_conflict_code(err: DbError, expected: &str) {
        match err {
            DbError::Conflict { code, .. } => assert_eq!(code, expected),
            other => panic!("expected Conflict({expected}), got {other:?}"),
        }
    }

    fn assert_invalid_code(err: DbError, expected: &str) {
        match err {
            DbError::InvalidInput { code, .. } => assert_eq!(code, expected),
            other => panic!("expected InvalidInput({expected}), got {other:?}"),
        }
    }

    fn assert_not_found_code(err: DbError, expected: &str) {
        match err {
            DbError::NotFound { code, .. } => assert_eq!(code, expected),
            other => panic!("expected NotFound({expected}), got {other:?}"),
        }
    }

    fn assert_forbidden_code(err: DbError, expected: &str) {
        match err {
            DbError::Forbidden { code, .. } => assert_eq!(code, expected),
            other => panic!("expected Forbidden({expected}), got {other:?}"),
        }
    }

    fn write_settings(dir: &Path, settings: &Value) {
        fs::write(
            dir.join("settings.json"),
            serde_json::to_string_pretty(settings).expect("settings json"),
        )
        .expect("write settings");
    }

    #[test]
    fn direct_api_integer_bounds_and_single_ceiling_round() {
        let rates = DirectApiTokenRates {
            rate_revision: 1,
            input_micro_usd_per_m: 3_000_000,
            cache_read_micro_usd_per_m: 0,
            cache_write_micro_usd_per_m: 0,
            cache_write_micro_usd_per_m_by_ttl: None,
            output_micro_usd_per_m: 15_000_000,
            reasoning_micro_usd_per_m: 0,
        };
        let charge = <DeskDb as DirectApiCallLedger>::compute_direct_api_charge_micro_usd(
            &sample_usage(1_001, 501),
            &rates,
        )
        .expect("compute charge");
        assert_eq!(charge, 10_518);

        let fractional_rates = DirectApiTokenRates {
            rate_revision: 1,
            input_micro_usd_per_m: 1,
            cache_read_micro_usd_per_m: 0,
            cache_write_micro_usd_per_m: 0,
            cache_write_micro_usd_per_m_by_ttl: None,
            output_micro_usd_per_m: 1,
            reasoning_micro_usd_per_m: 0,
        };
        let single_round = <DeskDb as DirectApiCallLedger>::compute_direct_api_charge_micro_usd(
            &sample_usage(1, 1),
            &fractional_rates,
        )
        .expect("single ceiling round");
        assert_eq!(single_round, 1);

        let zero_charge = <DeskDb as DirectApiCallLedger>::compute_direct_api_charge_micro_usd(
            &sample_usage(0, 0),
            &rates,
        )
        .expect("zero charge");
        assert_eq!(zero_charge, 0);

        let neg_token = <DeskDb as DirectApiCallLedger>::compute_direct_api_charge_micro_usd(
            &sample_usage(-1, 0),
            &rates,
        )
        .expect_err("negative token rejected");
        assert_invalid_code(neg_token, DIRECT_API_PRICING_UNAVAILABLE);

        let neg_rate = <DeskDb as DirectApiCallLedger>::compute_direct_api_charge_micro_usd(
            &sample_usage(1, 0),
            &DirectApiTokenRates {
                input_micro_usd_per_m: -1,
                ..rates
            },
        )
        .expect_err("negative rate rejected");
        assert_invalid_code(neg_rate, DIRECT_API_PRICING_UNAVAILABLE);

        let zero_rev = <DeskDb as DirectApiCallLedger>::compute_direct_api_charge_micro_usd(
            &sample_usage(1, 0),
            &DirectApiTokenRates {
                rate_revision: 0,
                ..rates
            },
        )
        .expect_err("zero revision rejected");
        assert_invalid_code(zero_rev, DIRECT_API_PRICING_UNAVAILABLE);

        let overflow_i64 = <DeskDb as DirectApiCallLedger>::compute_direct_api_charge_micro_usd(
            &sample_usage(i64::MAX, 0),
            &DirectApiTokenRates {
                input_micro_usd_per_m: i64::MAX,
                ..rates
            },
        )
        .expect_err("overflow rejected");
        assert_invalid_code(overflow_i64, DIRECT_API_PRICING_UNAVAILABLE);

        let overflow_i128 = <DeskDb as DirectApiCallLedger>::compute_direct_api_charge_micro_usd(
            &DirectApiTokenUsage {
                input_tokens: i64::MAX,
                cache_read_tokens: i64::MAX,
                cache_write_tokens: i64::MAX,
                cache_write_tokens_by_ttl: None,
                output_tokens: i64::MAX,
                reasoning_tokens: i64::MAX,
            },
            &DirectApiTokenRates {
                rate_revision: 1,
                input_micro_usd_per_m: i64::MAX,
                cache_read_micro_usd_per_m: i64::MAX,
                cache_write_micro_usd_per_m: i64::MAX,
                cache_write_micro_usd_per_m_by_ttl: None,
                output_micro_usd_per_m: i64::MAX,
                reasoning_micro_usd_per_m: i64::MAX,
            },
        )
        .expect_err("i128 overflow rejected");
        assert_invalid_code(overflow_i128, DIRECT_API_PRICING_UNAVAILABLE);
    }

    #[test]
    fn direct_api_migration_upgrade_reopen_rollback_and_checks() {
        let all_mig = migrations_dir();
        let dir = unique_temp_dir("upgrade");
        let pre_mig = dir.join("pre_migrations");
        fs::create_dir_all(&pre_mig).expect("mkdir pre");
        let target = "20261222030000_direct_api_call_ledger";
        for entry in fs::read_dir(&all_mig).expect("read migrations") {
            let entry = entry.expect("entry");
            let name = entry.file_name();
            let name_str = name.to_string_lossy();
            if !entry.file_type().expect("type").is_dir() || name_str.as_ref() >= target {
                continue;
            }
            let dst = pre_mig.join(&name);
            fs::create_dir_all(&dst).expect("mkdir dst");
            fs::copy(
                entry.path().join("migration.sql"),
                dst.join("migration.sql"),
            )
            .expect("copy sql");
        }

        let db_path = dir.join("agentflow.db");
        let backup_path = dir.join("agentflow.backup.db");
        {
            let pre_db = DeskDb::open(&db_path, Some(&pre_mig)).expect("open pre db");
            pre_db
                .with_conn(|conn| {
                    let exists: i64 = conn.query_row(
                        "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'direct_api_call_reservations'",
                        [],
                        |r| r.get(0),
                    )?;
                    assert_eq!(exists, 0);
                    conn.execute(
                        "VACUUM INTO ?1",
                        [backup_path.to_str().expect("backup path")],
                    )?;
                    Ok(())
                })
                .expect("verify pre state");
            pre_db.close().expect("close pre");
        }

        {
            let upgraded = DeskDb::open(&db_path, Some(&all_mig)).expect("upgrade db");
            upgraded
                .with_conn(|conn| {
                    let fk_errors: usize = conn
                        .prepare("PRAGMA foreign_key_check")?
                        .query_map([], |_| Ok(()))?
                        .count();
                    assert_eq!(fk_errors, 0);
                    let cols: Vec<String> = conn
                        .prepare("PRAGMA table_info(direct_api_call_reservations)")?
                        .query_map([], |r| r.get::<_, String>(1))?
                        .collect::<Result<Vec<_>, _>>()?;
                    for forbidden in [
                        "api_key",
                        "prompt",
                        "response",
                        "response_text",
                        "tool_args",
                        "secret",
                    ] {
                        assert!(
                            !cols.iter().any(|c| c.contains(forbidden)),
                            "forbidden column '{forbidden}' in {cols:?}"
                        );
                    }

                    conn.execute(
                        "INSERT INTO direct_api_budgets (bot_id, cap_micro_usd, active, budget_locked, revision, updated_at)                          VALUES ('bot-chk', 100, 1, 0, 1, '2026-12-22T00:00:00Z')",
                        [],
                    )?;
                    let invalid_inserts = [
                        "INSERT INTO direct_api_call_reservations (bot_id, turn_id, call_index, runtime, model, account_id, binding_generation, key_generation, estop_epoch, rate_revision, reserved_micro_usd, actual_micro_usd, status, release_reason, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens, reasoning_tokens, created_at, updated_at) VALUES ('bot-chk', 't1', 0, 'anthropic-messages', 'm1', 'a1', 1, 1, 0, 1, 0, NULL, 'RESERVED', NULL, NULL, NULL, NULL, NULL, NULL, 't', 't')",
                        "INSERT INTO direct_api_call_reservations (bot_id, turn_id, call_index, runtime, model, account_id, binding_generation, key_generation, estop_epoch, rate_revision, reserved_micro_usd, actual_micro_usd, status, release_reason, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens, reasoning_tokens, created_at, updated_at) VALUES ('bot-chk', 't1', 0, 'anthropic-messages', 'm1', 'a1', 1, 1, 0, 1, 1.5, NULL, 'RESERVED', NULL, NULL, NULL, NULL, NULL, NULL, 't', 't')",
                        "INSERT INTO direct_api_call_reservations (bot_id, turn_id, call_index, runtime, model, account_id, binding_generation, key_generation, estop_epoch, rate_revision, reserved_micro_usd, actual_micro_usd, status, release_reason, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens, reasoning_tokens, created_at, updated_at) VALUES ('bot-chk', 't1', 0, 'anthropic-messages', 'default', 'a1', 1, 1, 0, 1, 10, NULL, 'RESERVED', NULL, NULL, NULL, NULL, NULL, NULL, 't', 't')",
                        "INSERT INTO direct_api_call_reservations (bot_id, turn_id, call_index, runtime, model, account_id, binding_generation, key_generation, estop_epoch, rate_revision, reserved_micro_usd, actual_micro_usd, status, release_reason, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens, reasoning_tokens, created_at, updated_at) VALUES ('bot-chk', 't1', 0, 'bad-runtime', 'm1', 'a1', 1, 1, 0, 1, 10, NULL, 'RESERVED', NULL, NULL, NULL, NULL, NULL, NULL, 't', 't')",
                        "INSERT INTO direct_api_call_reservations (bot_id, turn_id, call_index, runtime, model, account_id, binding_generation, key_generation, estop_epoch, rate_revision, reserved_micro_usd, actual_micro_usd, status, release_reason, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens, reasoning_tokens, created_at, updated_at) VALUES ('bot-chk', 't1', 0, 'anthropic-messages', 'm1', 'a1', 1, 1, 0, 1, 10, NULL, 'RELEASED', NULL, NULL, NULL, NULL, NULL, NULL, 't', 't')",
                        "INSERT INTO direct_api_call_reservations (bot_id, turn_id, call_index, runtime, model, account_id, binding_generation, key_generation, estop_epoch, rate_revision, reserved_micro_usd, actual_micro_usd, status, release_reason, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens, reasoning_tokens, created_at, updated_at) VALUES ('bot-chk', 't1', 0, 'anthropic-messages', 'm1', 'a1', 1, 1, 0, 1, 10, 11, 'SETTLED', NULL, 1, 0, 0, 1, 0, 't', 't')",
                        "INSERT INTO direct_api_call_reservations (bot_id, turn_id, call_index, runtime, model, account_id, binding_generation, key_generation, estop_epoch, rate_revision, reserved_micro_usd, actual_micro_usd, status, release_reason, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens, reasoning_tokens, created_at, updated_at) VALUES ('bot-chk', 't1', 0, 'anthropic-messages', 'm1', 'a1', 1, 1, 0, 1, 10, 5, 'SETTLED', NULL, NULL, 0, 0, 1, 0, 't', 't')",
                        "INSERT INTO direct_api_call_reservations (bot_id, turn_id, call_index, runtime, model, account_id, binding_generation, key_generation, estop_epoch, rate_revision, reserved_micro_usd, actual_micro_usd, status, release_reason, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens, reasoning_tokens, created_at, updated_at) VALUES ('bot-chk', 't1', 0, 'anthropic-messages', 'm1', 'a1', 1, 1, 0, 1, 10, 12, 'UNKNOWN_OUTCOME', NULL, NULL, 0, 0, 0, 0, 't', 't')",
                        "INSERT INTO direct_api_call_reservations (bot_id, turn_id, call_index, runtime, model, account_id, binding_generation, key_generation, estop_epoch, rate_revision, reserved_micro_usd, actual_micro_usd, status, release_reason, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens, reasoning_tokens, created_at, updated_at) VALUES ('bot-chk', 't1', 0, 'anthropic-messages', 'm1', 'a1', 1, 1, 0, 1, 10, NULL, 'UNKNOWN_OUTCOME', NULL, 1, 0, 0, 0, 0, 't', 't')",
                    ];
                    for sql in invalid_inserts {
                        assert!(conn.execute(sql, []).is_err(), "expected CHECK failure: {sql}");
                    }
                    conn.execute(
                        "INSERT INTO direct_api_call_reservations (bot_id, turn_id, call_index, runtime, model, account_id, binding_generation, key_generation, estop_epoch, rate_revision, reserved_micro_usd, actual_micro_usd, status, release_reason, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens, reasoning_tokens, created_at, updated_at) VALUES ('bot-chk', 't-unk-ev', 0, 'anthropic-messages', 'm1', 'a1', 1, 1, 0, 1, 10, 15, 'UNKNOWN_OUTCOME', NULL, 10, 1, 2, 3, 4, 't', 't')",
                        [],
                    )?;
                    conn.execute(
                        "INSERT INTO direct_api_call_reservations (bot_id, turn_id, call_index, runtime, model, account_id, binding_generation, key_generation, estop_epoch, rate_revision, reserved_micro_usd, actual_micro_usd, status, release_reason, input_tokens, cache_read_tokens, cache_write_tokens, output_tokens, reasoning_tokens, created_at, updated_at) VALUES ('bot-chk', 't-keep', 0, 'anthropic-messages', 'm1', 'a1', 1, 1, 0, 1, 10, NULL, 'RESERVED', NULL, NULL, NULL, NULL, NULL, NULL, 't', 't')",
                        [],
                    )?;
                    assert!(
                        conn.execute("DELETE FROM direct_api_budgets WHERE bot_id = 'bot-chk'", [])
                            .is_err(),
                        "ON DELETE RESTRICT must block budget deletion with reservations"
                    );
                    Ok(())
                })
                .expect("verify constraints");
            upgraded.close().expect("close upgraded");
        }

        let reopened = DeskDb::open(&db_path, Some(&all_mig)).expect("reopen upgraded");
        reopened
            .with_conn(|conn| {
                let applied: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM __drizzle_migrations WHERE name = ?1",
                    [target],
                    |r| r.get(0),
                )?;
                assert_eq!(applied, 1);
                Ok(())
            })
            .expect("reopen count");
        reopened.close().expect("close reopened");

        let restored = DeskDb::open(&backup_path, Some(&pre_mig)).expect("open rollback backup");
        restored
            .with_conn(|conn| {
                let exists: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM sqlite_master WHERE type = 'table' AND name = 'direct_api_call_reservations'",
                    [],
                    |r| r.get(0),
                )?;
                assert_eq!(exists, 0);
                Ok(())
            })
            .expect("verify rollback");
        restored.close().expect("close restored");
    }

    #[test]
    fn direct_api_reserve_same_call_concurrently() {
        let dir = unique_temp_dir("race-same");
        let seed = open_file_db(&dir);
        seed_bot(&seed, "bot-race");
        seed.set_direct_api_budget("bot-race", 100, true, 0)
            .expect("set budget");
        seed.close().expect("close seed");

        let barrier = Arc::new(Barrier::new(2));
        let mut handles = Vec::new();
        for _ in 0..2 {
            let dir_path = dir.to_path_buf();
            let bar = Arc::clone(&barrier);
            handles.push(thread::spawn(move || {
                let db = open_file_db(&dir_path);
                let req = sample_reservation("bot-race", "turn-1", 0, 60);
                bar.wait();
                let outcome = db.reserve_direct_api_call(&req).expect("reserve outcome");
                db.close().expect("close worker");
                matches!(outcome, DirectApiReserveOutcome::Fresh(_))
            }));
        }
        let fresh_count = handles
            .into_iter()
            .filter_map(|h| h.join().expect("thread join").then_some(()))
            .count();
        assert_eq!(fresh_count, 1);

        let check = open_file_db(&dir);
        let snap = check.direct_api_budget("bot-race").expect("budget snap");
        assert_eq!(snap.reserved_micro_usd, 60);
        assert_eq!(snap.remaining_micro_usd, 40);
    }

    #[test]
    fn direct_api_reserve_distinct_calls_at_cap() {
        let dir = unique_temp_dir("race-cap");
        let seed = open_file_db(&dir);
        seed_bot(&seed, "bot-cap");
        seed.set_direct_api_budget("bot-cap", 100, true, 0)
            .expect("set budget");
        seed.close().expect("close seed");

        let barrier = Arc::new(Barrier::new(2));
        let mut handles = Vec::new();
        for idx in 0..2 {
            let dir_path = dir.to_path_buf();
            let bar = Arc::clone(&barrier);
            handles.push(thread::spawn(move || {
                let db = open_file_db(&dir_path);
                let req = sample_reservation("bot-cap", &format!("turn-{idx}"), 0, 70);
                bar.wait();
                let res = db.reserve_direct_api_call(&req);
                db.close().expect("close worker");
                res
            }));
        }
        let mut ok = 0;
        let mut exceeded = 0;
        for handle in handles {
            match handle.join().expect("thread join") {
                Ok(DirectApiReserveOutcome::Fresh(_)) => ok += 1,
                Err(err) => {
                    assert_conflict_code(err, DIRECT_API_BUDGET_EXCEEDED);
                    exceeded += 1;
                }
                other => panic!("unexpected result: {other:?}"),
            }
        }
        assert_eq!(ok, 1);
        assert_eq!(exceeded, 1);

        let check = open_file_db(&dir);
        let snap = check.direct_api_budget("bot-cap").expect("budget snap");
        assert_eq!(snap.reserved_micro_usd, 70);
        assert_eq!(snap.remaining_micro_usd, 30);
    }

    #[test]
    fn direct_api_reserve_exact_remaining_idempotency_and_conflicts() {
        let db = open_mem_db();
        assert_not_found_code(
            db.set_direct_api_budget("nonexistent-bot", 100, true, 0)
                .expect_err("nonexistent bot rejected"),
            "bot_not_found",
        );
        seed_bot(&db, "bot-idemp");
        assert_invalid_code(
            db.set_direct_api_budget("bot-idemp", -1, true, 0)
                .expect_err("negative cap rejected"),
            DIRECT_API_INVALID_BUDGET,
        );
        let req0 = sample_reservation("bot-idemp", "turn-1", 0, 60);
        assert_conflict_code(
            db.reserve_direct_api_call(&req0)
                .expect_err("missing budget must fail"),
            DIRECT_API_BUDGET_UNAVAILABLE,
        );

        db.set_direct_api_budget("bot-idemp", 100, false, 0)
            .expect("inactive budget");
        assert_conflict_code(
            db.reserve_direct_api_call(&req0)
                .expect_err("inactive budget must fail"),
            DIRECT_API_BUDGET_UNAVAILABLE,
        );

        db.set_direct_api_budget("bot-idemp", 100, true, 1)
            .expect("activate budget");
        let first = db.reserve_direct_api_call(&req0).expect("reserve 60");
        assert!(matches!(first, DirectApiReserveOutcome::Fresh(_)));

        let dup = db.reserve_direct_api_call(&req0).expect("idempotent dup");
        assert!(matches!(dup, DirectApiReserveOutcome::Existing(_)));

        let mut conflict = req0.clone();
        conflict.key_generation = 2;
        assert_conflict_code(
            db.reserve_direct_api_call(&conflict)
                .expect_err("conflicting key_generation must fail"),
            DIRECT_API_CALL_CONFLICT,
        );

        let req_seq_early = sample_reservation("bot-idemp", "turn-1", 1, 10);
        assert_conflict_code(
            db.reserve_direct_api_call(&req_seq_early)
                .expect_err("call_index=1 requires call_index=0 SETTLED"),
            DIRECT_API_CALL_CONFLICT,
        );

        let req_exact = sample_reservation("bot-idemp", "turn-2", 0, 40);
        assert!(matches!(
            db.reserve_direct_api_call(&req_exact)
                .expect("exact remaining succeeds"),
            DirectApiReserveOutcome::Fresh(_)
        ));

        let req_over = sample_reservation("bot-idemp", "turn-3", 0, 1);
        assert_conflict_code(
            db.reserve_direct_api_call(&req_over)
                .expect_err("1 over cap rejected"),
            DIRECT_API_BUDGET_EXCEEDED,
        );

        assert_conflict_code(
            db.set_direct_api_budget("bot-idemp", 99, true, 2)
                .expect_err("cannot lower cap below committed"),
            DIRECT_API_BUDGET_EXCEEDED,
        );
    }

    #[test]
    fn direct_api_followup_turn_pin_enforces_all_seven_attributes() {
        let db = open_mem_db();
        seed_bot(&db, "bot-pin");
        db.set_direct_api_budget("bot-pin", 500, true, 0)
            .expect("set budget");
        let req0 = sample_reservation("bot-pin", "turn-pin", 0, 50);
        assert!(matches!(
            db.reserve_direct_api_call(&req0).expect("reserve 0"),
            DirectApiReserveOutcome::Fresh(_)
        ));
        db.settle_direct_api_call(&req0.id, &sample_settlement(10, 10))
            .expect("settle 0");

        let mut base1 = req0.clone();
        base1.id.call_index = 1;
        let mismatches: [(&str, DirectApiReservation); 6] = [
            ("runtime", {
                let mut r = base1.clone();
                r.runtime = "openai-responses".to_string();
                r
            }),
            ("model", {
                let mut r = base1.clone();
                r.model = "claude-opus-4-5".to_string();
                r
            }),
            ("account_id", {
                let mut r = base1.clone();
                r.account_id = "acct-synth-2".to_string();
                r
            }),
            ("binding_generation", {
                let mut r = base1.clone();
                r.binding_generation = 2;
                r
            }),
            ("key_generation", {
                let mut r = base1.clone();
                r.key_generation = 2;
                r
            }),
            ("rate_revision", {
                let mut r = base1.clone();
                r.rate_revision = 2;
                r
            }),
        ];
        for (field, mutated) in mismatches {
            let err = db
                .reserve_direct_api_call(&mutated)
                .expect_err(&format!("expected binding_changed for {field}"));
            assert_conflict_code(err, DIRECT_API_BINDING_CHANGED);
        }

        assert!(matches!(
            db.reserve_direct_api_call(&base1)
                .expect("matching turn pin succeeds"),
            DirectApiReserveOutcome::Fresh(_)
        ));
        db.settle_direct_api_call(&base1.id, &sample_settlement(10, 10))
            .expect("settle 1");

        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO desk_flags (key, value, updated_at) VALUES ('estop_epoch', '2', 100) \
                 ON CONFLICT(key) DO UPDATE SET value = '2'",
                [],
            )?;
            Ok(())
        })
        .expect("bump estop_epoch");
        let mut call2_new_epoch = base1.clone();
        call2_new_epoch.id.call_index = 2;
        call2_new_epoch.estop_epoch = 2;
        let err = db
            .reserve_direct_api_call(&call2_new_epoch)
            .expect_err("estop_epoch mismatch against previous call must fail pin check");
        assert!(
            err.to_string().contains("Turn-pinned attributes changed"),
            "expected turn-pin error, got: {err}"
        );
        assert_conflict_code(err, DIRECT_API_BINDING_CHANGED);
        let stale_turn = sample_reservation("bot-pin", "turn-stale-estop", 0, 20);
        assert_conflict_code(
            db.reserve_direct_api_call(&stale_turn)
                .expect_err("stale estop_epoch must fail"),
            DIRECT_API_BINDING_CHANGED,
        );
    }

    #[test]
    fn direct_api_settle_once_conflicts_and_usage_projection() {
        let db = open_mem_db();
        seed_bot(&db, "bot-settle");
        db.set_direct_api_budget("bot-settle", 200, true, 0)
            .expect("set budget");
        let req0 = sample_reservation("bot-settle", "turn-1", 0, 80);
        assert!(matches!(
            db.reserve_direct_api_call(&req0).expect("reserve 0"),
            DirectApiReserveOutcome::Fresh(_)
        ));

        let mut wrong_rev = sample_settlement(30, 20);
        wrong_rev.rates = unit_rates(2);
        assert_conflict_code(
            db.settle_direct_api_call(&req0.id, &wrong_rev)
                .expect_err("rate_revision mismatch must fail"),
            DIRECT_API_SETTLEMENT_CONFLICT,
        );

        let mut overflow_usage = sample_settlement(0, 0);
        overflow_usage.rates = DirectApiTokenRates {
            rate_revision: 1,
            input_micro_usd_per_m: 0,
            cache_read_micro_usd_per_m: 0,
            cache_write_micro_usd_per_m: 0,
            cache_write_micro_usd_per_m_by_ttl: None,
            output_micro_usd_per_m: 0,
            reasoning_micro_usd_per_m: 0,
        };
        overflow_usage.usage = DirectApiTokenUsage {
            input_tokens: i64::MAX,
            cache_read_tokens: 1,
            cache_write_tokens: 0,
            cache_write_tokens_by_ttl: None,
            output_tokens: 0,
            reasoning_tokens: 0,
        };
        assert_invalid_code(
            db.settle_direct_api_call(&req0.id, &overflow_usage)
                .expect_err("token sum overflow must fail before write"),
            DIRECT_API_PRICING_UNAVAILABLE,
        );

        let settlement = sample_settlement(30, 20);
        let out1 = db
            .settle_direct_api_call(&req0.id, &settlement)
            .expect("settle 1");
        let DirectApiSettleOutcome::Settled(rec1) = out1 else {
            panic!("expected Settled");
        };
        assert_eq!(rec1.status, DirectApiCallStatus::Settled);
        assert_eq!(rec1.actual_micro_usd, Some(50));

        let out2 = db
            .settle_direct_api_call(&req0.id, &settlement)
            .expect("idempotent settle");
        assert!(matches!(out2, DirectApiSettleOutcome::Settled(_)));

        let mut bad_tokens = settlement.clone();
        bad_tokens.usage.output_tokens = 21;
        assert_conflict_code(
            db.settle_direct_api_call(&req0.id, &bad_tokens)
                .expect_err("conflicting tokens"),
            DIRECT_API_SETTLEMENT_CONFLICT,
        );

        let req1 = sample_reservation("bot-settle", "turn-1", 1, 50);
        assert!(matches!(
            db.reserve_direct_api_call(&req1)
                .expect("call_index=1 allowed after 0 SETTLED"),
            DirectApiReserveOutcome::Fresh(_)
        ));

        db.with_conn(|conn| {
            let count: i64 = conn.query_row(
                "SELECT COUNT(*) FROM usage_ledger WHERE session_id = 'bot:bot-settle' AND turn_id = 'turn-1:direct:0'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(count, 1);
            let reported: Option<f64> = conn.query_row(
                "SELECT reported_cost_usd FROM usage_ledger WHERE session_id = 'bot:bot-settle' AND turn_id = 'turn-1:direct:0'",
                [],
                |r| r.get(0),
            )?;
            assert!(reported.is_none());
            Ok(())
        })
        .expect("verify usage_ledger projection");

        let snap = db.direct_api_budget("bot-settle").expect("snap");
        assert_eq!(snap.settled_micro_usd, 50);
        assert_eq!(snap.reserved_micro_usd, 50);
        assert_eq!(snap.remaining_micro_usd, 100);
    }

    #[test]
    fn direct_api_overrun_transitions_unknown_and_locks_budget() {
        let db = open_mem_db();
        seed_bot(&db, "bot-overrun");
        db.set_direct_api_budget("bot-overrun", 500, true, 0)
            .expect("set budget");
        let req = sample_reservation("bot-overrun", "turn-over", 0, 50);
        db.reserve_direct_api_call(&req).expect("reserve");

        let overrun_settlement = DirectApiSettlement {
            usage: DirectApiTokenUsage {
                input_tokens: 40,
                cache_read_tokens: 5,
                cache_write_tokens: 5,
                cache_write_tokens_by_ttl: None,
                output_tokens: 20,
                reasoning_tokens: 5,
            },
            rates: unit_rates(1),
            thread_id: Some("thread-1".to_string()),
            project_id: None,
            initiator_kind: UsageInitiatorKind::Owner,
        };
        let overrun = db
            .settle_direct_api_call(&req.id, &overrun_settlement)
            .expect("overrun handled atomically");
        let DirectApiSettleOutcome::OverrunLocked(rec) = overrun else {
            panic!("expected OverrunLocked");
        };
        assert_eq!(rec.status, DirectApiCallStatus::UnknownOutcome);
        assert_eq!(rec.actual_micro_usd, Some(75));
        assert_eq!(rec.reserved_micro_usd, 50);
        assert_eq!(rec.input_tokens, Some(40));
        assert_eq!(rec.cache_read_tokens, Some(5));
        assert_eq!(rec.cache_write_tokens, Some(5));
        assert_eq!(rec.output_tokens, Some(20));
        assert_eq!(rec.reasoning_tokens, Some(5));

        let snap = db.direct_api_budget("bot-overrun").expect("snap");
        assert!(snap.budget_locked);
        assert_eq!(snap.unknown_micro_usd, 50);
        assert_eq!(snap.remaining_micro_usd, 450);

        let updated = db
            .set_direct_api_budget("bot-overrun", 1_000, true, snap.revision)
            .expect("update cap");
        assert!(updated.budget_locked, "budget_locked must remain locked");

        let next_req = sample_reservation("bot-overrun", "turn-next", 0, 10);
        assert_conflict_code(
            db.reserve_direct_api_call(&next_req)
                .expect_err("locked budget blocks reservations"),
            DIRECT_API_BUDGET_UNAVAILABLE,
        );
        assert_conflict_code(
            db.release_direct_api_call(&req.id, DirectApiReleaseReason::NeverAttempted)
                .expect_err("cannot release UNKNOWN_OUTCOME"),
            DIRECT_API_RELEASE_FORBIDDEN,
        );
        assert_conflict_code(
            db.settle_direct_api_call(&req.id, &sample_settlement(30, 20))
                .expect_err("cannot settle UNKNOWN_OUTCOME"),
            DIRECT_API_SETTLEMENT_CONFLICT,
        );
    }

    #[test]
    fn direct_api_release_before_send_and_unknown_retains_ceiling() {
        let db = open_mem_db();
        seed_bot(&db, "bot-rel");
        db.set_direct_api_budget("bot-rel", 100, true, 0)
            .expect("set budget");

        let r0 = sample_reservation("bot-rel", "t-rel", 0, 40);
        db.reserve_direct_api_call(&r0).expect("reserve r0");
        let released = db
            .release_direct_api_call(&r0.id, DirectApiReleaseReason::NeverAttempted)
            .expect("release r0");
        assert_eq!(released.status, DirectApiCallStatus::Released);
        assert_eq!(
            released.release_reason,
            Some(DirectApiReleaseReason::NeverAttempted)
        );
        let snap = db.direct_api_budget("bot-rel").expect("snap");
        assert_eq!(snap.remaining_micro_usd, 100);
        assert!(matches!(
            db.reserve_direct_api_call(&r0).expect("re-reserve returns existing"),
            DirectApiReserveOutcome::Existing(rec) if rec.status == DirectApiCallStatus::Released
        ));
        let released_again = db
            .release_direct_api_call(&r0.id, DirectApiReleaseReason::NeverAttempted)
            .expect("idempotent release");
        assert_eq!(released_again.status, DirectApiCallStatus::Released);

        let r1 = sample_reservation("bot-rel", "t-unk", 0, 60);
        db.reserve_direct_api_call(&r1).expect("reserve r1");
        let unk = db
            .mark_direct_api_call_unknown(&r1.id)
            .expect("mark unknown");
        assert_eq!(unk.status, DirectApiCallStatus::UnknownOutcome);
        let snap = db.direct_api_budget("bot-rel").expect("snap");
        assert_eq!(snap.unknown_micro_usd, 60);
        assert_eq!(snap.remaining_micro_usd, 40);
    }

    #[test]
    fn direct_api_boot_reconciles_reserved_and_rotation_preserves_budget() {
        let dir = unique_temp_dir("boot");
        {
            let db = open_file_db(&dir);
            seed_bot(&db, "bot-boot");
            db.set_direct_api_budget("bot-boot", 100, true, 0)
                .expect("set budget");
            let r0 = sample_reservation("bot-boot", "t-boot", 0, 45);
            db.reserve_direct_api_call(&r0).expect("reserve r0");
            db.close().expect("close before crash");
        }

        let db = open_file_db(&dir);
        let before = db.direct_api_budget("bot-boot").expect("before boot");
        assert_eq!(before.reserved_micro_usd, 45);
        assert_eq!(before.unknown_micro_usd, 0);

        let reconciled = db
            .reconcile_direct_api_calls_on_boot()
            .expect("first reconcile");
        assert_eq!(reconciled, 1);
        let second = db
            .reconcile_direct_api_calls_on_boot()
            .expect("second reconcile");
        assert_eq!(second, 0);

        let after = db.direct_api_budget("bot-boot").expect("after boot");
        assert_eq!(after.reserved_micro_usd, 0);
        assert_eq!(after.unknown_micro_usd, 45);
        assert_eq!(after.remaining_micro_usd, 55);

        let rec = db
            .direct_api_call(&DirectApiCallId {
                bot_id: "bot-boot".to_string(),
                turn_id: "t-boot".to_string(),
                call_index: 0,
            })
            .expect("read call")
            .expect("call exists");
        assert_eq!(rec.status, DirectApiCallStatus::UnknownOutcome);

        let mut rotated = sample_reservation("bot-boot", "t-rot", 0, 55);
        rotated.account_id = "acct-synth-2".to_string();
        rotated.key_generation = 2;
        assert!(matches!(
            db.reserve_direct_api_call(&rotated)
                .expect("exact remaining with rotated account"),
            DirectApiReserveOutcome::Fresh(_)
        ));
        let mut over = rotated.clone();
        over.id.turn_id = "t-rot-2".to_string();
        over.reserved_micro_usd = 1;
        assert_conflict_code(
            db.reserve_direct_api_call(&over)
                .expect_err("rotation must not reset cumulative budget"),
            DIRECT_API_BUDGET_EXCEEDED,
        );
    }

    #[test]
    fn direct_api_no_sensitive_persistence() {
        let db = open_mem_db();
        seed_bot(&db, "bot-safe");
        db.set_direct_api_budget("bot-safe", 100, true, 0)
            .expect("set budget");

        let secret_marker = "sk-ant-api03-SENTINEL1234567890abcdefABCDEF";
        let prompt_marker = "sk-proj-SENTINELPROMPT9876543210abcdefABCDEF";

        let mut bad_turn = sample_reservation("bot-safe", secret_marker, 0, 50);
        bad_turn.model = "claude-sonnet-4-5".to_string();
        assert!(
            db.reserve_direct_api_call(&bad_turn).is_err(),
            "secret sentinel in turn_id must be rejected"
        );
        let mut bad_model = sample_reservation("bot-safe", "turn-bad-model", 0, 50);
        bad_model.model = prompt_marker.to_string();
        assert!(
            db.reserve_direct_api_call(&bad_model).is_err(),
            "secret sentinel in model must be rejected"
        );

        let req = sample_reservation("bot-safe", "turn-safe", 0, 50);
        db.reserve_direct_api_call(&req).expect("reserve");
        db.settle_direct_api_call(&req.id, &sample_settlement(10, 10))
            .expect("settle");

        db.with_conn(|conn| {
            let count: i64 = conn.query_row(
                "SELECT COUNT(*) FROM direct_api_call_reservations",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(count, 1);
            for table in [
                "direct_api_budgets",
                "direct_api_call_reservations",
                "usage_ledger",
            ] {
                let mut stmt = conn.prepare(&format!("SELECT * FROM {table}"))?;
                let col_count = stmt.column_count();
                let rows = stmt.query_map([], |row| {
                    let mut cells = Vec::new();
                    for i in 0..col_count {
                        let s = row.get::<_, rusqlite::types::Value>(i)?;
                        cells.push(format!("{s:?}"));
                    }
                    Ok(cells.join(" "))
                })?;
                for r in rows {
                    let line = r?;
                    assert!(!line.contains(secret_marker));
                    assert!(!line.contains(prompt_marker));
                }
            }
            Ok(())
        })
        .expect("scan tables");
    }

    #[test]
    fn direct_api_binding_store_and_allowlist_explicit_only() {
        let dir = unique_temp_dir("binding-allowlist");
        let db = open_file_db(&dir);
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO provider_accounts (id, provider_kind, label, auth_mode, profile_isolation, vault_secret_ref, enabled, created_at, updated_at)                  VALUES ('acc-anth', 'anthropic-messages', 'Anth', 'api_key', 'host_default', 'vault:provider.acc-anth.apiKey', 1, '2026-12-22T00:00:00Z', '2026-12-22T00:00:00Z')",
                [],
            )?;
            conn.execute(
                "INSERT INTO provider_account_key_generations (account_id, generation, registration_id)                  VALUES ('acc-anth', 3, 'reg-synth-3')",
                [],
            )?;
            Ok(())
        })
        .expect("seed account");

        let body = json!({
            "harness": "anthropic-messages",
            "model": "claude-sonnet-4-5",
            "authMode": "vault_ref",
            "accountId": "acc-anth"
        });
        assert_invalid_code(
            db.upsert_provider_binding("bind-d", &body)
                .expect_err("legacy upsert must still refuse direct API"),
            "unsupported_harness",
        );

        assert_forbidden_code(
            <DeskDb as DirectApiBindingStore>::owner_authorization("mobile:standard")
                .expect_err("mobile:standard must be rejected"),
            "owner_required",
        );
        assert_forbidden_code(
            <DeskDb as DirectApiBindingStore>::owner_authorization("desktop_owner: ")
                .expect_err("empty owner suffix must be rejected"),
            "owner_required",
        );

        let auth = <DeskDb as DirectApiBindingStore>::owner_authorization("desktop_owner:local")
            .expect("owner authorization");
        assert_conflict_code(
            db.upsert_verified_direct_api_binding("bind-d", &body, &auth)
                .expect_err("missing host allowlist must fail"),
            DIRECT_API_HOST_NOT_ALLOWED,
        );

        write_settings(
            &dir,
            &json!({
                "providers": {
                    "httpEndpointHosts": ["api.anthropic.com"]
                }
            }),
        );

        let saved = db
            .upsert_verified_direct_api_binding("bind-d", &body, &auth)
            .expect("verified direct API binding saved");
        assert_eq!(saved["vaultRef"], "vault:provider.acc-anth.apiKey");

        db.create_bot(&json!({
            "botId": "bot-direct",
            "slug": "bot-direct",
            "displayName": "Direct Bot"
        }))
        .expect("create bot");
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE bots SET binding_id = 'bind-d' WHERE bot_id = 'bot-direct'",
                [],
            )?;
            Ok(())
        })
        .expect("link bot");

        let snap = db
            .load_verified_direct_api_binding("bot-direct")
            .expect("load verified snapshot");
        assert_eq!(snap.runtime, "anthropic-messages");
        assert_eq!(snap.model, "claude-sonnet-4-5");
        assert_eq!(snap.account_id, "acc-anth");
        assert_eq!(snap.key_generation, 3);
        assert_eq!(snap.binding_generation, 1);

        db.with_conn(|conn| {
            conn.execute(
                "UPDATE bots SET state = 'archived' WHERE bot_id = 'bot-direct'",
                [],
            )?;
            Ok(())
        })
        .expect("archive bot");
        assert_conflict_code(
            db.load_verified_direct_api_binding("bot-direct")
                .expect_err("archived bot rejected"),
            "bot_archived",
        );

        db.with_conn(|conn| {
            conn.execute(
                "UPDATE bots SET state = 'estopped' WHERE bot_id = 'bot-direct'",
                [],
            )?;
            Ok(())
        })
        .expect("estop bot");
        assert_forbidden_code(
            db.load_verified_direct_api_binding("bot-direct")
                .expect_err("estopped bot rejected"),
            "estop_active",
        );

        db.with_conn(|conn| {
            conn.execute(
                "UPDATE bots SET state = 'active' WHERE bot_id = 'bot-direct'",
                [],
            )?;
            conn.execute(
                "INSERT INTO desk_flags (key, value, updated_at) \
                 VALUES ('bot_write_mode_actor:bot-direct', 'mobile:standard', 100) \
                 ON CONFLICT(key) DO UPDATE SET value = 'mobile:standard'",
                [],
            )?;
            Ok(())
        })
        .expect("reactivate bot and seed mobile write_mode_actor");

        let updated_body = json!({
            "harness": "anthropic-messages",
            "model": "claude-opus-4-5",
            "authMode": "vault_ref",
            "accountId": "acc-anth"
        });
        let updated = db
            .upsert_verified_direct_api_binding("bind-d", &updated_body, &auth)
            .expect("update shared binding");
        assert_eq!(updated["affectedBots"], json!(["bot-direct"]));
        let preserved_actor: String = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT value FROM desk_flags WHERE key = 'bot_write_mode_actor:bot-direct'",
                    [],
                    |r| r.get(0),
                )
                .map_err(Into::into)
            })
            .expect("read preserved write_mode_actor");
        assert_eq!(preserved_actor, "mobile:standard");
        let snap2 = db
            .load_verified_direct_api_binding("bot-direct")
            .expect("reload verified snapshot");
        assert_eq!(snap2.binding_generation, 2);

        assert!(
            db.patch_settings_json_for_actor(
                &dir,
                &json!({
                    "providers": {
                        "allowlist": [
                            { "provider": "anthropic-messages", "model": "default", "account": "acc-anth" }
                        ]
                    }
                }),
                SettingsWriter::LocalOwner,
            )
            .is_err(),
            "direct API default model allowlist must be rejected"
        );

        assert!(
            db.patch_settings_json_for_actor(
                &dir,
                &json!({
                    "providers": {
                        "allowlist": [
                            { "provider": "anthropic-messages", "model": "claude-opus-4-5", "account": "default" }
                        ]
                    }
                }),
                SettingsWriter::LocalOwner,
            )
            .is_err(),
            "direct API default account allowlist must be rejected"
        );

        db.patch_settings_json_for_actor(
            &dir,
            &json!({
                "providers": {
                    "allowlist": [
                        { "provider": "anthropic-messages", "model": "claude-opus-4-5", "account": "acc-anth" },
                        { "provider": "codex", "model": "default", "account": "default" }
                    ]
                }
            }),
            SettingsWriter::LocalOwner,
        )
        .expect("explicit direct API allowlist accepted");

        let entries =
            read_provider_allowlist(&read_settings_json(&dir)).expect("allowlist present");
        assert!(entries.iter().any(|e| {
            e.provider == "anthropic-messages"
                && e.model == "claude-opus-4-5"
                && e.account == "acc-anth"
        }));
        assert!(!entries.iter().any(|e| {
            e.provider == "openai-responses" || e.provider == "google-generate-content"
        }));
    }
}
