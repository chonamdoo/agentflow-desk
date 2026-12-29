#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;

use af_desk_db::bot_answer_source::{
    BINDING_ACCOUNT_MISMATCH, BINDING_HAS_NO_CHAT, BINDING_KEY_NEEDS_ACCOUNT, BindingWriteMode,
    BotAnswerChange, BotAnswerSelection, BotAnswerSource, BotBindingSwitch,
};
use af_desk_db::direct_api_binding::BotRuntimeSelection;
use af_desk_db::read_bots::BotProviderPreference;
use af_desk_db::settings::{DefaultProviderKind, resolve_default_provider_for_kind};
use af_desk_db::{DbError, DeskDb};
use af_protocol::providers::ProviderId;
use rusqlite::params;
use serde_json::{Value, json};

const UNREGISTERED: [(&str, Option<&str>, Option<&str>); 6] = [
    ("gemini", None, None),
    ("ollama", None, None),
    ("lmstudio", None, None),
    ("acp", None, None),
    ("openai-compat", Some("http://127.0.0.1:1234"), None),
    (
        "http-media",
        Some("http://127.0.0.1:1234"),
        Some("fal-image"),
    ),
];

fn open_db() -> DeskDb {
    DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir())).expect("open db")
}

fn save_binding(db: &DeskDb, binding_id: &str, harness: &str, model: &str) {
    db.upsert_provider_binding(
        binding_id,
        &json!({"harness": harness, "model": model, "authMode": "none"}),
    )
    .expect("save binding");
}

fn save_unregistered_binding(db: &DeskDb, harness: &str) -> String {
    let (_, endpoint, adapter) = UNREGISTERED
        .into_iter()
        .find(|(name, _, _)| *name == harness)
        .expect("known harness");
    let binding_id = format!("bind-{harness}");
    let mut body = json!({"harness": harness, "model": "m1", "authMode": "none"});
    if let Some(endpoint) = endpoint {
        body["endpoint"] = json!(endpoint);
    }
    if let Some(adapter) = adapter {
        body["adapter"] = json!(adapter);
    }
    db.upsert_provider_binding(&binding_id, &body)
        .expect("a binding that no bot uses for answers is still saved");
    binding_id
}

fn create_bot(db: &DeskDb, bot_id: &str, extra: Value) -> Result<Value, DbError> {
    let mut body = json!({"botId": bot_id, "slug": bot_id, "displayName": bot_id});
    for (key, value) in extra.as_object().expect("object") {
        body[key] = value.clone();
    }
    db.create_bot(&body)
}

fn preference(
    harness: Option<&str>,
    model: Option<&str>,
    account_id: Option<&str>,
) -> BotProviderPreference {
    let owned = |value: Option<&str>| value.map(ToString::to_string);
    BotProviderPreference {
        harness: owned(harness),
        model: owned(model),
        account_id: owned(account_id),
    }
}

fn from_binding(
    harness: &str,
    model: Option<&str>,
    account_id: Option<&str>,
) -> BotAnswerSelection {
    BotAnswerSelection {
        source: BotAnswerSource::Binding,
        runtime: preference(Some(harness), model, account_id),
        direct_api: false,
        runtime_selection: BotRuntimeSelection::Unchanged,
    }
}

fn answer(db: &DeskDb, bot_id: &str) -> BotAnswerSelection {
    db.bot_answer_selection(bot_id).expect("answer")
}

fn refusal<T: std::fmt::Debug>(expected: &str, result: Result<T, DbError>) -> String {
    match result {
        Err(DbError::Conflict { code, message }) if code == expected => message,
        other => panic!("expected {expected}, got {other:?}"),
    }
}

fn switch<'a>(bot_id: &'a str, binding_id: &'a str) -> BotBindingSwitch<'a> {
    BotBindingSwitch {
        bot_id,
        binding_id,
        expected_binding_generation: 1,
        clear_bot_model: false,
        write_mode_actor: None,
    }
}

fn stored_rows(db: &DeskDb) -> Vec<String> {
    db.with_conn(|conn| {
        let mut rows = Vec::new();
        for table in ["bots", "desk_flags", "provider_bindings", "events"] {
            let mut stmt = conn.prepare(&format!("SELECT * FROM {table} ORDER BY 1"))?;
            let columns = stmt.column_count();
            let mut found = stmt.query([])?;
            while let Some(row) = found.next()? {
                let mut line = table.to_string();
                for column in 0..columns {
                    line.push_str(&format!("|{:?}", row.get_ref(column)?));
                }
                rows.push(line);
            }
        }
        Ok(rows)
    })
    .expect("dump rows")
}

#[test]
fn the_bot_model_comes_first_then_the_binding_then_the_default() {
    let db = open_db();
    save_binding(&db, "bind-a", "claude-code", "claude-sonnet-5-5");

    create_bot(&db, "b-default", json!({})).expect("bot without a binding");
    assert_eq!(answer(&db, "b-default"), BotAnswerSelection::bot_default());

    create_bot(&db, "b-binding", json!({"bindingId": "bind-a"})).expect("bot with a binding");
    assert_eq!(
        answer(&db, "b-binding"),
        from_binding("claude", Some("claude-sonnet-5-5"), None)
    );

    for (bot_id, chosen, expected) in [
        (
            "b-harness",
            json!({"agentHarness": "codex"}),
            preference(Some("codex"), None, None),
        ),
        (
            "b-model",
            json!({"model": "gpt-6.2"}),
            preference(None, Some("gpt-6.2"), None),
        ),
    ] {
        let mut body = chosen;
        body["bindingId"] = json!("bind-a");
        create_bot(&db, bot_id, body).expect("bot with a model");
        assert_eq!(
            answer(&db, bot_id),
            BotAnswerSelection {
                source: BotAnswerSource::BotModel,
                runtime: expected,
                direct_api: false,
                runtime_selection: BotRuntimeSelection::Unchanged,
            },
            "{bot_id}"
        );
    }
}

#[test]
fn every_registered_provider_answers_through_its_binding() {
    for provider in ProviderId::ALL {
        let registration = provider.registration();
        let db = open_db();
        for (binding_id, model, expected) in [
            ("bind-model", "m1", Some("m1")),
            ("bind-default", "default", None),
        ] {
            save_binding(&db, binding_id, registration.bot_binding_harness, model);
            let bot_id = format!("b-{binding_id}");
            create_bot(&db, &bot_id, json!({"bindingId": binding_id})).expect("create bot");
            assert_eq!(
                answer(&db, &bot_id),
                from_binding(registration.id, expected, None),
                "{} {model}",
                registration.id
            );
        }
    }
}

#[test]
fn a_binding_without_an_account_is_not_refused_when_it_holds_no_key() {
    for provider in ProviderId::ALL {
        let registration = provider.registration();
        for auth_mode in ["none", "host_cli_login"] {
            let db = open_db();
            db.upsert_provider_binding(
                "bind-no-account",
                &json!({
                    "harness": registration.bot_binding_harness,
                    "model": "m1",
                    "authMode": auth_mode,
                }),
            )
            .expect("save binding");
            create_bot(&db, "b-new", json!({"bindingId": "bind-no-account"}))
                .expect("a missing account alone refuses nothing");
            assert_eq!(
                answer(&db, "b-new"),
                from_binding(registration.id, Some("m1"), None),
                "{} {auth_mode}",
                registration.id
            );
        }
    }
}

#[test]
fn a_binding_with_two_problems_is_refused_for_the_one_to_fix_first() {
    let db = open_db();
    db.create_provider_account(&json!({
        "id": "acc-codex",
        "providerKind": "codex",
        "label": "acc-codex",
        "authMode": "api_key",
        "vaultSecretRef": "vault:acc-codex"
    }))
    .expect("create account");
    for (binding_id, harness, account_id, code) in [
        (
            "no-chat-and-only-a-key",
            "gemini",
            None,
            BINDING_HAS_NO_CHAT,
        ),
        (
            "no-chat-and-other-owner",
            "gemini",
            Some("acc-codex"),
            BINDING_HAS_NO_CHAT,
        ),
        (
            "other-owner-and-a-key",
            "claude-code",
            Some("acc-codex"),
            BINDING_ACCOUNT_MISMATCH,
        ),
        ("only-a-key", "claude-code", None, BINDING_KEY_NEEDS_ACCOUNT),
    ] {
        db.upsert_provider_binding(
            binding_id,
            &json!({
                "harness": harness,
                "model": "m1",
                "authMode": "vault_ref",
                "vaultRef": "vault:acc-codex",
                "accountId": account_id,
            }),
        )
        .expect("a binding that no bot uses for answers is still saved");
        let message = refusal(
            code,
            create_bot(&db, "b-new", json!({"bindingId": binding_id})),
        );
        assert!(message.contains(binding_id), "{message}");
    }
}

#[test]
fn reactivating_a_bot_is_refused_while_its_binding_cannot_answer() {
    let db = open_db();
    let binding_id = save_unregistered_binding(&db, "gemini");
    attach(&db, "b-asleep", Some(&binding_id), None);
    db.archive_bot("b-asleep").expect("archive");
    let archived = stored_rows(&db);

    refusal(
        "binding_has_no_chat",
        db.update_bot("b-asleep", &json!({"state": "active"})),
    );
    assert_eq!(stored_rows(&db), archived);

    db.update_bot(
        "b-asleep",
        &json!({"state": "active", "agentHarness": "codex"}),
    )
    .expect("a bot model of its own answers instead of the binding");
}

#[test]
fn a_binding_without_a_registered_provider_is_refused_where_it_would_answer() {
    for (harness, _, _) in UNREGISTERED {
        let db = open_db();
        let binding_id = save_unregistered_binding(&db, harness);
        save_binding(&db, "bind-ok", "codex", "gpt-6.2");
        create_bot(&db, "b-ok", json!({"bindingId": "bind-ok"})).expect("create bot");
        let before = stored_rows(&db);

        for message in [
            refusal(
                BINDING_HAS_NO_CHAT,
                create_bot(&db, "b-new", json!({"bindingId": binding_id})),
            ),
            refusal(
                BINDING_HAS_NO_CHAT,
                db.switch_bot_binding("b-ok", &binding_id, 1),
            ),
            refusal(
                BINDING_HAS_NO_CHAT,
                db.write_bot_binding_switch(
                    &switch("b-ok", &binding_id),
                    BindingWriteMode::Preview,
                ),
            ),
        ] {
            assert!(
                message.contains(harness) && message.contains(&binding_id),
                "{harness}: {message}"
            );
        }
        assert_eq!(
            stored_rows(&db),
            before,
            "{harness}: a refusal saves nothing"
        );

        create_bot(
            &db,
            "b-own-model",
            json!({"bindingId": binding_id, "agentHarness": "codex"}),
        )
        .expect("a bot with its own model keeps the binding for other uses");
        assert_eq!(answer(&db, "b-own-model").source, BotAnswerSource::BotModel);
    }
}

#[test]
fn a_shared_binding_cannot_become_one_that_leaves_a_bot_without_an_answer() {
    let db = open_db();
    save_binding(&db, "bind-shared", "codex", "gpt-6.2");
    create_bot(&db, "b-shared", json!({"bindingId": "bind-shared"})).expect("create bot");
    let before = stored_rows(&db);
    let unregistered = json!({"harness": "gemini", "model": "gemini-2.5-pro", "authMode": "none"});
    for mode in [BindingWriteMode::Preview, BindingWriteMode::Save] {
        refusal(
            BINDING_HAS_NO_CHAT,
            db.write_provider_binding("bind-shared", &unregistered, None, mode),
        );
    }
    assert_eq!(stored_rows(&db), before);
}

#[test]
fn a_vault_key_answers_only_through_an_account_of_the_same_provider() {
    let db = open_db();
    for (id, kind) in [("acc-codex", "codex"), ("acc-claude", "claude")] {
        db.create_provider_account(&json!({
            "id": id,
            "providerKind": kind,
            "label": id,
            "authMode": "api_key",
            "vaultSecretRef": format!("vault:{id}")
        }))
        .expect("create account");
    }
    let mut vault_binding = json!({
        "harness": "codex",
        "model": "gpt-6.2",
        "authMode": "vault_ref",
        "vaultRef": "vault:acc-codex"
    });
    db.upsert_provider_binding("bind-key-only", &vault_binding)
        .expect("binding with only a key");
    vault_binding["accountId"] = json!("acc-claude");
    db.upsert_provider_binding("bind-other-owner", &vault_binding)
        .expect("binding with another provider's account");
    vault_binding["accountId"] = json!("acc-codex");
    db.upsert_provider_binding("bind-account", &vault_binding)
        .expect("binding with its own account");

    for (binding_id, code) in [
        ("bind-key-only", BINDING_KEY_NEEDS_ACCOUNT),
        ("bind-other-owner", BINDING_ACCOUNT_MISMATCH),
    ] {
        let message = refusal(
            code,
            create_bot(&db, "b-key", json!({"bindingId": binding_id})),
        );
        assert!(message.contains(binding_id), "{message}");
    }
    create_bot(&db, "b-key", json!({"bindingId": "bind-account"})).expect("create bot");
    assert_eq!(
        answer(&db, "b-key"),
        from_binding("codex", Some("gpt-6.2"), Some("acc-codex"))
    );
}

#[test]
fn a_preview_reports_the_same_change_as_the_save_and_writes_nothing() {
    let db = open_db();
    save_binding(&db, "bind-codex", "codex", "gpt-6.2");
    save_binding(&db, "bind-claude", "claude-code", "claude-sonnet-5-5");
    create_bot(&db, "b-one", json!({"bindingId": "bind-codex"})).expect("create bot");
    create_bot(
        &db,
        "b-own-model",
        json!({"bindingId": "bind-codex", "agentHarness": "agy"}),
    )
    .expect("create bot with its own model");
    let before = stored_rows(&db);

    let to_claude = BotAnswerChange {
        bot_id: "b-one".to_string(),
        before: Some(from_binding("codex", Some("gpt-6.2"), None)),
        after: from_binding("claude", Some("claude-sonnet-5-5"), None),
    };
    let previewed = db
        .write_bot_binding_switch(&switch("b-one", "bind-claude"), BindingWriteMode::Preview)
        .expect("preview the switch");
    assert_eq!(previewed, [to_claude]);
    assert_eq!(stored_rows(&db), before, "a switch preview writes nothing");

    let next = json!({"harness": "codex", "model": "gpt-6.2-sol", "authMode": "none"});
    let (_, previewed) = db
        .write_provider_binding("bind-codex", &next, None, BindingWriteMode::Preview)
        .expect("preview the binding");
    assert_eq!(stored_rows(&db), before, "a binding preview writes nothing");
    let (_, saved) = db
        .write_provider_binding("bind-codex", &next, None, BindingWriteMode::Save)
        .expect("save the binding");
    assert_eq!(previewed, saved);
    assert_eq!(
        saved,
        [BotAnswerChange {
            bot_id: "b-one".to_string(),
            before: Some(from_binding("codex", Some("gpt-6.2"), None)),
            after: from_binding("codex", Some("gpt-6.2-sol"), None),
        }],
        "a bot with its own model is not listed"
    );
}

#[test]
fn a_bot_keeps_its_own_model_until_the_switch_clears_it() {
    let db = open_db();
    save_binding(&db, "bind-codex", "codex", "gpt-6.2");
    save_binding(&db, "bind-claude", "claude-code", "claude-sonnet-5-5");
    create_bot(
        &db,
        "b-model",
        json!({"bindingId": "bind-codex", "agentHarness": "agy"}),
    )
    .expect("create bot");
    let own_model = answer(&db, "b-model");

    let kept = db
        .write_bot_binding_switch(&switch("b-model", "bind-claude"), BindingWriteMode::Save)
        .expect("switch the binding only");
    assert_eq!(kept, []);
    assert_eq!(answer(&db, "b-model"), own_model);

    let cleared = db
        .write_bot_binding_switch(
            &BotBindingSwitch {
                expected_binding_generation: 2,
                clear_bot_model: true,
                ..switch("b-model", "bind-codex")
            },
            BindingWriteMode::Save,
        )
        .expect("switch and clear the bot model");
    let by_binding = from_binding("codex", Some("gpt-6.2"), None);
    assert_eq!(answer(&db, "b-model"), by_binding);
    assert_eq!(
        cleared,
        [BotAnswerChange {
            bot_id: "b-model".to_string(),
            before: Some(own_model),
            after: by_binding,
        }]
    );
}

const KEEPS_ANSWERS_MIGRATION: &str = "20261223060000_bot_model_before_binding_answers";

struct OldInstall {
    root: PathBuf,
    db_path: PathBuf,
}

impl OldInstall {
    fn new(label: &str) -> (Self, DeskDb) {
        let root =
            std::env::temp_dir().join(format!("af-answer-source-{label}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let migrations = root.join("migrations");
        for entry in fs::read_dir(af_desk_db::test_support::migrations_dir()).expect("migrations") {
            let entry = entry.expect("migration");
            let sql = entry.path().join("migration.sql");
            if entry.file_name() == KEEPS_ANSWERS_MIGRATION || !sql.is_file() {
                continue;
            }
            let copied = migrations.join(entry.file_name());
            fs::create_dir_all(&copied).expect("mkdir migration");
            fs::copy(sql, copied.join("migration.sql")).expect("copy migration");
        }
        let db_path = root.join("agentflow.db");
        let db = DeskDb::open(&db_path, Some(&migrations)).expect("open old install");
        (Self { root, db_path }, db)
    }

    fn upgrade(&self) -> DeskDb {
        DeskDb::open(
            &self.db_path,
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("upgrade")
    }
}

impl Drop for OldInstall {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn attach(db: &DeskDb, bot_id: &str, binding_id: Option<&str>, flag: Option<(&str, &str)>) {
    create_bot(db, bot_id, json!({})).expect("create bot");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bots SET binding_id = ?2 WHERE bot_id = ?1",
            params![bot_id, binding_id],
        )?;
        conn.execute(
            "DELETE FROM desk_flags WHERE key IN ('bot_provider_pref:' || ?1, 'bot_pref:' || ?1)",
            [bot_id],
        )?;
        if let Some((prefix, value)) = flag {
            conn.execute(
                "INSERT INTO desk_flags (key, value, updated_at) VALUES (?1, ?2, 5)",
                params![format!("{prefix}:{bot_id}"), value],
            )?;
        }
        Ok(())
    })
    .expect("attach the binding as an older server did");
}

fn preference_rows(db: &DeskDb, bot_id: &str) -> Vec<(String, String, i64)> {
    db.with_conn(|conn| {
        let mut stmt = conn.prepare(
            "SELECT key, value, updated_at FROM desk_flags \
             WHERE key IN ('bot_provider_pref:' || ?1, 'bot_pref:' || ?1) ORDER BY key",
        )?;
        let rows = stmt
            .query_map([bot_id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<Vec<_>, _>>()?;
        Ok(rows)
    })
    .expect("read the stored preference")
}

#[test]
fn an_upgrade_writes_the_model_that_answered_only_where_none_was_chosen() {
    let blank = r#"{"harness":null,"model":null,"accountId":null}"#;
    let (install, old) = OldInstall::new("upgrade");
    let mut unchosen = Vec::new();
    for provider in ProviderId::ALL {
        let registration = provider.registration();
        let binding_id = format!("bind-{}", registration.id);
        save_binding(&old, &binding_id, registration.bot_binding_harness, "m1");
        unchosen.push((format!("b-{}", registration.id), binding_id, None));
    }
    for (harness, _, _) in UNREGISTERED {
        let binding_id = save_unregistered_binding(&old, harness);
        unchosen.push((format!("b-{harness}"), binding_id, None));
    }
    for (bot_id, flag) in [
        ("b-blank", ("bot_provider_pref", blank)),
        (
            "b-spaces",
            ("bot_provider_pref", r#"{"harness":"  ","model":""}"#),
        ),
        ("b-older-blank", ("bot_pref", blank)),
    ] {
        unchosen.push((bot_id.to_string(), "bind-claude".to_string(), Some(flag)));
    }
    for (bot_id, binding_id, flag) in &unchosen {
        attach(&old, bot_id, Some(binding_id), *flag);
    }
    old.with_conn(|conn| {
        conn.execute(
            "INSERT INTO provider_bindings (binding_id, harness, model, auth_mode, vault_ref) \
             VALUES ('bind-direct', 'openai-responses', 'm1', 'vault_ref', 'vault:provider.x.apiKey')",
            [],
        )?;
        Ok(())
    })
    .expect("seed a direct API binding");
    let untouched = [
        (
            "b-harness",
            Some("bind-claude"),
            Some(("bot_provider_pref", r#"{"harness":"agy"}"#)),
        ),
        (
            "b-model",
            Some("bind-claude"),
            Some(("bot_provider_pref", r#"{"model":"gpt-6.2"}"#)),
        ),
        (
            "b-account",
            Some("bind-claude"),
            Some(("bot_provider_pref", r#"{"accountId":"acc-1"}"#)),
        ),
        (
            "b-older",
            Some("bind-claude"),
            Some(("bot_pref", r#"{"harness":"claude"}"#)),
        ),
        (
            "b-corrupt",
            Some("bind-claude"),
            Some(("bot_provider_pref", "{oops")),
        ),
        ("b-direct", Some("bind-direct"), None),
        (
            "b-direct-blank",
            Some("bind-direct"),
            Some(("bot_provider_pref", blank)),
        ),
        ("b-unbound", None, None),
    ];
    for (bot_id, binding_id, flag) in untouched {
        attach(&old, bot_id, binding_id, flag);
    }
    let direct_before = ["b-direct", "b-direct-blank"]
        .map(|bot_id| old.bot_runtime_selection(bot_id).expect("selection"));
    old.close().expect("close old install");

    let db = install.upgrade();
    let answered_before = resolve_default_provider_for_kind(
        DefaultProviderKind::Bot,
        &json!({"providers": {"default": "claude"}}),
    );
    for (bot_id, _, _) in &unchosen {
        assert_eq!(
            answer(&db, bot_id),
            BotAnswerSelection {
                source: BotAnswerSource::BotModel,
                runtime: preference(Some(&answered_before), None, None),
                direct_api: false,
                runtime_selection: BotRuntimeSelection::Unchanged,
            },
            "{bot_id}"
        );
    }
    for (bot_id, _, flag) in untouched {
        let kept = flag.map(|(prefix, value)| (format!("{prefix}:{bot_id}"), value.to_string(), 5));
        assert_eq!(
            preference_rows(&db, bot_id),
            Vec::from_iter(kept),
            "{bot_id} keeps exactly what it had"
        );
    }
    assert_eq!(
        ["b-direct", "b-direct-blank"]
            .map(|bot_id| db.bot_runtime_selection(bot_id).expect("selection")),
        direct_before
    );
    assert!(answer(&db, "b-direct").direct_api);

    let upgraded = stored_rows(&db);
    let sql = fs::read_to_string(
        af_desk_db::test_support::migrations_dir()
            .join(KEEPS_ANSWERS_MIGRATION)
            .join("migration.sql"),
    )
    .expect("read migration");
    db.with_conn(|conn| Ok(conn.execute_batch(&sql)?))
        .expect("run it again");
    assert_eq!(stored_rows(&db), upgraded, "a second run changes nothing");
    db.close().expect("close");
}
