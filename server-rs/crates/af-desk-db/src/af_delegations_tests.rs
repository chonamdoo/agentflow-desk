#[cfg(test)]
mod tests {
    use crate::af_delegations::*;
    use crate::migrate::DeskDb;
    use crate::write_bots::ConsumeBotApprovalInput;
    use af_desk_db_core::DbError;
    use serde_json::json;

    fn open_mem_db() -> DeskDb {
        DeskDb::open_in_memory(None).expect("open in-memory db")
    }

    #[test]
    fn af_delegation_create_update_and_list_roundtrip() {
        let db = open_mem_db();
        let created = db
            .create_af_delegation(&CreateAfDelegationInput {
                delegation_id: None,
                request_id: "11111111-1111-4111-8111-111111111111".to_string(),
                bot_id: "bot-coder".to_string(),
                run_id: "room:r1:c1".to_string(),
                step_id: "af_delegate:1".to_string(),
                repo_id: "proj-1".to_string(),
                task: "Implement feature X".to_string(),
                taint: false,
                af_run_id: Some("run-af-1".to_string()),
                status: AF_DELEGATION_STATUS_RUNNING.to_string(),
                receipt_json: Some(json!({ "source": "room" })),
            })
            .expect("create delegation");

        assert_eq!(created.af_run_id.as_deref(), Some("run-af-1"));
        assert_eq!(created.status, AF_DELEGATION_STATUS_RUNNING);
        assert_eq!(created.task_sha256.len(), 64);

        let (updated, transitioned) = db
            .update_af_delegation_status(&UpdateAfDelegationStatusInput {
                delegation_id: created.delegation_id.clone(),
                status: AF_DELEGATION_STATUS_NEEDS_YOU.to_string(),
                af_run_id: None,
                run_done_event_sha256: None,
                tamper_verdict_sha256: None,
                receipt_json: Some(json!({ "desired": "done", "branch": "af/run-af-1" })),
            })
            .expect("update delegation");
        assert!(transitioned);
        assert_eq!(updated.status, AF_DELEGATION_STATUS_NEEDS_YOU);
        assert_eq!(updated.af_run_id.as_deref(), Some("run-af-1"));
        assert!(
            db.update_af_delegation_status(&UpdateAfDelegationStatusInput {
                delegation_id: created.delegation_id.clone(),
                status: AF_DELEGATION_STATUS_DONE_VERIFIED.to_string(),
                af_run_id: None,
                run_done_event_sha256: None,
                tamper_verdict_sha256: None,
                receipt_json: None,
            })
            .is_err()
        );
        assert_eq!(
            updated
                .receipt_json
                .as_ref()
                .and_then(|v| v["branch"].as_str()),
            Some("af/run-af-1")
        );

        let (_, failed_transition) = db
            .update_af_delegation_status(&UpdateAfDelegationStatusInput {
                delegation_id: created.delegation_id.clone(),
                status: AF_DELEGATION_STATUS_FAILED.to_string(),
                af_run_id: None,
                run_done_event_sha256: None,
                tamper_verdict_sha256: None,
                receipt_json: None,
            })
            .expect("fail transition");
        assert!(failed_transition);
        let (after_terminal, transitioned_again) = db
            .update_af_delegation_status(&UpdateAfDelegationStatusInput {
                delegation_id: created.delegation_id.clone(),
                status: AF_DELEGATION_STATUS_RUNNING.to_string(),
                af_run_id: None,
                run_done_event_sha256: None,
                tamper_verdict_sha256: None,
                receipt_json: None,
            })
            .expect("terminal status stays immutable");
        assert!(!transitioned_again);
        assert_eq!(after_terminal.status, AF_DELEGATION_STATUS_FAILED);

        let listed = db
            .list_af_delegations(Some("proj-1"), Some("bot-coder"))
            .expect("list delegations");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].delegation_id, created.delegation_id);
    }

    #[test]
    fn delegation_approval_consumption_requires_every_binding_value() {
        let db =
            DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir())).expect("open db");
        db.create_bot(&json!({
            "botId": "bot-bind",
            "slug": "bot-bind",
            "displayName": "Bind",
            "kind": "specialist",
            "role": "coding"
        }))
        .expect("create bot");
        let payload = af_delegate_payload_sha256("proj-bind", "task");
        let created = db
            .create_bot_approval_bound(crate::write_bots::CreateBotApprovalBoundInput {
                bot_id: "bot-bind",
                run_id: "run-bind",
                action_id: "step-bind",
                action_class: "af_delegate",
                reversible: false,
                tainted: false,
                payload_sha256: &payload,
                ttl_sec: 600,
                channel: None,
            })
            .expect("create approval");
        let approval_id = created["approvalId"].as_str().expect("id").to_string();
        let epoch = created["policyEpoch"].as_i64().expect("epoch");
        db.approve_bot_approval_only("bot-bind", &approval_id, "local-human")
            .expect("approve");
        let attempt =
            |run: Option<&str>, step: Option<&str>, sha: Option<&str>, ep: Option<i64>| {
                db.with_conn(|conn| {
                    crate::write::with_write_tx(conn, |tx| {
                        DeskDb::consume_bot_approval_on_tx(
                            tx,
                            &ConsumeBotApprovalInput {
                                bot_id: "bot-bind",
                                approval_id: &approval_id,
                                decision: "approve",
                                run_id: run,
                                step_id: step,
                                expected_payload_sha256: sha,
                                expected_policy_epoch: ep,
                                channel: None,
                                actor: "local-human",
                            },
                            None,
                            true,
                        )
                    })
                })
            };
        for (run, step, sha, ep) in [
            (None, Some("step-bind"), Some(payload.as_str()), Some(epoch)),
            (Some("run-bind"), None, Some(payload.as_str()), Some(epoch)),
            (Some("run-bind"), Some("step-bind"), None, Some(epoch)),
            (
                Some("run-bind"),
                Some("step-bind"),
                Some(payload.as_str()),
                None,
            ),
        ] {
            let err = attempt(run, step, sha, ep).expect_err("incomplete binding");
            assert!(
                matches!(
                    err,
                    DbError::InvalidInput {
                        code: "approval_binding_incomplete",
                        ..
                    }
                ),
                "{err:?}"
            );
        }
        let status: String = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT status FROM bot_approvals WHERE approval_id = ?1",
                    [&approval_id],
                    |r| r.get(0),
                )
                .map_err(DbError::from)
            })
            .expect("status");
        assert_eq!(status, "approved");
        attempt(
            Some("run-bind"),
            Some("step-bind"),
            Some(payload.as_str()),
            Some(epoch),
        )
        .expect("complete binding")
        .expect("consumed");
    }

    #[test]
    fn append_bot_chat_notice_message_persists_completed_assistant_note() {
        let db = open_mem_db();
        let bot = db
            .create_bot(&json!({
                "botId": "bot-notice-1",
                "slug": "coder",
                "displayName": "코더",
                "role": "coding"
            }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("bot id");
        let msg = db
            .append_bot_chat_notice_message(
                bot_id,
                Some("conv-custom-1"),
                "코딩 위임 완료 (run-42)",
                Some("run-42"),
                Some("proj-1"),
            )
            .expect("append notice");
        assert_eq!(msg["conversationId"], "conv-custom-1");
        assert_eq!(msg["phase"], "done");
        assert_eq!(msg["linkedRunId"], "run-42");

        let items = db
            .list_bot_chat_messages(bot_id, Some("conv-custom-1"))
            .expect("list messages");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["content"], "코딩 위임 완료 (run-42)");
    }

    #[test]
    fn c56_delegation_rejects_pending_regression_and_foreign_run_or_seal_hijack() {
        let db =
            DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir())).expect("open db");
        let created = db
            .create_af_delegation(&CreateAfDelegationInput {
                delegation_id: Some("del-c56-owned".to_string()),
                request_id: "55555555-5555-4555-8555-555555555555".to_string(),
                bot_id: "bot-c56".to_string(),
                run_id: "bot:bot-c56:step-owned".to_string(),
                step_id: "step-owned".to_string(),
                repo_id: "proj-owned".to_string(),
                task: "Owned independent coding task".to_string(),
                taint: false,
                af_run_id: Some("af-run-owned".to_string()),
                status: AF_DELEGATION_STATUS_RUNNING.to_string(),
                receipt_json: None,
            })
            .expect("create owned delegation");

        let revert_err = db
            .update_af_delegation_status(&UpdateAfDelegationStatusInput {
                delegation_id: created.delegation_id.clone(),
                status: AF_DELEGATION_STATUS_PENDING.to_string(),
                af_run_id: None,
                run_done_event_sha256: None,
                tamper_verdict_sha256: None,
                receipt_json: None,
            })
            .expect_err("cannot revert running delegation to pending");
        assert!(matches!(
            revert_err,
            DbError::Conflict {
                code: "invalid_af_delegation_transition",
                ..
            }
        ));

        let foreign_run_err = db
            .update_af_delegation_status(&UpdateAfDelegationStatusInput {
                delegation_id: created.delegation_id.clone(),
                status: AF_DELEGATION_STATUS_NEEDS_YOU.to_string(),
                af_run_id: Some("af-run-foreign".to_string()),
                run_done_event_sha256: None,
                tamper_verdict_sha256: None,
                receipt_json: None,
            })
            .expect_err("cannot overwrite bound af_run_id");
        assert!(matches!(
            foreign_run_err,
            DbError::Conflict {
                code: "af_delegation_run_mismatch",
                ..
            }
        ));

        let valid_seal = AfRunSeal {
            step_id: "step-owned".to_string(),
            af_run_id: "af-run-owned".to_string(),
            repo_id: "proj-owned".to_string(),
            head_commit_sha: "1".repeat(40),
            run_done_event_sha256: "2".repeat(64),
            tamper_verdict_sha256: "3".repeat(64),
            scope_exec_output_sha256: "4".repeat(64),
            composite_artifact_sha256: "5".repeat(64),
            artifact_sha256: "6".repeat(64),
        };

        for (label, bad_seal, expected_code) in [
            (
                "foreign repo",
                AfRunSeal {
                    repo_id: "proj-other".to_string(),
                    ..valid_seal.clone()
                },
                "af_delegation_seal_mismatch",
            ),
            (
                "foreign step",
                AfRunSeal {
                    step_id: "step-other".to_string(),
                    ..valid_seal.clone()
                },
                "af_delegation_seal_mismatch",
            ),
            (
                "foreign af_run_id",
                AfRunSeal {
                    af_run_id: "af-run-other".to_string(),
                    ..valid_seal.clone()
                },
                "af_delegation_run_mismatch",
            ),
            (
                "empty hash",
                AfRunSeal {
                    run_done_event_sha256: "   ".to_string(),
                    ..valid_seal.clone()
                },
                "invalid_af_run_seal",
            ),
        ] {
            let err = db
                .complete_af_delegation_verified(&AfDelegationCompletion {
                    delegation_id: created.delegation_id.clone(),
                    receipt_json: json!({ "case": label }),
                    seal: bad_seal,
                })
                .expect_err(label);
            match err {
                DbError::Conflict { code, .. } | DbError::InvalidInput { code, .. } => {
                    assert_eq!(code, expected_code, "{label}");
                }
                other => panic!("{label}: unexpected {other:?}"),
            }
            assert!(
                db.get_af_run_seal(&created.delegation_id)
                    .expect("seal check")
                    .is_none(),
                "{label} must not persist a seal"
            );
        }

        let (done, transitioned) = db
            .complete_af_delegation_verified(&AfDelegationCompletion {
                delegation_id: created.delegation_id.clone(),
                receipt_json: json!({ "verified": true }),
                seal: valid_seal.clone(),
            })
            .expect("matching seal completes");
        assert!(transitioned);
        assert_eq!(done.status, AF_DELEGATION_STATUS_DONE_VERIFIED);
        assert_eq!(
            db.get_af_run_seal(&created.delegation_id)
                .expect("read seal"),
            Some(valid_seal)
        );
    }

    #[test]
    fn c56_submit_delegation_rejects_inactive_bot_without_consuming_approval() {
        let db =
            DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir())).expect("open db");
        db.create_project(&json!({
            "id": "proj-c56",
            "name": "C56 Project",
            "path": "/tmp/proj-c56-coding",
            "projectMode": "coding"
        }))
        .expect("create project");
        db.create_bot(&json!({
            "botId": "bot-c56-paused",
            "slug": "bot-c56-paused",
            "displayName": "Paused Coder",
            "kind": "specialist",
            "role": "coding"
        }))
        .expect("create bot");
        let payload = af_delegate_payload_sha256("proj-c56", "independent task");
        let run_id = "bot:bot-c56-paused:step-c56-1";
        let step_id = "step-c56-1";
        let created_approval = db
            .create_bot_approval_bound(crate::write_bots::CreateBotApprovalBoundInput {
                bot_id: "bot-c56-paused",
                run_id,
                action_id: step_id,
                action_class: "af_delegate",
                reversible: false,
                tainted: false,
                payload_sha256: &payload,
                ttl_sec: 600,
                channel: None,
            })
            .expect("create approval");
        let approval_id = created_approval["approvalId"]
            .as_str()
            .expect("approval id")
            .to_string();
        let policy_epoch = created_approval["policyEpoch"].as_i64().expect("epoch");
        db.approve_bot_approval_only("bot-c56-paused", &approval_id, "local-human")
            .expect("approve");
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE bots SET state = 'paused' WHERE bot_id = 'bot-c56-paused'",
                [],
            )?;
            Ok(())
        })
        .expect("pause bot");

        let input = CreateAfDelegationInput {
            delegation_id: None,
            request_id: af_protocol::af_delegation_request_id(run_id, step_id),
            bot_id: "bot-c56-paused".to_string(),
            run_id: run_id.to_string(),
            step_id: step_id.to_string(),
            repo_id: "proj-c56".to_string(),
            task: "independent task".to_string(),
            taint: false,
            af_run_id: None,
            status: AF_DELEGATION_STATUS_PENDING.to_string(),
            receipt_json: None,
        };
        let consume = AfDelegationApprovalConsume {
            approval_id: approval_id.clone(),
            actor: "local-human".to_string(),
            payload_sha256: payload,
            policy_epoch,
            allow_pending_improvement: false,
            expected_head_sha: None,
        };
        let err = db
            .submit_af_delegation(&input, &json!({ "startBody": {} }), Some(&consume))
            .expect_err("paused bot must not submit delegation");
        assert!(matches!(
            err,
            DbError::Conflict {
                code: "bot_not_active",
                ..
            }
        ));
        assert!(
            db.list_af_delegations(Some("proj-c56"), Some("bot-c56-paused"))
                .expect("list")
                .is_empty()
        );
        let consumed_at: Option<i64> = db
            .with_conn(|conn| {
                conn.query_row(
                    "SELECT consumed_at FROM bot_approvals WHERE approval_id = ?1",
                    [&approval_id],
                    |r| r.get(0),
                )
                .map_err(DbError::from)
            })
            .expect("read approval");
        assert!(
            consumed_at.is_none(),
            "paused bot refusal must not consume approval"
        );

        db.with_conn(|conn| {
            conn.execute(
                "UPDATE bots SET state = 'active' WHERE bot_id = 'bot-c56-paused'",
                [],
            )?;
            Ok(())
        })
        .expect("resume bot");
        let submitted = db
            .submit_af_delegation(&input, &json!({ "startBody": {} }), Some(&consume))
            .expect("active bot submits once");
        assert_eq!(submitted.status, AF_DELEGATION_STATUS_PENDING);
        assert_eq!(
            db.list_af_delegations(Some("proj-c56"), Some("bot-c56-paused"))
                .expect("list after")
                .len(),
            1
        );
    }

    #[test]
    fn c56_append_notice_enforces_owner_and_purge_boundaries() {
        let db =
            DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir())).expect("open db");
        for (bot_id, slug) in [("bot-owner-a", "owner-a"), ("bot-owner-b", "owner-b")] {
            db.create_bot(&json!({
                "botId": bot_id,
                "slug": slug,
                "displayName": slug,
                "role": "coding"
            }))
            .expect("create bot");
        }
        db.append_bot_chat_notice_message(
            "bot-owner-a",
            Some("conv-owner-a"),
            "owned notice",
            Some("run-owned-1"),
            Some("proj-1"),
        )
        .expect("owner writes notice");
        let cross_owner = db
            .append_bot_chat_notice_message(
                "bot-owner-b",
                Some("conv-owner-a"),
                "foreign notice",
                Some("run-foreign-1"),
                Some("proj-1"),
            )
            .expect_err("foreign bot cannot write into another bot conversation");
        assert!(matches!(
            cross_owner,
            DbError::Conflict {
                code: "bot_conversation_mismatch",
                ..
            }
        ));
        assert_eq!(
            db.list_bot_chat_messages("bot-owner-a", Some("conv-owner-a"))
                .expect("list")
                .len(),
            1
        );
        db.enqueue_history_purge("bot_conversation", "conv-owner-a")
            .expect("enqueue purge");
        let purged_err = db
            .append_bot_chat_notice_message(
                "bot-owner-a",
                Some("conv-owner-a"),
                "post-purge notice",
                Some("run-owned-2"),
                Some("proj-1"),
            )
            .expect_err("purging conversation rejects late notice");
        assert!(matches!(
            purged_err,
            DbError::NotFound {
                code: "conversation_not_found",
                ..
            }
        ));
    }

    #[test]
    fn submit_af_delegation_fails_closed_for_missing_and_mixed_projects() {
        let dir =
            std::env::temp_dir().join(format!("af-del-mixed-test-{}", crate::write::new_uuid()));
        let mixed_dir = dir.join("mixed");
        std::fs::create_dir_all(mixed_dir.join("src")).expect("mkdir src");
        std::fs::write(mixed_dir.join("src/lib.rs"), "pub fn ok() {}\n").expect("write lib");

        let db =
            DeskDb::open_in_memory(Some(&crate::test_support::migrations_dir())).expect("open db");
        db.create_bot(&json!({
            "botId": "bot-scope-check",
            "slug": "bot-scope-check",
            "displayName": "Scope Bot",
            "kind": "specialist",
            "role": "coding"
        }))
        .expect("create bot");
        let missing_run = "bot:bot-scope-check:step-missing";
        let missing_step = "step-missing";
        let missing_err = db
            .submit_af_delegation(
                &CreateAfDelegationInput {
                    delegation_id: None,
                    request_id: af_protocol::af_delegation_request_id(missing_run, missing_step),
                    bot_id: "bot-scope-check".to_string(),
                    run_id: missing_run.to_string(),
                    step_id: missing_step.to_string(),
                    repo_id: "proj-does-not-exist".to_string(),
                    task: "Missing project".to_string(),
                    taint: false,
                    af_run_id: None,
                    status: AF_DELEGATION_STATUS_PENDING.to_string(),
                    receipt_json: None,
                },
                &json!({ "startBody": {} }),
                None,
            )
            .expect_err("missing project must fail closed");
        assert!(matches!(
            missing_err,
            DbError::NotFound {
                code: "project_not_found",
                ..
            }
        ));

        db.create_project(&json!({
            "id": "proj-mixed-del",
            "name": "Mixed",
            "path": mixed_dir,
            "projectMode": "mixed",
            "codeScopeGlobs": ["src/**"]
        }))
        .expect("create mixed project");
        let mixed_run = "bot:bot-scope-check:step-mixed";
        let mixed_step = "step-mixed";
        let mixed_err = db
            .submit_af_delegation(
                &CreateAfDelegationInput {
                    delegation_id: None,
                    request_id: af_protocol::af_delegation_request_id(mixed_run, mixed_step),
                    bot_id: "bot-scope-check".to_string(),
                    run_id: mixed_run.to_string(),
                    step_id: mixed_step.to_string(),
                    repo_id: "proj-mixed-del".to_string(),
                    task: "In-scope but unenforceable".to_string(),
                    taint: false,
                    af_run_id: None,
                    status: AF_DELEGATION_STATUS_PENDING.to_string(),
                    receipt_json: None,
                },
                &json!({ "startBody": {}, "targetPaths": ["src/lib.rs"] }),
                None,
            )
            .expect_err("mixed delegation must fail closed as unenforceable");
        assert!(matches!(
            mixed_err,
            DbError::Forbidden {
                code: "mixed_scope_unenforceable",
                ..
            }
        ));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
