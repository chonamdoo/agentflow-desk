#[cfg(test)]
mod handoff_guard_tests {
    use crate::af_delegations::{
        AF_DELEGATION_STATUS_FAILED, AF_DELEGATION_STATUS_NEEDS_YOU, AF_DELEGATION_STATUS_PENDING,
        AfRunSeal, CreateAfDelegationInput,
    };
    use crate::bot_workflows::*;
    use crate::migrate::DeskDb;
    use crate::write::{new_uuid, now_millis, sha256_lower_hex};
    use af_desk_db_core::DbError;
    use rusqlite::params;
    use serde_json::{Value, json};
    use std::fs;
    use std::path::PathBuf;

    fn open_test_db(label: &str) -> (PathBuf, DeskDb) {
        let root = std::env::temp_dir().join(format!("af-db-wf-c14-{label}-{}", new_uuid()));
        let data_dir = root.join("data");
        fs::create_dir_all(&data_dir).expect("mkdir data");
        let mut db = DeskDb::open(
            &data_dir.join("agentflow.db"),
            Some(&crate::test_support::migrations_dir()),
        )
        .expect("open db");
        db.set_protected_login_dirs(|data_dir, home| {
            af_protocol::policy::collect_protected_login_dirs_with_env(Some(data_dir), home, &[])
        });
        (root, db)
    }

    fn seed_bot_and_workflow(db: &DeskDb, bot_id: &str, wf_id: &str, rel_path: &str) {
        db.create_bot(&json!({
            "botId": bot_id,
            "slug": bot_id,
            "displayName": "C14 Bot",
            "agentHarness": "claude"
        }))
        .expect("create bot");
        db.create_bot_workflow_definition(
            bot_id,
            &json!({
                "workflowId": wf_id,
                "name": "C14 Guard Workflow",
                "enabled": true,
                "steps": [
                    {
                        "stepName": "gate-1",
                        "kind": "ask_owner",
                        "question": "Approve gate 1?",
                        "outputKey": "d1"
                    },
                    {
                        "stepName": "write-effect",
                        "kind": "file",
                        "mode": "write",
                        "relPath": rel_path,
                        "contentFromStateKey": "payload",
                        "outputKey": "wrote"
                    },
                    {
                        "stepName": "gate-2",
                        "kind": "ask_owner",
                        "question": "Approve gate 2?",
                        "outputKey": "d2"
                    }
                ]
            }),
        )
        .expect("create workflow");
    }

    #[test]
    fn global_estop_toggle_invalidates_pre_estop_handoff_even_when_bot_epoch_exceeds_estop_epoch() {
        let (root, db) = open_test_db("estop-epoch");
        let effect_file = root
            .join("data")
            .join("bots")
            .join("c14-estop-bot")
            .join("workspace")
            .join("estop.txt");
        seed_bot_and_workflow(&db, "c14-estop-bot", "c14-estop-wf", "estop.txt");

        db.with_conn(|c| {
            c.execute(
                "UPDATE bots SET policy_epoch=4 WHERE bot_id='c14-estop-bot'",
                [],
            )?;
            Ok(())
        })
        .expect("set bot policy_epoch=4");

        let started = db
            .start_bot_workflow_run(
                "c14-estop-bot",
                "c14-estop-wf",
                &json!({
                    "workflowRunId": "c14-pre-estop",
                    "initialState": { "payload": "MUST_NOT_WRITE" }
                }),
            )
            .expect("start pre-estop run");
        assert_eq!(started["workflowRun"]["policyEpoch"], 4);
        let hid_pre = started["outcome"]["pendingHandoff"]["handoffId"]
            .as_str()
            .expect("hid_pre")
            .to_string();

        db.set_estop(true).expect("estop on");
        db.set_estop(false).expect("estop off");
        assert_eq!(db.get_estop_epoch().expect("estop epoch"), 2);

        let err_pre = db
            .complete_workflow_handoff_and_advance(
                "c14-pre-estop",
                &hid_pre,
                &json!({ "approved": true }),
            )
            .expect_err("pre-estop handoff must fail after estop on->off");
        assert!(
            matches!(
                err_pre,
                DbError::Conflict {
                    code: "stale_policy_epoch",
                    ..
                }
            ),
            "unexpected err: {err_pre:?}"
        );
        assert!(!effect_file.exists());

        let post = db
            .start_bot_workflow_run(
                "c14-estop-bot",
                "c14-estop-wf",
                &json!({
                    "workflowRunId": "c14-post-estop",
                    "initialState": { "payload": "POST_ESTOP_OK" }
                }),
            )
            .expect("start post-estop run");
        assert_eq!(post["workflowRun"]["policyEpoch"], 6);
        let hid_post = post["outcome"]["pendingHandoff"]["handoffId"]
            .as_str()
            .expect("hid_post")
            .to_string();
        let done = db
            .complete_workflow_handoff_and_advance(
                "c14-post-estop",
                &hid_post,
                &json!({ "approved": true }),
            )
            .expect("post-estop run must succeed");
        assert_eq!(done["workflowRun"]["status"], "WAITING_HANDOFF");
        assert_eq!(done["workflowRun"]["currentStepIndex"], 2);
        assert_eq!(
            fs::read_to_string(&effect_file).expect("read effect"),
            "POST_ESTOP_OK"
        );
        let _ = fs::remove_dir_all(&root);
    }

    fn seed_bot_only(db: &DeskDb, bot_id: &str) {
        db.create_bot(&json!({
            "botId": bot_id,
            "slug": bot_id,
            "displayName": "B10 Bot",
            "agentHarness": "claude"
        }))
        .expect("create bot");
    }

    #[test]
    fn handoff_rejects_definition_hash_change() {
        let (root, db) = open_test_db("def-hash");
        let effect_file = root
            .join("data")
            .join("bots")
            .join("b10-sha-bot")
            .join("workspace")
            .join("sha.txt");
        seed_bot_and_workflow(&db, "b10-sha-bot", "b10-sha-wf", "sha.txt");

        let started = db
            .start_bot_workflow_run(
                "b10-sha-bot",
                "b10-sha-wf",
                &json!({ "workflowRunId": "b10-sha-run", "initialState": { "payload": "OK" } }),
            )
            .expect("start");
        let hid = started["outcome"]["pendingHandoff"]["handoffId"]
            .as_str()
            .expect("hid")
            .to_string();

        db.update_bot_workflow_definition(
            "b10-sha-bot",
            "b10-sha-wf",
            &json!({ "description": "changed description" }),
        )
        .expect("patch description");

        let err = db
            .complete_workflow_handoff_and_advance(
                "b10-sha-run",
                &hid,
                &json!({ "approved": true }),
            )
            .expect_err("hash change at same version must invalidate handoff");
        assert!(
            matches!(
                err,
                DbError::Conflict {
                    code: "handoff_stale_generation",
                    ..
                }
            ),
            "unexpected err: {err:?}"
        );
        assert!(!effect_file.exists());

        let started2 = db
            .start_bot_workflow_run(
                "b10-sha-bot",
                "b10-sha-wf",
                &json!({ "workflowRunId": "b10-sha-run2", "initialState": { "payload": "NOOP" } }),
            )
            .expect("start 2");
        let hid2 = started2["outcome"]["pendingHandoff"]["handoffId"]
            .as_str()
            .expect("hid2")
            .to_string();
        db.update_bot_workflow_definition(
            "b10-sha-bot",
            "b10-sha-wf",
            &json!({ "description": "changed description" }),
        )
        .expect("identical noop patch");
        let advanced = db
            .complete_workflow_handoff_and_advance(
                "b10-sha-run2",
                &hid2,
                &json!({ "approved": true }),
            )
            .expect("identical patch preserves pending handoff");
        assert_eq!(advanced["workflowRun"]["status"], "WAITING_HANDOFF");
        assert_eq!(advanced["workflowRun"]["currentStepIndex"], 2);
        assert_eq!(fs::read_to_string(&effect_file).expect("read"), "NOOP");

        let started3 = db
            .start_bot_workflow_run(
                "b10-sha-bot",
                "b10-sha-wf",
                &json!({ "workflowRunId": "b10-sha-run3", "initialState": { "payload": "NO" } }),
            )
            .expect("start 3");
        let hid3 = started3["outcome"]["pendingHandoff"]["handoffId"]
            .as_str()
            .expect("hid3")
            .to_string();
        db.with_conn(|c| {
            c.execute(
                "UPDATE workflow_definitions SET definition_sha256=?1 WHERE workflow_id='b10-sha-wf'",
                [sha256_lower_hex(b"tampered")],
            )?;
            Ok(())
        })
        .expect("corrupt definition_sha256");
        let err3 = db
            .complete_workflow_handoff_and_advance(
                "b10-sha-run3",
                &hid3,
                &json!({ "approved": true }),
            )
            .expect_err("hash mismatch must fail");
        assert!(
            matches!(
                err3,
                DbError::Conflict {
                    code: "handoff_stale_step",
                    ..
                }
            ),
            "unexpected err: {err3:?}"
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn handoff_rejects_corrupt_state_with_matching_hash() {
        let (root, db) = open_test_db("corrupt-state-json");
        let effect_file = root
            .join("data")
            .join("bots")
            .join("b10-cj-bot")
            .join("workspace")
            .join("cj.txt");
        seed_bot_and_workflow(&db, "b10-cj-bot", "b10-cj-wf", "cj.txt");

        for bad_raw in ["{broken", "null", "[1,2]", "\"scalar\""] {
            let rid = format!("b10-cj-{}", bad_raw.len());
            let started = db
                .start_bot_workflow_run(
                    "b10-cj-bot",
                    "b10-cj-wf",
                    &json!({ "workflowRunId": rid, "initialState": { "payload": "NO" } }),
                )
                .expect("start");
            let hid = started["outcome"]["pendingHandoff"]["handoffId"]
                .as_str()
                .expect("hid")
                .to_string();
            let matching_sha = sha256_lower_hex(bad_raw.as_bytes());
            db.with_conn(|c| {
                c.execute(
                    "UPDATE workflow_runs SET state_json=?1,state_sha256=?2 WHERE workflow_run_id=?3",
                    params![bad_raw, matching_sha, rid],
                )?;
                Ok(())
            })
            .expect("inject corrupt state with matching hash");
            let err = db
                .complete_workflow_handoff_and_advance(&rid, &hid, &json!({ "approved": true }))
                .expect_err("corrupt state JSON must be rejected even with matching hash");
            assert!(
                matches!(
                    err,
                    DbError::Conflict {
                        code: "workflow_state_conflict",
                        ..
                    }
                ),
                "bad_raw={bad_raw} err={err:?}"
            );
            let (kept_raw, kept_sha): (String, String) = db
                .with_conn(|c| {
                    Ok(c.query_row(
                        "SELECT state_json,state_sha256 FROM workflow_runs WHERE workflow_run_id=?1",
                        [&rid],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )?)
                })
                .expect("read preserved state");
            assert_eq!(kept_raw, bad_raw);
            assert_eq!(kept_sha, matching_sha);
        }
        assert!(!effect_file.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn handoff_rejects_valid_state_with_wrong_hash() {
        let (root, db) = open_test_db("wrong-state-hash");
        let effect_file = root
            .join("data")
            .join("bots")
            .join("b10-wh-bot")
            .join("workspace")
            .join("wh.txt");
        seed_bot_and_workflow(&db, "b10-wh-bot", "b10-wh-wf", "wh.txt");

        let started = db
            .start_bot_workflow_run(
                "b10-wh-bot",
                "b10-wh-wf",
                &json!({ "workflowRunId": "b10-wh-run", "initialState": { "payload": "NO" } }),
            )
            .expect("start");
        let hid = started["outcome"]["pendingHandoff"]["handoffId"]
            .as_str()
            .expect("hid")
            .to_string();
        let orig_raw = started["workflowRun"]["stateJson"]
            .as_str()
            .expect("stateJson")
            .to_string();
        let wrong_sha = sha256_lower_hex(b"wrong");
        db.with_conn(|c| {
            c.execute(
                "UPDATE workflow_runs SET state_sha256=?1 WHERE workflow_run_id='b10-wh-run'",
                [&wrong_sha],
            )?;
            Ok(())
        })
        .expect("corrupt state_sha256");

        let err = db
            .complete_workflow_handoff_and_advance("b10-wh-run", &hid, &json!({ "approved": true }))
            .expect_err("wrong state_sha256 must fail");
        assert!(
            matches!(
                err,
                DbError::Conflict {
                    code: "workflow_state_conflict",
                    ..
                }
            ),
            "unexpected err: {err:?}"
        );
        let (kept_raw, kept_sha): (String, String) = db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT state_json,state_sha256 FROM workflow_runs WHERE workflow_run_id='b10-wh-run'",
                    [],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?)
            })
            .expect("read preserved state");
        assert_eq!(kept_raw, orig_raw);
        assert_eq!(kept_sha, wrong_sha);
        assert!(!effect_file.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn workflow_state_never_authorizes_bot_run_link() {
        let (root, db) = open_test_db("forged-bot-link");
        seed_bot_only(&db, "b10-lnk-bot");
        db.create_bot_workflow_definition(
            "b10-lnk-bot",
            &json!({
                "workflowId": "b10-lnk-wf",
                "name": "Ask Flow",
                "enabled": true,
                "steps": [
                    {
                        "stepName": "gate",
                        "kind": "ask_owner",
                        "question": "Approve?",
                        "outputKey": "ans"
                    }
                ]
            }),
        )
        .expect("create wf");

        let err_out = db
            .create_bot_workflow_definition(
                "b10-lnk-bot",
                &json!({
                    "workflowId": "b10-bad-out",
                    "name": "Reserved outputKey",
                    "enabled": true,
                    "steps": [
                        {
                            "stepName": "gate",
                            "kind": "ask_owner",
                            "question": "Approve?",
                            "outputKey": "botRunId"
                        }
                    ]
                }),
            )
            .expect_err("reserved outputKey botRunId must be rejected");
        assert!(matches!(
            err_out,
            DbError::InvalidInput {
                code: "invalid_workflow_definition",
                ..
            }
        ));

        let bot_run = db
            .create_bot_run(
                "b10-lnk-bot",
                &json!({ "domain": "custom", "prompt": "work" }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create bot run");
        let bot_run_id = bot_run["runId"].as_str().expect("runId").to_string();

        for bad_val in [json!(bot_run_id), json!(null), json!(42)] {
            let err_start = db
                .start_bot_workflow_run(
                    "b10-lnk-bot",
                    "b10-lnk-wf",
                    &json!({
                        "workflowRunId": "b10-lnk-bad-start",
                        "initialState": { "botRunId": bad_val }
                    }),
                )
                .expect_err("initialState.botRunId must be rejected");
            assert!(matches!(
                err_start,
                DbError::InvalidInput {
                    code: "invalid_workflow_run",
                    ..
                }
            ));
        }

        let err_create = db
            .create_workflow_run(
                "b10-lnk-bot",
                &json!({ "workflowId": "b10-lnk-wf", "state": { "botRunId": bot_run_id } }),
            )
            .expect_err("create_workflow_run state.botRunId must be rejected");
        assert!(matches!(
            err_create,
            DbError::InvalidInput {
                code: "invalid_workflow_run",
                ..
            }
        ));

        let forged_state = serde_json::to_string(&json!({
            "botRunId": bot_run_id,
            "workflowId": "b10-lnk-wf"
        }))
        .expect("forged state");
        let forged_sha = sha256_lower_hex(forged_state.as_bytes());
        let now = now_millis();
        db.with_conn(|c| {
            c.execute(
                "INSERT INTO workflow_runs (workflow_run_id,workflow_id,definition_version,definition_sha256,bot_id,status,step_count,completed_steps,current_step_index,state_seq,state_json,state_sha256,taint,authority_ceiling,policy_epoch,created_at,updated_at) \
                 VALUES ('b10-forged-run','b10-lnk-wf',1,?1,'b10-lnk-bot','WAITING_HANDOFF',1,0,0,1,?2,?3,0,3,1,?4,?4)",
                params![sha256_lower_hex(b"def"), forged_state, forged_sha, now],
            )?;
            Ok(())
        })
        .expect("insert legacy forged run");

        db.finish_bot_run(&bot_run_id, "DONE", None)
            .expect("finish bot run");
        let forged = db.list_workflow_steps("b10-forged-run").expect("forged");
        assert_eq!(forged["workflowRun"]["status"], "WAITING_HANDOFF");
        assert_eq!(forged["workflowRun"]["completedSteps"], 0);
        let _ = fs::remove_dir_all(&root);
    }

    fn seed_waiting_delegate_multi_step_run(
        db: &DeskDb,
        bot_id: &str,
        wf_id: &str,
        run_id: &str,
        handoff_id: &str,
        steps: Value,
    ) -> (String, String, String, i64) {
        let def = db
            .create_bot_workflow_definition(
                bot_id,
                &json!({
                    "workflowId": wf_id,
                    "name": "Delegate Flow",
                    "enabled": true,
                    "steps": steps,
                }),
            )
            .expect("create delegate def");
        let ver = def["version"].as_i64().expect("ver");
        let sha = jstr(&def, "definitionSha256").to_string();
        let step0 = def["definition"]["steps"][0].clone();
        let step_count = def["definition"]["steps"].as_array().expect("steps").len() as i64;
        let state_str = r#"{"seed":"ok"}"#.to_string();
        let state_sha = sha256_lower_hex(state_str.as_bytes());
        let repo_id = step0["repoId"].as_str().unwrap_or("repo-1");
        let now = now_millis();
        let goal = serde_json::to_string(&json!({
            "stepIndex": 0,
            "stepName": step0["stepName"],
            "kind": "delegate_af",
            "outputKey": step0["outputKey"],
            "repoId": step0["repoId"],
            "taskSummary": step0["taskSummary"],
            "handedState": { "seed": "ok" },
        }))
        .expect("goal json");
        db.with_conn(|c| {
            c.execute(
                "INSERT OR IGNORE INTO projects (id, kind, name, slug, path, is_git_repo, project_mode, created_at, updated_at, archived_at) \
                 VALUES (?1, 'local', 'Repo', ?1, ?2, 1, 'coding', '2026-12-28T00:00:00Z', '2026-12-28T00:00:00Z', NULL)",
                params![repo_id, format!("/tmp/{repo_id}")],
            )?;
            c.execute(
                "INSERT INTO workflow_runs (workflow_run_id,workflow_id,definition_version,definition_sha256,bot_id,status,step_count,completed_steps,current_step_index,state_seq,state_json,state_sha256,taint,authority_ceiling,policy_epoch,created_at,updated_at) \
                 VALUES (?1,?2,?3,?4,?5,'WAITING_HANDOFF',?6,0,0,1,?7,?8,0,3,1,?9,?9)",
                params![run_id, wf_id, ver, sha, bot_id, step_count, state_str, state_sha, now],
            )?;
            c.execute(
                "INSERT INTO workflow_handoffs (handoff_id,workflow_run_id,step_index,generation,kind,token_sha256,goal_json,deadline_at,state,escalation_card_id,result_json,created_at,updated_at) \
                 VALUES (?1,?2,0,1,'delegate_af',?3,?4,?5,'dispatched',NULL,NULL,?6,?6)",
                params![handoff_id, run_id, sha256_lower_hex(b"tok"), goal, now + 60_000, now],
            )?;
            Ok(())
        })
        .expect("seed waiting delegate run");
        (sha, state_str, state_sha, now)
    }

    fn make_delegation_input(
        wf_run_id: &str,
        handoff_id: &str,
        generation: i64,
        bot_id: &str,
        del_run_id: &str,
        step_id: &str,
        repo_id: &str,
    ) -> WorkflowAfDelegationInput {
        WorkflowAfDelegationInput {
            workflow_run_id: wf_run_id.to_string(),
            handoff_id: handoff_id.to_string(),
            generation,
            actor: "local-human".to_string(),
            create: CreateAfDelegationInput {
                delegation_id: None,
                request_id: af_protocol::af_delegation_request_id(del_run_id, step_id),
                bot_id: bot_id.to_string(),
                run_id: del_run_id.to_string(),
                step_id: step_id.to_string(),
                repo_id: repo_id.to_string(),
                task: "Fix bug".to_string(),
                taint: false,
                af_run_id: None,
                status: AF_DELEGATION_STATUS_PENDING.to_string(),
                receipt_json: None,
            },
            submit_json: json!({ "startBody": { "repoId": repo_id } }),
        }
    }

    fn build_valid_evidence(
        delegation_id: &str,
        step_id: &str,
        af_run_id: &str,
        repo_id: &str,
    ) -> crate::af_delegations::WorkflowAfCompletionEvidence {
        let base_commit = "a".repeat(40);
        let head_commit = "b".repeat(40);
        let run_done_line = format!(
            "{{\"schema\":\"af-events/1\",\"name\":\"run.done\",\"attributes\":{{\"agent_flow.run_id\":\"{af_run_id}\",\"agent_flow.seq\":4}}}}"
        );
        let summary_verify_json = r#"[{"name":"test","ok":true}]"#.to_string();
        let tamper_verdict_json = format!(
            "{{\"ruleVersion\":\"2026.12.p1\",\"baseCommit\":\"{base_commit}\",\"headCommit\":\"{head_commit}\",\"passed\":true,\"inspectedFiles\":[\"src/lib.rs\"],\"violations\":[],\"ownerOverride\":null}}"
        );
        let run_done_sha = sha256_lower_hex(run_done_line.as_bytes());
        let tamper_sha = sha256_lower_hex(tamper_verdict_json.as_bytes());
        let scope_sha = sha256_lower_hex(summary_verify_json.as_bytes());
        let composite_sha = sha256_lower_hex(
            json!([af_run_id, head_commit, run_done_sha, scope_sha])
                .to_string()
                .as_bytes(),
        );
        let artifact_sha = sha256_lower_hex(
            json!([
                step_id,
                af_run_id,
                repo_id,
                head_commit,
                run_done_sha,
                tamper_sha,
                scope_sha,
                composite_sha
            ])
            .to_string()
            .as_bytes(),
        );
        let seal = AfRunSeal {
            step_id: step_id.to_string(),
            af_run_id: af_run_id.to_string(),
            repo_id: repo_id.to_string(),
            head_commit_sha: head_commit.clone(),
            run_done_event_sha256: run_done_sha.clone(),
            tamper_verdict_sha256: tamper_sha.clone(),
            scope_exec_output_sha256: scope_sha.clone(),
            composite_artifact_sha256: composite_sha.clone(),
            artifact_sha256: artifact_sha,
        };
        let receipt_json = json!({
            "type": "af_run",
            "delegationId": delegation_id,
            "stepId": step_id,
            "afRunId": af_run_id,
            "repoId": repo_id,
            "headCommitSha": head_commit,
            "runDoneEventSha256": run_done_sha,
            "tamperVerdictSha256": tamper_sha,
            "scopeExecOutputSha256": scope_sha,
            "compositeArtifactSha256": composite_sha,
        });
        crate::af_delegations::WorkflowAfCompletionEvidence {
            completion: crate::af_delegations::AfDelegationCompletion {
                delegation_id: delegation_id.to_string(),
                receipt_json,
                seal,
            },
            run_done_line,
            summary_verify_json,
            tamper_verdict_json,
        }
    }

    fn bind_delegation_running(db: &DeskDb, delegation_id: &str, af_run_id: &str) {
        db.update_af_delegation_status(&crate::af_delegations::UpdateAfDelegationStatusInput {
            delegation_id: delegation_id.to_string(),
            status: crate::af_delegations::AF_DELEGATION_STATUS_RUNNING.to_string(),
            af_run_id: Some(af_run_id.to_string()),
            run_done_event_sha256: None,
            tamper_verdict_sha256: None,
            receipt_json: None,
        })
        .expect("bind delegation running");
    }

    #[test]
    fn delegate_af_link_failure_rolls_back_approval() {
        let (root, db) = open_test_db("d1-rollback-link");
        seed_bot_only(&db, "d1-rb-bot");
        seed_waiting_delegate_multi_step_run(
            &db,
            "d1-rb-bot",
            "d1-rb-wf",
            "d1-rb-run",
            "d1-rb-hoff",
            json!([
                {
                    "stepName": "impl",
                    "kind": "delegate_af",
                    "repoId": "repo-1",
                    "taskSummary": "Fix bug",
                    "outputKey": "af_out"
                }
            ]),
        );
        db.with_conn(|c| {
            c.execute_batch(
                "CREATE TRIGGER fail_wf_del_link BEFORE INSERT ON workflow_af_delegations \
                 BEGIN SELECT RAISE(ABORT, 'forced_link_failure'); END;",
            )?;
            Ok(())
        })
        .expect("install trigger");
        let input = make_delegation_input(
            "d1-rb-run",
            "d1-rb-hoff",
            1,
            "d1-rb-bot",
            "delrun-rb-1",
            "step-rb-1",
            "repo-1",
        );
        assert!(db.approve_workflow_af_delegation(&input).is_err());
        db.with_conn(|c| {
            let dels: i64 = c.query_row("SELECT COUNT(*) FROM af_delegations", [], |r| r.get(0))?;
            let apps: i64 = c.query_row("SELECT COUNT(*) FROM bot_approvals", [], |r| r.get(0))?;
            let wf_st: String = c.query_row(
                "SELECT status FROM workflow_runs WHERE workflow_run_id='d1-rb-run'",
                [],
                |r| r.get(0),
            )?;
            let h_st: String = c.query_row(
                "SELECT state FROM workflow_handoffs WHERE handoff_id='d1-rb-hoff'",
                [],
                |r| r.get(0),
            )?;
            assert_eq!(dels, 0);
            assert_eq!(apps, 0);
            assert_eq!(wf_st, "WAITING_HANDOFF");
            assert_eq!(h_st, "dispatched");
            Ok(())
        })
        .expect("verify full rollback");
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn invalid_current_seal_fails_workflow() {
        let (root, db) = open_test_db("d1-bad-seal");
        seed_bot_only(&db, "d1-bs-bot");
        seed_waiting_delegate_multi_step_run(
            &db,
            "d1-bs-bot",
            "d1-bs-wf",
            "d1-bs-run",
            "d1-bs-hoff",
            json!([
                {
                    "stepName": "impl",
                    "kind": "delegate_af",
                    "repoId": "repo-1",
                    "taskSummary": "Fix bug",
                    "outputKey": "af_out"
                }
            ]),
        );
        let started = db
            .approve_workflow_af_delegation(&make_delegation_input(
                "d1-bs-run",
                "d1-bs-hoff",
                1,
                "d1-bs-bot",
                "delrun-bs-1",
                "step-bs-1",
                "repo-1",
            ))
            .expect("approve");
        bind_delegation_running(&db, &started.delegation.delegation_id, "af-bs-1");
        let mut ev = build_valid_evidence(
            &started.delegation.delegation_id,
            "step-bs-1",
            "af-bs-1",
            "repo-1",
        );
        ev.completion.seal.artifact_sha256 = "f".repeat(64);
        let (failed_del, adv) = db
            .complete_workflow_af_delegation_verified(&ev)
            .expect("invalid seal fails workflow");
        assert_eq!(failed_del.status, AF_DELEGATION_STATUS_FAILED);
        assert_eq!(adv, WorkflowDelegationAdvance::Failed);
        assert_eq!(
            db.list_workflow_steps("d1-bs-run").expect("failed")["workflowRun"]["status"],
            "FAILED"
        );
        assert!(
            db.get_af_run_seal(&started.delegation.delegation_id)
                .expect("no seal")
                .is_none()
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn corrupt_state_is_never_rehashed_on_completion() {
        let (root, db) = open_test_db("d1-corrupt-state");
        seed_bot_only(&db, "d1-cs-bot");
        seed_waiting_delegate_multi_step_run(
            &db,
            "d1-cs-bot",
            "d1-cs-wf",
            "d1-cs-run",
            "d1-cs-hoff",
            json!([
                {
                    "stepName": "impl",
                    "kind": "delegate_af",
                    "repoId": "repo-1",
                    "taskSummary": "Fix bug",
                    "outputKey": "af_out"
                }
            ]),
        );
        let started = db
            .approve_workflow_af_delegation(&make_delegation_input(
                "d1-cs-run",
                "d1-cs-hoff",
                1,
                "d1-cs-bot",
                "delrun-cs-1",
                "step-cs-1",
                "repo-1",
            ))
            .expect("approve");
        bind_delegation_running(&db, &started.delegation.delegation_id, "af-cs-1");
        let bad_state = "{corrupt";
        let bad_sha = "0".repeat(64);
        db.with_conn(|c| {
            c.execute(
                "UPDATE workflow_runs SET state_json=?1, state_sha256=?2 WHERE workflow_run_id='d1-cs-run'",
                params![bad_state, bad_sha],
            )?;
            Ok(())
        })
        .expect("corrupt state");
        let ev = build_valid_evidence(
            &started.delegation.delegation_id,
            "step-cs-1",
            "af-cs-1",
            "repo-1",
        );
        let (del_after, adv) = db
            .complete_workflow_af_delegation_verified(&ev)
            .expect("corrupt state routes to NEEDS_YOU");
        assert_eq!(adv, WorkflowDelegationAdvance::NeedsYou);
        assert_eq!(
            del_after.status,
            crate::af_delegations::AF_DELEGATION_STATUS_RUNNING
        );
        let after = db.list_workflow_steps("d1-cs-run").expect("read");
        assert_eq!(after["workflowRun"]["status"], "NEEDS_YOU");
        assert_eq!(after["workflowRun"]["stateJson"], bad_state);
        assert_eq!(after["workflowRun"]["stateSha256"], bad_sha);
        assert!(
            db.get_af_run_seal(&started.delegation.delegation_id)
                .expect("no seal")
                .is_none()
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn claim_workflow_af_delegation_first_submit_claims_once_and_rejects_stale_or_cancelled() {
        let (root, db) = open_test_db("d1-claim-first");
        seed_bot_only(&db, "d1-cl-bot");
        for (wf, run, hoff, del_run, step_id) in [
            ("cl-wf-1", "cl-run-1", "cl-hoff-1", "cl-dr-1", "cl-st-1"),
            ("cl-wf-2", "cl-run-2", "cl-hoff-2", "cl-dr-2", "cl-st-2"),
            ("cl-wf-3", "cl-run-3", "cl-hoff-3", "cl-dr-3", "cl-st-3"),
        ] {
            seed_waiting_delegate_multi_step_run(
                &db,
                "d1-cl-bot",
                wf,
                run,
                hoff,
                json!([
                    {
                        "stepName": "impl",
                        "kind": "delegate_af",
                        "repoId": "repo-1",
                        "taskSummary": "Fix bug",
                        "outputKey": "af_out"
                    }
                ]),
            );
            db.approve_workflow_af_delegation(&make_delegation_input(
                run,
                hoff,
                1,
                "d1-cl-bot",
                del_run,
                step_id,
                "repo-1",
            ))
            .expect("approve");
        }
        let ids: Vec<String> = db
            .list_recoverable_workflow_af_delegations()
            .expect("list")
            .into_iter()
            .map(|r| r.delegation_id)
            .collect();
        assert_eq!(ids.len(), 3);
        let first = db
            .claim_workflow_af_delegation_first_submit(&ids[0])
            .expect("first claim succeeds");
        assert!(!first.start_attempted);
        let second_err = db
            .claim_workflow_af_delegation_first_submit(&ids[0])
            .expect_err("second claim must fail");
        assert!(matches!(
            second_err,
            DbError::Conflict {
                code: "af_delegation_already_claimed",
                ..
            }
        ));

        db.with_conn(|c| {
            c.execute(
                "UPDATE workflow_runs SET status='CANCELLED' WHERE workflow_run_id='cl-run-2'",
                [],
            )?;
            c.execute(
                "INSERT INTO workflow_handoffs (handoff_id,workflow_run_id,step_index,generation,kind,token_sha256,goal_json,deadline_at,state,escalation_card_id,result_json,created_at,updated_at) \
                 VALUES ('cl-hoff-3-gen2','cl-run-3',0,2,'delegate_af',?1,'{}',?2,'dispatched',NULL,NULL,?3,?3)",
                params![sha256_lower_hex(b"g2"), now_millis() + 60_000, now_millis()],
            )?;
            Ok(())
        })
        .expect("cancel and supersede");
        for stale_id in [&ids[1], &ids[2]] {
            let err = db
                .claim_workflow_af_delegation_first_submit(stale_id)
                .expect_err("cancelled/stale claim must fail");
            assert!(matches!(
                err,
                DbError::Conflict {
                    code: "workflow_delegation_not_active",
                    ..
                }
            ));
            let state = db
                .get_af_delegation_submit_state(stale_id)
                .expect("submit state");
            assert!(!state.start_attempted);
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn decide_rule_cannot_skip_delegate_af() {
        let (root, db) = open_test_db("skip-delegate");
        seed_bot_only(&db, "b10-skip-bot");
        let err = db
            .create_bot_workflow_definition(
                "b10-skip-bot",
                &json!({
                    "workflowId": "b10-skip-wf",
                    "name": "Skip Delegate",
                    "enabled": true,
                    "steps": [
                        {
                            "stepName": "branch",
                            "kind": "decide_rule",
                            "predicate": { "stateKey": "flag", "op": "equals", "expected": true },
                            "thenNextIndex": 2,
                            "elseNextIndex": 1
                        },
                        {
                            "stepName": "impl",
                            "kind": "delegate_af",
                            "repoId": "repo-1",
                            "taskSummary": "Fix",
                            "outputKey": "af_out"
                        },
                        {
                            "stepName": "done",
                            "kind": "ask_owner",
                            "question": "Done?",
                            "outputKey": "ok"
                        }
                    ]
                }),
            )
            .expect_err("decide_rule jumping over delegate_af must be rejected");
        assert!(matches!(
            err,
            DbError::InvalidInput {
                code: "invalid_workflow_definition",
                ..
            }
        ));

        let steps = vec![
            json!({
                "stepName": "branch",
                "kind": "decide_rule",
                "predicate": { "stateKey": "flag", "op": "equals", "expected": true },
                "thenNextIndex": 2,
                "elseNextIndex": 1
            }),
            json!({
                "stepName": "impl",
                "kind": "delegate_af",
                "repoId": "repo-1",
                "taskSummary": "Fix",
                "outputKey": "af_out"
            }),
            json!({
                "stepName": "done",
                "kind": "ask_owner",
                "question": "Done?",
                "outputKey": "ok"
            }),
        ];
        let state_str = r#"{"flag":true}"#;
        let state_sha = sha256_lower_hex(state_str.as_bytes());
        let now = now_millis();
        let (run, _, fail_code) = db
            .with_conn(|c| {
                c.execute(
                    "INSERT INTO workflow_runs (workflow_run_id,workflow_id,definition_version,definition_sha256,bot_id,status,step_count,completed_steps,current_step_index,state_seq,state_json,state_sha256,taint,authority_ceiling,policy_epoch,created_at,updated_at) \
                     VALUES ('b10-skip-run','b10-skip-legacy',1,?1,'b10-skip-bot','PENDING',3,0,0,0,?2,?3,1,1,1,?4,?4)",
                    params![sha256_lower_hex(b"legacy"), state_str, state_sha, now],
                )?;
                execute_steps(c, None, "b10-skip-run", &steps, now, false)
            })
            .expect("execute legacy skip run");
        assert_eq!(run["status"], "FAILED");
        assert_eq!(run["completedSteps"], 0);
        assert_eq!(
            fail_code.as_deref(),
            Some("E_WORKFLOW_CANNOT_SKIP_DELEGATE")
        );
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn deadline_boundaries_and_paused_bot_toctou_guard_block_with_zero_side_effects() {
        let (root, db) = open_test_db("deadline-paused");
        let effect_file = root
            .join("data")
            .join("bots")
            .join("c14-bnd-bot")
            .join("workspace")
            .join("bnd.txt");
        seed_bot_and_workflow(&db, "c14-bnd-bot", "c14-bnd-wf", "bnd.txt");

        let s_zero = db
            .start_bot_workflow_run(
                "c14-bnd-bot",
                "c14-bnd-wf",
                &json!({ "workflowRunId": "c14-dl-zero", "initialState": { "payload": "NO" } }),
            )
            .expect("start zero");
        let hid_zero = s_zero["outcome"]["pendingHandoff"]["handoffId"]
            .as_str()
            .expect("hid_zero")
            .to_string();
        for bad_dl in [0i64, -10i64] {
            db.with_conn(|c| {
                c.execute(
                    "UPDATE workflow_handoffs SET deadline_at=?1 WHERE handoff_id=?2",
                    params![bad_dl, hid_zero],
                )?;
                Ok(())
            })
            .expect("set bad deadline");
            let err = db
                .complete_workflow_handoff_and_advance(
                    "c14-dl-zero",
                    &hid_zero,
                    &json!({ "approved": true }),
                )
                .expect_err("non-positive deadline must expire");
            assert!(
                matches!(
                    err,
                    DbError::Conflict {
                        code: "handoff_expired",
                        ..
                    }
                ),
                "bad_dl={bad_dl} err={err:?}"
            );
        }
        assert!(!effect_file.exists());

        let exact_dl = 5_000_000_000_000i64;
        db.with_conn(|c| {
            c.execute(
                "UPDATE workflow_handoffs SET deadline_at=?1 WHERE handoff_id=?2",
                params![exact_dl, hid_zero],
            )?;
            Ok(())
        })
        .expect("set exact deadline");
        let files = db.file_step_scope();
        let err_eq = db
            .complete_workflow_handoff_with_now(
                "c14-dl-zero",
                &hid_zero,
                &json!({ "approved": true }),
                files.as_ref(),
                || exact_dl,
                false,
            )
            .expect_err("deadline_at == now must expire");
        assert!(
            matches!(
                err_eq,
                DbError::Conflict {
                    code: "handoff_expired",
                    ..
                }
            ),
            "unexpected err: {err_eq:?}"
        );
        assert!(!effect_file.exists());

        let s_paused = db
            .start_bot_workflow_run(
                "c14-bnd-bot",
                "c14-bnd-wf",
                &json!({ "workflowRunId": "c14-paused", "initialState": { "payload": "NO" } }),
            )
            .expect("start paused");
        let hid_paused = s_paused["outcome"]["pendingHandoff"]["handoffId"]
            .as_str()
            .expect("hid_paused")
            .to_string();
        db.with_conn(|c| {
            c.execute(
                "UPDATE bots SET state='paused' WHERE bot_id='c14-bnd-bot'",
                [],
            )?;
            Ok(())
        })
        .expect("pause bot without epoch bump");
        let err_paused = db
            .complete_workflow_handoff_and_advance(
                "c14-paused",
                &hid_paused,
                &json!({ "approved": true }),
            )
            .expect_err("paused bot must fail inside write tx");
        assert!(
            matches!(
                err_paused,
                DbError::Conflict {
                    code: "scope_paused",
                    ..
                }
            ),
            "unexpected err: {err_paused:?}"
        );
        assert!(!effect_file.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn delegate_af_preflight_blocks_prior_file_effects() {
        let (root, db) = open_test_db("delegate-preflight");
        let effect_file = root
            .join("data")
            .join("bots")
            .join("b10-pre-bot")
            .join("workspace")
            .join("early.txt");
        seed_bot_only(&db, "b10-pre-bot");
        db.create_bot_workflow_definition(
            "b10-pre-bot",
            &json!({
                "workflowId": "b10-pre-wf",
                "name": "File Then Delegate",
                "enabled": true,
                "steps": [
                    {
                        "stepName": "write-first",
                        "kind": "file",
                        "mode": "write",
                        "relPath": "early.txt",
                        "contentFromStateKey": "payload",
                        "outputKey": "wrote"
                    },
                    {
                        "stepName": "impl",
                        "kind": "delegate_af",
                        "repoId": "repo-1",
                        "taskSummary": "Ship",
                        "outputKey": "af_out"
                    }
                ]
            }),
        )
        .expect("create workflow");

        let err = db
            .start_bot_workflow_run(
                "b10-pre-bot",
                "b10-pre-wf",
                &json!({
                    "workflowRunId": "b10-pre-run",
                    "taint": 0,
                    "authorityCeiling": 3,
                    "initialState": { "payload": "MUST_NOT_EXIST" }
                }),
            )
            .expect_err("authorized delegate_af workflow must be rejected before step 0");
        assert!(
            matches!(
                err,
                DbError::CapabilityUnavailable {
                    capability: af_protocol::capabilities::CapabilityId::BotsWorkflowHandoffSteps,
                    reason: af_protocol::capabilities::CapabilityUnavailableReason::Disabled,
                    ..
                }
            ),
            "unexpected err: {err:?}"
        );
        assert!(!effect_file.exists());
        assert!(
            db.list_workflow_runs(Some("b10-pre-bot"))
                .expect("runs")
                .is_empty()
        );

        let tainted = db
            .start_bot_workflow_run(
                "b10-pre-bot",
                "b10-pre-wf",
                &json!({
                    "workflowRunId": "b10-pre-tainted",
                    "taint": 1,
                    "authorityCeiling": 3,
                    "initialState": { "payload": "MUST_NOT_EXIST" }
                }),
            )
            .expect("tainted run keeps policy NEEDS_YOU outcome");
        assert_eq!(tainted["workflowRun"]["status"], "NEEDS_YOU");
        assert_eq!(tainted["workflowRun"]["authorityCeiling"], 1);
        assert_eq!(tainted["outcome"]["failureCode"], "E_POLICY_ASK_CEILING");
        assert!(!effect_file.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn definition_change_after_submit_requires_owner() {
        let (root, db) = open_test_db("d1-def-change");
        seed_bot_only(&db, "d1-dc-bot");
        seed_waiting_delegate_multi_step_run(
            &db,
            "d1-dc-bot",
            "d1-dc-wf",
            "d1-dc-run",
            "d1-dc-hoff",
            json!([
                {
                    "stepName": "impl",
                    "kind": "delegate_af",
                    "repoId": "repo-1",
                    "taskSummary": "Fix bug",
                    "outputKey": "af_out"
                }
            ]),
        );
        let started = db
            .approve_workflow_af_delegation(&make_delegation_input(
                "d1-dc-run",
                "d1-dc-hoff",
                1,
                "d1-dc-bot",
                "delrun-dc-1",
                "step-dc-1",
                "repo-1",
            ))
            .expect("approve");
        bind_delegation_running(&db, &started.delegation.delegation_id, "af-dc-1");
        db.update_bot_workflow_definition(
            "d1-dc-bot",
            "d1-dc-wf",
            &json!({
                "steps": [
                    {
                        "stepName": "impl",
                        "kind": "delegate_af",
                        "repoId": "repo-1",
                        "taskSummary": "Different task",
                        "outputKey": "af_out"
                    }
                ]
            }),
        )
        .expect("change definition");
        let after_change = db.list_workflow_steps("d1-dc-run").expect("needs you");
        assert_eq!(after_change["workflowRun"]["status"], "NEEDS_YOU");
        let ev = build_valid_evidence(
            &started.delegation.delegation_id,
            "step-dc-1",
            "af-dc-1",
            "repo-1",
        );
        let (_, adv) = db
            .complete_workflow_af_delegation_verified(&ev)
            .expect("late done after def change ignored");
        assert_eq!(adv, WorkflowDelegationAdvance::Ignored);
        assert_eq!(
            db.list_workflow_steps("d1-dc-run")
                .expect("still needs you")["workflowRun"]["status"],
            "NEEDS_YOU"
        );
        let _ = fs::remove_dir_all(&root);
    }

    fn single_delegate_steps() -> Value {
        json!([
            {
                "stepName": "impl",
                "kind": "delegate_af",
                "repoId": "repo-1",
                "taskSummary": "Fix bug",
                "outputKey": "af_out"
            }
        ])
    }

    fn seed_bound_delegation(db: &DeskDb, bot_id: &str, key: &str) -> (String, String) {
        let run = format!("{key}-run");
        let hoff = format!("{key}-hoff");
        let (sha, ..) = seed_waiting_delegate_multi_step_run(
            db,
            bot_id,
            &format!("{key}-wf"),
            &run,
            &hoff,
            single_delegate_steps(),
        );
        let started = db
            .approve_workflow_af_delegation(&make_delegation_input(
                &run,
                &hoff,
                1,
                bot_id,
                &format!("{key}-dr"),
                &format!("{key}-st"),
                "repo-1",
            ))
            .expect("approve delegation");
        let delegation_id = started.delegation.delegation_id;
        bind_delegation_running(db, &delegation_id, &format!("{key}-af"));
        (sha, delegation_id)
    }

    fn mark_observation_lost(db: &DeskDb, delegation_id: &str, af_run_id: &str) {
        db.update_af_delegation_status(&crate::af_delegations::UpdateAfDelegationStatusInput {
            delegation_id: delegation_id.to_string(),
            status: AF_DELEGATION_STATUS_NEEDS_YOU.to_string(),
            af_run_id: Some(af_run_id.to_string()),
            run_done_event_sha256: None,
            tamper_verdict_sha256: None,
            receipt_json: Some(json!({ "reason": "observation_unavailable" })),
        })
        .expect("observation lost");
    }

    fn recreate_identical_delegate_definition(db: &DeskDb, bot_id: &str, wf_id: &str) {
        db.delete_bot_workflow_definition(bot_id, wf_id)
            .expect("delete definition");
        db.create_bot_workflow_definition(
            bot_id,
            &json!({
                "workflowId": wf_id,
                "name": "Delegate Flow",
                "enabled": true,
                "steps": single_delegate_steps(),
            }),
        )
        .expect("recreate identical definition");
    }

    #[test]
    fn invalidated_delegation_stays_closed_after_identical_definition_returns() {
        let (root, db) = open_test_db("d1-invalidated-return");
        seed_bot_only(&db, "d1-re-bot");
        for (key, observation_lost, toggle_enabled) in [
            ("re-run-recreate", false, false),
            ("re-run-toggle", false, true),
            ("re-lost-recreate", true, false),
            ("re-lost-toggle", true, true),
        ] {
            let (wf, run) = (format!("{key}-wf"), format!("{key}-run"));
            let (pinned_sha, delegation_id) = seed_bound_delegation(&db, "d1-re-bot", key);
            if observation_lost {
                mark_observation_lost(&db, &delegation_id, &format!("{key}-af"));
            }
            if toggle_enabled {
                for enabled in [false, true] {
                    let patch = json!({ "enabled": enabled });
                    db.update_bot_workflow_definition("d1-re-bot", &wf, &patch)
                        .expect("toggle enabled");
                }
            } else {
                recreate_identical_delegate_definition(&db, "d1-re-bot", &wf);
            }

            let def = db
                .get_bot_workflow_definition("d1-re-bot", &wf)
                .expect("current definition");
            let before = db.list_workflow_steps(&run).expect("before");
            let wf_run = &before["workflowRun"];
            assert_eq!(jstr(&def, "definitionSha256"), pinned_sha, "{key}");
            assert_eq!(wf_run["definitionVersion"], def["version"], "{key}");
            assert_eq!(wf_run["status"], "NEEDS_YOU", "{key}");
            assert_eq!(wf_run["completedSteps"], 0, "{key}");

            let recoverable = db
                .list_recoverable_workflow_af_delegations()
                .expect("recoverable");
            assert!(recoverable.is_empty(), "{key}");

            let record_before = db.get_af_delegation(&delegation_id).expect("record");
            let evidence = build_valid_evidence(
                &delegation_id,
                &format!("{key}-st"),
                &format!("{key}-af"),
                "repo-1",
            );
            let (record, advance) = db
                .complete_workflow_af_delegation_verified(&evidence)
                .expect("late completion ignored");
            assert_eq!(advance, WorkflowDelegationAdvance::Ignored, "{key}");
            assert_eq!(record, record_before, "{key}");
            let seal = db.get_af_run_seal(&delegation_id).expect("read seal");
            assert!(seal.is_none(), "{key}");
            let after = db.list_workflow_steps(&run).expect("after");
            assert_eq!(after, before, "{key}");
            assert_eq!(after["handoffs"][0]["state"], "superseded", "{key}");

            let cancelled = db.cancel_workflow_run(&run).expect("owner cancel");
            assert_eq!(cancelled["status"], "CANCELLED", "{key}");
        }
        let _ = fs::remove_dir_all(&root);
    }

    fn cancelled_event_count(db: &DeskDb, run_id: &str) -> i64 {
        db.with_conn(|c| {
            Ok(c.query_row(
                "SELECT COUNT(*) FROM events \
                 WHERE type = 'workflow.run.cancelled' \
                   AND json_extract(payload, '$.workflowRunId') = ?1",
                [run_id],
                |r| r.get(0),
            )?)
        })
        .expect("count cancelled events")
    }

    #[test]
    fn cancel_workflow_run_appends_cancelled_event_only_on_transition() {
        let (root, db) = open_test_db("cancel-event-once");
        seed_bot_and_workflow(&db, "c15-bot", "c15-wf", "c15.txt");

        for (label, status) in [
            ("succeeded", "SUCCEEDED"),
            ("failed", "FAILED"),
            ("cancelled", "CANCELLED"),
        ] {
            let run_id = format!("c15-term-{label}");
            db.start_bot_workflow_run("c15-bot", "c15-wf", &json!({ "workflowRunId": run_id }))
                .expect("start terminal run");
            let now = now_millis();
            db.with_conn(|c| {
                if status == "SUCCEEDED" {
                    c.execute(
                        "UPDATE workflow_runs \
                         SET status = 'SUCCEEDED', completed_steps = step_count, state_seq = 1 \
                         WHERE workflow_run_id = ?1",
                        [&run_id],
                    )?;
                } else {
                    c.execute(
                        "UPDATE workflow_runs SET status = ?2 WHERE workflow_run_id = ?1",
                        params![run_id, status],
                    )?;
                }
                c.execute(
                    "UPDATE workflow_handoffs SET state = 'queued', updated_at = ?2 \
                     WHERE workflow_run_id = ?1",
                    params![run_id, now],
                )?;
                Ok(())
            })
            .expect("set terminal status and queued handoff");
            let had_handoff: i64 = db
                .with_conn(|c| {
                    Ok(c.query_row(
                        "SELECT COUNT(*) FROM workflow_handoffs \
                         WHERE workflow_run_id = ?1 AND state IN ('queued', 'dispatched')",
                        [&run_id],
                        |r| r.get(0),
                    )?)
                })
                .expect("count queued handoffs");
            if had_handoff == 0 {
                db.with_conn(|c| {
                    c.execute(
                        "INSERT INTO workflow_handoffs \
                         (handoff_id, workflow_run_id, step_index, generation, kind, token_sha256, \
                          goal_json, deadline_at, state, escalation_card_id, result_json, created_at, updated_at) \
                         VALUES (?1, ?2, 0, 1, 'ask_owner', ?3, '{}', ?4, 'queued', NULL, NULL, ?5, ?5)",
                        params![
                            format!("c15-hoff-{label}"),
                            run_id,
                            sha256_lower_hex(format!("tok-{label}").as_bytes()),
                            now + 60_000,
                            now,
                        ],
                    )?;
                    Ok(())
                })
                .expect("seed queued handoff");
            }

            let resp = db.cancel_workflow_run(&run_id).expect("late cancel");
            assert_eq!(resp["workflowRunId"], run_id, "{label}");
            assert_eq!(resp["status"], status, "{label}");
            assert_eq!(cancelled_event_count(&db, &run_id), 0, "{label}");

            let active_handoffs: i64 = db
                .with_conn(|c| {
                    Ok(c.query_row(
                        "SELECT COUNT(*) FROM workflow_handoffs \
                         WHERE workflow_run_id = ?1 AND state IN ('queued', 'dispatched')",
                        [&run_id],
                        |r| r.get(0),
                    )?)
                })
                .expect("count remaining handoffs");
            assert_eq!(active_handoffs, 0, "{label}");
        }

        for (label, status) in [("running", "RUNNING"), ("pending", "PENDING")] {
            let run_id = format!("c15-active-{label}");
            db.start_bot_workflow_run("c15-bot", "c15-wf", &json!({ "workflowRunId": run_id }))
                .expect("start active run");
            db.with_conn(|c| {
                c.execute(
                    "UPDATE workflow_runs SET status = ?2 WHERE workflow_run_id = ?1",
                    params![run_id, status],
                )?;
                Ok(())
            })
            .expect("set active status");

            let first = db.cancel_workflow_run(&run_id).expect("first cancel");
            assert_eq!(first["workflowRunId"], run_id, "{label}");
            assert_eq!(first["status"], "CANCELLED", "{label}");
            assert_eq!(cancelled_event_count(&db, &run_id), 1, "{label}");

            let second = db.cancel_workflow_run(&run_id).expect("second cancel");
            assert_eq!(second["workflowRunId"], run_id, "{label}");
            assert_eq!(second["status"], "CANCELLED", "{label}");
            assert_eq!(cancelled_event_count(&db, &run_id), 1, "{label}");
        }

        let bot_run = db
            .create_bot_run(
                "c15-bot",
                &json!({
                    "domain": "custom",
                    "prompt": "routine",
                    "workflowId": "c15-wf"
                }),
                crate::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create bot run");
        let bot_run_id = bot_run["runId"].as_str().expect("runId").to_string();
        let linked_wf_run_id: String = db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT json_extract(payload_json, '$.workflowRunId') \
                     FROM bot_run_events WHERE run_id = ?1 AND seq = 1",
                    [&bot_run_id],
                    |r| r.get(0),
                )?)
            })
            .expect("read linked workflow run id");
        let now = now_millis();
        db.with_conn(|c| {
            c.execute(
                "UPDATE workflow_runs SET status = 'CANCELLED' WHERE workflow_run_id = ?1",
                [&linked_wf_run_id],
            )?;
            c.execute(
                "INSERT INTO bot_restart_continues \
                 (kind, cut_id, resumed_id, bot_id, conversation_id, routine_id, state, reason, \
                  starts, provider, account_id, estop_epoch, created_at_ms) \
                 VALUES ('routine_run', ?1, NULL, 'c15-bot', NULL, 'c15-routine', 'pending', NULL, \
                         0, 'claude', NULL, 0, ?2)",
                params![bot_run_id, now],
            )?;
            Ok(())
        })
        .expect("seed cancelled linked restart continue");

        let linked_resp = db
            .cancel_workflow_run(&linked_wf_run_id)
            .expect("late cancel linked run");
        assert_eq!(linked_resp["status"], "CANCELLED");
        assert_eq!(cancelled_event_count(&db, &linked_wf_run_id), 0);
        let (rc_state, rc_reason): (String, Option<String>) = db
            .with_conn(|c| {
                Ok(c.query_row(
                    "SELECT state, reason FROM bot_restart_continues \
                     WHERE kind = 'routine_run' AND cut_id = ?1",
                    [&bot_run_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?)
            })
            .expect("read restart continue");
        assert_eq!(rc_state, "closed");
        assert_eq!(rc_reason.as_deref(), Some("stopped"));

        let _ = fs::remove_dir_all(&root);
    }
}

#[cfg(all(test, unix))]
mod exec_file_step_tests {
    use std::os::unix::fs::symlink;

    use crate::bot_workflows::{FileStepScope, RunState, exec_file_step_with_home};
    use crate::migrate::DeskDb;
    use crate::write::new_uuid;
    use serde_json::{Map, Value, json};
    use std::fs;
    use std::path::Path;

    fn test_run_state(bot_id: &str) -> RunState {
        let mut state = Map::new();
        state.insert("body".into(), Value::String("payload".into()));
        RunState {
            run_id: "wfr_test".into(),
            bot_id: bot_id.into(),
            wf_id: "wf_test".into(),
            count: 1,
            comp: 0,
            cur: 0,
            seq: 0,
            state,
            taint: 0,
            ceil: 3,
            policy_epoch: 1,
        }
    }

    fn descriptor_login_dirs(data_dir: &Path, home: Option<&str>) -> Vec<String> {
        let mut dirs =
            af_protocol::policy::collect_protected_login_dirs_with_env(Some(data_dir), home, &[]);
        dirs.extend(home.map(|home| {
            af_protocol::policy::resolve_path_for_policy(&Path::new(home).join(".synthetic"))
        }));
        dirs
    }

    #[test]
    fn file_step_uses_injected_login_dirs_and_fails_closed_without_them() {
        let root = std::env::temp_dir().join(format!("af-db-login-dirs-{}", new_uuid()));
        let data_dir = root.join("data");
        let bot_id = "bot-login-dirs";
        let workspace = data_dir.join("bots").join(bot_id).join("workspace");
        let home = workspace.join("home");
        fs::create_dir_all(&home).expect("home");
        let scope = FileStepScope {
            data_dir,
            protected_login_dirs: descriptor_login_dirs,
        };
        let write = |scope: Option<&FileStepScope>, rel: &str| {
            let step = json!({
                "mode": "write",
                "relPath": rel,
                "contentFromStateKey": "body",
                "outputKey": "out"
            });
            exec_file_step_with_home(scope, home.to_str(), &step, &mut test_run_state(bot_id))
        };

        let denied = write(Some(&scope), "home/.synthetic/login.json").expect_err("login dir");
        assert_eq!(denied.0, "E_WF_UNSAFE_PATH");
        assert!(!home.join(".synthetic").exists());

        write(Some(&scope), "home/.synthetic-notes/login.json").expect("sibling dir");
        assert!(home.join(".synthetic-notes/login.json").exists());

        let unwired = write(None, "home/notes.txt").expect_err("missing login dirs");
        assert_eq!(unwired.0, "E_WF_WORKSPACE_UNAVAILABLE");
        assert!(!home.join("notes.txt").exists());

        let mut db = DeskDb::open(&root.join("scope.db"), None).expect("open db");
        assert!(db.file_step_scope().is_none());
        db.set_protected_login_dirs(descriptor_login_dirs);
        assert!(db.file_step_scope().is_some());
        drop(db);
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn exec_file_step_blocks_nested_symlinks_into_git_and_login_dirs() {
        let root = std::env::temp_dir().join(format!("af-db-p8-file-step-{}", new_uuid()));
        let data_dir = root.join("data");
        let bot_id = "bot-p8";
        let workspace = data_dir.join("bots").join(bot_id).join("workspace");
        let fake_git = root.join("repo").join(".git");
        let fake_home = root.join("home");
        let fake_claude = fake_home.join(".claude");
        fs::create_dir_all(&workspace).expect("workspace");
        fs::create_dir_all(&fake_git).expect("fake git");
        fs::create_dir_all(&fake_claude).expect("fake claude");
        let scope = FileStepScope {
            data_dir,
            protected_login_dirs: descriptor_login_dirs,
        };

        symlink(&fake_git, workspace.join("gl")).expect("symlink gl");
        symlink(&fake_claude, workspace.join("cl")).expect("symlink cl");
        symlink(workspace.join("hop2"), workspace.join("hop1")).expect("symlink hop1");
        symlink(fake_git.join("future"), workspace.join("hop2")).expect("symlink hop2");

        for rel in ["gl/newdir/payload", "cl/settings.json", "hop1/sub/payload"] {
            let mut rs = test_run_state(bot_id);
            let step = json!({
                "mode": "write",
                "relPath": rel,
                "contentFromStateKey": "body",
                "outputKey": "out"
            });
            let err = exec_file_step_with_home(Some(&scope), fake_home.to_str(), &step, &mut rs)
                .expect_err(&format!("expected E_WF_UNSAFE_PATH for {rel}"));
            assert_eq!(err.0, "E_WF_UNSAFE_PATH", "rel={rel}");
        }
        assert!(!fake_git.join("newdir").exists());
        assert!(!fake_claude.join("settings.json").exists());
        assert!(!fake_git.join("future").exists());

        let in_ws_home = workspace.join("subhome");
        let in_ws_claude = in_ws_home.join(".claude");
        fs::create_dir_all(&in_ws_claude).expect("in_ws_claude");
        symlink(&in_ws_claude, workspace.join("cl_in_ws")).expect("symlink cl_in_ws");
        let mut rs_in_ws = test_run_state(bot_id);
        let in_ws_step = json!({
            "mode": "write",
            "relPath": "cl_in_ws/settings.json",
            "contentFromStateKey": "body",
            "outputKey": "out"
        });
        let err_in_ws = exec_file_step_with_home(
            Some(&scope),
            in_ws_home.to_str(),
            &in_ws_step,
            &mut rs_in_ws,
        )
        .expect_err("expected E_WF_UNSAFE_PATH for in-workspace login dir");
        assert_eq!(err_in_ws.0, "E_WF_UNSAFE_PATH");
        assert!(!in_ws_claude.join("settings.json").exists());

        let mut rs = test_run_state(bot_id);
        let ok_step = json!({
            "mode": "write",
            "relPath": "notes/ok.txt",
            "contentFromStateKey": "body",
            "outputKey": "out"
        });
        exec_file_step_with_home(Some(&scope), fake_home.to_str(), &ok_step, &mut rs)
            .expect("normal workspace write should succeed");
        assert_eq!(
            fs::read_to_string(workspace.join("notes/ok.txt")).expect("read ok"),
            "payload"
        );
        let _ = fs::remove_dir_all(&root);
    }
}
