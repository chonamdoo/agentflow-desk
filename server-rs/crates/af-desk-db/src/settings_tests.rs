use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::settings::*;
use crate::{DbError, DeskDb};

fn temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!("af-db-settings-{label}-{nanos}"));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    crate::test_support::migrations_dir()
}

#[test]
fn damaged_limits_are_restrictive_and_direct_api_disables_round_trip() {
    let ids = json!([
        "anthropic-messages",
        "openai-responses",
        "google-generate-content"
    ]);
    let patch = json!({"providers":{"disabled":ids}});
    validate_settings_patch(&patch).unwrap();
    validate_merged_settings(&patch).unwrap();
    assert_eq!(
        project_settings_for_read(&patch)["providers"]["disabled"],
        ids
    );
    for invalid in ["unknown-slug", "openai_responses", "Anthropic-Messages"] {
        let entry = json!({"providers":{"disabled":[invalid]}});
        assert!(validate_settings_patch(&entry).is_err());
        assert!(validate_merged_settings(&entry).is_err());
    }
    let price = json!({"provider":"codex","model":"a","inputPerMTok":1,"outputPerMTok":2,
                        "cacheReadPerMTok":0,"cacheWritePerMTok":0,"asOf":"2026-01-01"});
    let invalid_default = project_settings_for_read(&json!({"autonomy":{"default":null}}));
    assert_eq!(invalid_default["autonomy"]["default"], "read_only");
    let raw = json!({
        "autonomy":{"ownerCap":7,"default":"invalid","unattendedCap":false},
        "tokenSaver":{"roles":{"reviewer":"bad","agent":"lite"}},
        "usage":{"prices":[1, price],"budgets":"bad"},
        "providers":{"disabled":["unknown-slug","openai-responses"]}
    });
    let view = project_settings_for_read(&raw);
    assert_eq!(read_owner_autonomy_cap(&view), Some("read_only"));
    assert_eq!(read_unattended_autonomy_cap(&view), Some("read_only"));
    assert_eq!(view["autonomy"]["default"], "read_only");
    assert_eq!(
        view["tokenSaver"]["roles"],
        json!({"reviewer":null,"agent":"lite"})
    );
    assert_eq!(view["usage"], json!({"prices":[price],"budgets":[]}));
    assert_eq!(view["providers"]["disabled"], json!(["openai-responses"]));
    assert!(validate_merged_settings(&raw).is_err());
    let scalar = project_settings_for_read(&json!({"autonomy":7}));
    assert_eq!(read_owner_autonomy_cap(&scalar), Some("read_only"));
    let reset = project_settings_for_read(&json!({"autonomy":{"ownerCap":null,"default":"auto"}}));
    assert_eq!(read_owner_autonomy_cap(&reset), None);
    assert_eq!(reset["autonomy"]["default"], "auto");
}

#[test]
fn project_autonomy_mode_never_leaks_into_session_permissions() {
    let dir = temp_dir("factory-mode-isolation");
    let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
    let proj_dir = dir.join("proj");
    fs::create_dir_all(&proj_dir).expect("mkdir proj");
    let (proj, _) = db
        .create_project(&json!({ "path": proj_dir.display().to_string(), "name": "Iso" }))
        .expect("create project");
    db.patch_settings_json(&dir, &json!({ "autonomy": { "default": "read_only" } }))
        .expect("set global read_only");

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE projects SET autonomy = NULL, autonomy_mode = 'full' WHERE id = ?1",
            rusqlite::params![proj.id],
        )
        .map_err(DbError::from)
    })
    .expect("seed legacy autonomy_mode=full row");

    let from_legacy_full = resolve_session_body_with_enabled_provider(
        &db,
        &dir,
        "worker",
        Some(&proj.id),
        None,
        &json!({ "provider": "codex" }),
    )
    .expect("resolve session with legacy autonomy_mode=full");
    assert_eq!(from_legacy_full["autonomy"], json!("read_only"));

    for mode in crate::factory::FACTORY_AUTONOMY_MODES {
        db.set_project_factory_mode(&proj.id, mode, None)
            .expect("set factory mode");
        let resolved = resolve_session_body_with_enabled_provider(
            &db,
            &dir,
            "worker",
            Some(&proj.id),
            None,
            &json!({ "provider": "codex" }),
        )
        .expect("resolve session");
        assert_eq!(resolved["autonomy"], json!("read_only"));
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn read_projection_sanitizes_only_corrupted_fields_and_preserves_disk_original() {
    let dir = temp_dir("read-projection-corrupt");
    let file = dir.join("settings.json");
    let favorite = json!({"provider":"agy","model":"kept","accountId":"default:agy"});
    let legacy = json!({
        "version": 1,
        "theme": "dark",
        "providers": {
            "orchestrator": { "provider": "claude", "model": 7, "effort": "high" }
        },
        "utilityModel": {
            "provider": "claude",
            "model": 7,
            "jobs": { "followups": false, "sessionTitles": "yes" }
        },
        "models": {
            "hidden": { "codex": [7, "x", "", null, "y"], "agy": ["z"], "Bad Key": [], "claude": false },
            "favorites": [false, favorite, { "provider": "codex", "model": "bad", "accountId": null }],
            "custom": {
                "agy": ["legacy", { "id": " legacy " }, null, { "id": "kept", "label": false }],
                "Bad Key": [],
                "codex": false,
                "claude": [{ "id": "x", "label": "X" }]
            }
        }
    });
    let raw_text = legacy.to_string();
    fs::write(&file, &raw_text).expect("write legacy");

    let view = try_read_settings_json(&dir).expect("read sanitized view");
    assert_eq!(view["theme"], json!("dark"));
    assert_eq!(
        view["providers"]["orchestrator"]["provider"],
        json!("claude")
    );
    assert_eq!(view["providers"]["orchestrator"]["model"], Value::Null);
    assert_eq!(view["providers"]["orchestrator"]["effort"], json!("high"));
    assert_eq!(view["utilityModel"]["provider"], json!("claude"));
    assert_eq!(view["utilityModel"]["model"], Value::Null);
    assert_eq!(view["utilityModel"]["jobs"]["followups"], json!(false));
    assert!(view["utilityModel"]["jobs"].get("sessionTitles").is_none());
    assert_eq!(
        view["models"],
        json!({
            "hidden": { "codex": ["x", "y"], "agy": ["z"] },
            "favorites": [favorite],
            "custom": {
                "agy": [{ "id": "legacy" }, { "id": "kept" }],
                "claude": [{ "id": "x", "label": "X" }]
            }
        })
    );
    assert_eq!(fs::read_to_string(&file).expect("disk unchanged"), raw_text);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn write_boundary_rejects_unrepaired_merged_corruption_without_losing_or_resaving() {
    let dir = temp_dir("write-boundary-corrupt");
    let file = dir.join("settings.json");
    let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
    let stored = json!({
        "version": 1,
        "theme": "dark",
        "utilityModel": {
            "provider": "claude",
            "model": 7,
            "jobs": { "followups": false }
        },
        "models": {
            "custom": {
                "agy": ["legacy"],
                "claude": [{ "id": "keep", "label": "Keep" }]
            }
        }
    })
    .to_string();
    fs::write(&file, &stored).expect("seed corrupted settings");
    let seq_before = db.head_seq().expect("seq");

    for partial in [
        json!({ "theme": "light" }),
        json!({ "utilityModel": { "jobs": { "sessionTitles": false } } }),
        json!({ "models": { "custom": { "agy": [{ "id": "fixed" }] } } }),
        json!({ "utilityModel": { "model": null } }),
    ] {
        let err = db
            .patch_settings_json(&dir, &partial)
            .expect_err("partial patch leaving corruption unrepaired must fail");
        assert!(
            matches!(
                err,
                DbError::InvalidInput {
                    code: "invalid_settings_patch",
                    ..
                }
            ),
            "{err:?}"
        );
        assert_eq!(fs::read_to_string(&file).expect("disk preserved"), stored);
        assert_eq!(db.head_seq().expect("seq unchanged"), seq_before);
    }

    let repaired = db
        .patch_settings_json(
            &dir,
            &json!({
                "utilityModel": { "model": null },
                "models": { "custom": { "agy": [{ "id": "fixed" }] } }
            }),
        )
        .expect("explicit repair of all corrupted fields must succeed");
    assert_eq!(repaired["utilityModel"]["provider"], json!("claude"));
    assert_eq!(repaired["utilityModel"]["model"], Value::Null);
    assert_eq!(repaired["utilityModel"]["jobs"]["followups"], json!(false));
    assert_eq!(
        repaired["models"]["custom"]["agy"],
        json!([{ "id": "fixed" }])
    );
    assert_eq!(
        repaired["models"]["custom"]["claude"],
        json!([{ "id": "keep", "label": "Keep" }])
    );
    let persisted: Value =
        serde_json::from_slice(&fs::read(&file).expect("read repaired")).expect("json");
    validate_merged_settings(&persisted).expect("persisted file is valid");
    let _ = fs::remove_dir_all(&dir);
}

fn read_optional_bool(settings: &Value, section: &str, key: &str) -> Option<bool> {
    settings
        .get(section)
        .and_then(Value::as_object)
        .and_then(|obj| obj.get(key))
        .and_then(Value::as_bool)
}

fn read_lsp_enabled(settings: &Value) -> Option<bool> {
    read_optional_bool(settings, "lsp", "enabled")
}

fn read_lsp_bridge_enabled(settings: &Value) -> Option<bool> {
    read_optional_bool(settings, "lsp", "bridgeEnabled")
}

fn read_lsp_direct_download(settings: &Value) -> Option<bool> {
    read_optional_bool(settings, "lsp", "directDownload")
}

fn read_conversation_quote(settings: &Value) -> Option<bool> {
    read_optional_bool(settings, "sessions", "conversationQuote")
}

fn read_approved_recall(settings: &Value) -> Option<bool> {
    read_optional_bool(settings, "sessions", "approvedRecall")
}

fn read_memory_restore_review(settings: &Value) -> Option<bool> {
    read_optional_bool(settings, "bots", "memoryRestoreReview")
}

fn read_multi_account_login(settings: &Value) -> Option<bool> {
    read_optional_bool(settings, "providers", "multiAccountLogin")
}

fn read_agy_read_only_sandbox(settings: &Value) -> Option<bool> {
    read_optional_bool(settings, "providers", "agyReadOnlySandbox")
}

fn read_claude_force_live_preflight(settings: &Value) -> Option<bool> {
    read_optional_bool(settings, "providers", "claudeForceLivePreflight")
}

#[test]
fn opt_in_settings_reject_parent_bypasses_and_non_owner_mutations() {
    let dir = temp_dir("opt-in-owner-guard");
    let file = dir.join("settings.json");
    let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");

    let seeded = json!({
        "lsp": {
            "enabled": true,
            "bridgeEnabled": true,
            "directDownload": true
        },
        "sessions": {
            "autoRetry": true,
            "conversationQuote": true,
            "approvedRecall": true
        },
        "bots": {
            "memoryRestoreReview": true
        },
        "providers": {
            "multiAccountLogin": true,
            "agyReadOnlySandbox": true,
            "claudeForceLivePreflight": true
        }
    });
    db.patch_settings_json_for_actor(&dir, &seeded, SettingsWriter::LocalOwner)
        .expect("seed opt-in keys");
    let snapshot = fs::read(&file).expect("snapshot");

    let non_objects = [
        Value::Null,
        json!(true),
        json!(false),
        json!(1),
        json!("off"),
        json!([]),
    ];
    for section in ["lsp", "sessions", "bots", "providers"] {
        for bad in &non_objects {
            let patch = json!({ section: bad });
            let non_owner = db
                .patch_settings_json_for_actor(&dir, &patch, SettingsWriter::Other)
                .expect_err("non-owner parent bypass must fail");
            assert!(
                matches!(
                    non_owner,
                    DbError::Forbidden {
                        code: "owner_required",
                        ..
                    }
                ),
                "non-owner {section}={bad}: {non_owner:?}"
            );
            let owner = db
                .patch_settings_json_for_actor(&dir, &patch, SettingsWriter::LocalOwner)
                .expect_err("owner non-object parent must fail");
            assert!(
                matches!(
                    owner,
                    DbError::InvalidInput {
                        code: "invalid_settings_patch",
                        ..
                    }
                ),
                "owner {section}={bad}: {owner:?}"
            );
        }
    }

    let all_keys = [
        ("lsp", "enabled"),
        ("lsp", "bridgeEnabled"),
        ("lsp", "directDownload"),
        ("sessions", "conversationQuote"),
        ("sessions", "approvedRecall"),
        ("sessions", "pmWorkTasks"),
        ("bots", "memoryRestoreReview"),
        ("providers", "multiAccountLogin"),
        ("providers", "agyReadOnlySandbox"),
        ("providers", "claudeForceLivePreflight"),
    ];
    for (section, key) in all_keys {
        for val in [
            json!(true),
            json!(false),
            Value::Null,
            json!("true"),
            json!(1),
        ] {
            let patch = json!({ section: { key: val } });
            let err = db
                .patch_settings_json_for_actor(&dir, &patch, SettingsWriter::Other)
                .expect_err("non-owner opt-in leaf mutation must fail");
            assert!(
                matches!(
                    err,
                    DbError::Forbidden {
                        code: "owner_required",
                        ..
                    }
                ),
                "non-owner {section}.{key}={val}: {err:?}"
            );
        }
    }
    assert_eq!(fs::read(&file).expect("unchanged after denials"), snapshot);

    for local_only in [
        json!({ "lsp": { "enabled": false } }),
        json!({ "lsp": { "bridgeEnabled": false } }),
        json!({ "lsp": { "directDownload": false } }),
        json!({ "bots": { "memoryRestoreReview": false } }),
        json!({ "lsp": null }),
        json!({ "bots": null }),
        json!({ "lsp": { "enabled": false }, "sessions": { "approvedRecall": false } }),
    ] {
        let err = db
            .patch_settings_json_for_actor(&dir, &local_only, SettingsWriter::OwnerApproval)
            .expect_err("ssh_attach/OwnerApproval must not modify local-owner-only settings");
        assert!(
            matches!(
                err,
                DbError::Forbidden {
                    code: "owner_required",
                    ..
                }
            ),
            "owner_approval {local_only}: {err:?}"
        );
    }
    assert_eq!(
        fs::read(&file).expect("unchanged after owner_approval denials"),
        snapshot
    );

    let approval_ok = db
        .patch_settings_json_for_actor(
            &dir,
            &json!({
                "sessions": {
                    "conversationQuote": false,
                    "approvedRecall": false
                },
                "providers": {
                    "multiAccountLogin": false,
                    "agyReadOnlySandbox": false,
                    "claudeForceLivePreflight": false
                }
            }),
            SettingsWriter::OwnerApproval,
        )
        .expect("OwnerApproval may update sessions/providers opt-in keys");
    assert_eq!(read_conversation_quote(&approval_ok), Some(false));
    assert_eq!(read_approved_recall(&approval_ok), Some(false));
    assert_eq!(read_multi_account_login(&approval_ok), Some(false));
    assert_eq!(read_agy_read_only_sandbox(&approval_ok), Some(false));
    assert_eq!(read_claude_force_live_preflight(&approval_ok), Some(false));
    assert_eq!(read_lsp_enabled(&approval_ok), Some(true));
    assert_eq!(read_lsp_bridge_enabled(&approval_ok), Some(true));
    assert_eq!(read_lsp_direct_download(&approval_ok), Some(true));
    assert_eq!(read_memory_restore_review(&approval_ok), Some(true));

    let unrelated = db
        .patch_settings_json_for_actor(
            &dir,
            &json!({
                "theme": "light",
                "sessions": { "autoRetry": false },
                "providers": { "disabled": ["cursor"] }
            }),
            SettingsWriter::Other,
        )
        .expect("non-owner unrelated patch stays allowed");
    assert_eq!(unrelated["theme"], json!("light"));
    assert!(!read_sessions_settings(&unrelated).auto_retry);
    assert_eq!(read_lsp_enabled(&unrelated), Some(true));
    assert_eq!(read_conversation_quote(&unrelated), Some(false));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn option1_autonomy_defaults_inheritance_and_unattended_protection() {
    assert_eq!(
        normalize_autonomy_level(Some("read_only")),
        Some("read_only")
    );
    assert_eq!(
        normalize_autonomy_level(Some(" readonly ")),
        Some("read_only")
    );
    assert_eq!(
        normalize_autonomy_level(Some("read-only")),
        Some("read_only")
    );
    assert_eq!(normalize_autonomy_level(Some("auto")), Some("auto"));
    assert_eq!(
        normalize_autonomy_level(Some(" SUPERVISED ")),
        Some("supervised")
    );
    assert_eq!(normalize_autonomy_level(Some("full")), Some("full"));
    assert_eq!(normalize_autonomy_level(Some("assisted")), None);
    assert_eq!(normalize_autonomy_level(Some("")), None);
    assert_eq!(normalize_autonomy_level(None), None);

    let defs = default_settings_json();
    assert_eq!(defs["autonomy"]["default"], json!("auto"));

    let dir = temp_dir("option1-autonomy");
    let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
    let proj_dir = dir.join("proj");
    fs::create_dir_all(&proj_dir).expect("mkdir proj");
    let (proj, _) = db
        .create_project(&json!({ "path": proj_dir.display().to_string(), "name": "Opt1" }))
        .expect("create project");

    let human_default = resolve_session_body_with_enabled_provider(
        &db,
        &dir,
        "worker",
        Some(&proj.id),
        None,
        &json!({ "provider": "codex" }),
    )
    .expect("human default");
    assert_eq!(human_default["autonomy"], json!("auto"));
    assert_eq!(human_default["startMeta"]["autonomyExplicit"], json!(false));

    db.patch_settings_json(&dir, &json!({ "autonomy": { "default": "full" } }))
        .expect("set global full");
    let human_settings_full = resolve_session_body_with_enabled_provider(
        &db,
        &dir,
        "worker",
        Some(&proj.id),
        None,
        &json!({ "provider": "claude" }),
    )
    .expect("human inherits settings full");
    assert_eq!(human_settings_full["autonomy"], json!("full"));
    assert_eq!(
        human_settings_full["startMeta"]["autonomyExplicit"],
        json!(false)
    );
    let pm_stays_read_only = resolve_session_body_with_enabled_provider(
        &db,
        &dir,
        "pm",
        Some(&proj.id),
        None,
        &json!({ "provider": "claude" }),
    )
    .expect("pm stays read_only under full global setting");
    assert_eq!(pm_stays_read_only["autonomy"], json!("read_only"));
    assert_eq!(
        pm_stays_read_only["startMeta"]["autonomyExplicit"],
        json!(false)
    );

    let unattended_blocked = resolve_session_body_with_enabled_provider(
        &db,
        &dir,
        "worker",
        Some(&proj.id),
        None,
        &json!({ "provider": "claude", "startedBy": { "kind": "cron" } }),
    )
    .expect("unattended blocked");
    assert_eq!(unattended_blocked["autonomy"], json!("supervised"));
    assert_eq!(
        unattended_blocked["startMeta"]["autonomyExplicit"],
        json!(false)
    );

    db.update_project(&proj.id, &json!({ "autonomy": "supervised" }))
        .expect("set project autonomy");
    let human_proj_override = resolve_session_body_with_enabled_provider(
        &db,
        &dir,
        "worker",
        Some(&proj.id),
        None,
        &json!({ "provider": "codex" }),
    )
    .expect("project autonomy overrides settings");
    assert_eq!(human_proj_override["autonomy"], json!("supervised"));
    assert_eq!(
        human_proj_override["startMeta"]["autonomyExplicit"],
        json!(false)
    );

    let human_explicit = resolve_session_body_with_enabled_provider(
        &db,
        &dir,
        "worker",
        Some(&proj.id),
        None,
        &json!({ "provider": "codex", "autonomy": "full" }),
    )
    .expect("explicit overrides project");
    assert_eq!(human_explicit["autonomy"], json!("full"));
    assert_eq!(human_explicit["startMeta"]["autonomyExplicit"], json!(true));

    db.update_project(&proj.id, &json!({ "autonomy": null }))
        .expect("clear project autonomy");
    db.patch_settings_json(&dir, &json!({ "autonomy": { "default": "read_only" } }))
        .expect("set global read_only");
    let human_read_only = resolve_session_body_with_enabled_provider(
        &db,
        &dir,
        "worker",
        Some(&proj.id),
        None,
        &json!({ "provider": "codex" }),
    )
    .expect("human inherits settings read_only");
    assert_eq!(human_read_only["autonomy"], json!("read_only"));
    assert_eq!(
        human_read_only["startMeta"]["autonomyExplicit"],
        json!(false)
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn obsolete_auto_failover_keys_rejected_on_write_while_fallbacks_and_mobile_preserved() {
    let dir = temp_dir("obsolete-failover-write-reject");
    let file = dir.join("settings.json");
    let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");

    let baseline = db
        .patch_settings_json(
            &dir,
            &json!({
                "providers": {
                    "fallbacks": {
                        "orchestrator": [{ "provider": "claude", "model": "claude-sonnet-4-6" }]
                    },
                    "projects": {
                        "proj-1": {
                            "code_implement": {
                                "provider": "codex",
                                "model": "gpt-5.4",
                                "fallback": [{ "provider": "claude", "model": "claude-sonnet-4-6" }]
                            }
                        }
                    },
                    "autoFailoverScopes": {
                        "bots": false,
                        "sessions": true
                    }
                },
                "mobile": {
                    "allowConversationAccountSwitch": true
                }
            }),
        )
        .expect("valid baseline patch");
    assert_eq!(
        baseline["providers"]["fallbacks"]["orchestrator"][0]["model"],
        json!("claude-sonnet-4-6")
    );
    assert_eq!(
        baseline["providers"]["projects"]["proj-1"]["code_implement"]["fallback"][0]["provider"],
        json!("claude")
    );
    assert_eq!(
        baseline["providers"]["autoFailoverScopes"],
        json!({ "bots": false, "sessions": true })
    );
    assert!(read_mobile_allow_conversation_account_switch(&baseline));

    let saved_before = fs::read_to_string(&file).expect("read baseline file");
    let seq_before = db.head_seq().expect("seq before");

    for obsolete in [
        json!({ "providers": { "failoverChain": [{ "provider": "claude", "model": "claude-sonnet-4-6" }] } }),
        json!({ "providers": { "failoverChain": [] } }),
        json!({ "providers": { "failoverChain": null } }),
        json!({ "providers": { "returnOnReset": true } }),
        json!({ "providers": { "returnOnReset": false } }),
        json!({ "providers": { "returnOnReset": null } }),
        json!({ "providers": { "autoFailoverScopes": { "roles": true } } }),
        json!({ "providers": { "autoFailoverScopes": { "roles": false } } }),
        json!({ "providers": { "autoFailoverScopes": { "afPreStart": true } } }),
        json!({ "providers": { "autoFailoverScopes": { "bots": true, "afPreStart": false } } }),
    ] {
        let err = db
            .patch_settings_json(&dir, &obsolete)
            .expect_err(&format!("obsolete patch must fail: {obsolete}"));
        assert!(
            matches!(
                err,
                DbError::InvalidInput {
                    code: "invalid_settings_patch",
                    ..
                }
            ),
            "{obsolete}: {err:?}"
        );
        assert_eq!(
            fs::read_to_string(&file).expect("disk unchanged"),
            saved_before
        );
        assert_eq!(db.head_seq().expect("seq unchanged"), seq_before);
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn legacy_on_disk_auto_failover_keys_preserved_on_read_without_runtime_restoration() {
    let dir = temp_dir("legacy-failover-read-compat");
    let file = dir.join("settings.json");
    let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");

    let legacy = json!({
        "version": 1,
        "theme": "dark",
        "providers": {
            "failoverChain": [{ "provider": "claude", "model": "claude-sonnet-4-6" }],
            "returnOnReset": true,
            "autoFailoverScopes": {
                "roles": true,
                "afPreStart": true,
                "bots": false,
                "sessions": true
            },
            "fallbacks": {
                "orchestrator": [{ "provider": "codex", "model": "gpt-5.4" }]
            },
            "projects": {
                "proj-legacy": {
                    "code_review": {
                        "provider": "claude",
                        "model": "claude-sonnet-4-6",
                        "fallback": [{ "provider": "codex", "model": "gpt-5.4" }]
                    }
                }
            }
        },
        "mobile": {
            "allowConversationAccountSwitch": true
        }
    });
    let raw_text = legacy.to_string();
    fs::write(&file, &raw_text).expect("write legacy settings");

    let view = try_read_settings_json(&dir).expect("read legacy settings without crashing");
    assert_eq!(
        fs::read_to_string(&file).expect("disk original preserved on read"),
        raw_text
    );
    let providers = view["providers"].as_object().expect("providers object");
    assert!(providers.get("failoverChain").is_none());
    assert!(providers.get("returnOnReset").is_none());
    let scopes = providers["autoFailoverScopes"]
        .as_object()
        .expect("autoFailoverScopes object");
    assert!(scopes.get("roles").is_none());
    assert!(scopes.get("afPreStart").is_none());
    assert_eq!(scopes.get("bots"), Some(&json!(false)));
    assert_eq!(scopes.get("sessions"), Some(&json!(true)));
    assert_eq!(
        view["providers"]["fallbacks"]["orchestrator"][0]["model"],
        json!("gpt-5.4")
    );
    assert_eq!(
        view["providers"]["projects"]["proj-legacy"]["code_review"]["fallback"][0]["provider"],
        json!("codex")
    );
    assert!(read_mobile_allow_conversation_account_switch(&view));

    let updated = db
        .patch_settings_json(&dir, &json!({ "theme": "light" }))
        .expect("unrelated patch succeeds against legacy disk settings");
    assert_eq!(updated["theme"], json!("light"));
    assert!(updated["providers"].get("failoverChain").is_none());
    assert!(updated["providers"].get("returnOnReset").is_none());
    assert!(
        updated["providers"]["autoFailoverScopes"]
            .get("roles")
            .is_none()
    );
    assert!(
        updated["providers"]["autoFailoverScopes"]
            .get("afPreStart")
            .is_none()
    );
    assert_eq!(
        updated["providers"]["autoFailoverScopes"]["bots"],
        json!(false)
    );
    assert_eq!(
        updated["providers"]["autoFailoverScopes"]["sessions"],
        json!(true)
    );
    assert_eq!(
        updated["providers"]["fallbacks"]["orchestrator"][0]["model"],
        json!("gpt-5.4")
    );
    assert!(read_mobile_allow_conversation_account_switch(&updated));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn workflow_defaults_provider_and_steps_follow_provider_registry() {
    let dir = temp_dir("workflow-provider-registry");
    let file = dir.join("settings.json");
    let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");

    for provider in af_protocol::providers::ProviderId::ALL {
        let updated = db
            .patch_settings_json(
                &dir,
                &json!({
                    "af": {
                        "workflowDefaults": {
                            "wf-reg": {
                                "provider": provider.id(),
                                "model": "model-1",
                                "effort": "high",
                                "steps": {
                                    "plan": {
                                        "provider": provider.id(),
                                        "model": "model-plan",
                                        "effort": "medium"
                                    }
                                }
                            }
                        }
                    }
                }),
            )
            .expect("registered provider must save");
        assert_eq!(
            updated["af"]["workflowDefaults"]["wf-reg"]["provider"],
            json!(provider.id())
        );
        assert_eq!(
            updated["af"]["workflowDefaults"]["wf-reg"]["steps"]["plan"]["provider"],
            json!(provider.id())
        );
        for alias in provider.registration().aliases {
            let updated = db
                .patch_settings_json(
                    &dir,
                    &json!({
                        "af": {
                            "workflowDefaults": {
                                "wf-reg": {
                                    "provider": alias,
                                    "steps": {
                                        "plan": { "provider": alias }
                                    }
                                }
                            }
                        }
                    }),
                )
                .expect("registered provider alias must save");
            assert_eq!(
                updated["af"]["workflowDefaults"]["wf-reg"]["provider"],
                json!(provider.id())
            );
            assert_eq!(
                updated["af"]["workflowDefaults"]["wf-reg"]["steps"]["plan"]["provider"],
                json!(provider.id())
            );
        }
    }

    for invalid in [
        "never-registered",
        "unknown-cli",
        "gemini",
        "",
        "   ",
        "../evil",
    ] {
        let err = db
            .patch_settings_json(
                &dir,
                &json!({
                    "af": {
                        "workflowDefaults": {
                            "wf-reg": { "provider": invalid }
                        }
                    }
                }),
            )
            .expect_err("unregistered workflow provider must fail");
        assert!(
            matches!(
                err,
                DbError::InvalidInput {
                    code: "invalid_settings_patch",
                    ..
                }
            ),
            "{invalid}: {err:?}"
        );
        if invalid != "gemini" {
            let step_err = db
                .patch_settings_json(
                    &dir,
                    &json!({
                        "af": {
                            "workflowDefaults": {
                                "wf-reg": {
                                    "steps": { "plan": { "provider": invalid } }
                                }
                            }
                        }
                    }),
                )
                .expect_err("unregistered step provider must fail");
            assert!(
                matches!(
                    step_err,
                    DbError::InvalidInput {
                        code: "invalid_settings_patch",
                        ..
                    }
                ),
                "step {invalid}: {step_err:?}"
            );
        }
    }

    let cleared = db
        .patch_settings_json(
            &dir,
            &json!({
                "af": {
                    "workflowDefaults": {
                        "wf-reg": { "steps": null }
                    }
                }
            }),
        )
        .expect("steps: null must clear steps map on PATCH");
    assert!(
        cleared["af"]["workflowDefaults"]["wf-reg"]
            .get("steps")
            .is_none()
    );

    let mut seeded = serde_json::Map::new();
    for provider in af_protocol::providers::ProviderId::ALL {
        seeded.insert(
            format!("wf-{}", provider.id()),
            json!({
                "provider": provider.id(),
                "steps": { "build": { "provider": provider.id() } }
            }),
        );
    }
    seeded.insert(
        "wf-unknown".to_string(),
        json!({
            "provider": "never-registered",
            "steps": { "build": { "provider": "never-registered" } }
        }),
    );
    fs::write(
        &file,
        json!({ "version": 1, "af": { "workflowDefaults": seeded } }).to_string(),
    )
    .expect("seed workflow defaults");
    let view = try_read_settings_json(&dir).expect("read sanitized workflow defaults");
    for provider in af_protocol::providers::ProviderId::ALL {
        let key = format!("wf-{}", provider.id());
        assert_eq!(
            view["af"]["workflowDefaults"][&key]["provider"],
            json!(provider.id())
        );
        assert_eq!(
            view["af"]["workflowDefaults"][&key]["steps"]["build"]["provider"],
            json!(provider.id())
        );
    }
    assert_eq!(
        view["af"]["workflowDefaults"]["wf-unknown"]["provider"],
        Value::Null
    );
    assert_eq!(
        view["af"]["workflowDefaults"]["wf-unknown"]["steps"]["build"]["provider"],
        Value::Null
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn desktop_keep_awake_defaults_true_and_honors_boolean_setting() {
    assert!(read_desktop_keep_awake(&json!({})));
    assert!(read_desktop_keep_awake(&json!({ "desktop": {} })));
    assert!(read_desktop_keep_awake(
        &json!({ "desktop": { "keepAwake": true } })
    ));
    assert!(!read_desktop_keep_awake(
        &json!({ "desktop": { "keepAwake": false } })
    ));
    assert!(read_desktop_keep_awake(
        &json!({ "desktop": { "keepAwake": "false" } })
    ));
    assert!(read_desktop_keep_awake(&json!({ "desktop": null })));
}

#[test]
fn owner_auto_rotate_requires_owner_and_tolerates_orphan_backups_while_rejecting_wrong_provider() {
    let dir = std::env::temp_dir().join(format!("af-owner-rotate-db-{}", uuid::Uuid::new_v4()));
    fs::create_dir_all(&dir).expect("mkdir");
    let db = DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir())).expect("open db");
    for (id, kind) in [
        ("acc-c1", "claude"),
        ("acc-c2", "claude"),
        ("acc-arch", "claude"),
        ("acc-x1", "codex"),
    ] {
        db.create_provider_account(&json!({
            "id": id,
            "providerKind": kind,
            "label": id,
            "enabled": true,
            "authMode": "subscription_cli",
            "profileIsolation": "isolated_dir",
            "profileDir": format!("profiles/{id}")
        }))
        .expect("create account");
    }
    db.delete_provider_account("acc-arch")
        .expect("archive acc-arch");

    for denied_patch in [
        json!({"providers": {"accountFailover": {"claude": {"ownerAutoRotate": true}}}}),
        json!({"providers": {"accountFailover": {"claude": {"proactiveSwitchRemainingPct": 15}}}}),
        json!({"providers": {"accountFailover": {"claude": {"ownerAutoRotate": false}}}}),
    ] {
        let err = db
            .patch_settings_json_for_actor(&dir, &denied_patch, SettingsWriter::Other)
            .expect_err("non-owner must be rejected");
        assert!(
            matches!(
                err,
                DbError::Forbidden {
                    code: "owner_required",
                    ..
                }
            ),
            "{denied_patch}: {err:?}"
        );
    }

    let wrong_provider = db
        .patch_settings_json_for_actor(
            &dir,
            &json!({
                "providers": {
                    "accountFailover": {
                        "claude": {
                            "ownerAutoRotate": true,
                            "backupAccountIds": ["acc-x1"]
                        }
                    }
                }
            }),
            SettingsWriter::LocalOwner,
        )
        .expect_err("wrong provider backup must fail");
    assert!(
        matches!(
            wrong_provider,
            DbError::InvalidInput {
                code: "invalid_settings_patch",
                ..
            }
        ),
        "{wrong_provider:?}"
    );

    let saved = db
        .patch_settings_json_for_actor(
            &dir,
            &json!({
                "providers": {
                    "accountFailover": {
                        "claude": {
                            "ownerAutoRotate": true,
                            "proactiveSwitchRemainingPct": 15,
                            "backupAccountIds": ["missing-orphan", "acc-arch", "acc-c2"]
                        }
                    }
                }
            }),
            SettingsWriter::LocalOwner,
        )
        .expect("owner opt-in preserves explicit backup list with orphan/archived ids");
    assert_eq!(
        saved["providers"]["accountFailover"]["claude"]["ownerAutoRotate"],
        json!(true)
    );
    assert_eq!(
        saved["providers"]["accountFailover"]["claude"]["proactiveSwitchRemainingPct"],
        json!(15)
    );
    assert_eq!(
        saved["providers"]["accountFailover"]["claude"]["backupAccountIds"],
        json!(["missing-orphan", "acc-arch", "acc-c2"])
    );

    let orphan_only_saved = db
        .patch_settings_json_for_actor(
            &dir,
            &json!({
                "providers": {
                    "accountFailover": {
                        "claude": {
                            "ownerAutoRotate": true,
                            "backupAccountIds": ["deleted-orphan"]
                        }
                    }
                }
            }),
            SettingsWriter::LocalOwner,
        )
        .expect("orphan-only list stays intact without silently widening to []");
    assert_eq!(
        orphan_only_saved["providers"]["accountFailover"]["claude"]["backupAccountIds"],
        json!(["deleted-orphan"])
    );

    let non_owner_backup_tamper = db
        .patch_settings_json_for_actor(
            &dir,
            &json!({
                "providers": {
                    "accountFailover": {
                        "claude": {
                            "backupAccountIds": ["acc-c1"]
                        }
                    }
                }
            }),
            SettingsWriter::Other,
        )
        .expect_err("non-owner cannot modify active backupAccountIds");
    assert!(matches!(
        non_owner_backup_tamper,
        DbError::Forbidden {
            code: "owner_required",
            ..
        }
    ));

    let turned_off_with_stale = db
        .patch_settings_json_for_actor(
            &dir,
            &json!({
                "providers": {
                    "accountFailover": {
                        "claude": {
                            "ownerAutoRotate": false,
                            "backupAccountIds": ["deleted-orphan"]
                        }
                    }
                }
            }),
            SettingsWriter::LocalOwner,
        )
        .expect("turning ownerAutoRotate off with stale backupAccountIds must succeed");
    assert_eq!(
        turned_off_with_stale["providers"]["accountFailover"]["claude"]["ownerAutoRotate"],
        json!(false)
    );
    assert_eq!(
        turned_off_with_stale["providers"]["accountFailover"]["claude"]["backupAccountIds"],
        json!([])
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn limit_resume_mode_owner_guard_and_schema_validation_on_patch() {
    let dir = temp_dir("limit-resume-owner-guard");
    let file = dir.join("settings.json");
    let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");

    let denied = db
        .patch_settings_json_for_actor(
            &dir,
            &json!({ "sessions": { "limitResumeMode": "auto_resume" } }),
            SettingsWriter::Other,
        )
        .expect_err("non-owner must not elevate to auto_resume");
    assert!(matches!(
        denied,
        DbError::Forbidden {
            code: "owner_required",
            ..
        }
    ));
    assert!(!file.exists());

    for invalid in [
        json!(null),
        json!(true),
        json!(1),
        json!(""),
        json!("MANUAL"),
        json!("auto"),
        json!("notify "),
        json!([]),
    ] {
        let err = db
            .patch_settings_json_for_actor(
                &dir,
                &json!({ "sessions": { "limitResumeMode": invalid } }),
                SettingsWriter::LocalOwner,
            )
            .expect_err("invalid limitResumeMode must fail");
        assert!(
            matches!(
                err,
                DbError::InvalidInput {
                    code: "invalid_settings_patch",
                    ..
                }
            ),
            "{invalid}: {err:?}"
        );
    }

    let notify = db
        .patch_settings_json_for_actor(
            &dir,
            &json!({ "sessions": { "limitResumeMode": "notify" } }),
            SettingsWriter::Other,
        )
        .expect("non-owner may set notify");
    assert_eq!(notify["sessions"]["limitResumeMode"], json!("notify"));

    let manual = db
        .patch_settings_json_for_actor(
            &dir,
            &json!({ "sessions": { "limitResumeMode": "manual" } }),
            SettingsWriter::Other,
        )
        .expect("non-owner may set manual");
    assert_eq!(manual["sessions"]["limitResumeMode"], json!("manual"));

    let auto_owner = db
        .patch_settings_json_for_actor(
            &dir,
            &json!({ "sessions": { "autoRetry": false, "limitResumeMode": "auto_resume" } }),
            SettingsWriter::OwnerApproval,
        )
        .expect("owner approval actor may set auto_resume");
    assert_eq!(auto_owner["sessions"]["autoRetry"], json!(false));
    assert_eq!(
        auto_owner["sessions"]["limitResumeMode"],
        json!("auto_resume")
    );

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn limit_resume_install_origin_persists_once_and_unknown_fails_closed() {
    let dir = temp_dir("limit-resume-origin");
    let db = DeskDb::open_without_install_origin_init(
        &dir.join("agentflow.db"),
        Some(&migrations_dir()),
    )
    .expect("open db");

    db.with_conn(|conn| {
        assert_eq!(
            af_desk_db_base::write::read_limit_resume_install_origin_on_conn(conn)?,
            LimitResumeInstallOrigin::Unknown
        );
        let withheld =
            af_desk_db_base::write::resolve_effective_sessions_limit_policy_on_conn(conn, &dir);
        assert_eq!(
            withheld,
            EffectiveSessionsLimitPolicy::Withheld(
                LimitResumePolicyBlockReason::InstallOriginUnknown
            )
        );
        assert!(!withheld.transient_auto_retry_enabled());
        assert!(!withheld.allows_auto_resume());

        let prev = try_read_persisted_settings_json(&dir)?;
        let mut merged = prev.clone();
        let err = af_desk_db_base::write::settle_sessions_limit_resume_patch_on_tx(
            conn,
            &prev,
            &mut merged,
            &json!({ "theme": "dark" }),
            1_000,
        )
        .expect_err("unknown origin must block settings patch");
        assert!(matches!(
            err,
            DbError::Conflict {
                code: "install_origin_unknown",
                ..
            }
        ));

        let recorded = af_desk_db_base::write::ensure_limit_resume_install_origin_on_conn(
            conn,
            LimitResumeInstallOrigin::VerifiedNewInstall,
        )?;
        assert_eq!(recorded, LimitResumeInstallOrigin::VerifiedNewInstall);

        let unchanged = af_desk_db_base::write::ensure_limit_resume_install_origin_on_conn(
            conn,
            LimitResumeInstallOrigin::VerifiedExistingInstall,
        )?;
        assert_eq!(unchanged, LimitResumeInstallOrigin::VerifiedNewInstall);

        let policy =
            af_desk_db_base::write::resolve_effective_sessions_limit_policy_on_conn(conn, &dir);
        assert_eq!(
            policy,
            EffectiveSessionsLimitPolicy::Active {
                auto_retry: true,
                limit_resume_mode: LimitResumeMode::Notify,
                explicit_limit_resume_mode: false,
            }
        );
        let view = af_desk_db_base::write::try_read_settings_json_for_limit_resume_on_conn(
            conn, &dir, false,
        )?;
        assert_eq!(view["sessions"]["autoRetry"], json!(true));
        assert_eq!(view["sessions"]["limitResumeMode"], json!("notify"));
        assert!(!dir.join("settings.json").exists());

        conn.execute(
            "UPDATE desk_flags SET value = 'corrupted_marker' WHERE key = ?1",
            [LIMIT_RESUME_INSTALL_ORIGIN_KEY],
        )?;
        assert_eq!(
            af_desk_db_base::write::read_limit_resume_install_origin_on_conn(conn)?,
            LimitResumeInstallOrigin::Unknown
        );
        assert_eq!(
            af_desk_db_base::write::resolve_effective_sessions_limit_policy_on_conn(conn, &dir),
            EffectiveSessionsLimitPolicy::Withheld(
                LimitResumePolicyBlockReason::InstallOriginUnknown
            )
        );
        Ok(())
    })
    .expect("origin checks");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn legacy_server_rollback_and_reupgrade_preserve_unchanged_and_block_unconsented_execution() {
    let dir = temp_dir("limit-resume-rollback-new");
    let db = DeskDb::open(&dir.join("agentflow.db"), Some(&migrations_dir())).expect("open db");

    db.with_conn(|conn| {
        af_desk_db_base::write::ensure_limit_resume_install_origin_on_conn(
            conn,
            LimitResumeInstallOrigin::VerifiedNewInstall,
        )?;

        let mut saw_global_auto_resume = None;
        let report = af_desk_db_base::write::execute_legacy_server_rollback_on_conn(
            conn,
            &dir,
            |_tx, ok| {
                saw_global_auto_resume = Some(ok);
                Ok(2)
            },
        )?;
        assert_eq!(saw_global_auto_resume, Some(false));
        assert_eq!(report.closed_unconsented_exec_resumes, 2);
        assert!(!report.record.combined_legacy_auto_retry);
        assert_eq!(
            report.record.pre_rollback_limit_resume_mode,
            LimitResumeMode::Notify
        );

        let disk_after_rollback: Value =
            serde_json::from_slice(&fs::read(dir.join("settings.json"))?)?;
        assert_eq!(disk_after_rollback["version"], json!(1));
        assert_eq!(disk_after_rollback["sessions"]["autoRetry"], json!(false));
        assert!(
            disk_after_rollback["sessions"]
                .get("limitResumeMode")
                .is_none()
        );

        assert_eq!(
            af_desk_db_base::write::resolve_effective_sessions_limit_policy_on_conn(conn, &dir),
            EffectiveSessionsLimitPolicy::Withheld(
                LimitResumePolicyBlockReason::PendingRollbackReconciliation
            )
        );

        let reconcile = af_desk_db_base::write::reconcile_after_legacy_rollback_on_conn(
            conn,
            &dir,
            |_tx, _| Ok(99),
        )?;
        assert!(matches!(
            reconcile,
            LegacyRollbackReconcileReport::Reconciled {
                outcome: LegacyRollbackReconcileOutcome::PreservedUnchanged,
                auto_retry: true,
                limit_resume_mode: LimitResumeMode::Notify,
                closed_pending_exec_resumes: 0,
                ..
            }
        ));
        assert_eq!(
            af_desk_db_base::write::resolve_effective_sessions_limit_policy_on_conn(conn, &dir),
            EffectiveSessionsLimitPolicy::Active {
                auto_retry: true,
                limit_resume_mode: LimitResumeMode::Notify,
                explicit_limit_resume_mode: true,
            }
        );
        Ok(())
    })
    .expect("new install rollback round-trip");
    let _ = fs::remove_dir_all(&dir);

    let dir_toggle = temp_dir("limit-resume-rollback-toggle");
    let db_toggle = DeskDb::open_without_install_origin_init(
        &dir_toggle.join("agentflow.db"),
        Some(&migrations_dir()),
    )
    .expect("open db");
    fs::write(
        dir_toggle.join("settings.json"),
        json!({
            "version": 1,
            "sessions": { "autoRetry": true, "limitResumeMode": "auto_resume" }
        })
        .to_string(),
    )
    .expect("seed auto_resume");

    db_toggle
        .with_conn(|conn| {
            af_desk_db_base::write::ensure_limit_resume_install_origin_on_conn(
                conn,
                LimitResumeInstallOrigin::VerifiedExistingInstall,
            )?;
            let rollback = af_desk_db_base::write::execute_legacy_server_rollback_on_conn(
                conn,
                &dir_toggle,
                |_tx, global_ok| {
                    assert!(global_ok);
                    Ok(0)
                },
            )?;
            assert!(rollback.record.combined_legacy_auto_retry);

            let off_settings = json!({ "version": 1, "sessions": { "autoRetry": false } });
            af_desk_db_base::write::persist_settings_on_conn(conn, &dir_toggle, &off_settings)?;
            let on_settings = json!({ "version": 1, "sessions": { "autoRetry": true } });
            af_desk_db_base::write::persist_settings_on_conn(conn, &dir_toggle, &on_settings)?;

            let reconcile = af_desk_db_base::write::reconcile_after_legacy_rollback_on_conn(
                conn,
                &dir_toggle,
                |_tx, _| Ok(3),
            )?;
            assert!(matches!(
                reconcile,
                LegacyRollbackReconcileReport::Reconciled {
                    outcome: LegacyRollbackReconcileOutcome::ClosedToManualAfterLegacyDisable,
                    auto_retry: true,
                    limit_resume_mode: LimitResumeMode::Manual,
                    closed_pending_exec_resumes: 3,
                    ..
                }
            ));
            Ok(())
        })
        .expect("toggle off then on closes auto_resume");
    let _ = fs::remove_dir_all(&dir_toggle);

    let dir_tamper = temp_dir("limit-resume-rollback-tamper");
    let db_tamper = DeskDb::open_without_install_origin_init(
        &dir_tamper.join("agentflow.db"),
        Some(&migrations_dir()),
    )
    .expect("open db");
    fs::write(
        dir_tamper.join("settings.json"),
        json!({
            "version": 1,
            "sessions": { "autoRetry": false, "limitResumeMode": "auto_resume" }
        })
        .to_string(),
    )
    .expect("seed split auto_resume");

    db_tamper
        .with_conn(|conn| {
            af_desk_db_base::write::ensure_limit_resume_install_origin_on_conn(
                conn,
                LimitResumeInstallOrigin::VerifiedExistingInstall,
            )?;
            let rollback = af_desk_db_base::write::execute_legacy_server_rollback_on_conn(
                conn,
                &dir_tamper,
                |_tx, global_ok| {
                    assert!(global_ok);
                    Ok(0)
                },
            )?;
            assert!(!rollback.record.combined_legacy_auto_retry);

            fs::write(
                dir_tamper.join("settings.json"),
                json!({
                    "version": 1,
                    "sessions": { "autoRetry": true, "limitResumeMode": "auto_resume" }
                })
                .to_string(),
            )?;

            let reconcile = af_desk_db_base::write::reconcile_after_legacy_rollback_on_conn(
                conn,
                &dir_tamper,
                |_tx, _| Ok(1),
            )?;
            assert!(matches!(
                reconcile,
                LegacyRollbackReconcileReport::Reconciled {
                    outcome: LegacyRollbackReconcileOutcome::ClosedToManualUnverifiable,
                    auto_retry: true,
                    limit_resume_mode: LimitResumeMode::Manual,
                    closed_pending_exec_resumes: 1,
                    ..
                }
            ));
            Ok(())
        })
        .expect("unlogged edit and leftover limitResumeMode close to manual");
    let _ = fs::remove_dir_all(&dir_tamper);

    let dir_corrupt = temp_dir("limit-resume-rollback-corrupt");
    let db_corrupt = DeskDb::open_without_install_origin_init(
        &dir_corrupt.join("agentflow.db"),
        Some(&migrations_dir()),
    )
    .expect("open db");
    let bad_raw = r#"{"version":1,"sessions":{"autoRetry":"bad"}}"#;
    fs::write(dir_corrupt.join("settings.json"), bad_raw).expect("write corrupt");

    db_corrupt
        .with_conn(|conn| {
            af_desk_db_base::write::ensure_limit_resume_install_origin_on_conn(
                conn,
                LimitResumeInstallOrigin::VerifiedExistingInstall,
            )?;
            let err = af_desk_db_base::write::execute_legacy_server_rollback_on_conn(
                conn,
                &dir_corrupt,
                |_tx, _| Ok(0),
            )
            .expect_err("corrupt settings must abort rollback");
            assert!(matches!(err, DbError::Io(_)));
            assert_eq!(
                fs::read_to_string(dir_corrupt.join("settings.json"))?,
                bad_raw
            );
            Ok(())
        })
        .expect("corrupt settings preserved on rollback abort");
    let _ = fs::remove_dir_all(&dir_corrupt);

    let dir_notify_on = temp_dir("limit-resume-rollback-notify-on");
    let db_notify_on = DeskDb::open(&dir_notify_on.join("agentflow.db"), Some(&migrations_dir()))
        .expect("open db");
    db_notify_on
        .with_conn(|conn| {
            af_desk_db_base::write::ensure_limit_resume_install_origin_on_conn(
                conn,
                LimitResumeInstallOrigin::VerifiedNewInstall,
            )?;
            let rollback = af_desk_db_base::write::execute_legacy_server_rollback_on_conn(
                conn,
                &dir_notify_on,
                |_tx, global_ok| {
                    assert!(!global_ok);
                    Ok(1)
                },
            )?;
            assert!(!rollback.record.combined_legacy_auto_retry);

            let legacy_on = json!({ "version": 1, "sessions": { "autoRetry": true } });
            af_desk_db_base::write::persist_settings_on_conn(conn, &dir_notify_on, &legacy_on)?;

            let reconcile = af_desk_db_base::write::reconcile_after_legacy_rollback_on_conn(
                conn,
                &dir_notify_on,
                |_tx, _| Ok(2),
            )?;
            assert!(matches!(
                reconcile,
                LegacyRollbackReconcileReport::Reconciled {
                    outcome: LegacyRollbackReconcileOutcome::AppliedVerifiedLegacyChanges,
                    auto_retry: true,
                    limit_resume_mode: LimitResumeMode::Notify,
                    closed_pending_exec_resumes: 2,
                    ..
                }
            ));
            Ok(())
        })
        .expect("legacy autoRetry on does not elevate notify to auto_resume");
    let _ = fs::remove_dir_all(&dir_notify_on);

    let dir_pruned = temp_dir("limit-resume-rollback-pruned");
    let db_pruned = DeskDb::open_without_install_origin_init(
        &dir_pruned.join("agentflow.db"),
        Some(&migrations_dir()),
    )
    .expect("open db");
    fs::write(
        dir_pruned.join("settings.json"),
        json!({
            "version": 1,
            "sessions": { "autoRetry": true, "limitResumeMode": "auto_resume" }
        })
        .to_string(),
    )
    .expect("seed pruned");
    db_pruned
        .with_conn(|conn| {
            af_desk_db_base::write::ensure_limit_resume_install_origin_on_conn(
                conn,
                LimitResumeInstallOrigin::VerifiedExistingInstall,
            )?;
            let rollback = af_desk_db_base::write::execute_legacy_server_rollback_on_conn(
                conn,
                &dir_pruned,
                |_tx, _| Ok(0),
            )?;
            conn.execute(
                "DELETE FROM events WHERE seq = ?1",
                [rollback.record.baseline_events_max_seq],
            )?;
            let reconcile = af_desk_db_base::write::reconcile_after_legacy_rollback_on_conn(
                conn,
                &dir_pruned,
                |_tx, _| Ok(4),
            )?;
            assert!(matches!(
                reconcile,
                LegacyRollbackReconcileReport::Reconciled {
                    outcome: LegacyRollbackReconcileOutcome::ClosedToManualUnverifiable,
                    auto_retry: true,
                    limit_resume_mode: LimitResumeMode::Manual,
                    closed_pending_exec_resumes: 4,
                    ..
                }
            ));
            Ok(())
        })
        .expect("pruned event history fails closed to manual");
    let _ = fs::remove_dir_all(&dir_pruned);
}

#[test]
fn unrelated_settings_writers_enforce_install_origin_and_rollback_boundaries() {
    fn assert_unknown<T>(res: Result<T, DbError>, settings: &std::path::Path, label: &str) {
        assert!(
            matches!(
                res,
                Err(DbError::Conflict {
                    code: "install_origin_unknown",
                    ..
                })
            ),
            "{label} must fail closed on unknown origin"
        );
        assert!(
            !settings.exists(),
            "{label} must not create settings.json when origin is unknown"
        );
    }

    fn assert_rollback_blocked<T>(
        res: Result<T, DbError>,
        settings: &std::path::Path,
        snapshot: &[u8],
        label: &str,
    ) {
        assert!(
            matches!(
                res,
                Err(DbError::Conflict {
                    code: "rollback_reconciliation_required",
                    ..
                })
            ),
            "{label} must fail closed while rollback reconciliation is pending"
        );
        assert_eq!(
            fs::read(settings).expect("read rollback settings"),
            snapshot,
            "{label} must not overwrite settings.json during pending rollback"
        );
    }

    let setup_patch = json!({
        "setupCompleted": true,
        "setup": { "completed": true, "completedAt": "2026-12-31T00:00:00Z" }
    });
    let reply_style_off_patch = json!({
        "personalAssist": { "replyStyleEnabled": false }
    });

    let dir_unknown = temp_dir("writers-unknown-origin");
    let db_unknown = DeskDb::open_without_install_origin_init(
        &dir_unknown.join("agentflow.db"),
        Some(&migrations_dir()),
    )
    .expect("open db without origin");
    let unknown_settings = dir_unknown.join("settings.json");

    assert_unknown(
        db_unknown.seed_initial_provider_policy_for_server(&dir_unknown, true),
        &unknown_settings,
        "seed_initial_provider_policy_for_server",
    );
    assert_unknown(
        db_unknown.append_account_to_provider_allowlist(
            &dir_unknown,
            "codex",
            "acc-unknown",
            Some("gpt-5"),
        ),
        &unknown_settings,
        "append_account_to_provider_allowlist",
    );
    assert_unknown(
        db_unknown
            .apply_global_factory_command(&dir_unknown, crate::write::GlobalFactoryCommand::Stop),
        &unknown_settings,
        "apply_global_factory_command",
    );
    assert_unknown(
        db_unknown.toggle_provider_disabled_for_actor(&dir_unknown, "codex", false, true),
        &unknown_settings,
        "toggle_provider_disabled_for_actor",
    );
    assert_unknown(
        db_unknown.patch_settings_json_for_server_with_reply_style(
            &dir_unknown,
            &setup_patch,
            SettingsWriter::Other,
            false,
        ),
        &unknown_settings,
        "setup_complete_server_patch",
    );
    assert_unknown(
        db_unknown.patch_settings_json_for_server_with_reply_style(
            &dir_unknown,
            &reply_style_off_patch,
            SettingsWriter::LocalOwner,
            false,
        ),
        &unknown_settings,
        "reply_style_disable_server_patch",
    );
    let _ = fs::remove_dir_all(&dir_unknown);

    let dir_rollback = temp_dir("writers-pending-rollback");
    let db_rollback =
        DeskDb::open(&dir_rollback.join("agentflow.db"), Some(&migrations_dir())).expect("open db");
    db_rollback
        .execute_legacy_server_rollback(&dir_rollback)
        .expect("prepare legacy rollback");
    let rollback_settings = dir_rollback.join("settings.json");
    let rollback_snapshot = fs::read(&rollback_settings).expect("snapshot rollback settings");

    assert_rollback_blocked(
        db_rollback.seed_initial_provider_policy_for_server(&dir_rollback, true),
        &rollback_settings,
        &rollback_snapshot,
        "seed_initial_provider_policy_for_server",
    );
    assert_rollback_blocked(
        db_rollback.append_account_to_provider_allowlist(
            &dir_rollback,
            "codex",
            "acc-rb",
            Some("gpt-5"),
        ),
        &rollback_settings,
        &rollback_snapshot,
        "append_account_to_provider_allowlist",
    );
    assert_rollback_blocked(
        db_rollback
            .apply_global_factory_command(&dir_rollback, crate::write::GlobalFactoryCommand::Stop),
        &rollback_settings,
        &rollback_snapshot,
        "apply_global_factory_command",
    );
    assert_rollback_blocked(
        db_rollback.toggle_provider_disabled_for_actor(&dir_rollback, "codex", false, true),
        &rollback_settings,
        &rollback_snapshot,
        "toggle_provider_disabled_for_actor",
    );
    assert_rollback_blocked(
        db_rollback.patch_settings_json_for_server_with_reply_style(
            &dir_rollback,
            &setup_patch,
            SettingsWriter::Other,
            false,
        ),
        &rollback_settings,
        &rollback_snapshot,
        "setup_complete_server_patch",
    );
    assert_rollback_blocked(
        db_rollback.patch_settings_json_for_server_with_reply_style(
            &dir_rollback,
            &reply_style_off_patch,
            SettingsWriter::LocalOwner,
            false,
        ),
        &rollback_settings,
        &rollback_snapshot,
        "reply_style_disable_server_patch",
    );
    let _ = fs::remove_dir_all(&dir_rollback);

    let new_install_writers: [(&str, fn(&DeskDb, &std::path::Path) -> Result<(), DbError>); 6] = [
        ("seed", |db, dir| {
            db.seed_initial_provider_policy_for_server(dir, true)
                .map(|_| ())
        }),
        ("allowlist", |db, dir| {
            db.append_account_to_provider_allowlist(dir, "codex", "acc-new", Some("gpt-5"))
                .map(|_| ())
        }),
        ("factory", |db, dir| {
            db.apply_global_factory_command(dir, crate::write::GlobalFactoryCommand::Stop)
                .map(|_| ())
        }),
        ("toggle", |db, dir| {
            db.toggle_provider_disabled_for_actor(dir, "codex", false, true)
                .map(|_| ())
        }),
        ("setup-complete", |db, dir| {
            db.patch_settings_json_for_server_with_reply_style(
                dir,
                &json!({
                    "setupCompleted": true,
                    "setup": { "completed": true, "completedAt": "2026-12-31T00:00:00Z" }
                }),
                SettingsWriter::Other,
                false,
            )
            .map(|_| ())
        }),
        ("reply-style-off", |db, dir| {
            db.patch_settings_json_for_server_with_reply_style(
                dir,
                &json!({ "personalAssist": { "replyStyleEnabled": false } }),
                SettingsWriter::LocalOwner,
                false,
            )
            .map(|_| ())
        }),
    ];
    for (label, writer_fn) in new_install_writers {
        let dir_new = temp_dir(&format!("writers-new-{label}"));
        let db_new = DeskDb::open(&dir_new.join("agentflow.db"), Some(&migrations_dir()))
            .expect("open new install db");
        writer_fn(&db_new, &dir_new).expect("first write on verified new install");
        let persisted = try_read_persisted_settings_json(&dir_new).expect("read persisted");
        assert_eq!(
            persisted["sessions"]["limitResumeMode"],
            json!("notify"),
            "{label} must pin notify on verified new install first write"
        );
        assert_eq!(
            persisted["notifications"]["toasts"],
            json!(true),
            "{label} must keep toasts on for verified new install"
        );
        assert_eq!(
            persisted["notifications"]["browser"],
            json!(false),
            "{label} must keep browser off for verified new install"
        );
        assert_eq!(
            persisted["notifications"]["sound"],
            json!(false),
            "{label} must keep sound off for verified new install"
        );
        assert_eq!(
            persisted["notifications"]["categories"]["turn_completed"],
            json!(false),
            "{label} must keep turn_completed off for verified new install"
        );
        assert_eq!(
            db_new.resolve_effective_sessions_limit_policy(&dir_new),
            EffectiveSessionsLimitPolicy::Active {
                auto_retry: true,
                limit_resume_mode: LimitResumeMode::Notify,
                explicit_limit_resume_mode: true,
            }
        );
        let _ = fs::remove_dir_all(&dir_new);
    }

    let dir_existing = temp_dir("writers-existing-preserve");
    fs::write(
        dir_existing.join("settings.json"),
        json!({
            "version": 1,
            "sessions": { "autoRetry": false }
        })
        .to_string(),
    )
    .expect("seed existing settings");
    let db_existing = DeskDb::open(&dir_existing.join("agentflow.db"), Some(&migrations_dir()))
        .expect("open existing install db");
    db_existing
        .seed_initial_provider_policy_for_server(&dir_existing, true)
        .expect("seed on existing install");
    db_existing
        .append_account_to_provider_allowlist(&dir_existing, "codex", "acc-ex", Some("gpt-5"))
        .expect("append allowlist on existing install");
    db_existing
        .apply_global_factory_command(&dir_existing, crate::write::GlobalFactoryCommand::Stop)
        .expect("factory stop on existing install");
    db_existing
        .toggle_provider_disabled_for_actor(&dir_existing, "codex", false, true)
        .expect("toggle provider on existing install");
    db_existing
        .patch_settings_json_for_server_with_reply_style(
            &dir_existing,
            &setup_patch,
            SettingsWriter::Other,
            false,
        )
        .expect("setup complete on existing install");
    db_existing
        .patch_settings_json_for_server_with_reply_style(
            &dir_existing,
            &reply_style_off_patch,
            SettingsWriter::LocalOwner,
            false,
        )
        .expect("reply style disable on existing install");

    let persisted_existing =
        try_read_persisted_settings_json(&dir_existing).expect("read existing persisted");
    assert_eq!(persisted_existing["sessions"]["autoRetry"], json!(false));
    assert!(
        persisted_existing["sessions"]
            .get("limitResumeMode")
            .is_none()
    );
    assert!(persisted_existing.get("notifications").is_none());
    assert_eq!(
        db_existing.resolve_effective_sessions_limit_policy(&dir_existing),
        EffectiveSessionsLimitPolicy::Active {
            auto_retry: false,
            limit_resume_mode: LimitResumeMode::Manual,
            explicit_limit_resume_mode: false,
        }
    );
    let _ = fs::remove_dir_all(&dir_existing);
}

#[test]
fn turn_completed_category_install_origin_legacy_preservation_and_validation() {
    let mig = migrations_dir();

    let fresh_dir = temp_dir("turn-completed-fresh");
    let fresh_db_path = fresh_dir.join("agentflow.db");
    let fresh_db = DeskDb::open(&fresh_db_path, Some(&mig)).expect("open fresh db");
    assert_eq!(
        fresh_db.notification_install_origin(),
        NotificationInstallOrigin::VerifiedNewInstall
    );
    let fresh_view = fresh_db
        .try_read_settings_json_with_reply_style(&fresh_dir, false)
        .expect("read fresh settings");
    assert_eq!(
        fresh_view["notifications"]["categories"]["turn_completed"],
        json!(false)
    );
    assert!(!fresh_dir.join("settings.json").exists());
    let seeded = fresh_db
        .seed_initial_provider_policy_before_clients(&fresh_dir)
        .expect("seed settings as on server startup");
    for view in [&fresh_view, &seeded.settings] {
        assert_eq!(view["notifications"]["toasts"], json!(true));
        assert_eq!(view["notifications"]["browser"], json!(false));
        assert_eq!(view["notifications"]["sound"], json!(false));
        assert_eq!(
            view["notifications"]["categories"]["turn_completed"],
            json!(false)
        );
    }

    let after_theme = fresh_db
        .patch_settings_json(&fresh_dir, &json!({ "theme": "dark" }))
        .expect("patch theme on fresh install");
    assert_eq!(
        after_theme["notifications"]["categories"]["turn_completed"],
        json!(false)
    );
    let disk_after_theme: Value =
        serde_json::from_slice(&fs::read(fresh_dir.join("settings.json")).expect("read disk"))
            .expect("json");
    assert_eq!(
        disk_after_theme["notifications"]["categories"]["turn_completed"],
        json!(false)
    );

    let after_legacy_client_patch = fresh_db
        .patch_settings_json(
            &fresh_dir,
            &json!({
                "notifications": {
                    "categories": {
                        "needs_you": true,
                        "failure": false,
                        "factory": false,
                        "automation": true
                    }
                }
            }),
        )
        .expect("legacy 4-key patch preserves explicit turn_completed false");
    assert_eq!(
        after_legacy_client_patch["notifications"]["categories"]["turn_completed"],
        json!(false)
    );
    assert_eq!(
        after_legacy_client_patch["notifications"]["categories"]["needs_you"],
        json!(true)
    );
    assert_eq!(
        after_legacy_client_patch["notifications"]["categories"]["failure"],
        json!(false)
    );

    for bad in [
        json!({ "notifications": { "categories": { "turn_completed": null } } }),
        json!({ "notifications": { "categories": { "turn_completed": "yes" } } }),
        json!({ "notifications": { "categories": { "turn_completed": 1 } } }),
    ] {
        assert!(
            matches!(
                fresh_db.patch_settings_json(&fresh_dir, &bad),
                Err(DbError::InvalidInput {
                    code: "invalid_settings_patch",
                    ..
                })
            ),
            "{bad}"
        );
    }

    let flipped = fresh_db
        .patch_settings_json(
            &fresh_dir,
            &json!({ "notifications": { "categories": { "turn_completed": true, "needs_you": false } } }),
        )
        .expect("enable turn_completed independently");
    assert_eq!(
        flipped["notifications"]["categories"]["turn_completed"],
        json!(true)
    );
    assert_eq!(
        flipped["notifications"]["categories"]["needs_you"],
        json!(false)
    );
    drop(fresh_db);

    let fresh_reopen_dir = temp_dir("turn-completed-fresh-restart");
    let fresh_reopen_path = fresh_reopen_dir.join("agentflow.db");
    let first = DeskDb::open(&fresh_reopen_path, Some(&mig)).expect("first open");
    assert_eq!(
        first.notification_install_origin(),
        NotificationInstallOrigin::VerifiedNewInstall
    );
    first
        .patch_settings_json(
            &fresh_reopen_dir,
            &json!({
                "notifications":{"sound":true, "toasts":false,"browser":true}
            }),
        )
        .expect("opt in on first device");
    drop(first);
    let second = DeskDb::open(&fresh_reopen_path, Some(&mig)).expect("restart open");
    assert_eq!(
        second.notification_install_origin(),
        NotificationInstallOrigin::VerifiedNewInstall
    );
    let saved = second
        .try_read_settings_json_with_reply_style(&fresh_reopen_dir, false)
        .expect("second device reads the same server settings");
    assert_eq!(saved["notifications"]["sound"], json!(true));
    assert_eq!(saved["notifications"]["toasts"], json!(false));
    assert_eq!(saved["notifications"]["browser"], json!(true));
    assert_eq!(
        second
            .try_read_settings_json_with_reply_style(&fresh_reopen_dir, false)
            .expect("read after restart")["notifications"]["categories"]["turn_completed"],
        json!(false)
    );
    drop(second);

    let upgraded_no_file_dir = temp_dir("turn-completed-upgraded-no-file");
    let upgraded_db_path = upgraded_no_file_dir.join("agentflow.db");
    {
        let seeded = DeskDb::open(&upgraded_db_path, Some(&mig)).expect("seed pre-upgrade db");
        seeded
            .with_write_tx(|tx| {
                tx.execute(
                    "DELETE FROM desk_flags WHERE key = ?1",
                    [NOTIFICATION_TURN_COMPLETED_INSTALL_ORIGIN_KEY],
                )?;
                Ok(())
            })
            .expect("simulate pre-upgrade db without origin flag");
    }
    let upgraded = DeskDb::open(&upgraded_db_path, Some(&mig)).expect("reopen upgraded db");
    assert_eq!(
        upgraded.notification_install_origin(),
        NotificationInstallOrigin::ExistingOrUnknown
    );
    assert_eq!(
        upgraded
            .try_read_settings_json_with_reply_style(&upgraded_no_file_dir, false)
            .expect("read upgraded")["notifications"]["categories"]["turn_completed"],
        json!(true)
    );
    let upgraded_after_theme = upgraded
        .patch_settings_json(&upgraded_no_file_dir, &json!({ "theme": "light" }))
        .expect("theme patch on upgraded install");
    assert_eq!(
        upgraded_after_theme["notifications"]["categories"]["turn_completed"],
        json!(true)
    );
    let upgraded_disk: Value = serde_json::from_slice(
        &fs::read(upgraded_no_file_dir.join("settings.json")).expect("read upgraded disk"),
    )
    .expect("json");
    assert!(upgraded_disk.pointer("/notifications/sound").is_none());
    assert!(
        upgraded_disk
            .pointer("/notifications/categories/turn_completed")
            .is_none()
    );
    let upgraded_needs_off = upgraded
        .patch_settings_json(
            &upgraded_no_file_dir,
            &json!({ "notifications": { "categories": { "needs_you": false } } }),
        )
        .expect("legacy needs_you off");
    assert_eq!(
        upgraded_needs_off["notifications"]["categories"]["turn_completed"],
        json!(false)
    );
    drop(upgraded);

    let legacy_off_dir = temp_dir("turn-completed-legacy-needs-off");
    fs::write(
        legacy_off_dir.join("settings.json"),
        json!({
            "version": 1,
            "notifications": {
                "categories": {
                    "needs_you": false
                }
            }
        })
        .to_string(),
    )
    .expect("seed legacy off settings");
    let legacy_off_db =
        DeskDb::open(&legacy_off_dir.join("agentflow.db"), Some(&mig)).expect("open legacy off");
    assert_eq!(
        legacy_off_db.notification_install_origin(),
        NotificationInstallOrigin::ExistingOrUnknown
    );
    assert_eq!(
        legacy_off_db
            .try_read_settings_json_with_reply_style(&legacy_off_dir, false)
            .expect("read legacy off")["notifications"]["categories"]["turn_completed"],
        json!(false)
    );
    let legacy_off_after_other = legacy_off_db
        .patch_settings_json(
            &legacy_off_dir,
            &json!({ "notifications": { "categories": { "failure": false } } }),
        )
        .expect("unrelated category patch keeps explicit needs_you false");
    assert_eq!(
        legacy_off_after_other["notifications"]["categories"]["turn_completed"],
        json!(false)
    );
    assert_eq!(
        legacy_off_after_other["notifications"]["categories"]["needs_you"],
        json!(false)
    );
    drop(legacy_off_db);

    let mem_db = DeskDb::open_in_memory(Some(&mig)).expect("in-memory db");
    assert_eq!(
        mem_db.notification_install_origin(),
        NotificationInstallOrigin::ExistingOrUnknown
    );
    assert!(resolve_notification_turn_completed_enabled(&json!({})));
    assert!(resolve_notification_turn_completed_enabled(&json!({
        "notifications": { "categories": { "turn_completed": "bad", "needs_you": true } }
    })));
    assert!(!resolve_notification_turn_completed_enabled(&json!({
        "notifications": { "categories": { "turn_completed": "bad", "needs_you": false } }
    })));

    for dir in [
        fresh_dir,
        fresh_reopen_dir,
        upgraded_no_file_dir,
        legacy_off_dir,
    ] {
        let _ = fs::remove_dir_all(&dir);
    }
}

#[test]
fn project_skill_approval_version_guards_legacy_tampering_clearing_and_atomicity() {
    let dir = temp_dir("skill-approval-version");
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
    let entry = json!({
        "slug": "customer-guide",
        "source": ".agent-flow/skills",
        "sha256": format!("sha256:{}", "a".repeat(64)),
        "scope": "b".repeat(64),
    });

    assert_eq!(
        read_project_skill_approval_version(&read_settings_json(&dir), "p1"),
        0
    );

    let legacy = json!({
        "projects": {
            "p1": { "approvedSkills": [entry] },
            "p2": { "approvedSkills": [] }
        }
    });
    fs::write(
        dir.join("settings.json"),
        serde_json::to_string_pretty(&legacy).expect("serialize legacy"),
    )
    .expect("write legacy settings");
    assert_eq!(
        read_project_skill_approval_version(&read_settings_json(&dir), "p1"),
        0
    );

    let normal = db
        .patch_settings_json_for_actor(
            &dir,
            &json!({ "theme": "dark", "projects": { "p1": { "model": "claude-sonnet-4" } } }),
            SettingsWriter::LocalOwner,
        )
        .expect("normal settings save preserves legacy approval");
    assert_eq!(normal["projects"]["p1"]["approvedSkills"], json!([entry]));
    assert!(
        normal["projects"]["p1"]
            .get("approvedSkillsVersion")
            .is_none()
    );

    let missing_version = db
        .patch_settings_json_for_actor(
            &dir,
            &json!({ "projects": { "p1": { "approvedSkills": [] } } }),
            SettingsWriter::LocalOwner,
        )
        .expect_err("missing version must conflict");
    assert!(matches!(
        missing_version,
        DbError::Conflict {
            code: PROJECT_SKILL_APPROVAL_VERSION_CONFLICT_CODE,
            ..
        }
    ));

    let non_owner_version = db
        .patch_settings_json_for_actor(
            &dir,
            &json!({ "projects": { "p1": { "approvedSkillsVersion": 5 } } }),
            SettingsWriter::Other,
        )
        .expect_err("non-owner cannot touch approvedSkillsVersion");
    assert!(matches!(
        non_owner_version,
        DbError::Forbidden {
            code: "owner_required",
            ..
        }
    ));

    for null_patch in [
        json!({ "projects": { "p1": null } }),
        json!({ "projects": null }),
    ] {
        for write in [
            DeskDb::patch_settings_json_for_actor_with_reply_style,
            DeskDb::patch_settings_json_for_server_with_reply_style,
        ] {
            let err = write(&db, &dir, &null_patch, SettingsWriter::Other, false)
                .expect_err("non-owner cannot clear projects with skill approvals");
            assert!(
                matches!(
                    err,
                    DbError::Forbidden {
                        code: "owner_required",
                        ..
                    }
                ),
                "{null_patch}: {err:?}"
            );
        }
    }

    for bad_patch in [
        json!({ "projects": { "p1": { "approvedSkillsVersion": 0 } } }),
        json!({ "projects": { "p1": { "approvedSkillsVersion": 99 } } }),
        json!({ "projects": { "p1": { "approvedSkillsVersion": null } } }),
        json!({ "projects": { "p1": { "approvedSkills": null, "approvedSkillsVersion": 0 } } }),
        json!({ "projects": { "p1": { "approvedSkills": [], "approvedSkillsVersion": "0" } } }),
        json!({ "projects": { "p1": { "approvedSkills": [], "approvedSkillsVersion": -1 } } }),
        json!({
            "projects": {
                "p1": { "approvedSkills": [], "approvedSkillsVersion": AF_ATTACH_SAFE_INTEGER_MAX + 1 }
            }
        }),
        json!({ "projects": { "p1": null } }),
        json!({ "projects": null }),
    ] {
        let err = db
            .patch_settings_json_for_actor(&dir, &bad_patch, SettingsWriter::LocalOwner)
            .expect_err("invalid or clearing patch must fail");
        assert!(
            matches!(
                err,
                DbError::InvalidInput {
                    code: "invalid_settings_patch",
                    ..
                }
            ),
            "{bad_patch}: {err:?}"
        );
    }

    let first_write = db
        .patch_settings_json_for_actor(
            &dir,
            &json!({ "projects": { "p1": { "approvedSkills": [], "approvedSkillsVersion": 0 } } }),
            SettingsWriter::LocalOwner,
        )
        .expect("legacy version 0 write must advance version");
    assert_eq!(first_write["projects"]["p1"]["approvedSkills"], json!([]));
    assert_eq!(
        first_write["projects"]["p1"]["approvedSkillsVersion"],
        json!(1)
    );
    assert_eq!(
        read_project_skill_approval_version(&read_settings_json(&dir), "p2"),
        0
    );

    let same_version_tamper = db
        .patch_settings_json_for_actor(
            &dir,
            &json!({ "projects": { "p1": { "approvedSkillsVersion": 1 } } }),
            SettingsWriter::LocalOwner,
        )
        .expect_err("direct write of current server version must fail");
    assert!(matches!(
        same_version_tamper,
        DbError::InvalidInput {
            code: "invalid_settings_patch",
            ..
        }
    ));

    let partial_conflict = db
        .patch_settings_json_for_actor(
            &dir,
            &json!({
                "projects": {
                    "p1": { "approvedSkills": [entry], "approvedSkillsVersion": 1 },
                    "p2": { "approvedSkills": [entry], "approvedSkillsVersion": 9 }
                }
            }),
            SettingsWriter::LocalOwner,
        )
        .expect_err("stale sibling project must abort entire patch");
    assert!(matches!(
        partial_conflict,
        DbError::Conflict {
            code: PROJECT_SKILL_APPROVAL_VERSION_CONFLICT_CODE,
            ..
        }
    ));
    let after_conflict = read_settings_json(&dir);
    assert_eq!(
        after_conflict["projects"]["p1"]["approvedSkills"],
        json!([])
    );
    assert_eq!(
        after_conflict["projects"]["p1"]["approvedSkillsVersion"],
        json!(1)
    );
    assert_eq!(
        after_conflict["projects"]["p2"]["approvedSkills"],
        json!([])
    );
    assert!(
        after_conflict["projects"]["p2"]
            .get("approvedSkillsVersion")
            .is_none()
    );

    let corrupt = json!({
        "theme": "dark",
        "providers": { "disabled": ["cursor"] },
        "projects": {
            "p1": { "approvedSkills": [entry], "approvedSkillsVersion": "bad" },
            "p2": { "approvedSkills": [entry], "approvedSkillsVersion": 2 }
        }
    });
    let corrupt_text = serde_json::to_string_pretty(&corrupt).expect("serialize corrupt");
    fs::write(dir.join("settings.json"), &corrupt_text).expect("write corrupt settings");
    let persisted = try_read_persisted_settings_json(&dir)
        .expect("corrupt skill version on one project must not break whole settings");
    assert_eq!(persisted["theme"], json!("dark"));
    assert_eq!(
        persisted["projects"]["p1"]["approvedSkillsVersion"],
        json!("bad")
    );
    assert_eq!(
        persisted["projects"]["p2"]["approvedSkillsVersion"],
        json!(2)
    );
    assert_eq!(read_disabled_providers(&dir), vec!["cursor".to_string()]);
    assert_eq!(
        read_project_skill_approval_version(&read_settings_json(&dir), "p2"),
        2
    );
    for null_patch in [
        json!({ "projects": { "p1": null } }),
        json!({ "projects": null }),
    ] {
        let err = db
            .patch_settings_json_for_actor(&dir, &null_patch, SettingsWriter::Other)
            .expect_err("non-owner cannot delete corrupt skill approval project");
        assert!(matches!(
            err,
            DbError::Forbidden {
                code: "owner_required",
                ..
            }
        ));
    }
    let corrupt_write = db
        .patch_settings_json_for_actor(
            &dir,
            &json!({ "projects": { "p1": { "approvedSkills": [], "approvedSkillsVersion": 0 } } }),
            SettingsWriter::LocalOwner,
        )
        .expect_err("corrupt stored version must never be treated as 0");
    assert!(matches!(
        corrupt_write,
        DbError::InvalidInput {
            code: "invalid_settings_patch",
            ..
        }
    ));
    let mixed_corrupt = db
        .patch_settings_json_for_actor(
            &dir,
            &json!({
                "projects": {
                    "p1": { "approvedSkills": [], "approvedSkillsVersion": 0 },
                    "p2": { "approvedSkills": [], "approvedSkillsVersion": 2 }
                }
            }),
            SettingsWriter::LocalOwner,
        )
        .expect_err("corrupt sibling must abort entire patch");
    assert!(matches!(
        mixed_corrupt,
        DbError::InvalidInput {
            code: "invalid_settings_patch",
            ..
        }
    ));
    assert_eq!(
        fs::read_to_string(dir.join("settings.json")).expect("disk unchanged"),
        corrupt_text
    );
    let updated = db
        .patch_settings_json_for_actor(
            &dir,
            &json!({
                "theme": "light",
                "projects": { "p2": { "approvedSkills": [], "approvedSkillsVersion": 2 } }
            }),
            SettingsWriter::LocalOwner,
        )
        .expect("unrelated settings and healthy project remain writable");
    assert_eq!(updated["theme"], json!("light"));
    assert_eq!(read_disabled_providers(&dir), vec!["cursor".to_string()]);
    assert_eq!(
        updated["projects"]["p1"]["approvedSkillsVersion"],
        json!("bad")
    );
    assert_eq!(updated["projects"]["p1"]["approvedSkills"], json!([entry]));
    assert_eq!(updated["projects"]["p2"]["approvedSkills"], json!([]));
    assert_eq!(updated["projects"]["p2"]["approvedSkillsVersion"], json!(3));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn project_skill_approval_blocks_archived_and_missing_projects_in_db_tx() {
    let dir = temp_dir("skill-approval-targets-tx");
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open in-memory db");
    let active_dir = dir.join("active");
    let archived_dir = dir.join("archived");
    fs::create_dir_all(&active_dir).expect("mkdir active");
    fs::create_dir_all(&archived_dir).expect("mkdir archived");
    let (active, _) = db
        .create_project(&json!({ "path": active_dir.display().to_string(), "name": "Active" }))
        .expect("create active project");
    let (archived, _) = db
        .create_project(&json!({ "path": archived_dir.display().to_string(), "name": "Archived" }))
        .expect("create archived project");
    let active_id = active.id.as_str();
    let archived_id = archived.id.as_str();
    db.archive_project(archived_id).expect("archive project");
    let entry = json!({
        "slug": "customer-guide",
        "source": ".agent-flow/skills",
        "sha256": format!("sha256:{}", "a".repeat(64)),
        "scope": "b".repeat(64),
    });

    let archived_err = db
        .patch_settings_json_for_actor(
            &dir,
            &json!({
                "projects": {
                    (archived_id): { "approvedSkills": [entry], "approvedSkillsVersion": 0 }
                }
            }),
            SettingsWriter::LocalOwner,
        )
        .expect_err("archived project approval must fail in db tx");
    assert!(matches!(
        archived_err,
        DbError::InvalidInput {
            code: "invalid_settings_patch",
            ..
        }
    ));

    let missing_err = db
        .patch_settings_json_for_actor(
            &dir,
            &json!({
                "projects": {
                    "missing-project": { "approvedSkills": [entry], "approvedSkillsVersion": 0 }
                }
            }),
            SettingsWriter::LocalOwner,
        )
        .expect_err("missing project approval must fail in db tx");
    assert!(matches!(
        missing_err,
        DbError::NotFound {
            code: "project_not_found",
            ..
        }
    ));

    let mixed_err = db
        .patch_settings_json_for_actor(
            &dir,
            &json!({
                "projects": {
                    (active_id): { "approvedSkills": [entry], "approvedSkillsVersion": 0 },
                    (archived_id): { "approvedSkills": [entry], "approvedSkillsVersion": 0 }
                }
            }),
            SettingsWriter::LocalOwner,
        )
        .expect_err("archived sibling must roll back active project approval");
    assert!(matches!(
        mixed_err,
        DbError::InvalidInput {
            code: "invalid_settings_patch",
            ..
        }
    ));
    assert_eq!(
        read_project_skill_approval_version(&read_settings_json(&dir), active_id),
        0
    );

    let conflict_first = db
        .patch_settings_json_for_actor(
            &dir,
            &json!({
                "projects": {
                    (archived_id): { "approvedSkills": [entry], "approvedSkillsVersion": 0 },
                    (active_id): { "approvedSkills": [entry], "approvedSkillsVersion": 9 }
                }
            }),
            SettingsWriter::LocalOwner,
        )
        .expect_err("stale sibling version conflict must precede target lookup");
    assert!(matches!(
        conflict_first,
        DbError::Conflict {
            code: PROJECT_SKILL_APPROVAL_VERSION_CONFLICT_CODE,
            ..
        }
    ));

    let approved = db
        .patch_settings_json_for_actor(
            &dir,
            &json!({
                "projects": {
                    (active_id): { "approvedSkills": [entry], "approvedSkillsVersion": 0 }
                }
            }),
            SettingsWriter::LocalOwner,
        )
        .expect("active project approval succeeds");
    assert_eq!(
        approved["projects"][active_id]["approvedSkillsVersion"],
        json!(1)
    );

    fs::write(
        dir.join("settings.json"),
        serde_json::to_string_pretty(&json!({
            "projects": {
                (archived_id): { "approvedSkills": [entry], "approvedSkillsVersion": 1 }
            }
        }))
        .expect("serialize archived seed"),
    )
    .expect("seed archived approval");
    let revoked = db
        .patch_settings_json_for_actor(
            &dir,
            &json!({
                "projects": {
                    (archived_id): { "approvedSkills": [], "approvedSkillsVersion": 1 }
                }
            }),
            SettingsWriter::LocalOwner,
        )
        .expect("archived project revocation with current version remains allowed");
    assert_eq!(
        revoked["projects"][archived_id]["approvedSkills"],
        json!([])
    );
    assert_eq!(
        revoked["projects"][archived_id]["approvedSkillsVersion"],
        json!(2)
    );

    let _ = fs::remove_dir_all(&dir);
}
