#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::PathBuf;
    use std::sync::{Arc, Barrier};
    use std::thread;
    use std::time::{SystemTime, UNIX_EPOCH};

    use af_desk_db::channel_tickets::RecordSignedWebhookDeliveryInput;
    use af_desk_db::migrate::DeskDb;
    use af_desk_db::workflow_routine_webhook::*;
    use af_desk_db::write::now_millis;
    use af_desk_db::write::sha256_lower_hex;
    use af_desk_db_core::DbError;
    use rusqlite::params;
    use serde_json::{Value, json};

    fn temp_db_path(label: &str) -> (PathBuf, PathBuf) {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "af-w2-g5-62-{label}-{}-{nanos}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        let path = dir.join("agentflow.db");
        (dir, path)
    }

    fn seed_bot(db: &DeskDb, bot_id: &str) {
        let now = now_millis();
        let soul_sha = sha256_lower_hex(bot_id.as_bytes());
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO bots (bot_id, slug, display_name, kind, role, soul_sha256, state, policy_epoch, created_at, updated_at) \
                 VALUES (?1, ?1, ?1, 'specialist', 'assistant', ?2, 'active', 1, ?3, ?3)",
                params![bot_id, soul_sha, now],
            )?;
            Ok(())
        })
        .expect("seed bot");
    }

    fn seed_connector_and_binding(db: &DeskDb, bot_id: &str, connector_id: &str) {
        let now = now_millis();
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO external_connectors \
                 (id, kind, label, transport_mode, state, vault_ref, config_json_nonsecret, cursor_json, allowlist_json, created_at, updated_at) \
                 VALUES (?1, 'slack', 'Slack Test', 'webhook', 'connected', 'vault:connector.slack.test', '{}', '{}', '{}', ?2, ?2)",
                params![connector_id, now],
            )?;
            conn.execute(
                "INSERT INTO bot_channel_bindings (bot_id, connector_id, mode, owner_only_chat, allowlist_json, created_at, updated_at) \
                 VALUES (?1, ?2, 'owner_chat', 1, '{}', ?3, ?3)",
                params![bot_id, connector_id, now],
            )?;
            Ok(())
        })
        .expect("seed connector and binding");
    }

    fn seed_review_approval(
        db: &DeskDb,
        bot_id: &str,
        run_id: &str,
        handoff_id: &str,
        approval_id: &str,
        now: i64,
    ) {
        let sha = sha256_lower_hex(format!("{run_id}:{handoff_id}").as_bytes());
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO bot_approvals \
                 (approval_id, bot_id, run_id, action_id, action_class, reversible, tainted, \
                  payload_sha256, policy_epoch, status, created_at, expires_at, approved_at, approved_by) \
                 VALUES (?1, ?2, ?3, ?4, 'deliverable_signoff', 0, 0, ?5, 1, 'approved', ?6, ?7, ?6, 'owner')",
                params![
                    approval_id,
                    bot_id,
                    run_id,
                    handoff_id,
                    sha,
                    now,
                    now + 600_000
                ],
            )?;
            Ok(())
        })
        .expect("seed review approval");
    }

    fn start_single_step_workflow(
        db: &DeskDb,
        bot_id: &str,
        wf_id: &str,
        run_id: &str,
        step: Value,
    ) -> (String, i64) {
        let def = json!({
            "workflowId": wf_id,
            "name": "Test Workflow",
            "enabled": true,
            "steps": [step],
        });
        db.create_bot_workflow_definition(bot_id, &def)
            .expect("create workflow def");
        let started = db
            .start_bot_workflow_run_with_delegate_af(
                bot_id,
                wf_id,
                &json!({ "workflowRunId": run_id, "initialState": { "seed": 1 } }),
            )
            .expect("start workflow run");
        let pending = &started["outcome"]["pendingHandoff"];
        (
            pending["handoffId"]
                .as_str()
                .expect("handoffId")
                .to_string(),
            pending["generation"].as_i64().expect("generation"),
        )
    }

    #[test]
    fn ai_handoff_claim_finish_persists_verified_result_and_state_sha() {
        let db = DeskDb::open_in_memory(None).expect("open db");
        seed_bot(&db, "bot-ai");
        let (handoff_id, generation) = start_single_step_workflow(
            &db,
            "bot-ai",
            "wf-ai",
            "wfr-ai",
            json!({
                "stepName": "Summarize",
                "kind": "ai",
                "goalPrompt": "Summarize input",
                "outputKey": "summaryOut"
            }),
        );
        let now = now_millis();
        let claimed = db
            .claim_workflow_model_handoff(&ClaimWorkflowModelHandoffInput {
                workflow_run_id: "wfr-ai".into(),
                handoff_id: handoff_id.clone(),
                generation,
                lease_owner: "worker-a".into(),
                lease_ttl_ms: 60_000,
                owner_approval_id: None,
                review_payload_sha256: None,
                now_ms: now,
            })
            .expect("claim ai handoff");
        assert_eq!(claimed.claim.kind, ModelHandoffKind::Ai);
        assert_eq!(claimed.output_key.as_deref(), Some("summaryOut"));

        let finished = db
            .finish_workflow_model_handoff(&FinishWorkflowModelHandoffInput {
                claim_id: claimed.claim.claim_id.clone(),
                workflow_run_id: "wfr-ai".into(),
                handoff_id,
                generation,
                kind: ModelHandoffKind::Ai,
                lease_owner: "worker-a".into(),
                verdict: None,
                summary: "Summary complete".into(),
                findings: vec![],
                output: json!({ "bullets": ["ok"] }),
                allow_delegate_af_handoff: false,
                now_ms: now + 50,
            })
            .expect("finish ai handoff");
        let FinishWorkflowModelHandoffOutcome::Succeeded {
            claim,
            workflow_run,
        } = finished
        else {
            panic!("expected Succeeded");
        };
        assert_eq!(claim.status, "succeeded");
        assert_eq!(workflow_run["status"], "SUCCEEDED");
        assert_eq!(workflow_run["completedSteps"], 1);
        let raw_state = workflow_run["stateJson"].as_str().expect("stateJson");
        let stored_sha = workflow_run["stateSha256"].as_str().expect("stateSha256");
        assert_eq!(sha256_lower_hex(raw_state.as_bytes()), stored_sha);
        let parsed: Value = serde_json::from_str(raw_state).expect("parse stateJson");
        assert_eq!(parsed["summaryOut"]["output"]["bullets"][0], "ok");
        assert_eq!(parsed["summaryOut"]["generation"], generation);
    }

    #[test]
    fn review_handoff_requires_owner_approval_and_routes_verdicts() {
        let db = DeskDb::open_in_memory(None).expect("open db");
        seed_bot(&db, "bot-rev");
        let now = now_millis();

        let (h_pass, g_pass) = start_single_step_workflow(
            &db,
            "bot-rev",
            "wf-rev-pass",
            "wfr-rev-pass",
            json!({
                "stepName": "ReviewPass",
                "kind": "review",
                "goalPrompt": "Review work",
                "outputKey": "reviewOut"
            }),
        );
        let err = db
            .claim_workflow_model_handoff(&ClaimWorkflowModelHandoffInput {
                workflow_run_id: "wfr-rev-pass".into(),
                handoff_id: h_pass.clone(),
                generation: g_pass,
                lease_owner: "worker-r".into(),
                lease_ttl_ms: 60_000,
                owner_approval_id: None,
                review_payload_sha256: None,
                now_ms: now,
            })
            .expect_err("review without owner approval must fail");
        assert!(matches!(
            err,
            DbError::Forbidden {
                code: "review_owner_approval_required",
                ..
            }
        ));

        seed_review_approval(&db, "bot-rev", "wfr-rev-pass", &h_pass, "appr-pass", now);
        let claimed = db
            .claim_workflow_model_handoff(&ClaimWorkflowModelHandoffInput {
                workflow_run_id: "wfr-rev-pass".into(),
                handoff_id: h_pass.clone(),
                generation: g_pass,
                lease_owner: "worker-r".into(),
                lease_ttl_ms: 60_000,
                owner_approval_id: Some("appr-pass".into()),
                review_payload_sha256: None,
                now_ms: now,
            })
            .expect("approved review claim succeeds");
        let out = db
            .finish_workflow_model_handoff(&FinishWorkflowModelHandoffInput {
                claim_id: claimed.claim.claim_id,
                workflow_run_id: "wfr-rev-pass".into(),
                handoff_id: h_pass,
                generation: g_pass,
                kind: ModelHandoffKind::Review,
                lease_owner: "worker-r".into(),
                verdict: Some(ModelHandoffReviewVerdict::Pass),
                summary: "Approved".into(),
                findings: vec![],
                output: json!({ "checked": true }),
                allow_delegate_af_handoff: false,
                now_ms: now + 10,
            })
            .expect("review pass succeeds");
        assert!(matches!(
            out,
            FinishWorkflowModelHandoffOutcome::Succeeded { .. }
        ));

        for (suffix, verdict) in [
            ("changes", ModelHandoffReviewVerdict::ChangesRequested),
            ("blocked", ModelHandoffReviewVerdict::Blocked),
        ] {
            let wf_id = format!("wf-rev-{suffix}");
            let run_id = format!("wfr-rev-{suffix}");
            let appr_id = format!("appr-{suffix}");
            let (hid, generation) = start_single_step_workflow(
                &db,
                "bot-rev",
                &wf_id,
                &run_id,
                json!({
                    "stepName": "ReviewGate",
                    "kind": "review",
                    "goalPrompt": "Check constraints",
                    "outputKey": "reviewOut"
                }),
            );
            seed_review_approval(&db, "bot-rev", &run_id, &hid, &appr_id, now);
            let c = db
                .claim_workflow_model_handoff(&ClaimWorkflowModelHandoffInput {
                    workflow_run_id: run_id.clone(),
                    handoff_id: hid.clone(),
                    generation,
                    lease_owner: "worker-r".into(),
                    lease_ttl_ms: 60_000,
                    owner_approval_id: Some(appr_id),
                    review_payload_sha256: None,
                    now_ms: now,
                })
                .expect("claim review");
            let res = db
                .finish_workflow_model_handoff(&FinishWorkflowModelHandoffInput {
                    claim_id: c.claim.claim_id,
                    workflow_run_id: run_id,
                    handoff_id: hid,
                    generation,
                    kind: ModelHandoffKind::Review,
                    lease_owner: "worker-r".into(),
                    verdict: Some(verdict),
                    summary: "Needs owner attention".into(),
                    findings: vec![json!({ "severity": "high" })],
                    output: json!({}),
                    allow_delegate_af_handoff: false,
                    now_ms: now + 10,
                })
                .expect("finish non-pass review");
            let FinishWorkflowModelHandoffOutcome::NeedsYou {
                claim,
                workflow_run,
            } = res
            else {
                panic!("expected NeedsYou for {suffix}");
            };
            assert_eq!(claim.status, "needs_you");
            assert_eq!(claim.verdict.as_deref(), Some(verdict.as_str()));
            assert_eq!(workflow_run["status"], "NEEDS_YOU");
            assert_eq!(workflow_run["completedSteps"], 0);
            assert_eq!(workflow_run["currentStepIndex"], 0);
        }
    }

    #[test]
    fn delegate_af_rejected_at_api_and_db_constraint_and_concurrent_double_claim() {
        let (dir, db_path) = temp_db_path("race");
        let db = DeskDb::open(&db_path, None).expect("open file db");
        seed_bot(&db, "bot-b10");
        let now = now_millis();

        let (del_hid, del_gen) = start_single_step_workflow(
            &db,
            "bot-b10",
            "wf-del",
            "wfr-del",
            json!({
                "stepName": "Delegate",
                "kind": "delegate_af",
                "repoId": "repo-1",
                "taskSummary": "Fix bug",
                "outputKey": "delOut"
            }),
        );
        let err = db
            .claim_workflow_model_handoff(&ClaimWorkflowModelHandoffInput {
                workflow_run_id: "wfr-del".into(),
                handoff_id: del_hid.clone(),
                generation: del_gen,
                lease_owner: "worker-x".into(),
                lease_ttl_ms: 60_000,
                owner_approval_id: None,
                review_payload_sha256: None,
                now_ms: now,
            })
            .expect_err("delegate_af must be forbidden");
        assert!(matches!(
            err,
            DbError::Forbidden {
                code: "workflow_model_handoff_kind_forbidden",
                ..
            }
        ));

        let sha = sha256_lower_hex(b"dummy");
        db.with_conn(|conn| {
            let sql_err = conn.execute(
                "INSERT INTO workflow_model_handoff_claims \
                 (claim_id,workflow_run_id,step_index,generation,handoff_id,kind,\
                  definition_sha256,state_sha256_at_claim,policy_epoch,owner_approval_id,\
                  lease_owner,lease_expires_at,status,verdict,result_json,error_code,\
                  claimed_at,completed_at,updated_at) \
                 VALUES ('bad','wfr-del',0,?1,?2,'delegate_af',?3,?3,1,NULL,'w',?4,'claimed',NULL,NULL,NULL,?5,NULL,?5)",
                params![del_gen, del_hid, sha, now + 60_000, now],
            );
            assert!(sql_err.is_err(), "DB CHECK must reject delegate_af");
            Ok(())
        })
        .expect("raw sql check");

        let (ai_hid, ai_gen) = start_single_step_workflow(
            &db,
            "bot-b10",
            "wf-race",
            "wfr-race",
            json!({
                "stepName": "RaceAI",
                "kind": "ai",
                "goalPrompt": "Race test",
                "outputKey": "out"
            }),
        );
        drop(db);

        let barrier = Arc::new(Barrier::new(2));
        let mut handles = Vec::new();
        for idx in 0..2 {
            let path = db_path.clone();
            let hid = ai_hid.clone();
            let b = Arc::clone(&barrier);
            handles.push(thread::spawn(move || {
                let conn_db = DeskDb::open(&path, None).expect("open conn");
                b.wait();
                conn_db.claim_workflow_model_handoff(&ClaimWorkflowModelHandoffInput {
                    workflow_run_id: "wfr-race".into(),
                    handoff_id: hid,
                    generation: ai_gen,
                    lease_owner: format!("worker-{idx}"),
                    lease_ttl_ms: 60_000,
                    owner_approval_id: None,
                    review_payload_sha256: None,
                    now_ms: now,
                })
            }));
        }
        let results: Vec<_> = handles
            .into_iter()
            .map(|h| h.join().expect("join"))
            .collect();
        let winners = results.iter().filter(|r| r.is_ok()).count();
        let conflicts = results
            .iter()
            .filter(|r| {
                matches!(
                    r,
                    Err(DbError::Conflict {
                        code: "workflow_model_handoff_already_claimed",
                        ..
                    })
                )
            })
            .count();
        assert_eq!(winners, 1);
        assert_eq!(conflicts, 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_state_and_replaced_definition_and_fail_recovery_are_enforced() {
        let db = DeskDb::open_in_memory(None).expect("open db");
        seed_bot(&db, "bot-sec");
        let now = now_millis();

        let (h_corrupt, g_corrupt) = start_single_step_workflow(
            &db,
            "bot-sec",
            "wf-corrupt",
            "wfr-corrupt",
            json!({ "stepName": "S1", "kind": "ai", "goalPrompt": "g", "outputKey": "o" }),
        );
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE workflow_runs SET state_json='{\"tampered\":true}' WHERE workflow_run_id='wfr-corrupt'",
                [],
            )?;
            Ok(())
        })
        .expect("corrupt state");
        let err = db
            .claim_workflow_model_handoff(&ClaimWorkflowModelHandoffInput {
                workflow_run_id: "wfr-corrupt".into(),
                handoff_id: h_corrupt,
                generation: g_corrupt,
                lease_owner: "w".into(),
                lease_ttl_ms: 60_000,
                owner_approval_id: None,
                review_payload_sha256: None,
                now_ms: now,
            })
            .expect_err("corrupt state_sha256 must fail");
        assert!(matches!(
            err,
            DbError::Conflict {
                code: "workflow_state_conflict",
                ..
            }
        ));

        let (h_def, g_def) = start_single_step_workflow(
            &db,
            "bot-sec",
            "wf-def",
            "wfr-def",
            json!({ "stepName": "S1", "kind": "ai", "goalPrompt": "g", "outputKey": "o" }),
        );
        db.update_bot_workflow_definition(
            "bot-sec",
            "wf-def",
            &json!({
                "steps": [{ "stepName": "S1Changed", "kind": "ai", "goalPrompt": "g2", "outputKey": "o" }]
            }),
        )
        .expect("update def");
        let err = db
            .claim_workflow_model_handoff(&ClaimWorkflowModelHandoffInput {
                workflow_run_id: "wfr-def".into(),
                handoff_id: h_def,
                generation: g_def,
                lease_owner: "w".into(),
                lease_ttl_ms: 60_000,
                owner_approval_id: None,
                review_payload_sha256: None,
                now_ms: now,
            })
            .expect_err("replaced definition must fail");
        assert!(matches!(err, DbError::Conflict { .. }));

        let (h_rec, g_rec) = start_single_step_workflow(
            &db,
            "bot-sec",
            "wf-rec",
            "wfr-rec",
            json!({ "stepName": "S1", "kind": "ai", "goalPrompt": "g", "outputKey": "o" }),
        );
        let claimed = db
            .claim_workflow_model_handoff(&ClaimWorkflowModelHandoffInput {
                workflow_run_id: "wfr-rec".into(),
                handoff_id: h_rec,
                generation: g_rec,
                lease_owner: "dead-worker".into(),
                lease_ttl_ms: 5_000,
                owner_approval_id: None,
                review_payload_sha256: None,
                now_ms: now,
            })
            .expect("claim for recovery");
        let list = db
            .list_recoverable_workflow_model_handoffs(Some(now + 10_000), 10)
            .expect("list recoverable");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].claim_id, claimed.claim.claim_id);

        let recovered = db
            .fail_workflow_model_handoff(&FailWorkflowModelHandoffInput {
                claim_id: claimed.claim.claim_id,
                lease_owner: "recovery-daemon".into(),
                error_code: "lease_expired_uncertain_dispatch".into(),
                uncertain_dispatch: true,
                is_recovery: true,
                now_ms: now + 10_000,
            })
            .expect("recover uncertain dispatch to needs_you");
        assert_eq!(recovered.status, "needs_you");
        let empty = db
            .list_recoverable_workflow_model_handoffs(Some(now + 20_000), 10)
            .expect("list empty after recovery");
        assert!(empty.is_empty());
        let run = db
            .with_conn(|conn| load_workflow_run_json_on_conn(conn, "wfr-rec"))
            .expect("load run");
        assert_eq!(run["status"], "NEEDS_YOU");
    }

    #[test]
    fn trigger_dedup_persists_and_blocks_self_trigger_loops() {
        let db = DeskDb::open_in_memory(None).expect("open db");
        seed_bot(&db, "bot-trig");
        let now = now_millis();
        start_single_step_workflow(
            &db,
            "bot-trig",
            "wf-trig",
            "wfr-origin",
            json!({ "stepName": "S1", "kind": "ai", "goalPrompt": "g", "outputKey": "o" }),
        );

        let first = db
            .try_claim_workflow_trigger_firing(&ClaimWorkflowTriggerInput {
                workflow_id: "wf-trig".into(),
                workflow_version: 1,
                trigger_kind: WorkflowTriggerKind::Schedule,
                dedup_key: "v1:2026-12-22T01:00:00Z".into(),
                bot_id: "bot-trig".into(),
                origin_workflow_run_id: None,
                claimed_workflow_run_id: Some("wfr-sched-1".into()),
                now_ms: now,
            })
            .expect("first trigger");
        assert!(matches!(first, WorkflowTriggerClaimOutcome::Claimed(_)));

        let dup = db
            .try_claim_workflow_trigger_firing(&ClaimWorkflowTriggerInput {
                workflow_id: "wf-trig".into(),
                workflow_version: 1,
                trigger_kind: WorkflowTriggerKind::Schedule,
                dedup_key: "v1:2026-12-22T01:00:00Z".into(),
                bot_id: "bot-trig".into(),
                origin_workflow_run_id: None,
                claimed_workflow_run_id: Some("wfr-sched-2".into()),
                now_ms: now + 10,
            })
            .expect("dup trigger");
        assert!(matches!(dup, WorkflowTriggerClaimOutcome::Duplicate(_)));

        let v2 = db
            .try_claim_workflow_trigger_firing(&ClaimWorkflowTriggerInput {
                workflow_id: "wf-trig".into(),
                workflow_version: 2,
                trigger_kind: WorkflowTriggerKind::Schedule,
                dedup_key: "v1:2026-12-22T01:00:00Z".into(),
                bot_id: "bot-trig".into(),
                origin_workflow_run_id: None,
                claimed_workflow_run_id: Some("wfr-sched-v2".into()),
                now_ms: now + 20,
            })
            .expect("v2 trigger");
        assert!(matches!(v2, WorkflowTriggerClaimOutcome::Claimed(_)));

        let looped = db
            .try_claim_workflow_trigger_firing(&ClaimWorkflowTriggerInput {
                workflow_id: "wf-trig".into(),
                workflow_version: 1,
                trigger_kind: WorkflowTriggerKind::Event,
                dedup_key: "v1:evt-self".into(),
                bot_id: "bot-trig".into(),
                origin_workflow_run_id: Some("wfr-origin".into()),
                claimed_workflow_run_id: None,
                now_ms: now + 30,
            })
            .expect("self loop");
        assert!(matches!(
            looped,
            WorkflowTriggerClaimOutcome::SelfTriggerRejected { .. }
        ));
    }

    #[test]
    fn routine_wake_100_missed_slots_claims_once_and_restart_claims_zero() {
        let (dir, db_path) = temp_db_path("routine-wake");
        let t0 = 1_700_000_000_000i64;
        let t100 = t0 + 100 * 60_000;
        {
            let db = DeskDb::open(&db_path, None).expect("open db");
            seed_bot(&db, "bot-rt");
            let init = db
                .load_or_init_routine_wake_cursor("bot-rt", "rt-daily", 1, true, t0)
                .expect("init cursor");
            assert_eq!(init.evaluated_through_ms, t0);

            let quiet = db
                .claim_routine_wake_slot(&ClaimRoutineWakeSlotInput {
                    bot_id: "bot-rt".into(),
                    routine_id: "rt-daily".into(),
                    schedule_version: 1,
                    enabled: true,
                    now_ms: t100,
                    candidate_slot_ms: Some(t100),
                    quiet_hours: true,
                    dark_wake: false,
                    proposed_run_id: None,
                })
                .expect("quiet hours defer");
            assert!(matches!(
                quiet,
                RoutineWakeClaimOutcome::DeferredQuietHours { pending_slot_ms, .. } if pending_slot_ms == t100
            ));

            let claimed = db
                .claim_routine_wake_slot(&ClaimRoutineWakeSlotInput {
                    bot_id: "bot-rt".into(),
                    routine_id: "rt-daily".into(),
                    schedule_version: 1,
                    enabled: true,
                    now_ms: t100 + 60_000,
                    candidate_slot_ms: Some(t100),
                    quiet_hours: false,
                    dark_wake: false,
                    proposed_run_id: Some("rrun-1".into()),
                })
                .expect("wake claim after quiet");
            assert!(matches!(
                claimed,
                RoutineWakeClaimOutcome::Claimed { slot_ms, ref run_id, .. }
                if slot_ms == t100 && run_id == "rrun-1"
            ));
            db.close().expect("close db");
        }
        {
            let db = DeskDb::open(&db_path, None).expect("reopen db");
            let after_restart = db
                .claim_routine_wake_slot(&ClaimRoutineWakeSlotInput {
                    bot_id: "bot-rt".into(),
                    routine_id: "rt-daily".into(),
                    schedule_version: 1,
                    enabled: true,
                    now_ms: t100 + 90_000,
                    candidate_slot_ms: Some(t100),
                    quiet_hours: false,
                    dark_wake: false,
                    proposed_run_id: Some("rrun-2".into()),
                })
                .expect("restart claim");
            assert!(matches!(
                after_restart,
                RoutineWakeClaimOutcome::NoDueSlot { .. }
            ));

            let reset = db
                .claim_routine_wake_slot(&ClaimRoutineWakeSlotInput {
                    bot_id: "bot-rt".into(),
                    routine_id: "rt-daily".into(),
                    schedule_version: 2,
                    enabled: true,
                    now_ms: t100 + 120_000,
                    candidate_slot_ms: Some(t100 + 110_000),
                    quiet_hours: false,
                    dark_wake: false,
                    proposed_run_id: Some("rrun-3".into()),
                })
                .expect("schedule change reset");
            assert!(matches!(
                reset,
                RoutineWakeClaimOutcome::ScheduleReset { .. }
            ));
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn webhook_dedup_and_wake_enqueue_are_atomic_and_recover_once() {
        let (dir, db_path) = temp_db_path("webhook-wake");
        let now = now_millis();
        let env_digest = sha256_lower_hex(b"env-1");
        let body_digest = sha256_lower_hex(b"body-1");
        let delivery_key = {
            let db = DeskDb::open(&db_path, None).expect("open db");
            seed_bot(&db, "bot-wh");
            seed_connector_and_binding(&db, "bot-wh", "conn-slack-1");

            let bad_taint =
                db.record_signed_webhook_delivery_and_enqueue_wake(WebhookDeliveryWakeInput {
                    delivery: RecordSignedWebhookDeliveryInput {
                        provider: "slack",
                        connector_id: "conn-slack-1",
                        envelope_digest: &env_digest,
                        body_digest: &body_digest,
                        explicit_delivery_id: Some("del-1"),
                        body_event_id: Some("evt-1"),
                        ttl_ms: 660_000,
                    },
                    bot_id: "bot-wh",
                    payload_json: "{\"event\":\"ping\"}",
                    taint_level: 0,
                    authority_ceiling: 1,
                    now_ms: now,
                });
            assert!(bad_taint.is_err());

            let enq = db
                .record_signed_webhook_delivery_and_enqueue_wake(WebhookDeliveryWakeInput {
                    delivery: RecordSignedWebhookDeliveryInput {
                        provider: "slack",
                        connector_id: "conn-slack-1",
                        envelope_digest: &env_digest,
                        body_digest: &body_digest,
                        explicit_delivery_id: Some("del-1"),
                        body_event_id: Some("evt-1"),
                        ttl_ms: 660_000,
                    },
                    bot_id: "bot-wh",
                    payload_json: "{\"event\":\"ping\"}",
                    taint_level: 1,
                    authority_ceiling: 1,
                    now_ms: now,
                })
                .expect("enqueue webhook wake");
            let WebhookBotWakeEnqueueOutcome::Enqueued(job) = enq else {
                panic!("expected Enqueued");
            };
            assert_eq!(job.taint_level, 1);
            assert_eq!(job.authority_ceiling, 1);
            assert_eq!(job.status, "pending");

            let dup = db
                .record_signed_webhook_delivery_and_enqueue_wake(WebhookDeliveryWakeInput {
                    delivery: RecordSignedWebhookDeliveryInput {
                        provider: "slack",
                        connector_id: "conn-slack-1",
                        envelope_digest: &env_digest,
                        body_digest: &body_digest,
                        explicit_delivery_id: Some("del-1"),
                        body_event_id: Some("evt-1"),
                        ttl_ms: 660_000,
                    },
                    bot_id: "bot-wh",
                    payload_json: "{\"event\":\"ping\"}",
                    taint_level: 1,
                    authority_ceiling: 1,
                    now_ms: now + 5,
                })
                .expect("duplicate webhook");
            assert!(matches!(
                dup,
                WebhookBotWakeEnqueueOutcome::Duplicate { .. }
            ));
            let key = job.delivery_key;
            db.close().expect("close");
            key
        };
        {
            let db = DeskDb::open(&db_path, None).expect("reopen after crash");
            let recoverable = db
                .list_recoverable_webhook_bot_wakes(now + 10, 10)
                .expect("list recoverable");
            assert_eq!(recoverable.len(), 1);
            assert_eq!(recoverable[0].delivery_key, delivery_key);

            let claimed = db
                .claim_pending_webhook_bot_wakes(&ClaimPendingWebhookBotWakesInput {
                    lease_owner: "wh-worker-1".into(),
                    limit: 10,
                    now_ms: now + 20,
                })
                .expect("claim pending");
            assert_eq!(claimed.len(), 1);
            assert_eq!(claimed[0].delivery_key, delivery_key);

            let second = db
                .claim_pending_webhook_bot_wakes(&ClaimPendingWebhookBotWakesInput {
                    lease_owner: "wh-worker-2".into(),
                    limit: 10,
                    now_ms: now + 25,
                })
                .expect("second claim empty");
            assert!(second.is_empty());

            let done = db
                .complete_webhook_bot_wake(&CompleteWebhookBotWakeInput {
                    delivery_key: delivery_key.clone(),
                    lease_owner: "wh-worker-1".into(),
                    now_ms: now + 30,
                })
                .expect("complete wake");
            assert_eq!(done.status, "completed");

            let none_left = db
                .list_recoverable_webhook_bot_wakes(now + 60, 10)
                .expect("none recoverable");
            assert!(none_left.is_empty());
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn webhook_stale_claimed_recovery_and_post_ttl_replay_return_duplicate() {
        let db = DeskDb::open_in_memory(None).expect("open db");
        seed_bot(&db, "bot-wh-rec");
        seed_connector_and_binding(&db, "bot-wh-rec", "conn-slack-rec");
        let now = now_millis();
        let env_digest = sha256_lower_hex(b"env-rec");
        let body_digest = sha256_lower_hex(b"body-rec");

        let enq = db
            .record_signed_webhook_delivery_and_enqueue_wake(WebhookDeliveryWakeInput {
                delivery: RecordSignedWebhookDeliveryInput {
                    provider: "slack",
                    connector_id: "conn-slack-rec",
                    envelope_digest: &env_digest,
                    body_digest: &body_digest,
                    explicit_delivery_id: Some("del-rec-1"),
                    body_event_id: Some("evt-rec-1"),
                    ttl_ms: 60_000,
                },
                bot_id: "bot-wh-rec",
                payload_json: "{\"event\":\"retry\"}",
                taint_level: 1,
                authority_ceiling: 1,
                now_ms: now,
            })
            .expect("enqueue");
        let WebhookBotWakeEnqueueOutcome::Enqueued(job) = enq else {
            panic!("expected Enqueued");
        };
        let key = job.delivery_key;

        let claimed = db
            .claim_pending_webhook_bot_wakes(&ClaimPendingWebhookBotWakesInput {
                lease_owner: "wh-worker-1".into(),
                limit: 10,
                now_ms: now + 20,
            })
            .expect("claim");
        assert_eq!(claimed.len(), 1);

        let wrong_owner = db
            .fail_webhook_bot_wake(&FailWebhookBotWakeInput {
                delivery_key: key.clone(),
                lease_owner: "wh-worker-2".into(),
                error_code: "lease_expired_uncertain_wake".into(),
                is_recovery: false,
                stale_before_ms: None,
                now_ms: now + 200,
            })
            .expect_err("non-recovery fail by different owner must fail");
        assert!(matches!(
            wrong_owner,
            DbError::Conflict {
                code: "webhook_bot_wake_claim_conflict",
                ..
            }
        ));

        let too_fresh = db
            .fail_webhook_bot_wake(&FailWebhookBotWakeInput {
                delivery_key: key.clone(),
                lease_owner: "wh-worker-2".into(),
                error_code: "lease_expired_uncertain_wake".into(),
                is_recovery: true,
                stale_before_ms: Some(now + 10),
                now_ms: now + 200,
            })
            .expect_err("fresh claim must not be recovered");
        assert!(matches!(
            too_fresh,
            DbError::Conflict {
                code: "webhook_bot_wake_claim_conflict",
                ..
            }
        ));

        let stale_list = db
            .list_recoverable_webhook_bot_wakes(now + 100, 10)
            .expect("list stale");
        assert_eq!(stale_list.len(), 1);
        assert_eq!(stale_list[0].delivery_key, key);

        let recovered = db
            .fail_webhook_bot_wake(&FailWebhookBotWakeInput {
                delivery_key: key.clone(),
                lease_owner: "wh-worker-2".into(),
                error_code: "lease_expired_uncertain_wake".into(),
                is_recovery: true,
                stale_before_ms: Some(now + 100),
                now_ms: now + 200,
            })
            .expect("stale claim recovery succeeds");
        assert_eq!(recovered.status, "failed");
        assert_eq!(
            recovered.error_code.as_deref(),
            Some("lease_expired_uncertain_wake")
        );
        assert!(
            db.list_recoverable_webhook_bot_wakes(now + 500, 10)
                .expect("none recoverable after fail")
                .is_empty()
        );

        let replay_after_ttl = db
            .record_signed_webhook_delivery_and_enqueue_wake(WebhookDeliveryWakeInput {
                delivery: RecordSignedWebhookDeliveryInput {
                    provider: "slack",
                    connector_id: "conn-slack-rec",
                    envelope_digest: &env_digest,
                    body_digest: &body_digest,
                    explicit_delivery_id: Some("del-rec-1"),
                    body_event_id: Some("evt-rec-1"),
                    ttl_ms: 60_000,
                },
                bot_id: "bot-wh-rec",
                payload_json: "{\"event\":\"retry\"}",
                taint_level: 1,
                authority_ceiling: 1,
                now_ms: now + 120_000,
            })
            .expect("replay after desk_flags TTL expiry must return Duplicate");
        assert!(matches!(
            replay_after_ttl,
            WebhookBotWakeEnqueueOutcome::Duplicate { .. }
        ));
        let verified_events: i64 = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT COUNT(*) FROM events WHERE type='webhook.verified'",
                    [],
                    |r| r.get(0),
                )?)
            })
            .expect("count webhook.verified events");
        assert_eq!(verified_events, 1);

        let toggle_init = db
            .load_or_init_routine_wake_cursor("bot-wh-rec", "rt-toggle", 1, true, now)
            .expect("init routine cursor");
        assert_eq!(toggle_init.status, "idle");
        let claimed = db
            .claim_routine_wake_slot(&ClaimRoutineWakeSlotInput {
                bot_id: "bot-wh-rec".into(),
                routine_id: "rt-toggle".into(),
                schedule_version: 1,
                enabled: true,
                now_ms: now + 1_000,
                candidate_slot_ms: Some(now + 500),
                quiet_hours: false,
                dark_wake: false,
                proposed_run_id: Some("rrun-toggle-1".into()),
            })
            .expect("claim routine slot");
        assert!(matches!(claimed, RoutineWakeClaimOutcome::Claimed { .. }));
        let disabled = db
            .load_or_init_routine_wake_cursor("bot-wh-rec", "rt-toggle", 1, false, now + 2_000)
            .expect("disable routine cursor");
        assert_eq!(disabled.status, "disabled");
        assert_eq!(disabled.last_claimed_slot_ms, None);
        assert_eq!(disabled.claimed_run_id, None);
    }

    #[test]
    fn m1_delete_connector_atomic_and_multibot_webhook_wake_and_stop_gates() {
        let db = DeskDb::open_in_memory(None).expect("open db");
        seed_bot(&db, "bot-mb-1");
        seed_bot(&db, "bot-mb-2");
        seed_connector_and_binding(&db, "bot-mb-1", "conn-mb");
        let now = now_millis();
        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO bot_channel_bindings (bot_id, connector_id, mode, owner_only_chat, allowlist_json, created_at, updated_at) \
                 VALUES ('bot-mb-2', 'conn-mb', 'owner_chat', 1, '{}', ?1, ?1)",
                [now],
            )?;
            Ok(())
        })
        .expect("bind second bot");

        let env_digest = sha256_lower_hex(b"env-mb");
        let body_digest = sha256_lower_hex(b"body-mb");
        let enq1 = db
            .record_signed_webhook_delivery_and_enqueue_wake(WebhookDeliveryWakeInput {
                delivery: RecordSignedWebhookDeliveryInput {
                    provider: "slack",
                    connector_id: "conn-mb",
                    envelope_digest: &env_digest,
                    body_digest: &body_digest,
                    explicit_delivery_id: Some("del-mb-1"),
                    body_event_id: None,
                    ttl_ms: 660_000,
                },
                bot_id: "bot-mb-1",
                payload_json: "{\"event\":\"fanout\"}",
                taint_level: 1,
                authority_ceiling: 1,
                now_ms: now,
            })
            .expect("enqueue bot 1");
        let enq2 = db
            .record_signed_webhook_delivery_and_enqueue_wake(WebhookDeliveryWakeInput {
                delivery: RecordSignedWebhookDeliveryInput {
                    provider: "slack",
                    connector_id: "conn-mb",
                    envelope_digest: &env_digest,
                    body_digest: &body_digest,
                    explicit_delivery_id: Some("del-mb-1"),
                    body_event_id: None,
                    ttl_ms: 660_000,
                },
                bot_id: "bot-mb-2",
                payload_json: "{\"event\":\"fanout\"}",
                taint_level: 1,
                authority_ceiling: 1,
                now_ms: now + 1,
            })
            .expect("enqueue bot 2");
        let WebhookBotWakeEnqueueOutcome::Enqueued(j1) = enq1 else {
            panic!("expected bot 1 enqueued");
        };
        let WebhookBotWakeEnqueueOutcome::Enqueued(j2) = enq2 else {
            panic!("expected bot 2 enqueued");
        };
        assert_ne!(j1.delivery_key, j2.delivery_key);

        let dup1 = db
            .record_signed_webhook_delivery_and_enqueue_wake(WebhookDeliveryWakeInput {
                delivery: RecordSignedWebhookDeliveryInput {
                    provider: "slack",
                    connector_id: "conn-mb",
                    envelope_digest: &env_digest,
                    body_digest: &body_digest,
                    explicit_delivery_id: Some("del-mb-1"),
                    body_event_id: None,
                    ttl_ms: 660_000,
                },
                bot_id: "bot-mb-1",
                payload_json: "{\"event\":\"fanout\"}",
                taint_level: 1,
                authority_ceiling: 1,
                now_ms: now + 2,
            })
            .expect("dup bot 1");
        assert!(matches!(
            dup1,
            WebhookBotWakeEnqueueOutcome::Duplicate { .. }
        ));

        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO desk_flags (key, value, updated_at) VALUES ('estop', '1', ?1) \
                 ON CONFLICT(key) DO UPDATE SET value='1', updated_at=?1",
                [now + 3],
            )?;
            Ok(())
        })
        .expect("enable estop");
        let blocked_estop = db
            .claim_pending_webhook_bot_wakes(&ClaimPendingWebhookBotWakesInput {
                lease_owner: "w-estop".into(),
                limit: 10,
                now_ms: now + 4,
            })
            .expect_err("estop must block webhook claim");
        assert!(matches!(
            blocked_estop,
            DbError::Forbidden {
                code: "estop_active",
                ..
            }
        ));
        db.with_conn(|conn| {
            conn.execute("DELETE FROM desk_flags WHERE key='estop'", [])?;
            conn.execute("UPDATE bots SET state='paused' WHERE bot_id='bot-mb-1'", [])?;
            Ok(())
        })
        .expect("clear estop and pause bot 1");

        let only_b2 = db
            .claim_pending_webhook_bot_wakes(&ClaimPendingWebhookBotWakesInput {
                lease_owner: "w-live".into(),
                limit: 10,
                now_ms: now + 5,
            })
            .expect("claim skipping paused bot");
        assert_eq!(only_b2.len(), 1);
        assert_eq!(only_b2[0].bot_id, "bot-mb-2");

        let done = db
            .complete_webhook_bot_wake(&CompleteWebhookBotWakeInput {
                delivery_key: j2.delivery_key,
                lease_owner: "w-live".into(),
                now_ms: now + 6,
            })
            .expect("complete bot 2");
        assert_eq!(done.status, "completed");

        db.with_conn(|conn| {
            conn.execute("UPDATE bots SET state='active' WHERE bot_id='bot-mb-1'", [])?;
            Ok(())
        })
        .expect("resume bot 1");
        let deleted = db
            .delete_connector_atomic("conn-mb", Some("slack"))
            .expect("delete connector with existing webhook jobs");
        assert!(deleted);

        let after_delete = db
            .claim_pending_webhook_bot_wakes(&ClaimPendingWebhookBotWakesInput {
                lease_owner: "w-live".into(),
                limit: 10,
                now_ms: now + 7,
            })
            .expect("deleted connector jobs stay unclaimable");
        assert!(after_delete.is_empty());
    }

    #[test]
    fn m2_ai_then_delegate_af_and_lease_clamp_and_review_approval_and_envelope_cap() {
        let db = DeskDb::open_in_memory(None).expect("open db");
        seed_bot(&db, "bot-m2");
        let now = now_millis();

        let def = json!({
            "workflowId": "wf-ai-del",
            "name": "AI then delegate",
            "enabled": true,
            "steps": [
                {
                    "stepName": "Draft",
                    "kind": "ai",
                    "goalPrompt": "Draft plan",
                    "outputKey": "draftOut",
                    "deadlineMs": 10_000
                },
                {
                    "stepName": "Delegate",
                    "kind": "delegate_af",
                    "repoId": "repo-1",
                    "taskSummary": "Apply fix",
                    "outputKey": "delOut"
                }
            ]
        });
        db.create_bot_workflow_definition("bot-m2", &def)
            .expect("create multi-step def");
        let started = db
            .start_bot_workflow_run_with_delegate_af(
                "bot-m2",
                "wf-ai-del",
                &json!({ "workflowRunId": "wfr-ai-del", "initialState": {} }),
            )
            .expect("start multi-step run");
        let pending = &started["outcome"]["pendingHandoff"];
        let hid = pending["handoffId"].as_str().expect("hid").to_string();
        let generation = pending["generation"].as_i64().expect("gen");

        let claimed = db
            .claim_workflow_model_handoff(&ClaimWorkflowModelHandoffInput {
                workflow_run_id: "wfr-ai-del".into(),
                handoff_id: hid.clone(),
                generation,
                lease_owner: "worker-m2".into(),
                lease_ttl_ms: 3_600_000,
                owner_approval_id: None,
                review_payload_sha256: None,
                now_ms: now,
            })
            .expect("claim ai step");
        assert!(claimed.claim.lease_expires_at <= now + 15_000);

        let oversized_summary =
            db.finish_workflow_model_handoff(&FinishWorkflowModelHandoffInput {
                claim_id: claimed.claim.claim_id.clone(),
                workflow_run_id: "wfr-ai-del".into(),
                handoff_id: hid.clone(),
                generation,
                kind: ModelHandoffKind::Ai,
                lease_owner: "worker-m2".into(),
                verdict: None,
                summary: "s".repeat(MAX_SUMMARY_BYTES + 1),
                findings: vec![],
                output: json!({}),
                allow_delegate_af_handoff: true,
                now_ms: now + 10,
            });
        assert!(matches!(
            oversized_summary,
            Err(DbError::InvalidInput {
                code: "invalid_workflow_handoff",
                ..
            })
        ));

        let disallowed = db.finish_workflow_model_handoff(&FinishWorkflowModelHandoffInput {
            claim_id: claimed.claim.claim_id.clone(),
            workflow_run_id: "wfr-ai-del".into(),
            handoff_id: hid.clone(),
            generation,
            kind: ModelHandoffKind::Ai,
            lease_owner: "worker-m2".into(),
            verdict: None,
            summary: "Draft ready".into(),
            findings: vec![json!({ "text": "x".repeat(6_000) })],
            output: json!({ "blob": "y".repeat(9_000) }),
            allow_delegate_af_handoff: false,
            now_ms: now + 10,
        });
        assert!(matches!(
            disallowed,
            Err(DbError::CapabilityUnavailable { .. })
        ));

        let advanced = db
            .finish_workflow_model_handoff(&FinishWorkflowModelHandoffInput {
                claim_id: claimed.claim.claim_id,
                workflow_run_id: "wfr-ai-del".into(),
                handoff_id: hid,
                generation,
                kind: ModelHandoffKind::Ai,
                lease_owner: "worker-m2".into(),
                verdict: None,
                summary: "Draft ready".into(),
                findings: vec![json!({ "text": "x".repeat(6_000) })],
                output: json!({ "blob": "y".repeat(9_000) }),
                allow_delegate_af_handoff: true,
                now_ms: now + 10,
            })
            .expect("advance to delegate_af handoff");
        let FinishWorkflowModelHandoffOutcome::Advanced {
            claim: fin_claim,
            workflow_run,
        } = advanced
        else {
            panic!("expected Advanced");
        };
        assert_eq!(workflow_run["status"], "WAITING_HANDOFF");
        assert_eq!(workflow_run["currentStepIndex"], 1);
        assert_eq!(workflow_run["completedSteps"], 1);
        assert!(fin_claim.result_json.expect("result_json").len() <= MAX_HANDED_INPUT_BYTES);

        let (r_hid, r_gen) = start_single_step_workflow(
            &db,
            "bot-m2",
            "wf-rev-sha",
            "wfr-rev-sha",
            json!({
                "stepName": "ReviewSha",
                "kind": "review",
                "goalPrompt": "Review",
                "outputKey": "revOut"
            }),
        );
        let good_sha = sha256_lower_hex(format!("wfr-rev-sha:{r_hid}").as_bytes());
        let bad_sha = sha256_lower_hex(b"wrong");
        seed_review_approval(&db, "bot-m2", "wfr-rev-sha", &r_hid, "appr-sha", now);
        let sha_err = db
            .claim_workflow_model_handoff(&ClaimWorkflowModelHandoffInput {
                workflow_run_id: "wfr-rev-sha".into(),
                handoff_id: r_hid.clone(),
                generation: r_gen,
                lease_owner: "worker-m2".into(),
                lease_ttl_ms: 60_000,
                owner_approval_id: Some("appr-sha".into()),
                review_payload_sha256: Some(bad_sha),
                now_ms: now,
            })
            .expect_err("payload sha mismatch must fail");
        assert!(matches!(
            sha_err,
            DbError::Forbidden {
                code: "review_owner_approval_payload_mismatch",
                ..
            }
        ));
        let ok_claim = db
            .claim_workflow_model_handoff(&ClaimWorkflowModelHandoffInput {
                workflow_run_id: "wfr-rev-sha".into(),
                handoff_id: r_hid,
                generation: r_gen,
                lease_owner: "worker-m2".into(),
                lease_ttl_ms: 60_000,
                owner_approval_id: Some("appr-sha".into()),
                review_payload_sha256: Some(good_sha),
                now_ms: now,
            })
            .expect("matching payload sha succeeds");
        assert_eq!(ok_claim.claim.kind, ModelHandoffKind::Review);
    }

    #[test]
    fn m4_indirect_trigger_loop_depth_and_estop_gate() {
        let db = DeskDb::open_in_memory(None).expect("open db");
        seed_bot(&db, "bot-loop");
        let now = now_millis();

        db.with_conn(|conn| {
            conn.execute(
                "INSERT INTO desk_flags (key, value, updated_at) VALUES ('estop', '1', ?1) \
                 ON CONFLICT(key) DO UPDATE SET value='1', updated_at=?1",
                [now],
            )?;
            Ok(())
        })
        .expect("enable estop");
        let estop_err = db
            .try_claim_workflow_trigger_firing(&ClaimWorkflowTriggerInput {
                workflow_id: "wf-a".into(),
                workflow_version: 1,
                trigger_kind: WorkflowTriggerKind::Event,
                dedup_key: "v1:evt-estop".into(),
                bot_id: "bot-loop".into(),
                origin_workflow_run_id: None,
                claimed_workflow_run_id: Some("wfr-a1".into()),
                now_ms: now,
            })
            .expect_err("estop must block trigger without burning dedup key");
        assert!(matches!(
            estop_err,
            DbError::Forbidden {
                code: "estop_active",
                ..
            }
        ));
        db.with_conn(|conn| {
            conn.execute("DELETE FROM desk_flags WHERE key='estop'", [])?;
            Ok(())
        })
        .expect("clear estop");

        let a_after = db
            .try_claim_workflow_trigger_firing(&ClaimWorkflowTriggerInput {
                workflow_id: "wf-a".into(),
                workflow_version: 1,
                trigger_kind: WorkflowTriggerKind::Event,
                dedup_key: "v1:evt-estop".into(),
                bot_id: "bot-loop".into(),
                origin_workflow_run_id: None,
                claimed_workflow_run_id: Some("wfr-a1".into()),
                now_ms: now + 1,
            })
            .expect("trigger succeeds after estop cleared");
        assert!(matches!(a_after, WorkflowTriggerClaimOutcome::Claimed(_)));

        let b_from_a = db
            .try_claim_workflow_trigger_firing(&ClaimWorkflowTriggerInput {
                workflow_id: "wf-b".into(),
                workflow_version: 1,
                trigger_kind: WorkflowTriggerKind::Event,
                dedup_key: "v1:evt-b1".into(),
                bot_id: "bot-loop".into(),
                origin_workflow_run_id: Some("wfr-a1".into()),
                claimed_workflow_run_id: Some("wfr-b1".into()),
                now_ms: now + 2,
            })
            .expect("A -> B allowed");
        assert!(matches!(b_from_a, WorkflowTriggerClaimOutcome::Claimed(_)));

        let a_from_b = db
            .try_claim_workflow_trigger_firing(&ClaimWorkflowTriggerInput {
                workflow_id: "wf-a".into(),
                workflow_version: 1,
                trigger_kind: WorkflowTriggerKind::Event,
                dedup_key: "v1:evt-a2".into(),
                bot_id: "bot-loop".into(),
                origin_workflow_run_id: Some("wfr-b1".into()),
                claimed_workflow_run_id: Some("wfr-a2".into()),
                now_ms: now + 3,
            })
            .expect("A -> B -> A must be rejected");
        assert!(matches!(
            a_from_b,
            WorkflowTriggerClaimOutcome::SelfTriggerRejected { .. }
        ));

        let mut prev_run = "wfr-chain-0".to_string();
        for idx in 1..=(MAX_TRIGGER_CHAIN_DEPTH + 1) {
            let next_run = format!("wfr-chain-{idx}");
            let res = db
                .try_claim_workflow_trigger_firing(&ClaimWorkflowTriggerInput {
                    workflow_id: format!("wf-c-{idx}"),
                    workflow_version: 1,
                    trigger_kind: WorkflowTriggerKind::Event,
                    dedup_key: format!("v1:chain-{idx}"),
                    bot_id: "bot-loop".into(),
                    origin_workflow_run_id: Some(prev_run.clone()),
                    claimed_workflow_run_id: Some(next_run.clone()),
                    now_ms: now + 10 + idx as i64,
                })
                .expect("chain claim");
            if idx <= MAX_TRIGGER_CHAIN_DEPTH {
                assert!(matches!(res, WorkflowTriggerClaimOutcome::Claimed(_)));
            } else {
                assert!(matches!(
                    res,
                    WorkflowTriggerClaimOutcome::SelfTriggerRejected { .. }
                ));
            }
            prev_run = next_run;
        }
    }

    #[test]
    fn n1_disconnected_connector_enqueues_and_claims_while_paused_stays_pending() {
        let db = DeskDb::open_in_memory(None).expect("open db");
        seed_bot(&db, "bot-n1");
        seed_connector_and_binding(&db, "bot-n1", "conn-n1");
        let now = now_millis();
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE external_connectors SET state='disconnected' WHERE id='conn-n1'",
                [],
            )?;
            Ok(())
        })
        .expect("set connector disconnected");

        let env_d = sha256_lower_hex(b"env-n1-disc");
        let body_d = sha256_lower_hex(b"body-n1-disc");
        let enq_disc = db
            .record_signed_webhook_delivery_and_enqueue_wake(WebhookDeliveryWakeInput {
                delivery: RecordSignedWebhookDeliveryInput {
                    provider: "slack",
                    connector_id: "conn-n1",
                    envelope_digest: &env_d,
                    body_digest: &body_d,
                    explicit_delivery_id: Some("del-n1-disc"),
                    body_event_id: None,
                    ttl_ms: 660_000,
                },
                bot_id: "bot-n1",
                payload_json: "{\"event\":\"disc\"}",
                taint_level: 1,
                authority_ceiling: 1,
                now_ms: now,
            })
            .expect("disconnected connector must enqueue");
        let WebhookBotWakeEnqueueOutcome::Enqueued(disc_job) = enq_disc else {
            panic!("expected Enqueued");
        };

        let claimed_disc = db
            .claim_pending_webhook_bot_wakes(&ClaimPendingWebhookBotWakesInput {
                lease_owner: "w-n1".into(),
                limit: 10,
                now_ms: now + 1,
            })
            .expect("disconnected connector must claim");
        assert_eq!(claimed_disc.len(), 1);
        assert_eq!(claimed_disc[0].delivery_key, disc_job.delivery_key);

        let env_p = sha256_lower_hex(b"env-n1-pause");
        let body_p = sha256_lower_hex(b"body-n1-pause");
        let enq_p = db
            .record_signed_webhook_delivery_and_enqueue_wake(WebhookDeliveryWakeInput {
                delivery: RecordSignedWebhookDeliveryInput {
                    provider: "slack",
                    connector_id: "conn-n1",
                    envelope_digest: &env_p,
                    body_digest: &body_p,
                    explicit_delivery_id: Some("del-n1-pause"),
                    body_event_id: None,
                    ttl_ms: 660_000,
                },
                bot_id: "bot-n1",
                payload_json: "{\"event\":\"pause\"}",
                taint_level: 1,
                authority_ceiling: 1,
                now_ms: now + 2,
            })
            .expect("enqueue before pause");
        let WebhookBotWakeEnqueueOutcome::Enqueued(paused_job) = enq_p else {
            panic!("expected Enqueued");
        };
        db.with_conn(|conn| {
            conn.execute(
                "UPDATE external_connectors SET state='paused' WHERE id='conn-n1'",
                [],
            )?;
            Ok(())
        })
        .expect("pause connector");

        let blocked = db
            .claim_pending_webhook_bot_wakes(&ClaimPendingWebhookBotWakesInput {
                lease_owner: "w-n1".into(),
                limit: 10,
                now_ms: now + 3,
            })
            .expect("paused connector must skip claim");
        assert!(blocked.is_empty());
        let still_pending: String = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT status FROM webhook_bot_wake_jobs WHERE delivery_key=?1",
                    [&paused_job.delivery_key],
                    |r| r.get(0),
                )?)
            })
            .expect("check status");
        assert_eq!(still_pending, "pending");
    }
}
