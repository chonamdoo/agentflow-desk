#![forbid(unsafe_code)]

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::bot_home_skills::{
    compute_script_execution_binding_sha256, compute_skill_promote_binding_sha256,
    compute_skill_tree_sha256,
};
use af_desk_db::bot_policy::{ActionClass, ToolRoute};
use af_desk_db::write::sha256_lower_hex;
use af_desk_db::write_bots::{
    AppendMemoryNoteInput, CreateBotApprovalBoundInput, ProposeMemoryNoteInput,
    RecordToolIntentInput, RecordToolReceiptInput,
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
        "af-desk-skills-{label}-{}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn seed_run_step(db: &DeskDb, bot_id: &str, run_id: &str, step_id: &str, seq: i64) {
    db.with_conn(|conn| {
        let now = 1_700_000_000_000i64;
        let _ = conn.execute(
            "INSERT OR IGNORE INTO bot_runs \
             (run_id, bot_id, domain, chain_id, root_principal, taint, authority_ceiling, \
              policy_epoch, state, token_budget, created_at, updated_at) \
             VALUES (?1, ?2, 'custom', ?3, 'owner', 0, 2, 1, 'RUNNING', 100000, ?4, ?4)",
            params![run_id, bot_id, format!("ch-{run_id}"), now],
        )?;
        conn.execute(
            "INSERT INTO bot_run_steps \
             (step_id, run_id, seq, kind, action_class, side_effect, state, started_at) \
             VALUES (?1, ?2, ?3, 'tool', 'write_scoped', 1, 'succeeded', ?4)",
            params![step_id, run_id, seq, now],
        )?;
        Ok(())
    })
    .expect("seed run and step");
}

struct ToolCallSpec<'a> {
    bot_id: &'a str,
    turn_key: &'a str,
    slot: i64,
    step_id: &'a str,
    tool_name: &'a str,
    route: ToolRoute,
    schema_sha: &'a str,
    payload_sha: &'a str,
}

fn record_tool_success(db: &DeskDb, spec: ToolCallSpec<'_>) {
    let intent = db
        .record_bot_tool_intent(RecordToolIntentInput {
            call_id: None,
            bot_id: spec.bot_id,
            turn_key: spec.turn_key,
            slot: spec.slot,
            step_id: Some(spec.step_id),
            tool_name: spec.tool_name,
            action_class: ActionClass::WriteScoped,
            route: spec.route,
            schema_sha256: spec.schema_sha,
            payload_sha256: spec.payload_sha,
            policy_epoch: 1,
            binding_generation: 1,
        })
        .expect("record intent");
    let call_id = intent["callId"].as_str().expect("callId");
    db.record_bot_tool_receipt(RecordToolReceiptInput {
        call_id: Some(call_id),
        bot_id: spec.bot_id,
        turn_key: None,
        slot: None,
        expected_payload_sha256: None,
        outcome: "succeeded",
        result_sha256: &sha256_lower_hex(b"ok"),
        result_ref: None,
        external_effect_ref: None,
    })
    .expect("record receipt");
}

fn file_sha256(path: &Path) -> String {
    let bytes = fs::read(path).expect("read file for sha256");
    sha256_lower_hex(&bytes)
}

#[test]
fn detects_3_run_ordered_procedure_dedupes_retries_and_rejects_secret_metadata() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    db.create_bot(&json!({
        "botId": "bot-promo",
        "slug": "bot-promo",
        "displayName": "Promo Bot",
        "kind": "specialist",
        "role": "ops",
        "autonomyLevel": 2
    }))
    .expect("create bot");

    let schema_a = sha256_lower_hex(b"schema-fetch");
    let schema_b = sha256_lower_hex(b"schema-write");

    for idx in 1..=3 {
        let run_id = format!("run-{idx}");
        let s1 = format!("step-{idx}-a");
        let s2 = format!("step-{idx}-b");
        seed_run_step(&db, "bot-promo", &run_id, &s1, 1);
        seed_run_step(&db, "bot-promo", &run_id, &s2, 2);

        let p1 = sha256_lower_hex(format!("arg-a-{idx}").as_bytes());
        let p2 = sha256_lower_hex(format!("arg-b-{idx}").as_bytes());
        record_tool_success(
            &db,
            ToolCallSpec {
                bot_id: "bot-promo",
                turn_key: &format!("turn-{idx}"),
                slot: 0,
                step_id: &s1,
                tool_name: "fetch_doc",
                route: ToolRoute::McpNative,
                schema_sha: &schema_a,
                payload_sha: &p1,
            },
        );
        record_tool_success(
            &db,
            ToolCallSpec {
                bot_id: "bot-promo",
                turn_key: &format!("turn-{idx}"),
                slot: 1,
                step_id: &s2,
                tool_name: "write_note",
                route: ToolRoute::Host,
                schema_sha: &schema_b,
                payload_sha: &p2,
            },
        );

        if idx == 1 {
            let s_fail = "step-1-fail";
            seed_run_step(&db, "bot-promo", &run_id, s_fail, 3);
            let failed_intent = db
                .record_bot_tool_intent(RecordToolIntentInput {
                    call_id: None,
                    bot_id: "bot-promo",
                    turn_key: "turn-1-fail",
                    slot: 0,
                    step_id: Some(s_fail),
                    tool_name: "fetch_doc",
                    action_class: ActionClass::WriteScoped,
                    route: ToolRoute::McpNative,
                    schema_sha256: &schema_a,
                    payload_sha256: &p1,
                    policy_epoch: 1,
                    binding_generation: 1,
                })
                .expect("failed attempt intent");
            db.record_bot_tool_receipt(RecordToolReceiptInput {
                call_id: failed_intent["callId"].as_str(),
                bot_id: "bot-promo",
                turn_key: None,
                slot: None,
                expected_payload_sha256: None,
                outcome: "failed",
                result_sha256: &sha256_lower_hex(b"err"),
                result_ref: None,
                external_effect_ref: None,
            })
            .expect("failed attempt receipt");

            let s_retry = "step-1-retry";
            seed_run_step(&db, "bot-promo", &run_id, s_retry, 4);
            record_tool_success(
                &db,
                ToolCallSpec {
                    bot_id: "bot-promo",
                    turn_key: "turn-1-retry",
                    slot: 0,
                    step_id: s_retry,
                    tool_name: "fetch_doc",
                    route: ToolRoute::McpNative,
                    schema_sha: &schema_a,
                    payload_sha: &p1,
                },
            );
        }
    }

    seed_run_step(&db, "bot-promo", "run-rev", "step-rev-1", 1);
    seed_run_step(&db, "bot-promo", "run-rev", "step-rev-2", 2);
    record_tool_success(
        &db,
        ToolCallSpec {
            bot_id: "bot-promo",
            turn_key: "turn-rev",
            slot: 0,
            step_id: "step-rev-1",
            tool_name: "write_note",
            route: ToolRoute::Host,
            schema_sha: &schema_b,
            payload_sha: &sha256_lower_hex(b"rev-b"),
        },
    );
    record_tool_success(
        &db,
        ToolCallSpec {
            bot_id: "bot-promo",
            turn_key: "turn-rev",
            slot: 1,
            step_id: "step-rev-2",
            tool_name: "fetch_doc",
            route: ToolRoute::McpNative,
            schema_sha: &schema_a,
            payload_sha: &sha256_lower_hex(b"rev-a"),
        },
    );

    let candidates = db
        .detect_skill_promotion_candidates("bot-promo", 0)
        .expect("detect 3-run candidates");
    assert_eq!(candidates.len(), 1);
    let cand = &candidates[0];
    assert_eq!(cand["status"], "staged");
    assert_eq!(cand["distinctRunCount"], 3);
    assert_eq!(cand["procedure"][0]["toolName"], "fetch_doc");
    assert_eq!(cand["procedure"][1]["toolName"], "write_note");
    assert_eq!(cand["sourceStepIds"].as_array().expect("steps").len(), 6);

    assert!(
        db.list_bot_skills("bot-promo")
            .expect("list skills")
            .is_empty()
    );
    let staged_again = db
        .detect_skill_promotion_candidates("bot-promo", 3)
        .expect("idempotent re-detection");
    assert_eq!(staged_again.len(), 1);
    assert_eq!(staged_again[0]["stagingId"], cand["stagingId"]);
    assert!(staged_again[0].get("approvalId").is_some());
    assert!(staged_again[0]["createdAt"].as_i64().is_some());
    assert!(staged_again[0]["updatedAt"].as_i64().is_some());
    assert_eq!(
        db.list_bot_skill_promotion_sources(cand["stagingId"].as_str().expect("stagingId"))
            .expect("sources")
            .len(),
        6
    );

    db.create_bot(&json!({
        "botId": "bot-secret",
        "slug": "bot-secret",
        "displayName": "Secret Bot",
        "kind": "specialist",
        "role": "ops"
    }))
    .expect("create secret bot");
    let schema_sec = sha256_lower_hex(b"schema-sec");
    for idx in 1..=3 {
        let rid = format!("srun-{idx}");
        let sid = format!("sstep-{idx}");
        seed_run_step(&db, "bot-secret", &rid, &sid, 1);
        let call_id = format!("scall-{idx}");
        let payload_sha = sha256_lower_hex(format!("sarg-{idx}").as_bytes());
        let result_sha = sha256_lower_hex(b"ok");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO bot_tool_intents \
                 (call_id, bot_id, turn_key, slot, step_id, tool_name, action_class, route, \
                  schema_sha256, payload_sha256, policy_epoch, binding_generation, created_at) \
                 VALUES (?1, 'bot-secret', ?2, 0, ?3, 'fetch?api_key=sk-proj-canarysecret1234567890', \
                  'write_scoped', 'host', ?4, ?5, 1, 1, ?6)",
                params![
                    call_id,
                    format!("sturn-{idx}"),
                    sid,
                    schema_sec,
                    payload_sha,
                    idx as i64
                ],
            )?;
            conn.execute(
                "INSERT INTO bot_tool_receipts \
                 (call_id, outcome, result_sha256, recorded_at) VALUES (?1, 'succeeded', ?2, ?3)",
                params![call_id, result_sha, idx as i64],
            )?;
            Ok(())
        })
        .expect("seed raw intent with secret tool metadata");
    }
    let sec_err = db
        .detect_skill_promotion_candidates("bot-secret", 3)
        .expect_err("secret metadata must fail closed");
    assert!(matches!(
        sec_err,
        DbError::InvalidInput {
            code: "secret_detected",
            ..
        }
    ));
    let staging_count: i64 = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM bot_skill_staging WHERE bot_id = 'bot-secret'",
                [],
                |r| r.get(0),
            )
            .map_err(DbError::from)
        })
        .expect("count staging");
    assert_eq!(staging_count, 0);
}

#[test]
fn staging_to_one_time_approval_cas_to_bot_skills_pin() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    db.create_bot(&json!({
        "botId": "bot-pin",
        "slug": "bot-pin",
        "displayName": "Pin Bot",
        "kind": "specialist",
        "role": "ops"
    }))
    .expect("create bot");

    let schema_a = sha256_lower_hex(b"schema-a");
    for idx in 1..=3 {
        let rid = format!("prun-{idx}");
        let sid = format!("pstep-{idx}");
        seed_run_step(&db, "bot-pin", &rid, &sid, 1);
        record_tool_success(
            &db,
            ToolCallSpec {
                bot_id: "bot-pin",
                turn_key: &format!("pturn-{idx}"),
                slot: 0,
                step_id: &sid,
                tool_name: "sync_report",
                route: ToolRoute::Host,
                schema_sha: &schema_a,
                payload_sha: &sha256_lower_hex(format!("parg-{idx}").as_bytes()),
            },
        );
    }

    let cands = db
        .detect_skill_promotion_candidates("bot-pin", 3)
        .expect("detect");
    assert_eq!(cands.len(), 1);
    let staging_id = cands[0]["stagingId"]
        .as_str()
        .expect("stagingId")
        .to_string();
    let manifest_sha = cands[0]["manifestSha256"]
        .as_str()
        .expect("manifestSha256")
        .to_string();
    let tree_sha = cands[0]["treeSha256"]
        .as_str()
        .expect("treeSha256")
        .to_string();
    let git_commit = "0123456789abcdef0123456789abcdef01234567";
    let skill_id = "sync-report-skill";

    let binding_sha = compute_skill_promote_binding_sha256(
        "bot-pin",
        skill_id,
        &manifest_sha,
        &tree_sha,
        git_commit,
        1,
    );
    let apr = db
        .create_bot_approval_bound(CreateBotApprovalBoundInput {
            bot_id: "bot-pin",
            run_id: "prun-3",
            action_id: skill_id,
            action_class: "write_scoped",
            reversible: false,
            tainted: false,
            payload_sha256: &binding_sha,
            ttl_sec: 300,
            channel: Some("desktop"),
        })
        .expect("create bound write_scoped approval");
    let approval_id = apr["approvalId"].as_str().expect("approvalId").to_string();

    let wrong_epoch = db
        .promote_staged_bot_skill(
            "bot-pin",
            &json!({
                "stagingId": staging_id,
                "skillId": skill_id,
                "gitCommit": git_commit,
                "treeSha256": tree_sha,
                "manifestSha256": manifest_sha,
                "approvalId": approval_id,
                "expectedPolicyEpoch": 2
            }),
        )
        .expect_err("stale/mismatched epoch must fail");
    assert!(matches!(
        wrong_epoch,
        DbError::Conflict {
            code: "policy_epoch_mismatch",
            ..
        }
    ));

    let wrong_commit = db
        .promote_staged_bot_skill(
            "bot-pin",
            &json!({
                "stagingId": staging_id,
                "skillId": skill_id,
                "gitCommit": "ffffffffffffffffffffffffffffffffffffffff",
                "treeSha256": tree_sha,
                "manifestSha256": manifest_sha,
                "approvalId": approval_id,
                "expectedPolicyEpoch": 1
            }),
        )
        .expect_err("tampered gitCommit must fail payload binding");
    assert!(matches!(
        wrong_commit,
        DbError::Conflict {
            code: "approval_payload_mismatch",
            ..
        }
    ));

    let promoted = db
        .promote_staged_bot_skill(
            "bot-pin",
            &json!({
                "stagingId": staging_id,
                "skillId": skill_id,
                "gitCommit": git_commit,
                "treeSha256": tree_sha,
                "manifestSha256": manifest_sha,
                "approvalId": approval_id,
                "expectedPolicyEpoch": 1,
                "name": "Sync Report Skill",
                "description": "Promoted from repeated runs"
            }),
        )
        .expect("promote staged skill");
    assert_eq!(promoted["ok"], true);
    assert_eq!(promoted["pinnedBy"], "owner");
    assert_eq!(promoted["skillId"], skill_id);

    let skills = db.list_bot_skills("bot-pin").expect("list pinned skills");
    assert_eq!(skills.len(), 1);
    assert_eq!(skills[0]["skillId"], skill_id);
    assert_eq!(skills[0]["gitCommit"], git_commit);
    assert_eq!(skills[0]["treeSha256"], tree_sha);
    assert_eq!(skills[0]["pinnedBy"], "owner");

    let approvals = db.list_bot_approvals(Some("bot-pin")).expect("approvals");
    assert_eq!(approvals[0]["status"], "consumed");

    let replay_err = db
        .promote_staged_bot_skill(
            "bot-pin",
            &json!({
                "stagingId": staging_id,
                "skillId": skill_id,
                "gitCommit": git_commit,
                "treeSha256": tree_sha,
                "manifestSha256": manifest_sha,
                "approvalId": approval_id,
                "expectedPolicyEpoch": 1
            }),
        )
        .expect_err("1-time approval replay must fail");
    assert!(matches!(replay_err, DbError::Conflict { .. }));

    db.create_bot(&json!({
        "botId": "bot-pin-sec",
        "slug": "bot-pin-sec",
        "displayName": "Pin Sec Bot",
        "kind": "specialist",
        "role": "ops"
    }))
    .expect("create bot-pin-sec");
    for idx in 1..=3 {
        let rid = format!("psrun-{idx}");
        let sid = format!("psstep-{idx}");
        seed_run_step(&db, "bot-pin-sec", &rid, &sid, 1);
        record_tool_success(
            &db,
            ToolCallSpec {
                bot_id: "bot-pin-sec",
                turn_key: &format!("psturn-{idx}"),
                slot: 0,
                step_id: &sid,
                tool_name: "sync_report",
                route: ToolRoute::Host,
                schema_sha: &schema_a,
                payload_sha: &sha256_lower_hex(format!("psarg-{idx}").as_bytes()),
            },
        );
    }
    let sec_cands = db
        .detect_skill_promotion_candidates("bot-pin-sec", 3)
        .expect("detect sec cands");
    let sec_stg_id = sec_cands[0]["stagingId"].as_str().expect("stagingId");
    let sec_manifest_sha = sec_cands[0]["manifestSha256"]
        .as_str()
        .expect("manifestSha256");
    let sec_tree_sha = sec_cands[0]["treeSha256"].as_str().expect("treeSha256");
    let sec_skill_id = "sync-sec-skill";
    let sec_bind_sha = compute_skill_promote_binding_sha256(
        "bot-pin-sec",
        sec_skill_id,
        sec_manifest_sha,
        sec_tree_sha,
        git_commit,
        1,
    );
    let sec_apr = db
        .create_bot_approval_bound(CreateBotApprovalBoundInput {
            bot_id: "bot-pin-sec",
            run_id: "psrun-3",
            action_id: sec_skill_id,
            action_class: "write_scoped",
            reversible: false,
            tainted: false,
            payload_sha256: &sec_bind_sha,
            ttl_sec: 300,
            channel: Some("desktop"),
        })
        .expect("create approval");
    let sec_apr_id = sec_apr["approvalId"].as_str().expect("approvalId");

    let bad_triggers_type = db
        .promote_staged_bot_skill(
            "bot-pin-sec",
            &json!({
                "stagingId": sec_stg_id,
                "skillId": sec_skill_id,
                "gitCommit": git_commit,
                "treeSha256": sec_tree_sha,
                "manifestSha256": sec_manifest_sha,
                "approvalId": sec_apr_id,
                "expectedPolicyEpoch": 1,
                "triggers": "not-an-array"
            }),
        )
        .expect_err("non-array triggers must be rejected");
    assert!(matches!(
        bad_triggers_type,
        DbError::InvalidInput {
            code: "invalid_skill_metadata",
            ..
        }
    ));

    let secret_trigger = db
        .promote_staged_bot_skill(
            "bot-pin-sec",
            &json!({
                "stagingId": sec_stg_id,
                "skillId": sec_skill_id,
                "gitCommit": git_commit,
                "treeSha256": sec_tree_sha,
                "manifestSha256": sec_manifest_sha,
                "approvalId": sec_apr_id,
                "expectedPolicyEpoch": 1,
                "triggers": ["sk-proj-canarysecret1234567890"]
            }),
        )
        .expect_err("secret in triggers must fail closed");
    assert!(matches!(
        secret_trigger,
        DbError::InvalidInput {
            code: "secret_detected",
            ..
        }
    ));

    let secret_tool = db
        .promote_staged_bot_skill(
            "bot-pin-sec",
            &json!({
                "stagingId": sec_stg_id,
                "skillId": sec_skill_id,
                "gitCommit": git_commit,
                "treeSha256": sec_tree_sha,
                "manifestSha256": sec_manifest_sha,
                "approvalId": sec_apr_id,
                "expectedPolicyEpoch": 1,
                "allowedTools": ["Bearer super_secret_token_999"]
            }),
        )
        .expect_err("secret in allowedTools must fail closed");
    assert!(matches!(
        secret_tool,
        DbError::InvalidInput {
            code: "secret_detected",
            ..
        }
    ));

    let secret_manifest = db
        .promote_staged_bot_skill(
            "bot-pin-sec",
            &json!({
                "stagingId": sec_stg_id,
                "skillId": sec_skill_id,
                "gitCommit": git_commit,
                "treeSha256": sec_tree_sha,
                "manifestSha256": sec_manifest_sha,
                "approvalId": sec_apr_id,
                "expectedPolicyEpoch": 1,
                "manifest": [{ "relPath": "SKILL.md", "note": "ghp_1234567890abcdef1234567890abcdef" }]
            }),
        )
        .expect_err("secret in manifest must fail closed");
    assert!(matches!(
        secret_manifest,
        DbError::InvalidInput {
            code: "secret_detected",
            ..
        }
    ));

    let sec_aprs = db
        .list_bot_approvals(Some("bot-pin-sec"))
        .expect("list sec approvals");
    assert_eq!(sec_aprs[0]["status"], "pending");
    assert!(
        db.list_bot_skills("bot-pin-sec")
            .expect("list sec skills")
            .is_empty()
    );
}

#[test]
fn detect_preserves_multi_turn_created_at_turn_key_slot_order() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    db.create_bot(&json!({
        "botId": "bot-mt",
        "slug": "bot-mt",
        "displayName": "MultiTurn Bot",
        "kind": "specialist",
        "role": "ops"
    }))
    .expect("create bot");

    let schema_a = sha256_lower_hex(b"mt-a");
    let schema_b = sha256_lower_hex(b"mt-b");
    let schema_c = sha256_lower_hex(b"mt-c");
    let res_sha = sha256_lower_hex(b"ok");

    for idx in 1..=3i64 {
        let rid = format!("mtrun-{idx}");
        let s1 = format!("mt-{idx}-1");
        let s2 = format!("mt-{idx}-2");
        let s3 = format!("mt-{idx}-3");
        seed_run_step(&db, "bot-mt", &rid, &s1, 1);
        seed_run_step(&db, "bot-mt", &rid, &s2, 2);
        seed_run_step(&db, "bot-mt", &rid, &s3, 3);
        let t1 = format!("turn-{idx}-01");
        let t2 = format!("turn-{idx}-02");
        let base_ts = idx * 1000;
        let p1 = sha256_lower_hex(format!("p1-{idx}").as_bytes());
        let p2 = sha256_lower_hex(format!("p2-{idx}").as_bytes());
        let p3 = sha256_lower_hex(format!("p3-{idx}").as_bytes());
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO bot_tool_intents \
                 (call_id, bot_id, turn_key, slot, step_id, tool_name, action_class, route, \
                  schema_sha256, payload_sha256, policy_epoch, binding_generation, created_at) \
                 VALUES (?1, 'bot-mt', ?2, 0, ?3, 'step_a', 'write_scoped', 'host', ?4, ?5, 1, 1, ?6)",
                params![format!("c-{idx}-1"), t1, s1, schema_a, p1, base_ts + 10],
            )?;
            conn.execute(
                "INSERT INTO bot_tool_intents \
                 (call_id, bot_id, turn_key, slot, step_id, tool_name, action_class, route, \
                  schema_sha256, payload_sha256, policy_epoch, binding_generation, created_at) \
                 VALUES (?1, 'bot-mt', ?2, 1, ?3, 'step_b', 'write_scoped', 'host', ?4, ?5, 1, 1, ?6)",
                params![format!("c-{idx}-2"), t1, s2, schema_b, p2, base_ts + 20],
            )?;
            conn.execute(
                "INSERT INTO bot_tool_intents \
                 (call_id, bot_id, turn_key, slot, step_id, tool_name, action_class, route, \
                  schema_sha256, payload_sha256, policy_epoch, binding_generation, created_at) \
                 VALUES (?1, 'bot-mt', ?2, 0, ?3, 'step_c', 'write_scoped', 'host', ?4, ?5, 1, 1, ?6)",
                params![format!("c-{idx}-3"), t2, s3, schema_c, p3, base_ts + 30],
            )?;
            for c_idx in 1..=3 {
                conn.execute(
                    "INSERT INTO bot_tool_receipts (call_id, outcome, result_sha256, recorded_at) \
                     VALUES (?1, 'succeeded', ?2, ?3)",
                    params![format!("c-{idx}-{c_idx}"), res_sha, base_ts + 40],
                )?;
            }
            Ok(())
        })
        .expect("seed multi-turn run");
    }

    let cands = db
        .detect_skill_promotion_candidates("bot-mt", 3)
        .expect("detect multi-turn candidates");
    assert_eq!(cands.len(), 1);
    let proc_steps = cands[0]["procedure"].as_array().expect("procedure");
    assert_eq!(proc_steps.len(), 3);
    assert_eq!(proc_steps[0]["toolName"], "step_a");
    assert_eq!(proc_steps[1]["toolName"], "step_b");
    assert_eq!(proc_steps[2]["toolName"], "step_c");
}

#[test]
fn activation_fails_closed_on_tamper_extra_symlink_unapproved_script_and_pin_conflict() {
    let dir = unique_temp_dir("activate");
    let skill_dir = dir.join("skill-src");
    let outside_dir = dir.join("outside");
    fs::create_dir_all(skill_dir.join("references")).expect("create skill refs");
    fs::create_dir_all(&outside_dir).expect("create outside");
    fs::write(
        skill_dir.join("SKILL.md"),
        "# Verified Skill\n\nFollow steps.\n",
    )
    .expect("SKILL.md");
    fs::write(skill_dir.join("references/guide.md"), "Guide v1\n").expect("guide.md");
    fs::write(outside_dir.join("secret.txt"), "secret").expect("outside file");

    let (tree_sha, files) = compute_skill_tree_sha256(&skill_dir).expect("compute tree sha");
    assert_eq!(files.len(), 2);

    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    db.create_bot(&json!({
        "botId": "bot-act",
        "slug": "bot-act",
        "displayName": "Activate Bot",
        "kind": "specialist",
        "role": "ops"
    }))
    .expect("create bot");

    let run = db
        .create_bot_run(
            "bot-act",
            &json!({ "domain": "custom" }),
            af_desk_db::UsageInitiatorKind::Unknown,
        )
        .expect("create run");
    let run_id = run["runId"].as_str().expect("runId").to_string();
    let commit = "1111111111111111111111111111111111111111";

    let manifest_json = serde_json::to_string(&files).expect("manifest json");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_skills (bot_id, skill_id, git_commit, tree_sha256, pinned_by, pinned_at) \
             VALUES ('bot-act', 'sk-safe', ?1, ?2, 'owner', 1)",
            params![commit, tree_sha],
        )?;
        conn.execute(
            "INSERT INTO bot_skill_catalog \
             (bot_id, skill_id, git_commit, tree_sha256, name, description, manifest_json, instructions_bytes, origin, pinned_by, pinned_at) \
             VALUES ('bot-act', 'sk-safe', ?1, ?2, 'Safe Skill', 'Desc', ?3, 32, 'owner', 'owner', 1)",
            params![commit, tree_sha, manifest_json],
        )?;
        Ok(())
    })
    .expect("seed pinned skill");

    fs::write(skill_dir.join("references/guide.md"), "Guide v2\n").expect("1-byte tamper");
    let tamper_err = db
        .activate_bot_skill_for_run(
            "bot-act",
            &json!({
                "runId": run_id,
                "skillId": "sk-safe",
                "skillDir": skill_dir.to_string_lossy()
            }),
        )
        .expect_err("1-byte tamper must fail");
    assert!(matches!(
        tamper_err,
        DbError::Conflict {
            code: "skill_tree_tampered",
            ..
        }
    ));
    fs::write(skill_dir.join("references/guide.md"), "Guide v1\n").expect("restore guide.md");

    fs::write(skill_dir.join("extra.txt"), "rogue").expect("add extra file");
    let extra_err = db
        .activate_bot_skill_for_run(
            "bot-act",
            &json!({
                "runId": run_id,
                "skillId": "sk-safe",
                "skillDir": skill_dir.to_string_lossy()
            }),
        )
        .expect_err("extra file must fail");
    assert!(matches!(
        extra_err,
        DbError::Conflict {
            code: "skill_tree_tampered",
            ..
        }
    ));
    fs::remove_file(skill_dir.join("extra.txt")).expect("remove extra file");

    #[cfg(unix)]
    {
        let sym_path = skill_dir.join("escape.md");
        std::os::unix::fs::symlink(outside_dir.join("secret.txt"), &sym_path)
            .expect("create symlink");
        let sym_err = db
            .activate_bot_skill_for_run(
                "bot-act",
                &json!({
                    "runId": run_id,
                    "skillId": "sk-safe",
                    "skillDir": skill_dir.to_string_lossy()
                }),
            )
            .expect_err("symlink escape must fail");
        assert!(matches!(
            sym_err,
            DbError::Forbidden {
                code: "symlink_rejected",
                ..
            }
        ));
        fs::remove_file(&sym_path).expect("remove symlink");
    }

    let conflict_tree = sha256_lower_hex(b"conflicting-catalog");
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bot_skill_catalog SET tree_sha256 = ?1 WHERE bot_id = 'bot-act' AND skill_id = 'sk-safe'",
            [&conflict_tree],
        )?;
        Ok(())
    })
    .expect("inject pin/catalog conflict");
    let conflict_err = db
        .activate_bot_skill_for_run(
            "bot-act",
            &json!({
                "runId": run_id,
                "skillId": "sk-safe",
                "skillDir": skill_dir.to_string_lossy()
            }),
        )
        .expect_err("bot_skills/bot_skill_catalog conflict must fail");
    assert!(matches!(
        conflict_err,
        DbError::Conflict {
            code: "skill_pin_conflict",
            ..
        }
    ));
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE bot_skill_catalog SET tree_sha256 = ?1 WHERE bot_id = 'bot-act' AND skill_id = 'sk-safe'",
            [&tree_sha],
        )?;
        Ok(())
    })
    .expect("restore catalog pin");

    let activated = db
        .activate_bot_skill_for_run(
            "bot-act",
            &json!({
                "runId": run_id,
                "skillId": "sk-safe",
                "skillDir": skill_dir.to_string_lossy()
            }),
        )
        .expect("valid skill activates");
    assert_eq!(activated["ok"], true);
    assert_eq!(activated["alreadyActive"], false);
    assert_eq!(activated["seq"], 1);

    let script_dir = dir.join("skill-script");
    fs::create_dir_all(script_dir.join("scripts")).expect("create scripts dir");
    fs::write(
        script_dir.join("SKILL.md"),
        "# Script Skill\n\nRuns helper.\n",
    )
    .expect("SKILL.md");
    fs::write(script_dir.join("scripts/run.sh"), "#!/bin/sh\necho ok\n").expect("run.sh");
    fs::write(script_dir.join("helper.mjs"), "export default 1;\n").expect("helper.mjs");
    let (script_tree_sha, script_files) =
        compute_skill_tree_sha256(&script_dir).expect("compute script tree");
    let script_manifest = serde_json::to_string(&script_files).expect("script manifest");
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_skills (bot_id, skill_id, git_commit, tree_sha256, pinned_by, pinned_at) \
             VALUES ('bot-act', 'sk-script', ?1, ?2, 'owner', 1)",
            params![commit, script_tree_sha],
        )?;
        conn.execute(
            "INSERT INTO bot_skill_catalog \
             (bot_id, skill_id, git_commit, tree_sha256, name, description, manifest_json, instructions_bytes, origin, pinned_by, pinned_at) \
             VALUES ('bot-act', 'sk-script', ?1, ?2, 'Script Skill', 'Desc', ?3, 32, 'owner', 'owner', 1)",
            params![commit, script_tree_sha, script_manifest],
        )?;
        Ok(())
    })
    .expect("pin script skill");

    let inert_err = db
        .activate_bot_skill_for_run(
            "bot-act",
            &json!({
                "runId": run_id,
                "skillId": "sk-script",
                "skillDir": script_dir.to_string_lossy()
            }),
        )
        .expect_err("unapproved script/mjs must be rejected");
    assert!(matches!(
        inert_err,
        DbError::Forbidden {
            code: "script_execution_not_approved",
            ..
        }
    ));

    let script_pairs: Vec<(String, String)> = script_files
        .iter()
        .filter(|f| f.executable)
        .map(|f| (f.rel_path.clone(), f.sha256.clone()))
        .collect();
    let script_bind_sha = compute_script_execution_binding_sha256(
        "bot-act",
        "sk-script",
        &script_tree_sha,
        &script_pairs,
    );
    let script_apr = db
        .create_bot_approval_bound(CreateBotApprovalBoundInput {
            bot_id: "bot-act",
            run_id: &run_id,
            action_id: "sk-script",
            action_class: "write_scoped",
            reversible: false,
            tainted: false,
            payload_sha256: &script_bind_sha,
            ttl_sec: 300,
            channel: Some("desktop"),
        })
        .expect("create script approval");
    let script_apr_id = script_apr["approvalId"]
        .as_str()
        .expect("script approvalId");

    let script_ok = db
        .activate_bot_skill_for_run(
            "bot-act",
            &json!({
                "runId": run_id,
                "skillId": "sk-script",
                "skillDir": script_dir.to_string_lossy(),
                "scriptApprovalId": script_apr_id
            }),
        )
        .expect("approved script skill activates");
    assert_eq!(script_ok["scriptsApproved"], true);
    assert_eq!(script_ok["seq"], 2);

    let act_count: i64 = db
        .with_conn(|conn| {
            conn.query_row(
                "SELECT COUNT(*) FROM bot_run_skill_activations WHERE run_id = ?1 AND bot_id = 'bot-act'",
                [&run_id],
                |r| r.get(0),
            )
            .map_err(DbError::from)
        })
        .expect("count activations");
    assert_eq!(act_count, 2);

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let exec_bit_dir = dir.join("skill-exec-bit");
        fs::create_dir_all(&exec_bit_dir).expect("create exec bit dir");
        fs::write(
            exec_bit_dir.join("SKILL.md"),
            "# Exec Bit Skill\n\nTest +x.\n",
        )
        .expect("SKILL.md");
        let tool_bin = exec_bit_dir.join("runner.txt");
        fs::write(&tool_bin, "echo plain\n").expect("runner.txt");
        fs::set_permissions(&tool_bin, fs::Permissions::from_mode(0o755)).expect("chmod +x");
        let (exec_tree_sha, _) =
            compute_skill_tree_sha256(&exec_bit_dir).expect("compute exec tree");
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO bot_skills (bot_id, skill_id, git_commit, tree_sha256, pinned_by, pinned_at) \
                 VALUES ('bot-act', 'sk-exec-bit', ?1, ?2, 'owner', 1)",
                params![commit, exec_tree_sha],
            )?;
            Ok(())
        })
        .expect("pin exec bit skill");
        let exec_err = db
            .activate_bot_skill_for_run(
                "bot-act",
                &json!({
                    "runId": run_id,
                    "skillId": "sk-exec-bit",
                    "skillDir": exec_bit_dir.to_string_lossy()
                }),
            )
            .expect_err("executable bit on non-script extension must be rejected");
        assert!(matches!(
            exec_err,
            DbError::Forbidden {
                code: "script_execution_not_approved",
                ..
            }
        ));
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn single_source_readonly_projection_matches_sha256_across_claude_and_agents() {
    let dir = unique_temp_dir("materialize");
    let bots_root = dir.join("bots");
    let session_dir = dir.join("session-1");
    let skill_src = dir.join("approved-skill");
    fs::create_dir_all(skill_src.join("references")).expect("create skill refs");
    fs::write(
        skill_src.join("SKILL.md"),
        "# Deploy Check\n\nVerify build artifacts cleanly.\n",
    )
    .expect("SKILL.md");
    fs::write(
        skill_src.join("references/checklist.md"),
        "- Run unit tests\n- Check manifest\n",
    )
    .expect("checklist.md");
    let (tree_sha, files) = compute_skill_tree_sha256(&skill_src).expect("compute skill tree");
    let manifest_json = serde_json::to_string(&files).expect("manifest json");

    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    db.create_bot(&json!({
        "botId": "bot-proj",
        "slug": "bot-proj",
        "displayName": "Projection Bot",
        "kind": "specialist",
        "role": "ops"
    }))
    .expect("create bot");
    db.create_bot(&json!({
        "botId": "bot-other",
        "slug": "bot-other",
        "displayName": "Other Bot",
        "kind": "specialist",
        "role": "ops"
    }))
    .expect("create other bot");

    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO desk_flags (key, value, updated_at) \
             VALUES ('bot_soul:bot-proj', 'Always verify outputs.\nToken: sk-proj-canarysecret1234567890', 1)",
            [],
        )?;
        Ok(())
    })
    .expect("seed soul flag");

    db.append_bot_memory_note(AppendMemoryNoteInput {
        bot_id: "bot-proj",
        note_id: "mem-active",
        title: "Deploy Target",
        body: "Use staging cluster eu-west-1",
        pinned: true,
        priority: 10,
        expires_at: None,
        scope_ref: None,
    })
    .expect("append active memory");
    db.propose_bot_memory_note(ProposeMemoryNoteInput {
        bot_id: "bot-proj",
        note_id: Some("mem-quarantined"),
        source_run_id: "run-q",
        title: "Untrusted",
        body: "Must not leak into MEMORY.md",
        source_taint: 1,
        source_ref: Some("https://untrusted.example.com"),
        scope_ref: None,
    })
    .expect("propose quarantined memory");
    db.append_bot_memory_note(AppendMemoryNoteInput {
        bot_id: "bot-other",
        note_id: "mem-other",
        title: "Cross Bot Secret",
        body: "Must never appear in bot-proj session",
        pinned: true,
        priority: 10,
        expires_at: None,
        scope_ref: None,
    })
    .expect("append other bot memory");

    let commit = "2222222222222222222222222222222222222222";
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO bot_skills (bot_id, skill_id, git_commit, tree_sha256, pinned_by, pinned_at) \
             VALUES ('bot-proj', 'deploy-check', ?1, ?2, 'owner', 1)",
            params![commit, tree_sha],
        )?;
        conn.execute(
            "INSERT INTO bot_skill_catalog \
             (bot_id, skill_id, git_commit, tree_sha256, name, description, manifest_json, instructions_bytes, origin, pinned_by, pinned_at) \
             VALUES ('bot-proj', 'deploy-check', ?1, ?2, 'Deploy Check', 'Desc', ?3, 48, 'owner', 'owner', 1)",
            params![commit, tree_sha, manifest_json],
        )?;
        Ok(())
    })
    .expect("pin deploy-check");

    let mut sources = BTreeMap::new();
    sources.insert("deploy-check".to_string(), skill_src.clone());

    let res = db
        .materialize_bot_home_views("bot-proj", &bots_root, Some(&session_dir), &sources)
        .expect("materialize views");
    assert_eq!(res["botId"], "bot-proj");

    let soul_text = fs::read_to_string(bots_root.join("bot-proj/SOUL.md")).expect("read SOUL.md");
    assert!(soul_text.contains("Always verify outputs."));
    assert!(!soul_text.contains("sk-proj-canarysecret1234567890"));
    assert!(soul_text.contains("[REDACTED sha256:"));

    let memory_text =
        fs::read_to_string(bots_root.join("bot-proj/MEMORY.md")).expect("read MEMORY.md");
    assert!(memory_text.contains("Use staging cluster eu-west-1"));
    assert!(!memory_text.contains("Must not leak into MEMORY.md"));
    assert!(!memory_text.contains("Must never appear in bot-proj session"));

    let claude_md = fs::read_to_string(session_dir.join("CLAUDE.md")).expect("read CLAUDE.md");
    assert_eq!(claude_md, "@AGENTS.md\n");
    let agents_md = fs::read_to_string(session_dir.join("AGENTS.md")).expect("read AGENTS.md");
    assert!(agents_md.contains("deploy-check"));
    assert!(!agents_md.contains("sk-proj-canarysecret1234567890"));
    let bot_json: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(session_dir.join("bot.json")).expect("read bot.json"),
    )
    .expect("parse bot.json");
    assert_eq!(bot_json["botId"], "bot-proj");
    assert_eq!(bot_json["skills"][0]["skillId"], "deploy-check");
    assert_eq!(bot_json["skills"][0]["treeSha256"], tree_sha);

    assert!(!session_dir.join(".agent-flow").exists());
    assert!(!bots_root.join("bot-proj/.agent-flow").exists());
    assert!(!bots_root.join("bot-other").exists());

    for rel in ["SKILL.md", "references/checklist.md"] {
        let src_sha = file_sha256(&skill_src.join(rel));
        let home_file = bots_root.join("bot-proj/skills/deploy-check").join(rel);
        let claude_file = session_dir.join(".claude/skills/deploy-check").join(rel);
        let agents_file = session_dir.join(".agents/skills/deploy-check").join(rel);

        assert_eq!(file_sha256(&home_file), src_sha);
        assert_eq!(file_sha256(&claude_file), src_sha);
        assert_eq!(file_sha256(&agents_file), src_sha);

        assert!(
            fs::metadata(&home_file)
                .expect("home meta")
                .permissions()
                .readonly()
        );
        assert!(
            fs::metadata(&claude_file)
                .expect("claude meta")
                .permissions()
                .readonly()
        );
        assert!(
            fs::metadata(&agents_file)
                .expect("agents meta")
                .permissions()
                .readonly()
        );
    }

    let mut extra_sources = sources.clone();
    extra_sources.insert("unapproved".to_string(), skill_src.clone());
    let unapproved_err = db
        .materialize_bot_home_views("bot-proj", &bots_root, Some(&session_dir), &extra_sources)
        .expect_err("unpinned skill source must be rejected");
    assert!(matches!(
        unapproved_err,
        DbError::Forbidden {
            code: "unapproved_skill_source",
            ..
        }
    ));

    fs::write(skill_src.join("references/checklist.md"), "tampered\n").expect("tamper source");
    let tampered_err = db
        .materialize_bot_home_views("bot-proj", &bots_root, Some(&session_dir), &sources)
        .expect_err("tampered skill source must be rejected");
    assert!(matches!(
        tampered_err,
        DbError::Conflict {
            code: "skill_tree_tampered",
            ..
        }
    ));

    let _ = fs::remove_dir_all(&dir);
}
