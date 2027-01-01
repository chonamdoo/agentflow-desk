use std::path::PathBuf;

use serde_json::json;

use af_desk_db::self_improvement::*;
use af_desk_db::{DbError, DeskDb};
use chrono::{Duration, Utc};
use rusqlite::params;

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

#[test]
fn proposals_preserve_dismissed_and_reject_promotion_stages() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    let seeded = db
        .upsert_self_improvement_proposals(
            "proj-1",
            &[json!({
                "proposalId": "prop_abc123",
                "kind": "lx_experience_draft",
                "deviceClass": "B",
                "proposalStatus": "proposed",
                "provenance": "ledger",
                "cue": "When editing Rust routes",
                "lesson": "Run clippy with -D warnings",
                "evidence": "2 rework rounds",
                "removeWhen": "5 clean done runs",
                "modelObserved": null
            })],
        )
        .expect("seed proposals");
    assert_eq!(seeded.len(), 1);
    assert_eq!(seeded[0]["status"], "proposed");
    assert_eq!(seeded[0]["reviewStatus"], "inconclusive");

    let dismissed = db
        .update_self_improvement_proposal(
            "proj-1",
            "prop_abc123",
            &ProposalAuditUpdate {
                status: Some("dismissed"),
                ..Default::default()
            },
        )
        .expect("dismiss proposal");
    assert_eq!(dismissed["status"], "dismissed");

    let refreshed = db
        .upsert_self_improvement_proposals(
            "proj-1",
            &[json!({
                "proposalId": "prop_abc123",
                "kind": "lx_experience_draft",
                "deviceClass": "B",
                "proposalStatus": "proposed",
                "provenance": "ledger",
                "cue": "When editing Rust routes",
                "lesson": "Updated lesson text",
                "evidence": "3 rework rounds",
                "removeWhen": "5 clean done runs",
                "modelObserved": "model-a"
            })],
        )
        .expect("refresh proposals");
    assert_eq!(refreshed[0]["status"], "dismissed");

    for stage in ["staged", "local", "team", "promote", "auto_promote"] {
        let err = db
            .update_self_improvement_proposal(
                "proj-1",
                "prop_abc123",
                &ProposalAuditUpdate {
                    status: Some(stage),
                    ..Default::default()
                },
            )
            .expect_err("promotion stage must fail closed");
        assert!(matches!(
            err,
            DbError::Forbidden {
                code: "promotion_gated_by_m7_g7",
                ..
            }
        ));
    }
}

#[test]
fn retired_arch_rule_proposals_stay_stored_but_are_not_served() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    let served = db
        .upsert_self_improvement_proposals(
            "proj-1",
            &[
                "arch_rule_proposal",
                "subtract_arch_rule",
                "gate_first_note",
            ]
            .map(|kind| {
                json!({
                    "proposalId": kind,
                    "kind": kind,
                    "deviceClass": "J",
                    "proposalStatus": "proposed",
                    "cue": "When editing",
                    "lesson": "Keep the boundary"
                })
            }),
        )
        .expect("seed proposals");
    assert_eq!(served.len(), 1);
    assert_eq!(served[0]["kind"], "gate_first_note");

    for kind in ["arch_rule_proposal", "subtract_arch_rule"] {
        let read = db.get_self_improvement_proposal("proj-1", kind);
        assert!(matches!(read, Err(DbError::NotFound { .. })));
        let changed = db.update_self_improvement_proposal(
            "proj-1",
            kind,
            &ProposalAuditUpdate {
                status: Some("dismissed"),
                ..Default::default()
            },
        );
        assert!(matches!(changed, Err(DbError::NotFound { .. })));
        let reviewed = db.record_proposal_review(
            "proj-1",
            kind,
            &json!({"verdict": "refuted"}),
            "refuted",
            Some("dismissed"),
        );
        assert!(matches!(reviewed, Err(DbError::NotFound { .. })));
    }

    let stored: i64 = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "SELECT COUNT(*) FROM self_improvement_proposals
                 WHERE project_id = 'proj-1' AND status = 'proposed'",
                [],
                |row| row.get(0),
            )?)
        })
        .expect("count stored rows");
    assert_eq!(stored, 3);
}

#[test]
fn proposal_composite_pk_isolates_projects_with_same_proposal_id() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    db.upsert_self_improvement_proposals(
        "proj-b",
        &[json!({
            "proposalId": "prop_shared_id",
            "kind": "lx_experience_draft",
            "deviceClass": "B",
            "proposalStatus": "proposed",
            "provenance": "ledger",
            "cue": "Project B cue",
            "lesson": "Project B lesson",
            "evidence": "Project B evidence",
            "removeWhen": "Project B remove",
            "modelObserved": "model-b"
        })],
    )
    .expect("seed proj-b");

    db.upsert_self_improvement_proposals(
        "proj-a",
        &[json!({
            "proposalId": "prop_shared_id",
            "kind": "lx_experience_draft",
            "deviceClass": "B",
            "proposalStatus": "proposed",
            "provenance": "ledger",
            "cue": "Project A cue",
            "lesson": "Project A lesson",
            "evidence": "Project A evidence",
            "removeWhen": "Project A remove",
            "modelObserved": "model-a"
        })],
    )
    .expect("seed proj-a");

    let proj_b = db
        .get_self_improvement_proposal("proj-b", "prop_shared_id")
        .expect("get proj-b");
    let proj_a = db
        .get_self_improvement_proposal("proj-a", "prop_shared_id")
        .expect("get proj-a");
    assert_eq!(proj_b["lesson"], "Project B lesson");
    assert_eq!(proj_b["modelObserved"], "model-b");
    assert_eq!(proj_a["lesson"], "Project A lesson");
    assert_eq!(proj_a["modelObserved"], "model-a");
}

#[test]
fn proposal_upsert_redacts_secrets_and_bounds_all_text_fields() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    let upserted = db
        .upsert_self_improvement_proposals(
            "proj-sec",
            &[json!({
                "proposalId": "prop_secret_check",
                "kind": "lx_experience_draft",
                "deviceClass": "B",
                "proposalStatus": "proposed",
                "provenance": "ledger",
                "cue": "When calling Bearer topSecretToken999999",
                "lesson": "Avoid api_key=sk-1234567890abcdef123456 in logs",
                "evidence": ["password=mySuperSecret123 leaked"],
                "removeWhen": "Once token=ghp_1234567890abcdef123456 is rotated",
                "suggestedHumanCommand": "af skill detach lx-test --token=secretValue99999",
                "modelObserved": "model-a"
            })],
        )
        .expect("upsert secret proposal");
    assert_eq!(upserted[0]["cue"], "When calling Bearer [REDACTED]");
    assert_eq!(upserted[0]["lesson"], "Avoid api_key=[REDACTED] in logs");
    assert_eq!(
        upserted[0]["evidence"],
        json!(["password=[REDACTED] leaked"])
    );
    assert_eq!(
        upserted[0]["removeWhen"],
        "Once token=[REDACTED] is rotated"
    );
    assert_eq!(
        upserted[0]["suggestedCommand"],
        "af skill detach lx-test --token=[REDACTED]"
    );
    let encoded = serde_json::to_string(&upserted[0]).expect("serialize");
    for secret in [
        "topSecretToken999999",
        "sk-1234567890abcdef123456",
        "mySuperSecret123",
        "ghp_1234567890abcdef123456",
        "secretValue99999",
    ] {
        assert!(
            !encoded.contains(secret),
            "Persisted proposal must not retain secret '{secret}'"
        );
    }
    assert!(af_redact::inspect_text_clean(&encoded).is_ok());
}

#[test]
fn lessons_use_dedicated_table_redact_secrets_cap_300_chars_and_never_relearn_forgotten() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");

    let raw_secret = "Use Bearer superSecretToken123456 and api_key=sk-1234567890abcdef123456 with password=myPassWord99 when testing auth";
    let added = db
        .upsert_self_improvement_lesson("proj-1", raw_secret, Some("review#1"))
        .expect("add lesson");
    let saved_text = added["text"].as_str().expect("text");
    assert!(!saved_text.contains("superSecretToken123456"));
    assert!(!saved_text.contains("sk-1234567890abcdef123456"));
    assert!(!saved_text.contains("myPassWord99"));
    assert_eq!(
        saved_text,
        "Use Bearer [REDACTED] and api_key=[REDACTED] with password=[REDACTED] when testing auth"
    );
    assert!(af_redact::inspect_text_clean(saved_text).is_ok());

    let factory_count: i64 = db
        .with_conn(|conn| {
            Ok(conn.query_row("SELECT COUNT(*) FROM factory_lessons", [], |r| r.get(0))?)
        })
        .expect("count factory_lessons");
    assert_eq!(factory_count, 0);

    let long_text = "가".repeat(350);
    let capped = db
        .upsert_self_improvement_lesson("proj-1", &long_text, None)
        .expect("capped lesson");
    assert_eq!(
        capped["text"].as_str().expect("text").chars().count(),
        MAX_SELF_IMPROVEMENT_LESSON_CHARS
    );

    let first = db
        .upsert_self_improvement_lesson("proj-1", "Always validate input paths", None)
        .expect("first");
    let dup = db
        .upsert_self_improvement_lesson("proj-1", "  always   validate input paths! ", None)
        .expect("dup");
    assert_eq!(first["id"], dup["id"]);
    assert_eq!(dup["deduplicated"], true);

    let lesson_id = first["id"].as_str().expect("id");
    assert!(
        db.forget_self_improvement_lesson("proj-1", lesson_id)
            .expect("forget")
    );
    assert!(
        !db.forget_self_improvement_lesson("proj-1", lesson_id)
            .expect("forget twice returns false")
    );

    let relearn = db
        .upsert_self_improvement_lesson("proj-1", "Always validate input paths", None)
        .expect("relearn blocked");
    assert_eq!(relearn["forgotten"], true);
    assert_eq!(relearn["relearned"], false);

    let listed = db.list_self_improvement_lessons("proj-1").expect("list");
    assert!(!listed.iter().any(|item| item["id"] == lesson_id));
}

#[test]
fn rd837_legacy_authorless_proposal_ledger_promotion_clears_approval_and_blocks_non_ledger() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    db.with_write_tx(|tx| {
            tx.execute(
                "INSERT INTO self_improvement_proposals (
                    id, project_id, kind, device_class, status, cue, lesson, evidence_json,
                    remove_when, model_observed, review_status, target_path,
                    suggested_command, source_run_ids_json, payload_json, created_at, updated_at
                 ) VALUES (
                    'prop-main-authorless', 'proj-rd-auth', 'lx_experience_draft', 'B', 'proposed',
                    'legacy cue', 'legacy lesson', '[\"ev-1\"]',
                    'legacy rw', 'model-v1', 'reviewed', '.agent-flow/lessons/lx-main/EXPERIENCE.md',
                    NULL, '[\"run-1\"]',
                    '{\"category\":\"skills\",\"recommendationCode\":\"main_budget\",\"provenance\":\"ledger\",\"targetSurface\":\"skills\",\"lessonId\":\"lx-main\",\"approvedBy\":\"stale-approver\",\"reviewedBy\":\"stale-approver\"}',
                    '2026-12-01T00:00:00Z', '2026-12-01T00:00:00Z'
                 )",
                [],
            )?;
            Ok(())
        })
        .expect("seed main authorless proposal with stale approval");

    let after_client = db
        .upsert_self_improvement_proposals(
            "proj-rd-auth",
            &[json!({
                "proposalId": "prop-main-authorless",
                "kind": "lx_experience_draft",
                "deviceClass": "B",
                "category": "skills",
                "recommendationCode": "main_budget",
                "targetLessonPath": ".agent-flow/lessons/lx-main/EXPERIENCE.md",
                "targetSurface": "skills",
                "lessonId": "lx-main",
                "cue": "legacy cue",
                "lesson": "legacy lesson",
                "removeWhen": "legacy rw",
                "provenance": "client",
                "authorId": "system:af_retro",
                "evidence": ["ev-client"],
            })],
        )
        .expect("client upsert on authorless row");
    assert!(after_client[0]["payload"].get("authorId").is_none());
    assert!(after_client[0]["approvedBy"].is_null());
    assert_eq!(after_client[0]["reviewStatus"], "inconclusive");
    assert_eq!(after_client[0]["lifecyclePhase"], "hypothesis");

    let after_ledger = db
        .upsert_self_improvement_proposals(
            "proj-rd-auth",
            &[json!({
                "proposalId": "prop-main-authorless",
                "kind": "lx_experience_draft",
                "deviceClass": "B",
                "category": "skills",
                "recommendationCode": "main_budget",
                "targetLessonPath": ".agent-flow/lessons/lx-main/EXPERIENCE.md",
                "targetSurface": "skills",
                "lessonId": "lx-main",
                "cue": "legacy cue",
                "lesson": "legacy lesson",
                "removeWhen": "legacy rw",
                "provenance": "ledger",
                "modelObserved": "model-v1",
                "authorId": "system:af_retro",
                "evidence": ["ev-ledger"],
            })],
        )
        .expect("ledger upsert promotes authorless row");
    assert_eq!(after_ledger[0]["payload"]["authorId"], "system:af_retro");
    assert!(after_ledger[0]["approvedBy"].is_null());
    assert!(after_ledger[0]["payload"].get("approvedBy").is_none());
    assert_eq!(after_ledger[0]["reviewStatus"], "pending_human_review");
    assert_eq!(after_ledger[0]["lifecyclePhase"], "hypothesis");

    db.upsert_self_improvement_proposals(
        "proj-rd-auth",
        &[json!({
            "proposalId": "prop-human-owned",
            "kind": "lx_experience_draft",
            "deviceClass": "B",
            "category": "skills",
            "recommendationCode": "human_owned_code",
            "targetLessonPath": ".agent-flow/lessons/lx-human/EXPERIENCE.md",
            "targetSurface": "skills",
            "lessonId": "lx-human",
            "cue": "human cue",
            "lesson": "human lesson",
            "removeWhen": "human rw",
            "provenance": "ledger",
            "modelObserved": "model-v1",
            "authorId": "desktop_owner:alice",
            "evidence": ["ev-h1"],
        })],
    )
    .expect("seed human authored row");
    let after_ledger_human = db
        .upsert_self_improvement_proposals(
            "proj-rd-auth",
            &[json!({
                "proposalId": "prop-human-owned",
                "kind": "lx_experience_draft",
                "deviceClass": "B",
                "category": "skills",
                "recommendationCode": "human_owned_code",
                "targetLessonPath": ".agent-flow/lessons/lx-human/EXPERIENCE.md",
                "targetSurface": "skills",
                "lessonId": "lx-human",
                "cue": "human cue",
                "lesson": "human lesson",
                "removeWhen": "human rw",
                "provenance": "ledger",
                "modelObserved": "model-v1",
                "authorId": "system:af_retro",
                "evidence": ["ev-h2"],
            })],
        )
        .expect("ledger refresh preserves existing human author");
    let human_row = after_ledger_human
        .iter()
        .find(|r| r["id"] == "prop-human-owned")
        .expect("human row present");
    assert_eq!(human_row["payload"]["authorId"], "desktop_owner:alice");
}

#[test]
fn r2_patch_invalidation_non_approval_review_clearing_snapshot_guard_and_lesson_defaults() {
    let db = DeskDb::open_in_memory(Some(&migrations_dir())).expect("open db");
    let base_prop = json!({
        "proposalId": "prop-r2-guard",
        "kind": "lx_experience_draft",
        "deviceClass": "B",
        "category": "skills",
        "recommendationCode": "r2_guard_code",
        "targetLessonPath": ".agent-flow/lessons/lx-r2/EXPERIENCE.md",
        "targetSurface": "skills",
        "lessonId": "lx-r2",
        "cue": "When verify fails",
        "lesson": "Initial guidance",
        "removeWhen": "5 clean runs",
        "provenance": "ledger",
        "modelObserved": "model-v1",
        "authorId": "system:af_retro",
        "evidence": ["ev-1"],
    });
    db.upsert_self_improvement_proposals("proj-r2", std::slice::from_ref(&base_prop))
        .expect("seed proposal");

    let approve_record = json!({
        "authorId": "system:af_retro",
        "authenticatedActor": "reviewer-1",
        "reviewerId": "reviewer-1",
        "decision": "approve_draft",
    });
    let approved = db
        .record_proposal_review(
            "proj-r2",
            "prop-r2-guard",
            &approve_record,
            "reviewed",
            None,
        )
        .expect("approve");
    assert_eq!(approved["approvedBy"], "reviewer-1");
    assert_eq!(approved["reviewStatus"], "reviewed");
    assert_eq!(approved["lifecyclePhase"], "verification");

    let patched_lesson = db
        .update_self_improvement_proposal(
            "proj-r2",
            "prop-r2-guard",
            &ProposalAuditUpdate {
                lesson: Some("Modified guidance after approval"),
                actor: Some("owner-1"),
                ..Default::default()
            },
        )
        .expect("patch lesson");
    assert!(patched_lesson["approvedBy"].is_null());
    assert!(patched_lesson["payload"].get("approvedBy").is_none());
    assert_eq!(patched_lesson["reviewStatus"], "pending_human_review");
    assert_eq!(patched_lesson["lifecyclePhase"], "hypothesis");
    assert_eq!(
        patched_lesson["payload"]["reviewHistory"]
            .as_array()
            .expect("history")
            .len(),
        1
    );

    let reapproved_1 = db
        .record_proposal_review(
            "proj-r2",
            "prop-r2-guard",
            &approve_record,
            "reviewed",
            None,
        )
        .expect("reapprove 1");
    assert_eq!(reapproved_1["approvedBy"], "reviewer-1");
    assert_eq!(reapproved_1["lifecyclePhase"], "verification");

    let patched_rw = db
        .update_self_improvement_proposal(
            "proj-r2",
            "prop-r2-guard",
            &ProposalAuditUpdate {
                remove_when: Some("10 clean runs"),
                actor: Some("owner-1"),
                ..Default::default()
            },
        )
        .expect("patch remove_when");
    assert!(patched_rw["approvedBy"].is_null());
    assert_eq!(patched_rw["reviewStatus"], "pending_human_review");
    assert_eq!(patched_rw["lifecyclePhase"], "hypothesis");

    let reapproved_2 = db
        .record_proposal_review(
            "proj-r2",
            "prop-r2-guard",
            &approve_record,
            "reviewed",
            None,
        )
        .expect("reapprove 2");
    assert_eq!(reapproved_2["approvedBy"], "reviewer-1");

    let dismissed = db
        .update_self_improvement_proposal(
            "proj-r2",
            "prop-r2-guard",
            &ProposalAuditUpdate {
                status: Some("dismissed"),
                actor: Some("owner-2"),
                cancel_reason: Some("Paused"),
                ..Default::default()
            },
        )
        .expect("dismiss");
    assert_eq!(dismissed["status"], "dismissed");
    assert!(dismissed["approvedBy"].is_null());
    assert_eq!(dismissed["lifecyclePhase"], "hypothesis");

    let reopened = db
        .update_self_improvement_proposal(
            "proj-r2",
            "prop-r2-guard",
            &ProposalAuditUpdate {
                status: Some("proposed"),
                actor: Some("owner-2"),
                ..Default::default()
            },
        )
        .expect("reopen");
    assert_eq!(reopened["status"], "proposed");
    assert!(reopened["approvedBy"].is_null());
    assert_eq!(reopened["reviewStatus"], "pending_human_review");
    assert_eq!(reopened["lifecyclePhase"], "hypothesis");

    let reapproved_3 = db
        .record_proposal_review(
            "proj-r2",
            "prop-r2-guard",
            &approve_record,
            "reviewed",
            None,
        )
        .expect("reapprove 3");
    assert_eq!(reapproved_3["approvedBy"], "reviewer-1");
    assert_eq!(reapproved_3["lifecyclePhase"], "verification");

    let more_ev = db
        .record_proposal_review(
            "proj-r2",
            "prop-r2-guard",
            &json!({
                "authorId": "system:af_retro",
                "authenticatedActor": "reviewer-2",
                "reviewerId": "reviewer-2",
                "decision": "request_more_evidence",
            }),
            "reviewed",
            None,
        )
        .expect("request more evidence");
    assert!(more_ev["approvedBy"].is_null());
    assert!(more_ev["payload"].get("approvedBy").is_none());
    assert!(more_ev["payload"].get("approvedAt").is_none());
    assert_eq!(more_ev["reviewedBy"], "reviewer-2");
    assert_eq!(more_ev["lifecyclePhase"], "hypothesis");

    let mut refresh_same = base_prop;
    refresh_same["lesson"] = json!("Modified guidance after approval");
    refresh_same["removeWhen"] = json!("10 clean runs");
    refresh_same["evidence"] = json!(["ev-2"]);
    let after_refresh = db
        .upsert_self_improvement_proposals("proj-r2", &[refresh_same])
        .expect("refresh after non-approval");
    assert!(after_refresh[0]["approvedBy"].is_null());
    assert_eq!(after_refresh[0]["reviewStatus"], "pending_human_review");
    assert_eq!(after_refresh[0]["lifecyclePhase"], "hypothesis");

    let reapproved_4 = db
        .record_proposal_review(
            "proj-r2",
            "prop-r2-guard",
            &approve_record,
            "reviewed",
            None,
        )
        .expect("reapprove 4");
    let stale_snapshot_err = db
        .record_proposal_review(
            "proj-r2",
            "prop-r2-guard",
            &json!({
                "authorId": "system:af_retro",
                "authenticatedActor": "reviewer-2",
                "reviewerId": "reviewer-2",
                "decision": "approve_draft",
                "expectedSnapshot": {
                    "updatedAt": "1999-01-01T00:00:00Z",
                    "deviceClass": reapproved_4["deviceClass"],
                    "modelObserved": reapproved_4["modelObserved"],
                    "provenance": "ledger",
                    "authorId": "system:af_retro",
                    "cue": reapproved_4["cue"],
                    "lesson": reapproved_4["lesson"],
                    "removeWhen": reapproved_4["removeWhen"],
                }
            }),
            "reviewed",
            None,
        )
        .expect_err("stale snapshot must be rejected");
    assert!(matches!(
        stale_snapshot_err,
        DbError::Conflict {
            code: "proposal_modified_during_review",
            ..
        }
    ));

    let rejected = db
        .record_proposal_review(
            "proj-r2",
            "prop-r2-guard",
            &json!({
                "authorId": "system:af_retro",
                "authenticatedActor": "reviewer-2",
                "reviewerId": "reviewer-2",
                "decision": "reject",
                "reason": "Not reproducible",
            }),
            "reviewed",
            Some("dismissed"),
        )
        .expect("reject approved proposal");
    assert_eq!(rejected["status"], "dismissed");
    assert!(rejected["approvedBy"].is_null());
    assert!(rejected["payload"].get("approvedBy").is_none());
    assert!(rejected["payload"].get("approvedAt").is_none());
    assert_eq!(rejected["lifecyclePhase"], "hypothesis");

    let inserted_lesson = db
        .upsert_self_improvement_lesson_with_metadata(
            "proj-r2",
            "[rollback] Fresh rollback insert check",
            Some("sess-r2:1"),
            None,
        )
        .expect("insert fresh rollback");
    assert_eq!(inserted_lesson["occurrenceCount"], 1);
    assert_eq!(inserted_lesson["occurrenceCountLowerBound"], false);

    let five_days_ago = (Utc::now() - Duration::days(5)).to_rfc3339();
    let legacy_no_created_text = "[rollback] Legacy row missing createdAt";
    let legacy_no_created_key = normalize_lesson_dedup_key(legacy_no_created_text);
    db.with_write_tx(|tx| {
            tx.execute(
                "INSERT INTO self_improvement_lessons (id, project_id, key, lesson, last_seen_at, removed_at)
                 VALUES ('leg-no-created', 'proj-r2', ?1, ?2, ?3, NULL)",
                params![
                    legacy_no_created_key,
                    json!({ "text": legacy_no_created_text, "sourceRef": "sess-leg:1" }).to_string(),
                    five_days_ago,
                ],
            )?;
            Ok(())
        })
        .expect("seed legacy row without createdAt");
    let upserted_no_created = db
        .upsert_self_improvement_lesson_with_metadata(
            "proj-r2",
            legacy_no_created_text,
            Some("sess-leg:2"),
            None,
        )
        .expect("upsert legacy row missing createdAt");
    assert_eq!(upserted_no_created["createdAt"], five_days_ago);
}
