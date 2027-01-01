#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use af_desk_db::{
    AccountFailoverSettingsData, DeskDb, PROVIDER_ALLOWLIST_MAX_ENTRIES, ProviderAllowlistEntry,
    ProviderAllowlistTruncation, fair_share_provider_allowlist, read_provider_allowlist,
};
use af_protocol::capabilities::CapabilityId;
use af_protocol::providers::{AllowlistEnrollment, ProviderId};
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

fn seed_record(db: &DeskDb) -> Vec<String> {
    let raw: String = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT value FROM desk_flags WHERE key = 'provider_allowlist_seeded'",
                [],
                |row| row.get(0),
            )?)
        })
        .expect("seed record");
    serde_json::from_str(&raw).expect("seed record JSON")
}

fn forget_provider_was_seeded(db: &DeskDb, provider: &str) {
    let rest: Vec<String> = seed_record(db)
        .into_iter()
        .filter(|id| id != provider)
        .collect();
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE desk_flags SET value = ?1 WHERE key = 'provider_allowlist_seeded'",
            [json!(rest).to_string()],
        )?;
        Ok(())
    })
    .expect("rewrite seed record");
}

fn remove_provider_from_allowlist(db: &DeskDb, dir: &Path, provider: &str) {
    let kept: Vec<ProviderAllowlistEntry> = seeded_allowlist(dir)
        .into_iter()
        .filter(|entry| entry.provider != provider)
        .collect();
    db.patch_settings_json_for_actor(
        dir,
        &json!({"providers":{"allowlist": kept}}),
        af_desk_db::SettingsWriter::LocalOwner,
    )
    .expect("owner edits allowlist");
}

fn allows(dir: &Path, provider: &str) -> bool {
    seeded_allowlist(dir)
        .iter()
        .any(|entry| entry.provider == provider)
}

#[test]
fn boot_fills_each_newly_registered_provider_once_and_respects_a_later_removal() {
    for provider in ProviderId::ALL.iter().map(|p| p.id()) {
        let dir = temp_dir("fill-once");
        let db = open_db(&dir);
        db.seed_initial_provider_policy_before_clients(&dir)
            .expect("first boot");
        remove_provider_from_allowlist(&db, &dir, provider);
        db.seed_initial_provider_policy_before_clients(&dir)
            .expect("reboot after removal");
        assert!(!allows(&dir, provider), "{provider} came back");

        forget_provider_was_seeded(&db, provider);
        let others_before = seeded_allowlist(&dir);
        db.seed_initial_provider_policy_before_clients(&dir)
            .expect("boot that first sees the provider");
        assert!(allows(&dir, provider), "{provider} was not filled");
        let others_after: Vec<ProviderAllowlistEntry> = seeded_allowlist(&dir)
            .into_iter()
            .filter(|entry| entry.provider != provider)
            .collect();
        assert_eq!(others_after, others_before);

        remove_provider_from_allowlist(&db, &dir, provider);
        db.seed_initial_provider_policy_before_clients(&dir)
            .expect("reboot after second removal");
        assert!(!allows(&dir, provider), "{provider} was filled twice");
        let _ = fs::remove_dir_all(&dir);
    }
}

#[test]
fn boot_never_turns_back_on_a_single_model_the_owner_turned_off() {
    for provider in ProviderId::ALL.iter().map(|p| p.id()) {
        let dir = temp_dir("fill-one-model");
        let db = open_db(&dir);
        write_settings(
            &dir,
            &json!({"providers":{"defaultModels":{(provider): "owner-fixed-model"}}}),
        );
        db.seed_initial_provider_policy_before_clients(&dir)
            .expect("first boot");
        remove_provider_from_allowlist(&db, &dir, provider);
        forget_provider_was_seeded(&db, provider);
        db.seed_initial_provider_policy_before_clients(&dir)
            .expect("boot that first sees the provider");
        let filled = seeded_allowlist(&dir);
        let turned_off = ProviderAllowlistEntry {
            provider: provider.into(),
            model: "owner-fixed-model".into(),
            account: "default".into(),
        };
        assert!(filled.contains(&turned_off), "{provider}: {filled:?}");

        let kept: Vec<ProviderAllowlistEntry> = filled
            .into_iter()
            .filter(|entry| entry != &turned_off)
            .collect();
        db.patch_settings_json_for_actor(
            &dir,
            &json!({"providers":{"allowlist": kept}}),
            af_desk_db::SettingsWriter::LocalOwner,
        )
        .expect("owner turns one model off");
        for _ in 0..2 {
            db.seed_initial_provider_policy_before_clients(&dir)
                .expect("reboot");
            assert_eq!(seeded_allowlist(&dir), kept, "{provider}");
        }
        assert!(allows(&dir, provider), "{provider} lost its other models");
        let _ = fs::remove_dir_all(&dir);
    }
}

#[test]
fn boot_never_turns_on_a_direct_api_runtime() {
    let runtimes: Vec<&str> = CapabilityId::ALL
        .iter()
        .filter_map(|capability| capability.direct_api_runtime_id())
        .collect();
    assert!(!runtimes.is_empty());
    let dir = temp_dir("fill-direct-api");
    let db = open_db(&dir);
    let mut default_models = serde_json::Map::new();
    for runtime in &runtimes {
        let id = format!("acct-{runtime}");
        db.create_provider_account_with_key(
            &json!({
                "id": id,
                "providerKind": runtime,
                "label": "Direct",
                "authMode": "api_key",
                "vaultSecretRef": format!("vault:provider.{id}.apiKey"),
                "defaultModel": "direct-model",
            }),
            "reg-1",
        )
        .expect("owner registers a direct API account");
        default_models.insert((*runtime).to_string(), json!("direct-model"));
    }
    write_settings(
        &dir,
        &json!({"providers":{"defaultModels": default_models}}),
    );
    let assert_no_direct_api = |when: &str| {
        for entry in seeded_allowlist(&dir) {
            assert!(
                !runtimes.contains(&entry.provider.as_str())
                    && entry.model != "direct-model"
                    && !entry.account.starts_with("acct-"),
                "{when}: {entry:?}"
            );
        }
        for runtime in &runtimes {
            assert!(
                !seed_record(&db).iter().any(|id| id == runtime),
                "{when}: {runtime} is on the fill list"
            );
        }
    };
    db.seed_initial_provider_policy_before_clients(&dir)
        .expect("first boot");
    assert_no_direct_api("first boot");

    for provider in ProviderId::ALL.iter().map(|p| p.id()) {
        remove_provider_from_allowlist(&db, &dir, provider);
        forget_provider_was_seeded(&db, provider);
        db.seed_initial_provider_policy_before_clients(&dir)
            .expect("boot that fills a new provider");
        assert!(allows(&dir, provider), "{provider} was not filled");
        assert_no_direct_api(provider);
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn boot_does_not_fill_a_disabled_new_provider_until_the_owner_enables_it() {
    let dir = temp_dir("fill-disabled");
    let db = open_db(&dir);
    db.seed_initial_provider_policy_before_clients(&dir)
        .expect("first boot");
    remove_provider_from_allowlist(&db, &dir, "codex");
    db.patch_settings_json_for_actor(
        &dir,
        &json!({"providers":{"disabled":["codex"]}}),
        af_desk_db::SettingsWriter::LocalOwner,
    )
    .expect("disable");
    forget_provider_was_seeded(&db, "codex");
    db.seed_initial_provider_policy_before_clients(&dir)
        .expect("reboot");
    assert!(!allows(&dir, "codex"));
    db.patch_settings_json_for_actor(
        &dir,
        &json!({"providers":{"disabled":[]}}),
        af_desk_db::SettingsWriter::LocalOwner,
    )
    .expect("enable");
    assert!(allows(&dir, "codex"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn install_without_a_seed_record_keeps_removals_and_only_fills_later_providers() {
    let dir = temp_dir("fill-legacy");
    let db = open_db(&dir);
    write_settings(
        &dir,
        &json!({"providers":{"allowlist":[
            {"provider":"claude","model":"default","account":"default"}
        ]}}),
    );
    db.seed_initial_provider_policy_before_clients(&dir)
        .expect("boot");
    for provider in ProviderId::ALL {
        let registration = provider.registration();
        let expected = registration.id == "claude"
            || registration.allowlist_enrollment == AllowlistEnrollment::FillOnce;
        assert_eq!(
            allows(&dir, registration.id),
            expected,
            "{}",
            registration.id
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn full_allowlist_leaves_a_new_provider_pending_instead_of_recording_it_as_filled() {
    let dir = temp_dir("fill-at-cap");
    let db = open_db(&dir);
    db.seed_initial_provider_policy_before_clients(&dir)
        .expect("first boot");
    forget_provider_was_seeded(&db, "codex");
    let full: Vec<Value> = (0..PROVIDER_ALLOWLIST_MAX_ENTRIES)
        .map(|i| json!({"provider":"claude","model":format!("claude-m{i}"),"account":"default"}))
        .collect();
    write_settings(&dir, &json!({"providers":{"allowlist": full}}));
    let seed = db
        .seed_initial_provider_policy_before_clients(&dir)
        .expect("boot at cap");
    assert_eq!(seed.truncated.len(), 1, "{:?}", seed.truncated);
    assert!(!allows(&dir, "codex"));
    write_settings(&dir, &json!({"providers":{"allowlist":[full[0].clone()]}}));
    db.seed_initial_provider_policy_before_clients(&dir)
        .expect("boot with room");
    assert!(allows(&dir, "codex"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn registered_managed_clis_accept_the_auto_update_opt_in_and_other_ids_are_refused() {
    let dir = temp_dir("auto-update-ids");
    let db = open_db(&dir);
    let mut accepted = Vec::new();
    for id in ProviderId::ALL
        .iter()
        .map(|p| p.id())
        .chain(["cursor", "gemini", "never-registered"])
    {
        let patch = json!({"providers":{"cliAutoUpdate":{id:{"enabled":true}}}});
        let result =
            db.patch_settings_json_for_actor(&dir, &patch, af_desk_db::SettingsWriter::LocalOwner);
        if result.is_ok() {
            assert!(af_desk_db::settings::read_provider_cli_auto_update_enabled(
                &af_desk_db::read_settings_json(&dir),
                id
            ));
            accepted.push(id);
        }
    }
    let managed: Vec<&str> = ProviderId::ALL
        .iter()
        .filter(|p| p.registration().managed_local_cli)
        .map(|p| p.id())
        .collect();
    assert_eq!(accepted, managed);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_failover_policy_exists_exactly_for_providers_registered_to_store_one() {
    let policies = AccountFailoverSettingsData::default();
    for provider in ProviderId::ALL {
        let registration = provider.registration();
        assert_eq!(
            policies.policy_for(registration.id).is_some(),
            registration.stores_account_failover,
            "{}",
            registration.id
        );
    }
}

#[test]
fn owner_enable_without_allowlist_records_seed_so_removed_providers_stay_out_on_reboot() {
    let dir = temp_dir("owner-enable-seed-record");
    let db = open_db(&dir);
    write_settings(&dir, &json!({"providers":{"disabled":["codex"]}}));
    db.patch_settings_json_for_actor(
        &dir,
        &json!({"providers":{"disabled":[]}}),
        af_desk_db::SettingsWriter::LocalOwner,
    )
    .expect("owner enables codex without prior allowlist");
    let recorded = seed_record(&db);
    for provider in af_desk_db::settings::TRANSIT_PROVIDER_IDS {
        assert!(
            recorded.iter().any(|id| id == provider),
            "missing {provider} in seed record: {recorded:?}"
        );
    }
    for provider in ProviderId::ALL.iter().map(|p| p.id()) {
        assert!(allows(&dir, provider), "{provider} should be seeded");
        remove_provider_from_allowlist(&db, &dir, provider);
    }
    db.seed_initial_provider_policy_before_clients(&dir)
        .expect("reboot after removing providers");
    for provider in ProviderId::ALL.iter().map(|p| p.id()) {
        assert!(
            !allows(&dir, provider),
            "{provider} came back on reboot after owner enable seeded allowlist"
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn server_boot_seed_enrolls_new_provider_when_allowlist_exists_and_respects_origin_and_rollback() {
    let dir = temp_dir("server-boot-enroll-existing");
    write_settings(
        &dir,
        &json!({
            "version": 1,
            "sessions": { "autoRetry": false },
            "providers": {
                "allowlist": [
                    { "provider": "claude", "model": "default", "account": "default" }
                ]
            }
        }),
    );
    let db = open_db(&dir);

    db.seed_initial_provider_policy_for_server(&dir, false)
        .expect("server boot seed must enroll new FillOnce providers even when allowlist exists");
    for provider in ProviderId::ALL {
        let registration = provider.registration();
        let expected = registration.id == "claude"
            || registration.allowlist_enrollment == AllowlistEnrollment::FillOnce;
        assert_eq!(
            allows(&dir, registration.id),
            expected,
            "{}",
            registration.id
        );
    }
    assert_eq!(
        db.resolve_effective_sessions_limit_policy(&dir),
        af_desk_db::settings::EffectiveSessionsLimitPolicy::Active {
            auto_retry: false,
            limit_resume_mode: af_desk_db::settings::LimitResumeMode::Manual,
            explicit_limit_resume_mode: false,
        }
    );

    if let Some(fill_once) = ProviderId::ALL
        .iter()
        .find(|p| p.registration().allowlist_enrollment == AllowlistEnrollment::FillOnce)
    {
        remove_provider_from_allowlist(&db, &dir, fill_once.id());
        db.seed_initial_provider_policy_for_server(&dir, false)
            .expect("reboot after owner removal");
        assert!(
            !allows(&dir, fill_once.id()),
            "{} must not be re-enrolled after owner removal",
            fill_once.id()
        );
    }
    let _ = fs::remove_dir_all(&dir);

    let dir_unknown = temp_dir("server-boot-enroll-unknown");
    let initial_unknown = json!({
        "version": 1,
        "providers": {
            "allowlist": [
                { "provider": "claude", "model": "default", "account": "default" }
            ]
        }
    });
    write_settings(&dir_unknown, &initial_unknown);
    let snapshot_unknown = fs::read(dir_unknown.join("settings.json")).expect("read snapshot");
    let db_unknown = DeskDb::open_without_install_origin_init(
        &dir_unknown.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db without origin");
    let err = db_unknown
        .seed_initial_provider_policy_for_server(&dir_unknown, false)
        .expect_err("unknown origin must block enrolling unseeded provider into settings.json");
    assert!(matches!(
        err,
        af_desk_db::DbError::Conflict {
            code: "install_origin_unknown",
            ..
        }
    ));
    assert_eq!(
        fs::read(dir_unknown.join("settings.json")).expect("read unchanged"),
        snapshot_unknown
    );
    let _ = fs::remove_dir_all(&dir_unknown);

    let dir_rb = temp_dir("server-boot-enroll-rollback");
    let db_rb = open_db(&dir_rb);
    db_rb
        .seed_initial_provider_policy_for_server(&dir_rb, false)
        .expect("initial boot seed");
    remove_provider_from_allowlist(&db_rb, &dir_rb, "codex");
    forget_provider_was_seeded(&db_rb, "codex");
    db_rb
        .execute_legacy_server_rollback(&dir_rb)
        .expect("prepare rollback");
    let snapshot_rb = fs::read(dir_rb.join("settings.json")).expect("rollback snapshot");
    let err = db_rb
        .seed_initial_provider_policy_for_server(&dir_rb, false)
        .expect_err("pending rollback must block enrolling unseeded provider");
    assert!(matches!(
        err,
        af_desk_db::DbError::Conflict {
            code: "rollback_reconciliation_required",
            ..
        }
    ));
    assert_eq!(
        fs::read(dir_rb.join("settings.json")).expect("read unchanged rollback"),
        snapshot_rb
    );
    assert!(
        !seed_record(&db_rb).iter().any(|id| id == "codex"),
        "failed enrollment must roll back provider_allowlist_seeded flag"
    );
    let _ = fs::remove_dir_all(&dir_rb);
}

#[test]
fn fresh_install_enrolls_discovered_models_until_owner_writes_allowlist() {
    let dir = temp_dir("discovered-auto-owner");
    let db = open_db(&dir);
    db.seed_initial_provider_policy_before_clients(&dir)
        .expect("fresh boot seed");
    assert!(
        !seeded_allowlist(&dir)
            .iter()
            .any(|e| e.provider == "grok" && e.model == "grok-4.7")
    );

    let _ = db
        .patch_settings_json_for_actor(
            &dir,
            &json!({ "providers": { "allowlist": [] } }),
            af_desk_db::SettingsWriter::Other,
        )
        .expect("non-owner db call");
    let mode_after_non_owner: String = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT value FROM desk_flags WHERE key = 'provider_allowlist_mode' LIMIT 1",
                [],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("mode row still present");
    assert_eq!(mode_after_non_owner, "auto_managed");

    let too_long = "g".repeat(af_protocol::policy::MAX_MODEL_ID_LEN + 1);
    let changed = db
        .enroll_discovered_provider_models(
            &dir,
            "grok",
            &[
                "grok-4.7".into(),
                "grok-4.6".into(),
                "bad model".into(),
                "bad\\model".into(),
                "bad\x07model".into(),
                "--dangerously-skip-permissions".into(),
                "-c".into(),
                too_long,
            ],
        )
        .expect("enroll discovered grok models after non-owner rejection");
    assert!(changed);
    let after_enroll = seeded_allowlist(&dir);
    assert!(after_enroll.contains(&ProviderAllowlistEntry {
        provider: "grok".into(),
        model: "grok-4.7".into(),
        account: "default".into(),
    }));
    assert!(after_enroll.contains(&ProviderAllowlistEntry {
        provider: "grok".into(),
        model: "grok-4.6".into(),
        account: "default".into(),
    }));
    assert!(!after_enroll.iter().any(|e| {
        e.model.contains(' ')
            || e.model.contains('\\')
            || e.model.contains('\x07')
            || e.model.starts_with('-')
    }));
    assert!(
        !db.enroll_discovered_provider_models(&dir, "grok", &["grok-4.7".into()])
            .expect("idempotent re-enroll")
    );

    let kept: Vec<ProviderAllowlistEntry> = after_enroll
        .into_iter()
        .filter(|e| !(e.provider == "grok" && e.model == "grok-4.7"))
        .collect();
    db.patch_settings_json_for_actor(
        &dir,
        &json!({ "providers": { "allowlist": kept } }),
        af_desk_db::SettingsWriter::LocalOwner,
    )
    .expect("owner removes grok-4.7");
    assert!(
        !db.enroll_discovered_provider_models(
            &dir,
            "grok",
            &["grok-4.7".into(), "grok-4.8".into()]
        )
        .expect("owner-managed mode must not auto-enroll")
    );
    let after_owner = seeded_allowlist(&dir);
    assert!(
        !after_owner
            .iter()
            .any(|e| e.provider == "grok" && matches!(e.model.as_str(), "grok-4.7" | "grok-4.8"))
    );

    db.patch_settings_json_for_actor(
        &dir,
        &json!({ "providers": { "allowlist": Value::Null } }),
        af_desk_db::SettingsWriter::LocalOwner,
    )
    .expect("owner clears allowlist to null");
    let stored_mode: String = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT value FROM desk_flags WHERE key = 'provider_allowlist_mode' LIMIT 1",
                [],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("mode row present");
    assert_eq!(stored_mode, "owner_managed");
    db.seed_initial_provider_policy_before_clients(&dir)
        .expect("reseed after allowlist null");
    let mode_after_reseed: String = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT value FROM desk_flags WHERE key = 'provider_allowlist_mode' LIMIT 1",
                [],
                |r| r.get(0),
            )
            .map_err(Into::into)
        })
        .expect("mode row after reseed");
    assert_eq!(mode_after_reseed, "owner_managed");
    assert!(
        !db.enroll_discovered_provider_models(&dir, "grok", &["grok-4.7".into()])
            .expect("owner_managed must stay sticky across allowlist null and reseed")
    );
    assert!(
        !seeded_allowlist(&dir)
            .iter()
            .any(|e| e.provider == "grok" && e.model == "grok-4.7")
    );
    let _ = fs::remove_dir_all(&dir);

    let legacy_dir = temp_dir("discovered-legacy-owner-managed");
    write_settings(
        &legacy_dir,
        &json!({
            "version": 1,
            "providers": {
                "allowlist": [
                    { "provider": "grok", "model": "default", "account": "default" }
                ]
            }
        }),
    );
    let legacy_db = open_db(&legacy_dir);
    assert!(
        !legacy_db
            .enroll_discovered_provider_models(&legacy_dir, "grok", &["grok-4.7".into()])
            .expect("legacy install without mode flag defaults to owner_managed")
    );
    assert!(
        !seeded_allowlist(&legacy_dir)
            .iter()
            .any(|e| e.provider == "grok" && e.model == "grok-4.7")
    );
    let _ = fs::remove_dir_all(&legacy_dir);
}
