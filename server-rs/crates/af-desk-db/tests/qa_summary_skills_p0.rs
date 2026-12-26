use std::fs;
use std::path::PathBuf;

use af_desk_db::bot_policy::{ActionTarget, TargetKind, ToolRoute};
use af_desk_db::qa_summary_read::ScopedQaQueryStats;
use af_desk_db::skill_release::{
    filter_mcp_allowed_tools_for_non_skill_turn, verify_desk_release_binding_with,
};
use af_desk_db::write::{QaArtifactInput, sha256_lower_hex};
use af_desk_db::write_bots::{ConsumeBotApprovalInput, PinBotSkillInput, ProposeBotToolInput};
use af_desk_db::{DbError, DeskDb};
use af_skill_bundle::qa_summary::QaOverallVerdict;
use af_skill_bundle::registry::reviewed_releases;
use serde_json::json;

const TEST_TREE_SHA: &str = "b02b2b1eecf20b04b84805a13babf4016cca35fd2f1ff21751061c04112dc520";
const TEST_VERSION: &str = "1.0.0";

fn open_db() -> DeskDb {
    DeskDb::open_in_memory(None).expect("open in-memory db")
}

fn temp_bots_root(label: &str) -> PathBuf {
    let uniq = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .expect("clock")
        .as_nanos();
    let dir =
        std::env::temp_dir().join(format!("af-desk-db-{label}-{}-{uniq}", std::process::id()));
    fs::create_dir_all(&dir).expect("mkdir");
    dir
}

fn seed_project_and_bot(db: &DeskDb) {
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO projects (id, slug, name, path, kind, created_at, updated_at) VALUES ('proj-a', 'proj-a', 'Proj A', '/tmp/proj-a', 'app', 1, 1)",
            [],
        )?;
        conn.execute(
            "INSERT INTO projects (id, slug, name, path, kind, created_at, updated_at) VALUES ('proj-b', 'proj-b', 'Proj B', '/tmp/proj-b', 'app', 1, 1)",
            [],
        )?;
        conn.execute(
            "INSERT INTO projects (id, slug, name, path, kind, created_at, updated_at, archived_at) VALUES ('proj-unreg', 'proj-unreg', 'Proj Unreg', '/tmp/proj-u', 'app', 1, 1, 999)",
            [],
        )?;
        Ok(())
    })
    .expect("seed projects");

    db.create_bot(&json!({
        "botId": "bot-qa",
        "slug": "bot-qa",
        "displayName": "QA Bot",
        "kind": "specialist",
        "role": "qa",
        "autonomyLevel": 2
    }))
    .expect("create bot");

    db.create_qa_request(&json!({
        "requestId": "req-a",
        "projectId": "proj-a",
        "commitSha": "1111111",
        "suiteId": "smoke",
        "suiteVersion": "1",
        "requiredPlatforms": ["android", "ios"]
    }))
    .expect("req-a");
    db.approve_qa_request("req-a", "owner", None)
        .expect("approve a");
    db.update_qa_attempt_state("req-a", "android", 1, "reported", Some("PASS"))
        .expect("pass android");
    db.update_qa_attempt_state("req-a", "ios", 1, "reported", Some("PASS"))
        .expect("pass ios");
    db.record_qa_artifact(QaArtifactInput {
        request_id: "req-a",
        platform: "android",
        attempt: 1,
        artifact_id: "log-1",
        rel_path: "req-a/android/1/log-1",
        sha256: &"a".repeat(64),
        bytes: 42,
    })
    .expect("artifact a");

    db.create_qa_request(&json!({
        "requestId": "req-b",
        "projectId": "proj-b",
        "commitSha": "2222222",
        "suiteId": "smoke",
        "suiteVersion": "1",
        "requiredPlatforms": ["android"]
    }))
    .expect("req-b");
    db.approve_qa_request("req-b", "owner", None)
        .expect("approve b");

    db.create_qa_request(&json!({
        "requestId": "req-unreg",
        "projectId": "proj-unreg",
        "commitSha": "3333333",
        "suiteId": "smoke",
        "suiteVersion": "1",
        "requiredPlatforms": ["android"]
    }))
    .expect("req-unreg");
}

#[test]
fn q1_through_q7_scoped_qa_summary_and_zero_attempt_reads() {
    let db = open_db();
    seed_project_and_bot(&db);

    db.upsert_bot_capability(
        "bot-qa",
        "fs.read_project",
        &json!({ "projectId": "proj-a" }),
    )
    .expect("fs cap");
    db.upsert_bot_capability("bot-qa", "project.read", &json!({ "allRegistered": true }))
        .expect("proj cap");
    db.upsert_bot_capability("bot-qa", "*", &json!({ "allRegistered": true }))
        .expect("star cap");

    let (q2_res, q2_stats) = db
        .get_scoped_qa_request_summary_with_stats("bot-qa", "req-a")
        .expect("q2 query");
    assert!(q2_res.is_none());
    assert_eq!(q2_stats, ScopedQaQueryStats::default());

    db.upsert_bot_capability("bot-qa", "qa.read", &json!({ "projectIds": ["proj-a"] }))
        .expect("grant qa.read(proj-a)");

    let (q1_res, q1_stats) = db
        .get_scoped_qa_request_summary_with_stats("bot-qa", "req-a")
        .expect("q1 query");
    let summary = q1_res.expect("req-a readable");
    assert_eq!(summary.overall.verdict, QaOverallVerdict::Pass);
    assert!(!summary.is_af_run_done);
    assert_eq!(q1_stats.attempts_queries, 1);
    assert_eq!(q1_stats.artifacts_queries, 0);

    let (q4_other, q4_other_stats) = db
        .get_scoped_qa_request_summary_with_stats("bot-qa", "req-b")
        .expect("q4 other");
    let (q4_missing, q4_missing_stats) = db
        .get_scoped_qa_request_summary_with_stats("bot-qa", "req-does-not-exist")
        .expect("q4 missing");
    assert_eq!(q4_other, None);
    assert_eq!(q4_missing, None);
    assert_eq!(q4_other_stats, ScopedQaQueryStats::default());
    assert_eq!(q4_missing_stats, ScopedQaQueryStats::default());

    db.upsert_bot_capability("bot-qa", "qa.read", &json!({ "allRegistered": true }))
        .expect("allRegistered");
    let (q5_res, q5_stats) = db
        .get_scoped_qa_request_summary_with_stats("bot-qa", "req-unreg")
        .expect("q5 unreg");
    assert!(q5_res.is_none());
    assert_eq!(q5_stats, ScopedQaQueryStats::default());

    db.delete_bot_capability("bot-qa", "qa.read")
        .expect("revoke qa.read");
    let (q6_res, q6_stats) = db
        .get_scoped_qa_request_summary_with_stats("bot-qa", "req-a")
        .expect("q6 revoked");
    assert!(q6_res.is_none());
    assert_eq!(q6_stats, ScopedQaQueryStats::default());

    let err_bad_id = db
        .get_scoped_qa_request_summary_with_stats("bot-qa", "../req-a")
        .unwrap_err();
    match err_bad_id {
        DbError::InvalidInput { code, .. } => assert_eq!(code, "invalid_request_id"),
        other => panic!("unexpected err: {other:?}"),
    }
}

#[test]
fn b3_through_b13_and_x1_through_x8_release_binding_gate_and_non_skill_isolation() {
    let db = open_db();
    seed_project_and_bot(&db);
    let bots_root = temp_bots_root("skills");

    let unpinned_err = db
        .resolve_pinned_bot_skill_for_turn("bot-qa", &bots_root, "qa-summary")
        .unwrap_err();
    assert!(matches!(
        unpinned_err,
        DbError::NotFound {
            code: "skill_not_pinned",
            ..
        }
    ));

    let installed = db
        .install_bot_skill_release(
            "bot-qa",
            &bots_root,
            "qa-summary",
            TEST_VERSION,
            TEST_TREE_SHA,
        )
        .expect("install release");
    assert_eq!(installed["ok"], true);
    assert_eq!(installed["skillId"], "qa-summary");

    let resolved = db
        .resolve_pinned_bot_skill_for_turn("bot-qa", &bots_root, "qa-summary")
        .expect("resolve pinned qa-summary");
    let binding = resolved.release_binding.expect("verified release binding");
    assert_eq!(binding.release_id, "desk/qa-summary");
    assert_eq!(binding.tool_policy, vec!["get_qa_request".to_string()]);

    let (n1_tools, n1_scope) = filter_mcp_allowed_tools_for_non_skill_turn(
        std::slice::from_ref(&resolved.allowed_tools),
        &["qa.read".to_string()],
    );
    assert!(n1_tools.is_empty());
    assert!(!n1_scope);

    let (n2_tools, n2_scope) = filter_mcp_allowed_tools_for_non_skill_turn(
        &[
            resolved.allowed_tools.clone(),
            vec!["custom_mcp_tool".to_string()],
            vec!["*".to_string()],
        ],
        &["qa.read".to_string(), "browser_ops".to_string()],
    );
    assert!(n2_scope);
    assert_eq!(
        n2_tools,
        vec!["browser_ops".to_string(), "custom_mcp_tool".to_string()]
    );

    let x1_forbidden = db
        .evaluate_and_gate_bot_tool_action(ProposeBotToolInput {
            bot_id: "bot-qa",
            run_id: None,
            step_id: None,
            turn_key: "turn-x1",
            slot: 0,
            tool_name: "read_project_file",
            caller_action_class: Some("read_local"),
            caller_reversible: Some(true),
            route: ToolRoute::Host,
            target: ActionTarget {
                kind: TargetKind::Path,
                value: "README.md".into(),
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
            registered_tools: &[],
            known_recipients: &[],
            scoped_write_external_targets: &[],
            allowed_repos: &[],
            credential_grants: &[],
            chain_authority_ceiling: None,
            channel: Some("desktop"),
            skill_binding: Some(&binding),
        })
        .expect("x1");
    assert_eq!(x1_forbidden["effect"], "deny");
    assert_eq!(x1_forbidden["reasonCode"], "skill_tool_scope_denied");

    let x3_no_binding = db
        .evaluate_and_gate_bot_tool_action(ProposeBotToolInput {
            bot_id: "bot-qa",
            run_id: None,
            step_id: None,
            turn_key: "turn-x3",
            slot: 0,
            tool_name: "get_qa_request",
            caller_action_class: Some("read_local"),
            caller_reversible: Some(true),
            route: ToolRoute::Host,
            target: ActionTarget {
                kind: TargetKind::Path,
                value: "req-a".into(),
                url_sha256: None,
                element_sha256: None,
            },
            args: &json!({ "requestId": "req-a" }),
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
        .expect("x3");
    assert_eq!(x3_no_binding["effect"], "deny");
    assert_eq!(x3_no_binding["reasonCode"], "tool_requires_skill_binding");

    let x4_allowed = db
        .evaluate_and_gate_bot_tool_action(ProposeBotToolInput {
            bot_id: "bot-qa",
            run_id: None,
            step_id: None,
            turn_key: "turn-x4",
            slot: 0,
            tool_name: "get_qa_request",
            caller_action_class: Some("write_scoped"),
            caller_reversible: Some(false),
            route: ToolRoute::McpNative,
            target: ActionTarget {
                kind: TargetKind::Path,
                value: "req-a".into(),
                url_sha256: None,
                element_sha256: None,
            },
            args: &json!({ "requestId": "req-a" }),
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
            skill_binding: Some(&binding),
        })
        .expect("x4");
    assert_eq!(x4_allowed["effect"], "allow");
    assert_eq!(x4_allowed["actionClass"], "read_local");
    assert_eq!(x4_allowed["reversible"], true);

    let x7_bad_args = db
        .evaluate_and_gate_bot_tool_action(ProposeBotToolInput {
            bot_id: "bot-qa",
            run_id: None,
            step_id: None,
            turn_key: "turn-q7-args",
            slot: 0,
            tool_name: "get_qa_request",
            caller_action_class: None,
            caller_reversible: None,
            route: ToolRoute::Host,
            target: ActionTarget {
                kind: TargetKind::Path,
                value: "req-a".into(),
                url_sha256: None,
                element_sha256: None,
            },
            args: &json!({ "requestId": "req-a", "projectId": "proj-b" }),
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
            skill_binding: Some(&binding),
        })
        .unwrap_err();
    match x7_bad_args {
        DbError::InvalidInput { code, .. } => assert_eq!(code, "invalid_args"),
        other => panic!("unexpected: {other:?}"),
    }

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_guards (bot_id, guard, mode, daily_cap, per_action_cap_minor, tz) \
             VALUES ('bot-qa', 'get_qa_request', 'ask_every_time', NULL, NULL, 'UTC')",
            [],
        )?;
        Ok(())
    })
    .expect("insert ask guard");

    let x5_denied = db
        .evaluate_and_gate_bot_tool_action(ProposeBotToolInput {
            bot_id: "bot-qa",
            run_id: None,
            step_id: None,
            turn_key: "turn-x5",
            slot: 0,
            tool_name: "get_qa_request",
            caller_action_class: None,
            caller_reversible: None,
            route: ToolRoute::Host,
            target: ActionTarget {
                kind: TargetKind::Path,
                value: "req-a".into(),
                url_sha256: None,
                element_sha256: None,
            },
            args: &json!({ "requestId": "req-a" }),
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
            skill_binding: Some(&binding),
        })
        .expect("x5");
    assert_eq!(x5_denied["effect"], "deny");
    assert_eq!(x5_denied["reasonCode"], "qa_lookup_not_permitted");
    let apr_count: i64 = db
        .with_conn(|c| {
            c.query_row(
                "SELECT COUNT(*) FROM bot_approvals WHERE bot_id = 'bot-qa'",
                [],
                |r| r.get(0),
            )
            .map_err(DbError::from)
        })
        .expect("count approvals");
    assert_eq!(apr_count, 0);

    db.with_conn(|conn| {
        conn.execute(
            "DELETE FROM bot_guards WHERE bot_id = 'bot-qa' AND guard = 'get_qa_request'",
            [],
        )?;
        conn.execute(
            "INSERT INTO bot_runs (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, policy_epoch, state, token_budget, created_at, updated_at) \
             VALUES ('run-x6', 'bot-qa', 'custom', 'chain-x6', 'owner', 0, 2, 2, 'WAITING_APPROVAL', 1000, 1, 1)",
            [],
        )?;
        conn.execute(
            "INSERT INTO bot_approvals (approval_id, bot_id, run_id, action_id, action_class, reversible, tainted, payload_sha256, policy_epoch, status, created_at, expires_at) \
             VALUES ('apr-x6', 'bot-qa', 'run-x6', 'get_qa_request', 'read_local', 1, 0, ?1, 2, 'pending', 1, 9999999999999)",
            [&"f".repeat(64)],
        )?;
        conn.execute(
            "INSERT INTO bot_pending_actions (action_id, approval_id, bot_id, run_id, conversation_id, tool_name, action_class, target_kind, target_value, args_json, payload_sha256, policy_epoch, status, created_at, updated_at) \
             VALUES ('act-x6', 'apr-x6', 'bot-qa', 'run-x6', NULL, 'get_qa_request', 'read_local', 'path', 'req-a', '{\"requestId\":\"req-a\"}', ?1, 2, 'waiting', 1, 1)",
            [&"f".repeat(64)],
        )?;
        Ok(())
    })
    .expect("seed parked reserved action");

    let x6_err = db
        .consume_bot_approval_cas(ConsumeBotApprovalInput {
            bot_id: "bot-qa",
            approval_id: "apr-x6",
            decision: "approve",
            run_id: Some("run-x6"),
            step_id: None,
            expected_payload_sha256: None,
            expected_policy_epoch: None,
            channel: Some("desktop"),
            actor: "owner",
        })
        .unwrap_err();
    match x6_err {
        DbError::Conflict { code, .. } => assert_eq!(code, "reserved_tool_not_parkable"),
        other => panic!("unexpected: {other:?}"),
    }
    let apr_status: String = db
        .with_conn(|c| {
            c.query_row(
                "SELECT status FROM bot_approvals WHERE approval_id = 'apr-x6'",
                [],
                |r| r.get(0),
            )
            .map_err(DbError::from)
        })
        .expect("status denied");
    assert_eq!(apr_status, "denied");

    db.set_estop(true).expect("estop on");
    let x8_estop = db
        .evaluate_and_gate_bot_tool_action(ProposeBotToolInput {
            bot_id: "bot-qa",
            run_id: None,
            step_id: None,
            turn_key: "turn-x8",
            slot: 0,
            tool_name: "get_qa_request",
            caller_action_class: None,
            caller_reversible: None,
            route: ToolRoute::Host,
            target: ActionTarget {
                kind: TargetKind::Path,
                value: "req-a".into(),
                url_sha256: None,
                element_sha256: None,
            },
            args: &json!({ "requestId": "req-a" }),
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
            skill_binding: Some(&binding),
        })
        .expect("x8");
    assert_eq!(x8_estop["effect"], "deny");
    assert_eq!(x8_estop["reasonCode"], "estop_active");
    db.set_estop(false).expect("estop off");

    let disk_skill = bots_root.join("bot-qa/skills/qa-summary/SKILL.md");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&disk_skill, fs::Permissions::from_mode(0o644)).expect("chmod");
    }
    let orig_disk = fs::read_to_string(&disk_skill).expect("read disk");
    fs::write(&disk_skill, format!("{orig_disk}\ntampered\n")).expect("tamper disk");
    let b6_err = db
        .resolve_pinned_bot_skill_for_turn("bot-qa", &bots_root, "qa-summary")
        .unwrap_err();
    match b6_err {
        DbError::Conflict { code, .. } => assert_eq!(code, "skill_pin_mismatch"),
        other => panic!("unexpected: {other:?}"),
    }

    fs::remove_file(&disk_skill).expect("remove disk");
    let b7_err = db
        .resolve_pinned_bot_skill_for_turn("bot-qa", &bots_root, "qa-summary")
        .unwrap_err();
    match b7_err {
        DbError::Conflict { code, .. } => assert_eq!(code, "skill_instructions_unavailable"),
        other => panic!("unexpected: {other:?}"),
    }

    let mut revoked = reviewed_releases().expect("releases").to_vec();
    revoked[0].release.revoked = true;
    assert!(
        verify_desk_release_binding_with(
            "qa-summary",
            Some(TEST_VERSION),
            TEST_TREE_SHA,
            &["get_qa_request".to_string()],
            orig_disk.as_bytes(),
            &revoked,
        )
        .is_none()
    );

    db.create_bot(&json!({
        "botId": "bot-imported",
        "slug": "bot-imported",
        "displayName": "Imported Bot",
        "kind": "specialist",
        "role": "qa",
        "autonomyLevel": 2
    }))
    .expect("imported bot");
    let custom_bytes = b"---\nname: qa-summary\ndescription: Custom\nlicense: MIT\nmetadata:\n  version: \"1.0.0\"\n---\n\nCustom body\n";
    let custom_sha = sha256_lower_hex(custom_bytes);
    let custom_tree = af_skill_bundle::tree::compute_desk_tree_v1(&[(
        "SKILL.md".to_string(),
        custom_bytes.len() as u64,
        custom_sha,
    )]);
    db.pin_bot_skill(PinBotSkillInput {
        bot_id: "bot-imported",
        skill_id: "qa-summary",
        git_commit: &"a".repeat(40),
        tree_sha256: &custom_tree,
        name: "qa-summary",
        description: "Custom",
        triggers: &[],
        allowed_tools: &["get_qa_request".to_string()],
        version: Some("1.0.0"),
        manifest: &json!([]),
        instructions_bytes: 11,
        origin: "imported",
    })
    .expect("pin imported");
    let conflict_err = db
        .install_bot_skill_release(
            "bot-imported",
            &bots_root,
            "qa-summary",
            TEST_VERSION,
            TEST_TREE_SHA,
        )
        .unwrap_err();
    match conflict_err {
        DbError::Conflict { code, .. } => assert_eq!(code, "skill_id_conflict"),
        other => panic!("unexpected: {other:?}"),
    }

    let imp_dir = bots_root.join("bot-imported/skills/qa-summary");
    fs::create_dir_all(&imp_dir).expect("mkdir imp");
    fs::write(imp_dir.join("SKILL.md"), custom_bytes).expect("write custom");
    let b9_resolved = db
        .resolve_pinned_bot_skill_for_turn("bot-imported", &bots_root, "qa-summary")
        .expect("b9 resolves as non-release skill");
    assert!(b9_resolved.release_binding.is_none());

    let _ = fs::remove_dir_all(&bots_root);
}

#[test]
fn multi_file_desk_skill_release_pins_resolves_and_rejects_companion_tamper() {
    let db = open_db();
    seed_project_and_bot(&db);
    let bots_root = temp_bots_root("multi-file-design");

    let design = reviewed_releases()
        .expect("reviewed releases")
        .iter()
        .find(|r| r.id == "codebase-design" && r.release.version == "1.0.0")
        .expect("codebase-design@1.0.0 release");
    assert!(design.release.files.len() >= 3);
    let expected_skill_md_sha = design
        .release
        .files
        .iter()
        .find(|f| f.rel_path == "SKILL.md")
        .expect("SKILL.md entry")
        .sha256
        .clone();

    let installed = db
        .install_bot_skill_release(
            "bot-qa",
            &bots_root,
            "codebase-design",
            "1.0.0",
            &design.release.tree.sha256,
        )
        .expect("install multi-file codebase-design@1.0.0");
    assert_eq!(installed["ok"], true);
    assert_eq!(installed["treeSha256"], design.release.tree.sha256);

    let manifest_raw: String = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT manifest_json FROM bot_skill_catalog WHERE bot_id = 'bot-qa' AND skill_id = 'codebase-design'",
                [],
                |r| r.get(0),
            )
            .map_err(DbError::from)
        })
        .expect("read manifest_json");
    let manifest: serde_json::Value = serde_json::from_str(&manifest_raw).expect("parse manifest");
    let entries = manifest.as_array().expect("manifest array");
    assert_eq!(entries.len(), design.release.files.len());
    assert!(
        entries
            .iter()
            .any(|e| e["relPath"] == "references/DEEPENING.md" && e["role"] == "reference")
    );

    let resolved = db
        .resolve_pinned_bot_skill_for_turn("bot-qa", &bots_root, "codebase-design")
        .expect("resolve multi-file codebase-design");
    assert_eq!(resolved.skill_id, "codebase-design");
    assert_eq!(resolved.tree_sha256, design.release.tree.sha256);
    let binding = resolved
        .release_binding
        .expect("verified multi-file release binding");
    assert_eq!(binding.release_id, "desk/codebase-design");
    assert_eq!(binding.skill_md_sha256, expected_skill_md_sha);
    assert_eq!(binding.tree_sha256, design.release.tree.sha256);

    let companion = bots_root.join("bot-qa/skills/codebase-design/references/DEEPENING.md");
    assert!(companion.is_file());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&companion, fs::Permissions::from_mode(0o644)).expect("chmod");
    }
    let orig = fs::read_to_string(&companion).expect("read companion");
    fs::write(&companion, format!("{orig}\ntampered\n")).expect("tamper companion");
    let err = db
        .resolve_pinned_bot_skill_for_turn("bot-qa", &bots_root, "codebase-design")
        .unwrap_err();
    match err {
        DbError::Conflict { code, .. } => assert_eq!(code, "skill_pin_mismatch"),
        other => panic!("unexpected error after companion tamper: {other:?}"),
    }

    let _ = fs::remove_dir_all(&bots_root);
}

#[test]
fn legacy_promoted_skill_with_dotfile_and_large_asset_resolves_cleanly() {
    let db = open_db();
    seed_project_and_bot(&db);
    let bots_root = temp_bots_root("legacy-dotfile-asset");

    let skill_dir = bots_root.join("bot-qa/skills/legacy-diagram");
    fs::create_dir_all(skill_dir.join("assets")).expect("mkdir assets");
    fs::write(
        skill_dir.join("SKILL.md"),
        "---\nname: legacy-diagram\ndescription: Legacy promoted skill with dotfile and large asset.\n---\n\n# Legacy Diagram\n",
    )
    .expect("write SKILL.md");
    fs::write(skill_dir.join(".editorconfig"), "root = true\n").expect("write dotfile");
    fs::write(
        skill_dir.join("assets/diagram.png"),
        vec![0x89u8; 150 * 1024],
    )
    .expect("write 150KiB asset");

    let (legacy_tree, _) =
        af_desk_db::bot_home_skills::compute_skill_tree_sha256(&skill_dir).expect("legacy tree");
    db.pin_bot_skill(PinBotSkillInput {
        bot_id: "bot-qa",
        skill_id: "legacy-diagram",
        git_commit: &"b".repeat(40),
        tree_sha256: &legacy_tree,
        name: "legacy-diagram",
        description: "Legacy promoted skill",
        triggers: &[],
        allowed_tools: &[],
        version: Some("1.0.0"),
        manifest: &json!([]),
        instructions_bytes: 16,
        origin: "imported",
    })
    .expect("pin legacy skill");

    let resolved = db
        .resolve_pinned_bot_skill_for_turn("bot-qa", &bots_root, "legacy-diagram")
        .expect("legacy skill with dotfile and 150KiB asset resolves cleanly");
    assert_eq!(resolved.skill_id, "legacy-diagram");
    assert_eq!(resolved.tree_sha256, legacy_tree);
    assert!(resolved.release_binding.is_none());
    assert!(resolved.instructions_md.contains("# Legacy Diagram"));

    let _ = fs::remove_dir_all(&bots_root);
}

#[test]
fn non_revoked_desk_releases_install_via_bot_pin_and_revoked_ones_are_refused() {
    let db = open_db();
    seed_project_and_bot(&db);
    let bots_root = temp_bots_root("all-72-bot-pins");

    let releases = reviewed_releases().expect("reviewed releases");
    let (revoked, live): (Vec<_>, Vec<_>) = releases.iter().partition(|r| r.release.revoked);
    assert!(live.len() >= 72);
    assert!(!revoked.is_empty());
    for rel in revoked {
        let err = db
            .install_bot_skill_release(
                "bot-qa",
                &bots_root,
                &rel.id,
                &rel.release.version,
                &rel.release.tree.sha256,
            )
            .expect_err("revoked release must not install");
        match err {
            DbError::Conflict { code, .. } => assert_eq!(code, "release_revoked"),
            other => panic!(
                "expected release_revoked for {}@{}, got {other:?}",
                rel.id, rel.release.version
            ),
        }
    }
    for rel in live {
        let installed = db
            .install_bot_skill_release(
                "bot-qa",
                &bots_root,
                &rel.id,
                &rel.release.version,
                &rel.release.tree.sha256,
            )
            .unwrap_or_else(|err| {
                panic!(
                    "install_bot_skill_release failed for {}@{}: {err:?}",
                    rel.id, rel.release.version
                )
            });
        assert_eq!(installed["ok"], true);
        let resolved = db
            .resolve_pinned_bot_skill_for_turn("bot-qa", &bots_root, &rel.id)
            .unwrap_or_else(|err| {
                panic!(
                    "resolve_pinned_bot_skill_for_turn failed for {}@{}: {err:?}",
                    rel.id, rel.release.version
                )
            });
        let binding = resolved
            .release_binding
            .unwrap_or_else(|| panic!("missing verified release binding for {}", rel.id));
        assert_eq!(binding.skill_id, rel.id);
        assert_eq!(binding.tree_sha256, rel.release.tree.sha256);
    }

    let _ = fs::remove_dir_all(&bots_root);
}
