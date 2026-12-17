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
