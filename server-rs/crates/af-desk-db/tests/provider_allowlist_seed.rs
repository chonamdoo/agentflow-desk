#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use af_desk_db::{
    DeskDb, PROVIDER_ALLOWLIST_MAX_ENTRIES, ProviderAllowlistEntry, ProviderAllowlistTruncation,
    fair_share_provider_allowlist, read_provider_allowlist,
};
use serde_json::{Value, json};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-db-allowlist-{label}-{}-{seq}-{}",
        std::process::id(),
        uuid_like()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn uuid_like() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}

fn open_db(dir: &Path) -> DeskDb {
    DeskDb::open(
        &dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db")
}

fn write_settings(dir: &Path, settings: &Value) {
    fs::write(
        dir.join("settings.json"),
        serde_json::to_string_pretty(settings).expect("settings json"),
    )
    .expect("write settings");
}

fn seeded_allowlist(dir: &Path) -> Vec<af_desk_db::ProviderAllowlistEntry> {
    read_provider_allowlist(&af_desk_db::read_settings_json(dir)).expect("allowlist seeded")
}

fn settings_updated_events(db: &DeskDb) -> Vec<Value> {
    db.list_events_after(0, 500)
        .expect("events")
        .into_iter()
        .filter(|ev| ev.event_type == "settings.updated")
        .map(|ev| ev.payload)
        .collect()
}

fn count_by_provider(entries: &[af_desk_db::ProviderAllowlistEntry]) -> BTreeMap<String, usize> {
    let mut out = BTreeMap::new();
    for entry in entries {
        *out.entry(entry.provider.clone()).or_insert(0) += 1;
    }
    out
}

#[test]
fn non_owner_cannot_replace_provider_settings() {
    let dir = temp_dir("sandbox-owner");
    let db = open_db(&dir);
    let initial = json!({"providers":{"agyReadOnlySandbox":true}});
    write_settings(&dir, &initial);
    for providers in [
        json!([]),
        json!("off"),
        Value::Null,
        json!(false),
        json!(0),
        json!({"agyReadOnlySandbox":null}),
    ] {
        let result = db.patch_settings_json_for_actor(
            &dir,
            &json!({"providers": providers}),
            af_desk_db::SettingsWriter::Other,
        );
        assert!(
            matches!(
                result,
                Err(af_desk_db::DbError::Forbidden {
                    code: "owner_required",
                    ..
                })
            ),
            "{result:?}"
        );
    }
    let stored: Value =
        serde_json::from_slice(&fs::read(dir.join("settings.json")).expect("read settings"))
            .expect("settings JSON");
    assert_eq!(stored, initial);
    fs::remove_dir_all(dir).expect("cleanup");
}

#[test]
fn initial_seed_persists_through_settings_updated_event() {
    let dir = temp_dir("seed-event");
    let db = open_db(&dir);
    db.ensure_initial_provider_policy_seeded(&dir)
        .expect("seed allowlist");
    let events = settings_updated_events(&db);
    assert_eq!(events.len(), 1, "{events:?}");
    let allowlist = events[0]["settings"]["providers"]["allowlist"]
        .as_array()
        .expect("event carries allowlist");
    assert_eq!(allowlist.len(), seeded_allowlist(&dir).len());

    db.ensure_initial_provider_policy_seeded(&dir)
        .expect("seed is idempotent");
    assert_eq!(settings_updated_events(&db).len(), 1);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn boot_seed_before_clients_writes_the_allowlist_without_an_event() {
    let dir = temp_dir("boot-seed");
    let db = open_db(&dir);
    db.seed_initial_provider_policy_before_clients(&dir)
        .expect("boot seed");
    assert!(!seeded_allowlist(&dir).is_empty());
    assert!(settings_updated_events(&db).is_empty());
    db.ensure_initial_provider_policy_seeded(&dir)
        .expect("runtime seed is a no-op after boot");
    assert!(settings_updated_events(&db).is_empty());
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn account_append_persists_through_settings_updated_event() {
    let dir = temp_dir("append-event");
    let db = open_db(&dir);
    db.ensure_initial_provider_policy_seeded(&dir)
        .expect("seed allowlist");
    let before = settings_updated_events(&db).len();
    db.append_account_to_provider_allowlist(
        &dir,
        "codex",
        "acc-append-event",
        Some("gpt-x-append"),
    )
    .expect("append account");
    let events = settings_updated_events(&db);
    assert_eq!(events.len(), before + 1, "{events:?}");
    let last = events.last().expect("append event");
    let entries = last["settings"]["providers"]["allowlist"]
        .as_array()
        .expect("allowlist");
    for account in ["acc-append-event", "default"] {
        assert!(
            entries.contains(&json!({"provider":"codex","model":"gpt-x-append","account":account})),
            "{last}"
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn owner_enable_seeds_missing_allowlist_using_current_account_models() {
    let dir = temp_dir("owner-enable-unseeded");
    let db = open_db(&dir);
    write_settings(&dir, &json!({"providers":{"disabled":["codex", "agy"]}}));
    db.create_provider_account(&json!({"id":"acc-off", "providerKind":"codex", "label":"Off"}))
        .expect("account");
    db.update_provider_account("acc-off", &json!({"defaultModel":"stored-model"}))
        .expect("patch without owner enrollment");
    assert!(read_provider_allowlist(&af_desk_db::read_settings_json(&dir)).is_none());
    db.patch_settings_json_for_actor(
        &dir,
        &json!({"providers":{"disabled":["agy"]}}),
        af_desk_db::SettingsWriter::LocalOwner,
    )
    .expect("owner enables codex");
    let entries = seeded_allowlist(&dir);
    for account in ["acc-off", "default"] {
        assert!(entries.contains(&ProviderAllowlistEntry {
            provider: "codex".into(),
            model: "stored-model".into(),
            account: account.into()
        }));
    }
    assert!(entries.iter().any(|entry| entry.provider == "claude"));
    assert!(entries.iter().all(|entry| entry.provider != "agy"));
    assert_eq!(settings_updated_events(&db).len(), 1);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn seed_cap_keeps_every_enabled_provider_when_one_provider_overflows() {
    let dir = temp_dir("fair-cap");
    let custom: Vec<String> = (0..3000).map(|i| format!("claude-custom-{i:04}")).collect();
    write_settings(
        &dir,
        &json!({ "models": { "custom": { "claude": custom } } }),
    );
    let db = open_db(&dir);
    let seed = db
        .ensure_initial_provider_policy_seeded(&dir)
        .expect("seed allowlist");
    let entries = seeded_allowlist(&dir);
    assert_eq!(entries.len(), PROVIDER_ALLOWLIST_MAX_ENTRIES);
    let counts = count_by_provider(&entries);
    assert_eq!(seed.truncated.len(), 1, "{:?}", seed.truncated);
    let claude_cut = &seed.truncated[0];
    assert_eq!(claude_cut.provider, "claude");
    assert_eq!(claude_cut.kept, counts["claude"]);
    assert!(
        claude_cut.kept + claude_cut.dropped > 3000,
        "{claude_cut:?}"
    );
    for provider in ["claude", "codex", "agy", "cursor"] {
        assert!(
            counts.get(provider).copied().unwrap_or(0) > 0,
            "provider {provider} lost every seed entry: {counts:?}"
        );
    }
    for provider in ["codex", "agy", "cursor"] {
        assert!(
            entries
                .iter()
                .any(|e| e.provider == provider && e.model == "default" && e.account == "default"),
            "provider {provider} must keep its default combination: {counts:?}"
        );
    }
    assert!(
        entries
            .iter()
            .any(|e| e.provider == "claude" && e.model == "default" && e.account == "default"),
        "truncated provider must keep its default combination"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn seed_collects_subagent_models() {
    let dir = temp_dir("subagent-agy");
    let db = open_db(&dir);
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO desk_flags (key, value, updated_at) VALUES ('bot_subagent_config:sub-bot', ?1, 0)",
            [json!({
                "mode": "delegate",
                "subAgents": [
                    { "harness": "codex", "model": "gpt-subagent-only" },
                    { "harness": "claude-code", "model": "claude-subagent-only" }
                ]
            })
            .to_string()],
        )?;
        Ok(())
    })
    .expect("subagent config");
    db.ensure_initial_provider_policy_seeded(&dir)
        .expect("seed allowlist");
    let entries = seeded_allowlist(&dir);
    assert!(
        entries.iter().any(|e| e.provider == "codex"
            && e.model == "gpt-subagent-only"
            && e.account == "default"),
        "subagent codex model must be seeded"
    );
    assert!(
        entries.iter().any(|e| e.provider == "claude"
            && e.model == "claude-subagent-only"
            && e.account == "default"),
        "subagent claude model must be seeded"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn account_append_reports_entries_dropped_at_the_cap() {
    let dir = temp_dir("append-cap");
    let custom: Vec<String> = (0..3000).map(|i| format!("claude-custom-{i:04}")).collect();
    write_settings(
        &dir,
        &json!({ "models": { "custom": { "claude": custom } } }),
    );
    let db = open_db(&dir);
    db.ensure_initial_provider_policy_seeded(&dir)
        .expect("seed allowlist");
    let events_before = settings_updated_events(&db).len();
    let truncated = db
        .append_account_to_provider_allowlist(&dir, "codex", "acc-over-cap", None)
        .expect("append at cap");
    assert_eq!(truncated.len(), 1, "{truncated:?}");
    assert_eq!(truncated[0].provider, "codex");
    assert_eq!(truncated[0].kept, 0);
    assert!(truncated[0].dropped > 0, "{truncated:?}");
    assert_eq!(settings_updated_events(&db).len(), events_before);
    assert_eq!(seeded_allowlist(&dir).len(), PROVIDER_ALLOWLIST_MAX_ENTRIES);
    let _ = fs::remove_dir_all(&dir);
}

fn entries(provider: &str, n: usize) -> Vec<ProviderAllowlistEntry> {
    (0..n)
        .map(|i| ProviderAllowlistEntry {
            provider: provider.to_string(),
            model: if i == n - 1 {
                "default".to_string()
            } else {
                format!("{provider}-m{i:03}")
            },
            account: "default".to_string(),
        })
        .collect()
}

#[test]
fn fair_share_splits_the_cap_evenly_and_reports_each_truncated_provider() {
    let groups = vec![
        ("claude".to_string(), entries("claude", 10)),
        ("codex".to_string(), entries("codex", 2)),
        ("agy".to_string(), entries("agy", 10)),
    ];
    let (kept, truncated) = fair_share_provider_allowlist(groups, 12);
    let counts = count_by_provider(&kept);
    assert_eq!(counts["claude"], 5);
    assert_eq!(counts["codex"], 2);
    assert_eq!(counts["agy"], 5);
    assert_eq!(
        truncated,
        vec![
            ProviderAllowlistTruncation {
                provider: "claude".to_string(),
                kept: 5,
                dropped: 5,
            },
            ProviderAllowlistTruncation {
                provider: "agy".to_string(),
                kept: 5,
                dropped: 5,
            },
        ]
    );
    for provider in ["claude", "agy"] {
        assert!(
            kept.iter()
                .any(|e| e.provider == provider && e.model == "default"),
            "{provider} default combination must survive truncation"
        );
    }
    let (all, none) =
        fair_share_provider_allowlist(vec![("codex".to_string(), entries("codex", 3))], 12);
    assert_eq!(all, entries("codex", 3));
    assert!(none.is_empty());
}
