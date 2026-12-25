#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::bot_policy::{ActionClass, ActionTarget, RegisteredTool, TargetKind, ToolRoute};
use af_desk_db::write::sha256_lower_hex;
use af_desk_db::write_bots::{
    AppendMemoryNoteInput, ApproveMemoryProposalInput, ConsumeBotApprovalInput,
    GENESIS_EVENT_SHA256, PinBotSkillInput, ProposeBotToolInput, ProposeMemoryNoteInput,
    RecordToolIntentInput, RecordToolReceiptInput, UpdateMemoryNoteInput, canonical_json_string,
    compute_bot_run_event_sha256,
};
use af_desk_db::{DbError, DeskDb};
use rusqlite::params;
use serde_json::json;

fn unique_temp_dir(label: &str) -> PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-4axis-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

#[test]
fn model_swap_preserves_identity_and_enforces_binding_generation_cas_and_harness_checks() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");

    for bad_harness in ["omp", "pi", "opencode", "unknown-harness"] {
        let err = db
            .upsert_provider_binding(
                "b-bad",
                &json!({ "harness": bad_harness, "model": "x", "authMode": "none" }),
            )
            .expect_err("omp/pi/opencode/unknown must be rejected");
        assert!(matches!(
            err,
            DbError::InvalidInput {
                code: "unsupported_harness",
                ..
            }
        ));
    }

    let http_cli_err = db
        .upsert_provider_binding(
            "b-http-cli",
            &json!({
                "harness": "openai-compat",
                "model": "gpt-x",
                "authMode": "host_cli_login",
                "endpoint": "https://api.example.com"
            }),
        )
        .expect_err("openai-compat cannot use host_cli_login");
    assert!(matches!(
        http_cli_err,
        DbError::InvalidInput {
            code: "invalid_auth_mode",
            ..
        }
    ));

    let vault_err = db
        .upsert_provider_binding(
            "b-vault-missing",
            &json!({
                "harness": "codex",
                "model": "gpt-5",
                "authMode": "vault_ref"
            }),
        )
        .expect_err("vault_ref authMode requires vaultRef");
    assert!(matches!(
        vault_err,
        DbError::InvalidInput {
            code: "invalid_vault_ref",
            ..
        }
    ));

    let bind_a = db
        .upsert_provider_binding(
            "bind-a",
            &json!({
                "harness": "codex",
                "model": "gpt-5",
                "authMode": "host_cli_login"
            }),
        )
        .expect("create binding A");
    assert_eq!(bind_a["harness"], "codex");

    let bind_b = db
        .upsert_provider_binding(
            "bind-b",
            &json!({
                "harness": "grok",
                "model": "grok-3",
                "authMode": "vault_ref",
                "vaultRef": "vault:provider.grok.apiKey"
            }),
        )
        .expect("create grok binding B");
    assert_eq!(bind_b["harness"], "grok");
    assert_eq!(bind_b["vaultRef"], "vault:provider.grok.apiKey");

    let bot = db
        .create_bot(&json!({
            "botId": "bot-swap",
            "slug": "bot-swap",
            "displayName": "Swap Bot",
            "kind": "specialist",
            "role": "research",
            "autonomyLevel": 2,
            "agentHarness": "codex",
            "bindingId": "bind-a"
        }))
        .expect("create bot");
    assert_eq!(bot["bindingGeneration"], 1);
    assert_eq!(bot["policyEpoch"], 1);

    let archived_bot = db
        .create_bot(&json!({
            "botId": "bot-arch",
            "slug": "bot-arch",
            "displayName": "Archived Bot",
            "kind": "specialist",
            "role": "ops",
            "agentHarness": "codex",
            "bindingId": "bind-b"
        }))
        .expect("create archived bot");
    let _ = db.archive_bot("bot-arch").expect("archive bot");
    let arch_gen_before = db.get_bot("bot-arch").expect("get arch")["bindingGeneration"]
        .as_i64()
        .unwrap();
    let _ = archived_bot;

    db.upsert_bot_chat_turn(
        "bot-swap",
        &json!({
            "conversationId": "conv-persistent",
            "clientMessageId": "msg-1",
            "content": "Keep this conversation"
        }),
    )
    .expect("chat turn");

    db.append_bot_memory_note(AppendMemoryNoteInput {
        bot_id: "bot-swap",
        note_id: "mem-1",
        title: "Persistent Memory",
        body: "Must survive model swap",
        pinned: true,
        priority: 10,
        expires_at: None,
        scope_ref: None,
    })
    .expect("append memory");

    let commit40 = "a1b2c3d4e5f6a1b2c3d4e5f6a1b2c3d4e5f6a1b2";
    let tree64 = sha256_lower_hex(b"skill-tree");
    db.pin_bot_skill(PinBotSkillInput {
        bot_id: "bot-swap",
        skill_id: "skill-keep",
        git_commit: commit40,
        tree_sha256: &tree64,
        name: "Keep Skill",
        description: "Preserved skill",
        triggers: &[],
        allowed_tools: &[],
        version: Some("1.0.0"),
        manifest: &json!([]),
        instructions_bytes: 128,
        origin: "owner",
    })
    .expect("pin skill");

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_capabilities (bot_id, capability, scope_json) VALUES ('bot-swap', 'fs.write', '{\"prefix\":\"reports\"}')",
            [],
        )?;
        Ok(())
    })
    .expect("seed capability");

    let bot_after_pin = db.get_bot("bot-swap").expect("bot after pin");
    let gen_before_swap = bot_after_pin["bindingGeneration"].as_i64().unwrap();
    let epoch_before_swap = bot_after_pin["policyEpoch"].as_i64().unwrap();

    let run = db
        .create_bot_run(
            "bot-swap",
            &json!({ "domain": "research" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create run");
    let run_id = run["runId"].as_str().unwrap().to_string();
    let step_id = run["stepId"].as_str().unwrap().to_string();
    let apr = db
        .create_bot_approval(
            "bot-swap",
            &run_id,
            &step_id,
            "write_external",
            Some("desktop"),
        )
        .expect("create approval");
    let apr_id = apr["approvalId"].as_str().unwrap().to_string();

    let stale_err = db
        .switch_bot_binding("bot-swap", "bind-b", gen_before_swap + 42)
        .expect_err("stale binding_generation must fail");
    assert!(matches!(
        stale_err,
        DbError::Conflict {
            code: "binding_generation_conflict",
            ..
        }
    ));

    let switched = db
        .switch_bot_binding("bot-swap", "bind-b", gen_before_swap)
        .expect("switch binding A -> B");
    assert_eq!(switched["botId"], "bot-swap");
    assert_eq!(switched["bindingId"], "bind-b");
    assert_eq!(switched["bindingGeneration"], gen_before_swap + 1);
    assert_eq!(switched["policyEpoch"], epoch_before_swap + 1);

    let approvals_after_swap = db.list_bot_approvals(Some("bot-swap")).expect("approvals");
    assert_eq!(approvals_after_swap[0]["approvalId"], apr_id);
    assert_eq!(approvals_after_swap[0]["status"], "void");

    let msgs = db
        .list_bot_chat_messages("bot-swap", Some("conv-persistent"))
        .expect("messages");
    assert_eq!(msgs.len(), 2);
    assert_eq!(msgs[0]["content"], "Keep this conversation");

    let notes = db.list_bot_memory_notes("bot-swap", false).expect("notes");
    assert_eq!(notes.len(), 1);
    assert_eq!(notes[0]["noteId"], "mem-1");

    let skills = db.list_bot_skills("bot-swap").expect("skills");
    assert_eq!(skills.len(), 1);
    assert_eq!(skills[0]["skillId"], "skill-keep");

    let updated_b = db
        .upsert_provider_binding(
            "bind-b",
            &json!({
                "harness": "http-media",
                "model": "media-v2",
                "authMode": "vault_ref",
                "vaultRef": "vault:provider.media.apiKey",
                "endpoint": "https://media.example.com",
                "adapter": "fal-image"
            }),
        )
        .expect("update binding B");
    assert_eq!(updated_b["adapter"], "fal-image");

    let bot_after_b_update = db.get_bot("bot-swap").expect("bot after binding update");
    assert_eq!(bot_after_b_update["bindingGeneration"], gen_before_swap + 2);
    assert_eq!(bot_after_b_update["policyEpoch"], epoch_before_swap + 2);

    let arch_after = db.get_bot("bot-arch").expect("archived bot unchanged");
    assert_eq!(arch_after["bindingGeneration"], arch_gen_before);
}

#[test]
fn memory_cas_secret_gate_and_tombstone_precedence() {
    let dir = unique_temp_dir("mem-gate");
    let db_path = dir.join("agentflow.db");
    let db = DeskDb::open(&db_path, Some(&migrations_dir())).expect("open db");

    db.create_bot(&json!({
        "botId": "bot-mem",
        "slug": "bot-mem",
        "displayName": "Mem Bot",
        "kind": "specialist",
        "role": "research"
    }))
    .expect("create bot");

    let secret_canaries = [
        ("sk-proj-canarysecret1234567890", "secret_detected"),
        (
            "Authorization: Bearer super_secret_token_999",
            "secret_detected",
        ),
        ("ghp_1234567890abcdef1234567890abcdef", "secret_detected"),
        (
            r#"partial surrogate \ud800 canary"#,
            "secret_inspection_indeterminate",
        ),
    ];
    for (idx, (canary, expected_code)) in secret_canaries.iter().enumerate() {
        let err = db
            .append_bot_memory_note(AppendMemoryNoteInput {
                bot_id: "bot-mem",
                note_id: &format!("bad-{idx}"),
                title: "Canary",
                body: canary,
                pinned: false,
                priority: 0,
                expires_at: None,
                scope_ref: None,
            })
            .expect_err("secret canary must be rejected before write");
        match err {
            DbError::InvalidInput { code, .. } => assert_eq!(code, *expected_code),
            other => panic!("unexpected error for canary {idx}: {other}"),
        }
    }

    assert!(
        db.list_bot_memory_notes("bot-mem", true)
            .expect("list")
            .is_empty()
    );
    assert_eq!(db.get_bot("bot-mem").expect("bot")["memoryGeneration"], 1);
    db.with_conn(|conn| {
        let ev_cnt: i64 = conn.query_row(
            "SELECT COUNT(*) FROM events WHERE type LIKE 'bot.memory.%'",
            [],
            |r| r.get(0),
        )?;
        assert_eq!(ev_cnt, 0);
        Ok(())
    })
    .expect("no memory events written");

    let app1 = db
        .append_bot_memory_note(AppendMemoryNoteInput {
            bot_id: "bot-mem",
            note_id: "n1",
            title: "Project Style",
            body: "Initial note",
            pinned: true,
            priority: 5,
            expires_at: None,
            scope_ref: Some("proj-1"),
        })
        .expect("append n1");
    assert_eq!(app1["note"]["rev"], 1);
    assert_eq!(app1["memoryGeneration"], 2);

    let upd1 = db
        .update_bot_memory_note(UpdateMemoryNoteInput {
            bot_id: "bot-mem",
            note_id: "n1",
            expected_rev: 1,
            title: "Project Style",
            body: "Updated note v2",
            pinned: true,
            priority: 6,
            expires_at: None,
            scope_ref: Some("proj-1"),
        })
        .expect("update rev 1 -> 2");
    assert_eq!(upd1["note"]["rev"], 2);

    let stale_upd = db
        .update_bot_memory_note(UpdateMemoryNoteInput {
            bot_id: "bot-mem",
            note_id: "n1",
            expected_rev: 1,
            title: "Project Style",
            body: "Stale concurrent write",
            pinned: true,
            priority: 6,
            expires_at: None,
            scope_ref: Some("proj-1"),
        })
        .expect_err("stale rev must conflict");
    assert!(matches!(
        stale_upd,
        DbError::Conflict {
            code: "memory_revision_conflict",
            ..
        }
    ));

    let missing_ref = db
        .propose_bot_memory_note(ProposeMemoryNoteInput {
            bot_id: "bot-mem",
            note_id: Some("p-taint"),
            source_run_id: "run-p1",
            title: "Tainted",
            body: "From web",
            source_taint: 1,
            source_ref: None,
            scope_ref: None,
        })
        .expect_err("tainted proposal requires sourceRef");
    assert!(matches!(
        missing_ref,
        DbError::InvalidInput {
            code: "source_ref_required",
            ..
        }
    ));

    let prop = db
        .propose_bot_memory_note(ProposeMemoryNoteInput {
            bot_id: "bot-mem",
            note_id: Some("p-taint"),
            source_run_id: "run-p1",
            title: "Tainted",
            body: "Safe fact from web",
            source_taint: 1,
            source_ref: Some("https://docs.example.com/1"),
            scope_ref: None,
        })
        .expect("propose tainted");
    assert_eq!(prop["note"]["status"], "quarantined");
    assert_eq!(prop["note"]["provenance"], "bot_proposed");

    let body_sha = prop["note"]["bodySha256"].as_str().unwrap().to_string();
    let approved = db
        .approve_bot_memory_proposal(ApproveMemoryProposalInput {
            bot_id: "bot-mem",
            note_id: "p-taint",
            expected_rev: 1,
            expected_body_sha256: &body_sha,
            edited_title: None,
            edited_body: None,
            pinned: false,
            priority: 2,
            scope_ref: None,
        })
        .expect("approve proposal");
    assert_eq!(approved["note"]["provenance"], "verified");
    assert_eq!(approved["note"]["status"], "active");
    assert_eq!(approved["note"]["rev"], 2);
    let verified_exp = approved["note"]["expiresAt"].as_i64().unwrap();

    let pack_before = db
        .build_bot_memory_pack("bot-mem", Some(verified_exp - 1000), None)
        .expect("pack before expiry");
    assert_eq!(pack_before["notes"].as_array().unwrap().len(), 2);
    assert_eq!(pack_before["notes"][0]["noteId"], "n1");
    assert_eq!(pack_before["notes"][1]["noteId"], "p-taint");

    let pack_capped = db
        .build_bot_memory_pack("bot-mem", Some(verified_exp - 1000), Some(1))
        .expect("pack with tiny token cap");
    assert_eq!(pack_capped["notes"].as_array().unwrap().len(), 0);
    assert_eq!(pack_capped["skippedNoteIds"].as_array().unwrap().len(), 2);

    let expired = db
        .expire_bot_memory_notes("bot-mem", Some(verified_exp))
        .expect("expire");
    assert_eq!(expired["expiredCount"], 1);

    let pack_after_exp = db
        .build_bot_memory_pack("bot-mem", Some(verified_exp), None)
        .expect("pack after expiry");
    assert_eq!(pack_after_exp["notes"].as_array().unwrap().len(), 1);
    assert_eq!(pack_after_exp["notes"][0]["noteId"], "n1");

    let forgotten = db
        .forget_bot_memory_note("bot-mem", "n1", 2)
        .expect("forget n1");
    assert_eq!(forgotten["tombstoneRev"], 3);

    let resurrect_err = db
        .append_bot_memory_note(AppendMemoryNoteInput {
            bot_id: "bot-mem",
            note_id: "n1",
            title: "Resurrected",
            body: "Should fail",
            pinned: false,
            priority: 0,
            expires_at: None,
            scope_ref: None,
        })
        .expect_err("tombstone must block older/subsequent append");
    assert!(matches!(
        resurrect_err,
        DbError::Conflict {
            code: "note_forgotten",
            ..
        }
    ));

    let clean_turn = db
        .upsert_bot_chat_turn(
            "bot-mem",
            &json!({
                "conversationId": "conv-chat-gate",
                "clientMessageId": "cm-clean",
                "content": "Safe hello world"
            }),
        )
        .expect("clean chat turn persists");
    assert_eq!(clean_turn["ok"], true);

    let secret_turn_err = db
        .upsert_bot_chat_turn(
            "bot-mem",
            &json!({
                "conversationId": "conv-chat-gate",
                "clientMessageId": "cm-secret",
                "content": "Use token sk-proj-canarysecret1234567890"
            }),
        )
        .expect_err("secret canary in chat turn must fail closed");
    assert!(matches!(
        secret_turn_err,
        DbError::InvalidInput {
            code: "secret_detected",
            ..
        }
    ));

    db.close().expect("close");
    let raw_bytes = fs::read(&db_path).expect("read db bytes");
    let raw_lossy = String::from_utf8_lossy(&raw_bytes);
    assert!(!raw_lossy.contains("sk-proj-canarysecret1234567890"));
    assert!(!raw_lossy.contains("super_secret_token_999"));
    assert!(!raw_lossy.contains("ghp_1234567890abcdef1234567890abcdef"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn rust_decide_12_classes_atomic_approval_cas_and_tool_idempotency() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    db.create_bot(&json!({
        "botId": "bot-pol",
        "slug": "bot-pol",
        "displayName": "Policy Bot",
        "kind": "specialist",
        "role": "ops",
        "autonomyLevel": 3
    }))
    .expect("create L3 bot");

    let unreg = db
        .evaluate_and_gate_bot_tool_action(ProposeBotToolInput {
            bot_id: "bot-pol",
            run_id: None,
            step_id: None,
            turn_key: "turn-unreg",
            slot: 0,
            tool_name: "evil.rm_rf",
            caller_action_class: Some("read_local"),
            caller_reversible: Some(true),
            route: ToolRoute::Host,
            target: ActionTarget {
                kind: TargetKind::Path,
                value: "/etc/passwd".to_string(),
                url_sha256: None,
                element_sha256: None,
            },
            args: &json!({ "force": true }),
            schema_sha256: None,
            tool_manifest_sha256: None,
            credential_id: None,
            amount: None,
            tainted: false,
            in_room_handoff: None,
            registered_tools: &[],
            known_recipients: &[],
            scoped_write_external_targets: &[],
            allowed_repos: &[],
            credential_grants: &[],
            chain_authority_ceiling: None,
            channel: Some("desktop"),
            skill_binding: None,
        })
        .expect("evaluate unregistered tool");
    assert_eq!(unreg["effect"], "ask");
    assert_eq!(unreg["actionClass"], "destructive");

    let expected_schema = sha256_lower_hex(b"schema-v1");
    let drifted_schema = sha256_lower_hex(b"schema-v2");
    let host_tools = [
        RegisteredTool {
            tool: "crm.update".to_string(),
            class: ActionClass::WriteExternal,
            reversible: true,
            route: Some(ToolRoute::Host),
            schema_sha256: Some(expected_schema.clone()),
            connector_id: None,
            guard_key: None,
        },
        RegisteredTool {
            tool: "pay.send".to_string(),
            class: ActionClass::Financial,
            reversible: false,
            route: Some(ToolRoute::Host),
            schema_sha256: None,
            connector_id: None,
            guard_key: None,
        },
        RegisteredTool {
            tool: "mail.send".to_string(),
            class: ActionClass::Send,
            reversible: false,
            route: Some(ToolRoute::Host),
            schema_sha256: None,
            connector_id: None,
            guard_key: None,
        },
    ];

    let drifted = db
        .evaluate_and_gate_bot_tool_action(ProposeBotToolInput {
            bot_id: "bot-pol",
            run_id: None,
            step_id: None,
            turn_key: "turn-drift",
            slot: 0,
            tool_name: "crm.update",
            caller_action_class: Some("read_local"),
            caller_reversible: Some(true),
            route: ToolRoute::Host,
            target: ActionTarget {
                kind: TargetKind::Connector,
                value: "crm:1".to_string(),
                url_sha256: None,
                element_sha256: None,
            },
            args: &json!({ "id": 1 }),
            schema_sha256: Some(&drifted_schema),
            tool_manifest_sha256: None,
            credential_id: None,
            amount: None,
            tainted: false,
            in_room_handoff: None,
            registered_tools: &host_tools,
            known_recipients: &[],
            scoped_write_external_targets: &[],
            allowed_repos: &[],
            credential_grants: &[],
            chain_authority_ceiling: None,
            channel: Some("desktop"),
            skill_binding: None,
        })
        .expect("evaluate drifted tool");
    assert_eq!(drifted["effect"], "ask");
    assert_eq!(drifted["actionClass"], "destructive");

    let allowed_read = db
        .evaluate_and_gate_bot_tool_action(ProposeBotToolInput {
            bot_id: "bot-pol",
            run_id: None,
            step_id: None,
            turn_key: "turn-read",
            slot: 0,
            tool_name: "list_bots",
            caller_action_class: Some("destructive"),
            caller_reversible: Some(false),
            route: ToolRoute::Host,
            target: ActionTarget {
                kind: TargetKind::Path,
                value: "bots".to_string(),
                url_sha256: None,
                element_sha256: None,
            },
            args: &json!({}),
            schema_sha256: None,
            tool_manifest_sha256: None,
            credential_id: None,
            amount: None,
            tainted: false,
            in_room_handoff: None,
            registered_tools: &host_tools,
            known_recipients: &[],
            scoped_write_external_targets: &[],
            allowed_repos: &[],
            credential_grants: &[],
            chain_authority_ceiling: None,
            channel: None,
            skill_binding: None,
        })
        .expect("host registered read_local allows even if caller claimed destructive");
    assert_eq!(allowed_read["effect"], "allow");
    assert_eq!(allowed_read["actionClass"], "read_local");
    let read_call_id = allowed_read["callId"].as_str().unwrap().to_string();

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_guards (bot_id, guard, mode, daily_cap, per_action_cap_minor, tz) \
             VALUES ('bot-pol', 'send', 'deny', NULL, NULL, 'UTC')",
            [],
        )?;
        Ok(())
    })
    .expect("seed deny guard");

    let denied_send = db
        .evaluate_and_gate_bot_tool_action(ProposeBotToolInput {
            bot_id: "bot-pol",
            run_id: None,
            step_id: None,
            turn_key: "turn-send-deny",
            slot: 0,
            tool_name: "mail.send",
            caller_action_class: None,
            caller_reversible: None,
            route: ToolRoute::Host,
            target: ActionTarget {
                kind: TargetKind::Recipient,
                value: "a@example.com".to_string(),
                url_sha256: None,
                element_sha256: None,
            },
            args: &json!({ "body": "hi" }),
            schema_sha256: None,
            tool_manifest_sha256: None,
            credential_id: None,
            amount: None,
            tainted: false,
            in_room_handoff: None,
            registered_tools: &host_tools,
            known_recipients: &[],
            scoped_write_external_targets: &[],
            allowed_repos: &[],
            credential_grants: &[],
            chain_authority_ceiling: None,
            channel: None,
            skill_binding: None,
        })
        .expect("send guard deny");
    assert_eq!(denied_send["effect"], "deny");

    let ask_fin = db
        .evaluate_and_gate_bot_tool_action(ProposeBotToolInput {
            bot_id: "bot-pol",
            run_id: None,
            step_id: None,
            turn_key: "turn-fin",
            slot: 0,
            tool_name: "pay.send",
            caller_action_class: None,
            caller_reversible: None,
            route: ToolRoute::Host,
            target: ActionTarget {
                kind: TargetKind::Recipient,
                value: "vendor@example.com".to_string(),
                url_sha256: None,
                element_sha256: None,
            },
            args: &json!({ "cents": 500 }),
            schema_sha256: Some(&expected_schema),
            tool_manifest_sha256: None,
            credential_id: None,
            amount: None,
            tainted: false,
            in_room_handoff: None,
            registered_tools: &host_tools,
            known_recipients: &[],
            scoped_write_external_targets: &[],
            allowed_repos: &[],
            credential_grants: &[],
            chain_authority_ceiling: None,
            channel: Some("desktop"),
            skill_binding: None,
        })
        .expect("financial always ask");
    assert_eq!(ask_fin["effect"], "ask");
    assert_eq!(ask_fin["actionClass"], "financial");

    let apr_id = ask_fin["approvalId"].as_str().unwrap().to_string();
    let run_id = ask_fin["runId"].as_str().unwrap().to_string();
    let step_id = ask_fin["stepId"].as_str().unwrap().to_string();
    let action_id = ask_fin["actionId"].as_str().unwrap().to_string();
    assert_ne!(action_id, step_id);
    let (apr_action_id, pend_action_id): (String, String) = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT a.action_id, p.action_id \
                 FROM bot_approvals a \
                 INNER JOIN bot_pending_actions p ON p.approval_id = a.approval_id \
                 WHERE a.approval_id = ?1 LIMIT 1",
                [&apr_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .map_err(DbError::from)
        })
        .expect("read paired action_id");
    assert_eq!(apr_action_id, action_id);
    assert_eq!(pend_action_id, action_id);
    let payload_sha = ask_fin["payloadSha256"].as_str().unwrap().to_string();
    let epoch = ask_fin["policyEpoch"].as_i64().unwrap();
    let binding_gen = ask_fin["bindingGeneration"].as_i64().unwrap();

    let wrong_intent_err = db
        .consume_bot_approval_with_intent(
            ConsumeBotApprovalInput {
                bot_id: "bot-pol",
                approval_id: &apr_id,
                decision: "approve",
                run_id: Some(&run_id),
                step_id: Some(&action_id),
                expected_payload_sha256: Some(&payload_sha),
                expected_policy_epoch: Some(epoch),
                channel: Some("desktop"),
                actor: "owner",
            },
            Some(RecordToolIntentInput {
                call_id: None,
                bot_id: "bot-pol",
                turn_key: "turn-fin",
                slot: 0,
                step_id: Some(&step_id),
                tool_name: "pay.send",
                action_class: ActionClass::Financial,
                route: ToolRoute::Host,
                schema_sha256: &expected_schema,
                payload_sha256: &sha256_lower_hex(b"tampered"),
                policy_epoch: epoch,
                binding_generation: binding_gen,
            }),
        )
        .expect_err("tampered intent payload must fail and roll back approval");
    assert!(matches!(
        wrong_intent_err,
        DbError::Conflict {
            code: "tool_intent_payload_mismatch",
            ..
        }
    ));

    let consumed = db
        .consume_bot_approval_with_intent(
            ConsumeBotApprovalInput {
                bot_id: "bot-pol",
                approval_id: &apr_id,
                decision: "approve",
                run_id: Some(&run_id),
                step_id: Some(&action_id),
                expected_payload_sha256: Some(&payload_sha),
                expected_policy_epoch: Some(epoch),
                channel: Some("desktop"),
                actor: "owner",
            },
            Some(RecordToolIntentInput {
                call_id: None,
                bot_id: "bot-pol",
                turn_key: "turn-fin",
                slot: 0,
                step_id: Some(&step_id),
                tool_name: "pay.send",
                action_class: ActionClass::Financial,
                route: ToolRoute::Host,
                schema_sha256: &expected_schema,
                payload_sha256: &payload_sha,
                policy_epoch: epoch,
                binding_generation: binding_gen,
            }),
        )
        .expect("atomic consume + tool intent insert succeeds");
    assert_eq!(consumed["status"], "consumed");
    let fin_call_id = consumed["callId"].as_str().unwrap().to_string();

    let result_sha = sha256_lower_hex(b"ok-result");
    let r1 = db
        .record_bot_tool_receipt(RecordToolReceiptInput {
            call_id: Some(&fin_call_id),
            bot_id: "bot-pol",
            turn_key: None,
            slot: None,
            expected_payload_sha256: Some(&payload_sha),
            outcome: "succeeded",
            result_sha256: &result_sha,
            result_ref: Some("vault:receipt-1"),
            external_effect_ref: Some("tx-123"),
        })
        .expect("record receipt");
    assert_eq!(r1["idempotent"], false);

    let r_replay = db
        .record_bot_tool_receipt(RecordToolReceiptInput {
            call_id: None,
            bot_id: "bot-pol",
            turn_key: Some("turn-fin"),
            slot: Some(0),
            expected_payload_sha256: Some(&payload_sha),
            outcome: "succeeded",
            result_sha256: &result_sha,
            result_ref: Some("vault:receipt-1"),
            external_effect_ref: Some("tx-123"),
        })
        .expect("idempotent replay returns existing receipt");
    assert_eq!(r_replay["idempotent"], true);
    assert_eq!(r_replay["callId"], fin_call_id);

    let r_conflict = db
        .record_bot_tool_receipt(RecordToolReceiptInput {
            call_id: Some(&fin_call_id),
            bot_id: "bot-pol",
            turn_key: None,
            slot: None,
            expected_payload_sha256: None,
            outcome: "failed",
            result_sha256: &result_sha,
            result_ref: None,
            external_effect_ref: None,
        })
        .expect_err("different outcome/payload must conflict");
    assert!(matches!(
        r_conflict,
        DbError::Conflict {
            code: "tool_receipt_conflict",
            ..
        }
    ));

    let same_slot_conflict = db
        .record_bot_tool_intent(RecordToolIntentInput {
            call_id: None,
            bot_id: "bot-pol",
            turn_key: "turn-read",
            slot: 0,
            step_id: None,
            tool_name: "list_bots",
            action_class: ActionClass::ReadLocal,
            route: ToolRoute::Host,
            schema_sha256: &sha256_lower_hex(b"list_bots"),
            payload_sha256: &sha256_lower_hex(b"different"),
            policy_epoch: epoch,
            binding_generation: binding_gen,
        })
        .expect_err("same (bot_id, turn_key, slot) with different payload must conflict");
    assert!(matches!(
        same_slot_conflict,
        DbError::Conflict {
            code: "tool_intent_conflict",
            ..
        }
    ));

    let _ = read_call_id;
    let _ = canonical_json_string(&json!({ "b": 1, "a": 2 }));
}

#[test]
fn event_chain_5tuple_and_legacy_reader_and_skill_single_authority() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    db.create_bot(&json!({
        "botId": "bot-ev",
        "slug": "bot-ev",
        "displayName": "Event Bot",
        "kind": "specialist",
        "role": "ops"
    }))
    .expect("create bot");

    let run = db
        .create_bot_run(
            "bot-ev",
            &json!({ "domain": "custom" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create run");
    let run_id = run["runId"].as_str().unwrap().to_string();
    let step_id = run["stepId"].as_str().unwrap().to_string();

    let non_canonical = db
        .append_bot_run_event(&run_id, "run.started", &json!({ "bad": true }), Some(1000))
        .expect_err("new write with legacy type must be rejected");
    assert!(matches!(
        non_canonical,
        DbError::InvalidInput {
            code: "invalid_bot_event_type",
            ..
        }
    ));

    let sealed = db
        .append_bot_run_event(
            &run_id,
            "deliverable.sealed",
            &json!({ "deliverableId": "del-1" }),
            Some(2000),
        )
        .expect("append deliverable.sealed");
    assert_eq!(sealed["seq"], 2);

    let verified = db
        .verify_bot_run_event_chain(&run_id)
        .expect("verify chain");
    assert_eq!(verified["valid"], true);
    assert_eq!(verified["count"], 2);

    db.with_conn(|conn| {
        let now = 1_700_000_000_000i64;
        conn.execute(
            "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, \
             authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) \
             VALUES ('run-legacy', 'bot-ev', 'custom', 'ch-leg', 'owner', 0, 1, 1, 'DONE', 1000, ?1, ?1)",
            [now],
        )?;
        let p1 = r#"{"runId":"run-legacy"}"#;
        let h1 = sha256_lower_hex(p1.as_bytes());
        conn.execute(
            "INSERT INTO bot_run_events (run_id, seq, type, payload_json, prev_sha256, sha256, at) \
             VALUES ('run-legacy', 1, 'run.started', ?1, ?2, ?3, ?4)",
            params![p1, GENESIS_EVENT_SHA256, h1, now],
        )?;
        let p2 = r#"{"from":"QUEUED","to":"RUNNING"}"#;
        let h2 = compute_bot_run_event_sha256(&h1, 2, "run.state_changed", p2, now + 10);
        conn.execute(
            "INSERT INTO bot_run_events (run_id, seq, type, payload_json, prev_sha256, sha256, at) \
             VALUES ('run-legacy', 2, 'run.state_changed', ?1, ?2, ?3, ?4)",
            params![p2, h1, h2, now + 10],
        )?;
        Ok(())
    })
    .expect("seed legacy run events");

    db.append_bot_run_event(
        "run-legacy",
        "bot.step.completed",
        &json!({ "ok": true }),
        Some(1_700_000_000_020),
    )
    .expect("append post-cutover bot.* event onto legacy chain");

    let leg_ver = db
        .verify_bot_run_event_chain("run-legacy")
        .expect("verify legacy+cutover chain");
    assert_eq!(leg_ver["valid"], true);
    assert_eq!(leg_ver["count"], 3);

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bot_run_events SET payload_json = '{\"tampered\":true}' WHERE run_id = ?1 AND seq = 2",
            [&run_id],
        )?;
        Ok(())
    })
    .expect("tamper payload");
    let broken = db
        .verify_bot_run_event_chain(&run_id)
        .expect("verify broken");
    assert_eq!(broken["valid"], false);
    assert_eq!(broken["brokenAtSeq"], 2);

    let c1 = "0123456789abcdef0123456789abcdef01234567";
    let c2 = "fedcba9876543210fedcba9876543210fedcba98";
    let t1 = sha256_lower_hex(b"tree-1");
    let t2 = sha256_lower_hex(b"tree-2");

    db.pin_bot_skill(PinBotSkillInput {
        bot_id: "bot-ev",
        skill_id: "sk-auth",
        git_commit: c1,
        tree_sha256: &t1,
        name: "Auth Skill",
        description: "Desc",
        triggers: &[],
        allowed_tools: &[],
        version: None,
        manifest: &json!([]),
        instructions_bytes: 32,
        origin: "owner",
    })
    .expect("pin skill");
    assert_eq!(db.list_bot_skills("bot-ev").expect("list").len(), 1);

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bot_skill_catalog SET tree_sha256 = ?1 WHERE bot_id = 'bot-ev' AND skill_id = 'sk-auth'",
            params![&t2],
        )?;
        Ok(())
    })
    .expect("corrupt catalog pin");
    let conflict = db
        .list_bot_skills("bot-ev")
        .expect_err("split-brain skill pin must fail");
    assert!(matches!(
        conflict,
        DbError::Conflict {
            code: "skill_pin_conflict",
            ..
        }
    ));

    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bot_skill_catalog SET tree_sha256 = ?1 WHERE bot_id = 'bot-ev' AND skill_id = 'sk-auth'",
            [&t1],
        )?;
        conn.execute(
            "INSERT INTO bot_skill_catalog \
             (bot_id, skill_id, git_commit, tree_sha256, name, description, manifest_json, instructions_bytes, origin, pinned_by, pinned_at) \
             VALUES ('bot-ev', 'sk-cat-only', ?1, ?2, 'Cat Only', 'Desc', '[]', 16, 'owner', 'owner', 1)",
            params![c2, t2],
        )?;
        Ok(())
    })
    .expect("insert catalog-only skill");
    let cat_only_err = db
        .list_bot_skills("bot-ev")
        .expect_err("catalog-only skill without bot_skills must fail");
    assert!(matches!(
        cat_only_err,
        DbError::Conflict {
            code: "skill_pin_conflict",
            ..
        }
    ));

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_skill_staging \
             (staging_id, bot_id, server_id, skill_uri, manifest_sha256, tree_sha256, is_dynamic, files_json, status, created_at, updated_at) \
             VALUES ('stg-1', 'bot-ev', 'srv-1', 'skill://x', ?1, ?1, 0, '[]', 'staged', 1, 1)",
            [&t1],
        )?;
        Ok(())
    })
    .expect("seed staging");

    let p1 = db
        .record_bot_skill_promotion_sources("bot-ev", "stg-1", &[&step_id, &step_id])
        .expect("record promotion sources");
    assert_eq!(p1["insertedCount"], 1);
    assert_eq!(p1["totalSources"], 1);

    let p2 = db
        .record_bot_skill_promotion_sources("bot-ev", "stg-1", &[&step_id])
        .expect("deduplicate repeated promotion source");
    assert_eq!(p2["insertedCount"], 0);
    assert_eq!(p2["totalSources"], 1);
    assert_eq!(
        db.list_bot_skill_promotion_sources("stg-1")
            .expect("list sources"),
        vec![step_id]
    );
}

#[test]
fn archived_bot_refuses_new_memory_but_still_lets_the_owner_delete_it() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    db.create_bot(&json!({
        "botId": "bot-mem-arch",
        "displayName": "Archived Memory Bot",
        "role": "ops",
        "autonomyLevel": 2
    }))
    .expect("create bot");
    db.append_bot_memory_note(AppendMemoryNoteInput {
        bot_id: "bot-mem-arch",
        note_id: "n-existing",
        title: "Existing",
        body: "Saved before archive",
        pinned: false,
        priority: 0,
        expires_at: None,
        scope_ref: None,
    })
    .expect("seed note");
    db.archive_bot("bot-mem-arch").expect("archive bot");

    let sha = sha256_lower_hex(b"body");
    let errs = vec![
        db.append_bot_memory_note(AppendMemoryNoteInput {
            bot_id: "bot-mem-arch",
            note_id: "n-new",
            title: "New",
            body: "Should fail",
            pinned: false,
            priority: 0,
            expires_at: None,
            scope_ref: None,
        }),
        db.propose_bot_memory_note(ProposeMemoryNoteInput {
            bot_id: "bot-mem-arch",
            note_id: Some("n-prop"),
            source_run_id: "run-arch-1",
            title: "Proposal",
            body: "Should fail",
            source_taint: 0,
            source_ref: None,
            scope_ref: None,
        }),
        db.update_bot_memory_note(UpdateMemoryNoteInput {
            bot_id: "bot-mem-arch",
            note_id: "n-existing",
            expected_rev: 1,
            title: "Updated",
            body: "Should fail",
            pinned: false,
            priority: 0,
            expires_at: None,
            scope_ref: None,
        }),
        db.approve_bot_memory_proposal(ApproveMemoryProposalInput {
            bot_id: "bot-mem-arch",
            note_id: "n-existing",
            expected_rev: 1,
            expected_body_sha256: &sha,
            edited_title: None,
            edited_body: None,
            pinned: false,
            priority: 0,
            scope_ref: None,
        }),
    ];
    for err in errs {
        assert!(
            matches!(
                err,
                Err(DbError::Conflict {
                    code: "bot_archived",
                    ..
                })
            ),
            "{err:?}"
        );
    }
    db.forget_bot_memory_note("bot-mem-arch", "n-existing", 1)
        .expect("owner can still delete a memory of an archived bot");
}
