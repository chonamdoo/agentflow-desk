#![forbid(unsafe_code)]

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::{DbError, DeskDb};
use rusqlite::types::Value as SqlValue;
use serde_json::{Value, json};

const DIRECT_CODE: &str = "direct_api_owner_only_chat_required";
const SUBSCRIPTION_CODE: &str = "subscription_owner_only_required";
const CONNECTOR: &str = "conn-direct";

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-db-direct-owner-only-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn open(dir: &Path) -> DeskDb {
    DeskDb::open(
        &dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db")
}

fn snapshot(db: &DeskDb) -> Vec<String> {
    db.with_conn(|conn| {
        let tables: Vec<String> = {
            let mut stmt = conn.prepare(
                "SELECT name FROM sqlite_master WHERE type = 'table' \
                 AND name NOT LIKE 'sqlite_%' ORDER BY name",
            )?;
            stmt.query_map([], |r| r.get::<_, String>(0))?
                .collect::<Result<Vec<_>, _>>()?
        };
        let mut out = Vec::new();
        for table in tables {
            let mut stmt = conn.prepare(&format!("SELECT * FROM \"{table}\""))?;
            let cols = stmt.column_count();
            let mut rows = stmt
                .query_map([], |r| {
                    let mut cells = Vec::with_capacity(cols);
                    for i in 0..cols {
                        cells.push(format!("{:?}", r.get::<_, SqlValue>(i)?));
                    }
                    Ok(format!("{table}|{}", cells.join("|")))
                })?
                .collect::<Result<Vec<_>, _>>()?;
            rows.sort();
            out.extend(rows);
        }
        Ok(out)
    })
    .expect("snapshot")
}

fn settings_file(dir: &Path) -> Option<String> {
    fs::read_to_string(dir.join("settings.json")).ok()
}

fn assert_code(result: Result<Value, DbError>, code: &str, what: &str) {
    match result {
        Err(err) if err.forbidden_code() == Some(code) => {}
        other => panic!("{what}: expected 403 {code}, got {other:?}"),
    }
}

fn assert_code_for_bot(result: Result<Value, DbError>, code: &str, bot_id: &str, what: &str) {
    match result {
        Err(DbError::ForbiddenForBot {
            code: got,
            message,
            bot_id: got_bot,
        }) => {
            assert_eq!(got, code, "{what}: unexpected forbidden code");
            assert_eq!(got_bot, bot_id, "{what}: unexpected offending botId");
            assert!(
                message.contains(bot_id),
                "{what}: message should name {bot_id}, got: {message}"
            );
        }
        other => panic!("{what}: expected 403 {code} for {bot_id}, got {other:?}"),
    }
}

fn assert_rejected_without_writes(
    db: &DeskDb,
    dir: &Path,
    what: &str,
    op: impl FnOnce(&DeskDb) -> Result<Value, DbError>,
) {
    let before = snapshot(db);
    let settings_before = settings_file(dir);
    assert_code(op(db), DIRECT_CODE, what);
    assert_eq!(before, snapshot(db), "{what}: database must not change");
    assert_eq!(
        settings_before,
        settings_file(dir),
        "{what}: settings must not change"
    );
}

fn seed_open_channel_binding(db: &DeskDb, bot_id: &str) {
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_channel_bindings \
             (bot_id, connector_id, mode, owner_only_chat, allowlist_json, created_at, updated_at) \
             VALUES (?1, ?2, 'owner_chat', 0, '{\"ownerOnlyChat\":false}', 1, 1)",
            [bot_id, CONNECTOR],
        )?;
        Ok(())
    })
    .expect("seed open channel binding");
}

fn open_binding_state(db: &DeskDb, bot_id: &str) -> (Value, Value) {
    let rows = db
        .list_bot_channel_bindings(bot_id)
        .expect("list channel bindings");
    assert_eq!(rows.len(), 1, "{bot_id} must have one channel binding");
    (
        rows[0]["ownerOnlyChat"].clone(),
        rows[0]["allowlist"]["ownerOnlyChat"].clone(),
    )
}

fn direct_account(id: &str) -> Value {
    json!({
        "id": id,
        "providerKind": "openai-responses",
        "label": "Direct",
        "authMode": "api_key",
        "vaultSecretRef": format!("vault:provider.{id}.apiKey")
    })
}

fn fixture(label: &str) -> (PathBuf, DeskDb) {
    let dir = unique_temp_dir(label);
    let db = open(&dir);
    db.upsert_connector(&json!({ "id": CONNECTOR, "kind": "slack", "label": "Slack" }))
        .expect("connector");
    db.create_provider_account(&json!({
        "id": "acc-api",
        "providerKind": "codex",
        "label": "Codex API",
        "authMode": "api_key",
        "vaultSecretRef": "vault:codex_api"
    }))
    .expect("api key account");
    db.create_provider_account(&direct_account("acc-direct"))
        .expect("direct api account");
    db.upsert_provider_binding(
        "bind-api",
        &json!({
            "harness": "codex",
            "model": "gpt-6.2",
            "authMode": "vault_ref",
            "vaultRef": "vault:codex_api",
            "accountId": "acc-api"
        }),
    )
    .expect("api binding");
    db.upsert_provider_binding(
        "bind-direct",
        &json!({
            "harness": "codex",
            "model": "gpt-6.2",
            "authMode": "vault_ref",
            "vaultRef": "vault:provider.acc-direct.apiKey",
            "accountId": "acc-direct"
        }),
    )
    .expect("binding referencing a direct api account");
    db.create_bot(&json!({
        "botId": "b-open",
        "slug": "b-open",
        "displayName": "Open API bot",
        "bindingId": "bind-api",
        "agentHarness": "codex",
        "accountId": "acc-api",
        "subagentConfig": { "mode": "off" }
    }))
    .expect("open bot");
    db.upsert_bot_channel_binding("b-open", CONNECTOR, "owner_chat", false, &json!({}))
        .expect("non-subscription bot keeps an open channel binding");
    db.create_bot(&json!({
        "botId": "b-direct-binding",
        "slug": "b-direct-binding",
        "displayName": "Direct via binding",
        "bindingId": "bind-direct",
        "agentHarness": "codex",
        "accountId": "acc-api",
        "subagentConfig": { "mode": "off" }
    }))
    .expect("direct binding bot");
    db.create_bot(&json!({
        "botId": "b-direct-subagent",
        "slug": "b-direct-subagent",
        "displayName": "Direct via subagent",
        "bindingId": "bind-api",
        "agentHarness": "codex",
        "accountId": "acc-api",
        "subagentConfig": {
            "mode": "manual",
            "failoverOnLimit": false,
            "subAgents": [{ "harness": "codex", "accountId": "acc-direct" }]
        }
    }))
    .expect("direct subagent bot");
    db.create_bot(&json!({
        "botId": "b-direct-step",
        "slug": "b-direct-step",
        "displayName": "Direct via route step",
        "bindingId": "bind-api",
        "agentHarness": "codex",
        "accountId": "acc-api",
        "subagentConfig": { "mode": "off" }
    }))
    .expect("direct step bot");
    db.replace_bot_route_steps(
        "b-direct-step",
        "default",
        &[json!({
            "seq": 1,
            "stepKey": "draft",
            "slot": "bot_draft",
            "bindingId": "bind-direct"
        })],
    )
    .expect("route step referencing a direct api account");
    db.create_bot(&json!({
        "botId": "b-direct-pref",
        "slug": "b-direct-pref",
        "displayName": "Direct via preference",
        "bindingId": "bind-api",
        "agentHarness": "openai-responses",
        "accountId": "acc-direct",
        "subagentConfig": { "mode": "off" }
    }))
    .expect("direct preference bot");
    (dir, db)
}

const DIRECT_BOTS: [&str; 4] = [
    "b-direct-binding",
    "b-direct-subagent",
    "b-direct-step",
    "b-direct-pref",
];

#[test]
fn bots_referencing_direct_api_accounts_require_owner_only_chat() {
    let (dir, db) = fixture("judgment");
    for bot in DIRECT_BOTS {
        assert!(
            db.bot_requires_owner_only_chat(bot).expect("judgment"),
            "{bot} must require ownerOnlyChat"
        );
    }
    assert!(!db.bot_requires_owner_only_chat("b-open").expect("judgment"));
    drop(db);
    fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn point_1_update_bot_rejects_direct_api_reference_on_open_bot() {
    let (dir, db) = fixture("p1");
    assert_rejected_without_writes(&db, &dir, "update_bot preference", |db| {
        db.update_bot(
            "b-open",
            &json!({ "agentHarness": "openai-responses", "accountId": "acc-direct" }),
        )
    });
    assert_rejected_without_writes(&db, &dir, "update_bot subagent", |db| {
        db.update_bot(
            "b-open",
            &json!({
                "subagentConfig": {
                    "mode": "manual",
                    "failoverOnLimit": false,
                    "subAgents": [{ "harness": "codex", "accountId": "acc-direct" }]
                }
            }),
        )
    });
    db.archive_bot("b-direct-binding").expect("archive");
    seed_open_channel_binding(&db, "b-direct-binding");
    assert_rejected_without_writes(&db, &dir, "update_bot reactivate", |db| {
        db.update_bot("b-direct-binding", &json!({ "state": "active" }))
    });
    drop(db);
    fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn point_2_shared_binding_resave_rejects_direct_api_account() {
    let (dir, db) = fixture("p2");
    assert_rejected_without_writes(&db, &dir, "binding resave", |db| {
        db.upsert_provider_binding(
            "bind-api",
            &json!({
                "harness": "codex",
                "model": "gpt-6.2",
                "authMode": "vault_ref",
                "vaultRef": "vault:codex_api",
                "accountId": "acc-direct"
            }),
        )
    });
    drop(db);
    fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn point_3_bot_binding_switch_rejects_direct_api_binding() {
    let (dir, db) = fixture("p3");
    let generation = db.get_bot("b-open").expect("bot")["bindingGeneration"]
        .as_i64()
        .expect("generation");
    assert_rejected_without_writes(&db, &dir, "binding switch", |db| {
        db.switch_bot_binding("b-open", "bind-direct", generation)
    });
    drop(db);
    fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn point_4_route_step_replace_rejects_direct_api_binding() {
    let (dir, db) = fixture("p4");
    assert_rejected_without_writes(&db, &dir, "route steps", |db| {
        db.replace_bot_route_steps(
            "b-open",
            "default",
            &[json!({
                "seq": 1,
                "stepKey": "draft",
                "slot": "bot_draft",
                "bindingId": "bind-direct"
            })],
        )
        .map(Value::Array)
    });
    drop(db);
    fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn point_5_channel_binding_save_rejects_open_binding_for_direct_api_bot() {
    let (dir, db) = fixture("p5");
    for bot in DIRECT_BOTS {
        assert_rejected_without_writes(&db, &dir, bot, |db| {
            db.upsert_bot_channel_binding(bot, CONNECTOR, "owner_chat", false, &json!({}))
        });
        assert_rejected_without_writes(&db, &dir, bot, |db| {
            db.upsert_bot_channel_binding(
                bot,
                CONNECTOR,
                "owner_chat",
                true,
                &json!({ "ownerOnlyChat": false }),
            )
        });
        let saved = db
            .upsert_bot_channel_binding(bot, CONNECTOR, "owner_chat", true, &json!({}))
            .expect("owner-only channel binding is allowed");
        assert_eq!(saved["ownerOnlyChat"], true);
    }
    drop(db);
    fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn point_6_ticket_channel_binding_rejects_open_binding_for_direct_api_bot() {
    let (dir, db) = fixture("p6");
    for bot in DIRECT_BOTS {
        assert_rejected_without_writes(&db, &dir, bot, |db| {
            db.upsert_bot_channel_binding_atomic(bot, CONNECTOR, "owner_chat", false, &json!({}))
        });
        assert_rejected_without_writes(&db, &dir, bot, |db| {
            db.upsert_bot_channel_binding_atomic(
                bot,
                CONNECTOR,
                "owner_chat",
                true,
                &json!({ "ownerOnlyChat": false }),
            )
        });
    }
    drop(db);
    fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn point_7_direct_api_account_changes_reject_open_channel_bots() {
    let (dir, db) = fixture("p7");
    seed_open_channel_binding(&db, "b-direct-subagent");
    assert_rejected_without_writes(&db, &dir, "disable account", |db| {
        db.update_provider_account_for_actor("acc-direct", &json!({ "enabled": false }), None)
    });
    assert_rejected_without_writes(&db, &dir, "rotate key", |db| {
        db.update_provider_account_with_key_rotation("acc-direct", &json!({}), None, "reg-2")
    });
    assert_rejected_without_writes(&db, &dir, "delete account", |db| {
        db.delete_provider_account_revoking_key("acc-direct")
            .map(|()| Value::Null)
    });
    db.create_provider_account(&direct_account("acc-direct-new"))
        .expect("direct account to recreate");
    db.create_bot(&json!({
        "botId": "b-pending",
        "slug": "b-pending",
        "displayName": "Pending direct account",
        "bindingId": "bind-api",
        "agentHarness": "codex",
        "accountId": "acc-api",
        "subagentConfig": {
            "mode": "manual",
            "failoverOnLimit": false,
            "subAgents": [{ "harness": "codex", "accountId": "acc-direct-new" }]
        }
    }))
    .expect("bot naming a direct account");
    db.with_conn(|conn| {
        conn.execute(
            "DELETE FROM provider_accounts WHERE id = 'acc-direct-new'",
            [],
        )?;
        Ok(())
    })
    .expect("account removed before this release");
    seed_open_channel_binding(&db, "b-pending");
    assert_rejected_without_writes(&db, &dir, "create account", |db| {
        db.create_provider_account_with_key(&direct_account("acc-direct-new"), "reg-new")
    });
    let renamed = db
        .update_provider_account_for_actor("acc-direct", &json!({ "label": "Renamed" }), None)
        .expect("label only change does not affect runtime");
    assert_eq!(renamed["label"], "Renamed");
    drop(db);
    fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn point_8_provider_disable_rejects_open_direct_api_bot() {
    let (dir, db) = fixture("p8");
    seed_open_channel_binding(&db, "b-direct-binding");
    db.upsert_bot_channel_binding("b-open", CONNECTOR, "owner_chat", true, &json!({}))
        .expect("tighten unrelated open bot");
    assert_rejected_without_writes(&db, &dir, "patch settings", |db| {
        db.patch_settings_json(&dir, &json!({ "providers": { "disabled": ["codex"] } }))
    });
    assert_rejected_without_writes(&db, &dir, "toggle provider", |db| {
        db.toggle_provider_disabled_for_actor(&dir, "codex", false, true)
    });
    drop(db);
    fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn startup_backfill_raises_direct_api_bot_channel_bindings_to_owner_only() {
    let (dir, db) = fixture("backfill");
    for bot in DIRECT_BOTS {
        seed_open_channel_binding(&db, bot);
    }
    drop(db);
    let reopened = open(&dir);
    for bot in DIRECT_BOTS {
        assert_eq!(
            open_binding_state(&reopened, bot),
            (json!(true), json!(true)),
            "{bot} must be raised to owner-only"
        );
    }
    assert_eq!(
        open_binding_state(&reopened, "b-open"),
        (json!(false), json!(false)),
        "non-subscription bot keeps its open binding"
    );
    drop(reopened);
    fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn subscription_violation_keeps_existing_code() {
    let (dir, db) = fixture("subscription");
    db.upsert_provider_binding(
        "bind-host",
        &json!({ "harness": "agy", "model": "gemini-4-neon", "authMode": "host_cli_login" }),
    )
    .expect("host binding");
    let generation = db.get_bot("b-open").expect("bot")["bindingGeneration"]
        .as_i64()
        .expect("generation");
    assert_code(
        db.switch_bot_binding("b-open", "bind-host", generation),
        SUBSCRIPTION_CODE,
        "subscription switch",
    );
    assert_code(
        db.replace_bot_route_steps(
            "b-open",
            "default",
            &[
                json!({ "seq": 1, "stepKey": "a", "slot": "bot_draft", "bindingId": "bind-host" }),
                json!({ "seq": 2, "stepKey": "b", "slot": "bot_polish", "bindingId": "bind-direct" }),
            ],
        )
        .map(Value::Array),
        DIRECT_CODE,
        "subscription and direct api together",
    );
    drop(db);
    fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn underscore_direct_api_provider_kind_counts_as_direct_api() {
    let (dir, db) = fixture("underscore");
    db.create_provider_account(&json!({
        "id": "acc-underscore",
        "providerKind": "openai_responses",
        "label": "Underscore",
        "authMode": "api_key",
        "vaultSecretRef": "vault:provider.acc-underscore.apiKey"
    }))
    .expect("underscore account");
    db.upsert_provider_binding(
        "bind-underscore",
        &json!({
            "harness": "codex",
            "model": "gpt-6.2",
            "authMode": "vault_ref",
            "vaultRef": "vault:provider.acc-underscore.apiKey",
            "accountId": "acc-underscore"
        }),
    )
    .expect("binding referencing underscore account");
    db.create_bot(&json!({
        "botId": "b-underscore",
        "slug": "b-underscore",
        "displayName": "Underscore",
        "bindingId": "bind-underscore",
        "agentHarness": "codex",
        "accountId": "acc-api",
        "subagentConfig": { "mode": "off" }
    }))
    .expect("underscore bot");
    assert_rejected_without_writes(&db, &dir, "underscore channel binding", |db| {
        db.upsert_bot_channel_binding("b-underscore", CONNECTOR, "owner_chat", false, &json!({}))
    });

    db.create_provider_account(&json!({
        "id": "acc-underscore-new",
        "providerKind": "openai_responses",
        "label": "Underscore new",
        "authMode": "api_key"
    }))
    .expect("account to recreate");
    db.create_bot(&json!({
        "botId": "b-underscore-pending",
        "slug": "b-underscore-pending",
        "displayName": "Underscore pending",
        "bindingId": "bind-api",
        "agentHarness": "codex",
        "accountId": "acc-api",
        "subagentConfig": {
            "mode": "manual",
            "failoverOnLimit": false,
            "subAgents": [{ "harness": "codex", "accountId": "acc-underscore-new" }]
        }
    }))
    .expect("bot naming the underscore account");
    db.with_conn(|conn| {
        conn.execute(
            "DELETE FROM provider_accounts WHERE id = 'acc-underscore-new'",
            [],
        )?;
        Ok(())
    })
    .expect("account removed before this release");
    seed_open_channel_binding(&db, "b-underscore-pending");
    assert_rejected_without_writes(&db, &dir, "create underscore account", |db| {
        db.create_provider_account_with_key(
            &json!({
                "id": "acc-underscore-new",
                "providerKind": "openai_responses",
                "label": "Underscore new",
                "authMode": "api_key"
            }),
            "reg-u",
        )
    });
    drop(db);
    fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn harness_only_direct_api_preference_requires_owner_only_chat() {
    let (dir, db) = fixture("harness-only");
    db.create_bot(&json!({
        "botId": "b-harness-only",
        "slug": "b-harness-only",
        "displayName": "Harness only",
        "bindingId": "bind-api",
        "agentHarness": "openai-responses",
        "subagentConfig": { "mode": "off" }
    }))
    .expect("harness only bot");
    assert_rejected_without_writes(&db, &dir, "harness only", |db| {
        db.upsert_bot_channel_binding("b-harness-only", CONNECTOR, "owner_chat", false, &json!({}))
    });
    drop(db);
    fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn reenabling_subscription_login_account_of_direct_kind_keeps_auto_pool_check() {
    let (dir, db) = fixture("auto-pool");
    db.create_bot(&json!({
        "botId": "b-auto",
        "slug": "b-auto",
        "displayName": "Auto pool",
        "bindingId": "bind-api",
        "agentHarness": "codex",
        "accountId": "acc-api",
        "subagentConfig": { "mode": "auto", "failoverOnLimit": false, "subAgents": [] }
    }))
    .expect("auto pool bot");
    db.upsert_bot_channel_binding("b-auto", CONNECTOR, "owner_chat", false, &json!({}))
        .expect("open binding while no subscription account is active");
    db.create_provider_account(&json!({
        "id": "acc-direct-sub",
        "providerKind": "openai-responses",
        "label": "Direct kind subscription",
        "authMode": "subscription_cli",
        "enabled": false
    }))
    .expect("disabled subscription account");
    let before = snapshot(&db);
    assert_code(
        db.update_provider_account_for_actor("acc-direct-sub", &json!({ "enabled": true }), None),
        SUBSCRIPTION_CODE,
        "re-enable subscription account with an open auto pool bot",
    );
    assert_eq!(before, snapshot(&db), "re-enable must not write");
    drop(db);
    fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn direct_api_code_wins_when_several_open_bots_violate() {
    let (dir, db) = fixture("multi");
    db.create_bot(&json!({
        "botId": "a-sub",
        "slug": "a-sub",
        "displayName": "Subscription bot",
        "bindingId": "bind-api",
        "agentHarness": "codex",
        "subagentConfig": { "mode": "off" }
    }))
    .expect("subscription bot");
    assert!(db.bot_requires_owner_only_chat("a-sub").expect("judgment"));
    seed_open_channel_binding(&db, "a-sub");
    seed_open_channel_binding(&db, "b-direct-subagent");

    assert_rejected_without_writes(&db, &dir, "shared binding resave", |db| {
        db.upsert_provider_binding(
            "bind-api",
            &json!({
                "harness": "codex",
                "model": "gpt-6.3",
                "authMode": "vault_ref",
                "vaultRef": "vault:codex_api",
                "accountId": "acc-api"
            }),
        )
    });
    assert_rejected_without_writes(&db, &dir, "account change", |db| {
        db.update_provider_account_for_actor("acc-api", &json!({ "enabled": false }), None)
    });
    assert_rejected_without_writes(&db, &dir, "provider disable", |db| {
        db.patch_settings_json(&dir, &json!({ "providers": { "disabled": ["codex"] } }))
    });
    drop(db);
    fs::remove_dir_all(dir).expect("cleanup");
}

fn tighten(db: &DeskDb, bot: &str) {
    db.upsert_bot_channel_binding(bot, CONNECTOR, "owner_chat", true, &json!({}))
        .expect("owner-only channel binding");
}

fn resave_api_binding_with_direct_account(db: &DeskDb) -> Result<Value, DbError> {
    db.upsert_provider_binding(
        "bind-api",
        &json!({
            "harness": "codex",
            "model": "gpt-6.2",
            "authMode": "vault_ref",
            "vaultRef": "vault:codex_api",
            "accountId": "acc-direct"
        }),
    )
}

#[test]
fn point_2_shared_binding_resave_checks_archived_linked_bots() {
    let (dir, db) = fixture("p2-archived");
    tighten(&db, "b-open");
    db.create_bot(&json!({
        "botId": "b-archived-linked",
        "slug": "b-archived-linked",
        "displayName": "Archived linked",
        "bindingId": "bind-api",
        "agentHarness": "codex",
        "accountId": "acc-api",
        "subagentConfig": { "mode": "off" }
    }))
    .expect("linked bot");
    db.upsert_bot_channel_binding(
        "b-archived-linked",
        CONNECTOR,
        "owner_chat",
        false,
        &json!({}),
    )
    .expect("open binding on a non-subscription bot");
    db.archive_bot("b-archived-linked").expect("archive");
    assert_rejected_without_writes(
        &db,
        &dir,
        "archived linked bot",
        resave_api_binding_with_direct_account,
    );
    drop(db);
    fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn point_2_shared_binding_resave_checks_route_step_only_bots() {
    let (dir, db) = fixture("p2-route-only");
    tighten(&db, "b-open");
    db.upsert_provider_binding(
        "bind-other",
        &json!({
            "harness": "codex",
            "model": "gpt-6.2",
            "authMode": "vault_ref",
            "vaultRef": "vault:codex_api",
            "accountId": "acc-api"
        }),
    )
    .expect("other binding");
    db.create_bot(&json!({
        "botId": "b-route-only",
        "slug": "b-route-only",
        "displayName": "Route only",
        "bindingId": "bind-other",
        "agentHarness": "codex",
        "accountId": "acc-api",
        "subagentConfig": { "mode": "off" }
    }))
    .expect("route only bot");
    db.replace_bot_route_steps(
        "b-route-only",
        "default",
        &[json!({ "seq": 1, "stepKey": "draft", "slot": "bot_draft", "bindingId": "bind-api" })],
    )
    .expect("route step on the shared binding");
    db.upsert_bot_channel_binding("b-route-only", CONNECTOR, "owner_chat", false, &json!({}))
        .expect("open binding on a non-subscription bot");
    assert_rejected_without_writes(
        &db,
        &dir,
        "route step only bot",
        resave_api_binding_with_direct_account,
    );
    assert_eq!(
        open_binding_state(&db, "b-route-only"),
        (json!(false), json!(false))
    );
    assert_eq!(
        db.list_bot_route_steps("b-route-only").expect("steps")[0]["bindingId"],
        "bind-api"
    );
    drop(db);
    fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn points_5_and_6_reject_reopening_an_owner_only_binding() {
    let (dir, db) = fixture("reopen");
    for bot in DIRECT_BOTS {
        tighten(&db, bot);
        assert_rejected_without_writes(&db, &dir, bot, |db| {
            db.upsert_bot_channel_binding(bot, CONNECTOR, "owner_chat", false, &json!({}))
        });
        assert_rejected_without_writes(&db, &dir, bot, |db| {
            db.upsert_bot_channel_binding_atomic(bot, CONNECTOR, "owner_chat", false, &json!({}))
        });
        assert_eq!(open_binding_state(&db, bot), (json!(true), json!(true)));
    }
    drop(db);
    fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn point_8_matches_the_preferred_harness_case_insensitively() {
    let (dir, db) = fixture("p8-case");
    tighten(&db, "b-open");
    seed_open_channel_binding(&db, "b-direct-binding");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO desk_flags (key, value, updated_at) \
             VALUES ('bot_provider_pref:b-direct-binding', ?1, 1) \
             ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            [r#"{"harness":"Codex","accountId":"acc-api","model":null}"#],
        )?;
        Ok(())
    })
    .expect("mixed case preference");
    assert_rejected_without_writes(&db, &dir, "mixed case harness", |db| {
        db.patch_settings_json(&dir, &json!({ "providers": { "disabled": ["codex"] } }))
    });
    drop(db);
    fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn update_bot_binding_switch_rolls_back_with_rejected_preference() {
    let (dir, db) = fixture("switch-atomic");
    db.upsert_provider_binding(
        "bind-api-2",
        &json!({
            "harness": "codex",
            "model": "gpt-6.2",
            "authMode": "vault_ref",
            "vaultRef": "vault:codex_api",
            "accountId": "acc-api"
        }),
    )
    .expect("second api binding");
    let generation = db.get_bot("b-open").expect("bot")["bindingGeneration"]
        .as_i64()
        .expect("generation");
    assert_rejected_without_writes(&db, &dir, "binding switch with preference", |db| {
        db.update_bot(
            "b-open",
            &json!({
                "bindingId": "bind-api-2",
                "expectedBindingGeneration": generation,
                "agentHarness": "openai-responses",
                "accountId": "acc-direct"
            }),
        )
    });
    assert_eq!(db.get_bot("b-open").expect("bot")["bindingId"], "bind-api");
    drop(db);
    fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn same_value_shared_binding_resave_still_checks_linked_bots() {
    let (dir, db) = fixture("resave-same");
    seed_open_channel_binding(&db, "b-direct-binding");
    assert_rejected_without_writes(&db, &dir, "same value resave", |db| {
        db.upsert_provider_binding(
            "bind-direct",
            &json!({
                "harness": "codex",
                "model": "gpt-6.2",
                "authMode": "vault_ref",
                "vaultRef": "vault:provider.acc-direct.apiKey",
                "accountId": "acc-direct"
            }),
        )
    });
    drop(db);
    fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn corrupt_subagent_config_requires_owner_only_chat() {
    let (dir, db) = fixture("corrupt-subagent");
    corrupt_subagent_config(&db, "b-open");
    assert!(
        db.bot_requires_owner_only_chat("b-open").expect("judgment"),
        "unreadable subagent config must close"
    );
    let before = snapshot(&db);
    assert_code(
        db.upsert_bot_channel_binding("b-open", CONNECTOR, "owner_chat", false, &json!({})),
        SUBSCRIPTION_CODE,
        "open channel binding with corrupt subagent config",
    );
    assert_eq!(before, snapshot(&db));
    drop(db);
    fs::remove_dir_all(dir).expect("cleanup");
}

fn corrupt_subagent_config(db: &DeskDb, bot: &str) {
    db.with_conn(|conn| {
        Ok(conn.execute(
            "UPDATE desk_flags SET value = '{not json' WHERE key = ?1",
            [format!("bot_subagent_config:{bot}")],
        )?)
    })
    .map(|changed| assert_eq!(changed, 1, "subagent flag must exist"))
    .expect("corrupt subagent config");
}

fn event_count(db: &DeskDb, event_type: &str) -> i64 {
    db.with_conn(|conn| {
        Ok(conn.query_row(
            "SELECT COUNT(*) FROM events WHERE type = ?1",
            [event_type],
            |r| r.get(0),
        )?)
    })
    .expect("event count")
}

fn bot_number(db: &DeskDb, bot: &str, field: &str) -> i64 {
    db.get_bot(bot).expect("bot")[field]
        .as_i64()
        .unwrap_or_else(|| panic!("{bot}.{field} must be a number"))
}

#[test]
fn point_7_corrupt_subagent_config_is_closed_for_account_changes() {
    let (dir, db) = fixture("p7-corrupt");
    assert_eq!(
        db.get_bot("b-open").expect("valid bot")["subagentConfigStatus"],
        "valid"
    );
    assert_eq!(
        db.get_bot_detail_payload("b-open").expect("valid detail")["subagentConfigStatus"],
        "valid"
    );
    corrupt_subagent_config(&db, "b-open");
    let corrupt_bot = db.get_bot("b-open").expect("corrupt bot");
    assert_eq!(corrupt_bot["subagentConfig"], Value::Null);
    assert_eq!(corrupt_bot["subagentConfigStatus"], "corrupt");
    let corrupt_detail = db.get_bot_detail_payload("b-open").expect("corrupt detail");
    assert_eq!(corrupt_detail["subagentConfig"], Value::Null);
    assert_eq!(corrupt_detail["subagentConfigStatus"], "corrupt");

    let before = snapshot(&db);
    assert_code_for_bot(
        db.create_provider_account(&direct_account("acc-direct-new")),
        DIRECT_CODE,
        "b-open",
        "direct api account create with corrupt subagent config",
    );
    assert_eq!(
        before,
        snapshot(&db),
        "direct api account create must not write"
    );

    let before = snapshot(&db);
    assert_code_for_bot(
        db.create_provider_account(&json!({
            "id": "acc-sub-new",
            "providerKind": "codex",
            "label": "Codex login",
            "authMode": "subscription_cli"
        })),
        SUBSCRIPTION_CODE,
        "b-open",
        "subscription account create with a corrupt subagent config",
    );
    assert_eq!(
        before,
        snapshot(&db),
        "subscription account create must not write"
    );
    drop(db);
    fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn update_bot_switch_with_unrelated_fields_still_checks_owner_only() {
    let (dir, db) = fixture("switch-unrelated");
    let generation = bot_number(&db, "b-open", "bindingGeneration");
    assert_rejected_without_writes(&db, &dir, "switch with displayName", |db| {
        db.update_bot(
            "b-open",
            &json!({
                "bindingId": "bind-direct",
                "expectedBindingGeneration": generation,
                "displayName": "Renamed"
            }),
        )
    });
    assert_rejected_without_writes(&db, &dir, "switch while archiving", |db| {
        db.update_bot(
            "b-open",
            &json!({
                "bindingId": "bind-direct",
                "expectedBindingGeneration": generation,
                "state": "archived"
            }),
        )
    });
    drop(db);
    fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn allowed_same_value_resave_does_not_bump_linked_bots() {
    let (dir, db) = fixture("resave-no-bump");
    let generation = bot_number(&db, "b-open", "bindingGeneration");
    let epoch = bot_number(&db, "b-open", "policyEpoch");
    let changed_events = event_count(&db, "bot.binding.changed");
    let saved = db
        .upsert_provider_binding(
            "bind-api",
            &json!({
                "harness": "codex",
                "model": "gpt-6.2",
                "authMode": "vault_ref",
                "vaultRef": "vault:codex_api",
                "accountId": "acc-api"
            }),
        )
        .expect("same value resave of a binding whose linked bots comply");
    assert_eq!(saved["affectedBots"], json!([]));
    assert_eq!(bot_number(&db, "b-open", "bindingGeneration"), generation);
    assert_eq!(bot_number(&db, "b-open", "policyEpoch"), epoch);
    assert_eq!(event_count(&db, "bot.binding.changed"), changed_events);
    drop(db);
    fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn mixed_update_bot_switch_commits_with_the_other_fields() {
    let (dir, db) = fixture("switch-mixed-ok");
    db.upsert_provider_binding(
        "bind-api-2",
        &json!({
            "harness": "codex",
            "model": "gpt-6.2",
            "authMode": "vault_ref",
            "vaultRef": "vault:codex_api",
            "accountId": "acc-api"
        }),
    )
    .expect("second api binding");
    let generation = bot_number(&db, "b-open", "bindingGeneration");
    let switched_events = event_count(&db, "bot.binding.switched");
    let updated_events = event_count(&db, "bot.updated");
    let bot = db
        .update_bot_with_actor(
            "b-open",
            &json!({
                "bindingId": "bind-api-2",
                "expectedBindingGeneration": generation,
                "displayName": "Renamed"
            }),
            "mobile:standard",
            false,
        )
        .expect("mixed switch on a compliant bot");
    assert_eq!(bot["bindingId"], "bind-api-2");
    assert_eq!(bot["displayName"], "Renamed");
    assert_eq!(
        bot_number(&db, "b-open", "bindingGeneration"),
        generation + 1
    );
    assert_eq!(
        event_count(&db, "bot.binding.switched"),
        switched_events + 1
    );
    assert_eq!(event_count(&db, "bot.updated"), updated_events + 1);
    let actor: Option<String> = db
        .with_conn(|conn| {
            Ok(conn
                .query_row(
                    "SELECT value FROM desk_flags WHERE key = 'bot_write_mode_actor:b-open'",
                    [],
                    |r| r.get(0),
                )
                .ok())
        })
        .expect("actor flag");
    assert_eq!(actor.as_deref(), Some("mobile:standard"));
    drop(db);
    fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn missing_subagent_config_reports_missing_status() {
    let (dir, db) = fixture("subagent-status-missing");
    db.with_conn(|conn| {
        Ok(conn.execute(
            "DELETE FROM desk_flags WHERE key = 'bot_subagent_config:b-open'",
            [],
        )?)
    })
    .expect("delete subagent flag");
    let bot = db.get_bot("b-open").expect("bot");
    assert_eq!(bot["subagentConfig"], Value::Null);
    assert_eq!(bot["subagentConfigStatus"], "missing");
    let detail = db.get_bot_detail_payload("b-open").expect("detail");
    assert_eq!(detail["subagentConfig"], Value::Null);
    assert_eq!(detail["subagentConfigStatus"], "missing");
    drop(db);
    fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn corrupt_legacy_bot_pref_closes_account_changes_and_provider_disable() {
    let (dir, db) = fixture("corrupt-legacy-bot-pref");
    db.with_conn(|conn| {
        conn.execute(
            "DELETE FROM desk_flags WHERE key = 'bot_provider_pref:b-open'",
            [],
        )?;
        conn.execute(
            "INSERT INTO desk_flags (key, value, updated_at) VALUES ('bot_pref:b-open', '{not json', 1)",
            [],
        )?;
        Ok(())
    })
    .expect("seed corrupt legacy bot_pref");

    assert!(
        db.bot_requires_owner_only_chat("b-open")
            .expect("owner-only judgment"),
        "corrupt legacy bot_pref must close"
    );
    assert!(
        matches!(
            db.get_bot_provider_preference("b-open"),
            Err(DbError::Json(_))
        ),
        "direct preference read must fail closed on corrupt legacy bot_pref"
    );
    let detail = db
        .get_bot_detail_payload("b-open")
        .expect("detail remains readable for inspection");
    assert_eq!(detail["providerPreference"], Value::Null);

    let before = snapshot(&db);
    let settings_before = settings_file(&dir);
    assert_code_for_bot(
        db.create_provider_account(&direct_account("acc-direct-corrupt-pref")),
        DIRECT_CODE,
        "b-open",
        "direct api account create with corrupt legacy bot_pref",
    );
    assert_eq!(
        before,
        snapshot(&db),
        "direct api account create must not write"
    );
    assert_eq!(settings_before, settings_file(&dir));

    assert_code_for_bot(
        db.update_provider_account("acc-api", &json!({ "enabled": false })),
        SUBSCRIPTION_CODE,
        "b-open",
        "account disable with corrupt legacy bot_pref",
    );
    assert_eq!(before, snapshot(&db), "account disable must not write");

    assert_code_for_bot(
        db.patch_settings_json(&dir, &json!({ "providers": { "disabled": ["agy"] } })),
        SUBSCRIPTION_CODE,
        "b-open",
        "provider disable with corrupt legacy bot_pref",
    );
    assert_eq!(before, snapshot(&db), "provider disable must not write");
    assert_eq!(settings_before, settings_file(&dir));

    db.update_bot(
        "b-open",
        &json!({ "agentHarness": "codex", "accountId": "acc-api" }),
    )
    .expect("repairing corrupt legacy bot_pref must succeed");
    assert!(
        !db.bot_requires_owner_only_chat("b-open")
            .expect("repaired bot reopens")
    );
    let legacy_remaining: Option<String> = db
        .with_conn(|conn| {
            Ok(conn
                .query_row(
                    "SELECT value FROM desk_flags WHERE key = 'bot_pref:b-open'",
                    [],
                    |r| r.get(0),
                )
                .ok())
        })
        .expect("check legacy flag");
    assert_eq!(legacy_remaining, None);

    drop(db);
    fs::remove_dir_all(dir).expect("cleanup");
}
