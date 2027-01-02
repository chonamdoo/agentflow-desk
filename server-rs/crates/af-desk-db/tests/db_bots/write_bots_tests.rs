#[cfg(test)]
mod bot_name_dedup_tests {
    use std::fs;
    use std::path::PathBuf;

    use rusqlite::params;
    use serde_json::{Value, json};

    use af_desk_db::DeskDb;

    fn open_temp_db() -> (PathBuf, DeskDb) {
        let dir = std::env::temp_dir().join(format!("af-bot-dedup-{}", uuid::Uuid::new_v4()));
        let migrations = af_desk_db::test_support::migrations_dir();
        let db = DeskDb::open(&dir.join("desk.sqlite"), Some(&migrations)).expect("open test db");
        (dir, db)
    }

    #[test]
    fn bot_channel_binding_owner_only_enforced_for_subscription_and_downgrades() {
        let (dir, db) = open_temp_db();

        db.upsert_connector(&json!({
            "id": "conn-slack-unit",
            "kind": "slack",
            "label": "Slack Unit"
        }))
        .expect("create connector");

        db.create_provider_account(&json!({
            "id": "acc-sub-unit",
            "providerKind": "claude",
            "label": "Claude Sub",
            "authMode": "subscription_cli"
        }))
        .expect("create subscription account");
        db.create_provider_account(&json!({
            "id": "acc-api-unit",
            "providerKind": "codex",
            "label": "Codex API",
            "authMode": "api_key",
            "vaultSecretRef": "vault:codex_api"
        }))
        .expect("create api key account");
        db.create_provider_account(&json!({
            "id": "acc-api-claude-unit",
            "providerKind": "claude",
            "label": "Claude API",
            "authMode": "api_key",
            "vaultSecretRef": "vault:claude_api"
        }))
        .expect("create claude api key account");
        db.create_provider_account(&json!({
            "id": "acc-local-unit",
            "providerKind": "ollama",
            "label": "Ollama Local",
            "authMode": "local_none"
        }))
        .expect("create local account");

        db.upsert_provider_binding(
            "bind-host-unit",
            &json!({
                "harness": "agy",
                "model": "gemini-4-neon",
                "authMode": "host_cli_login"
            }),
        )
        .expect("host_cli_login binding");
        db.upsert_provider_binding(
            "bind-sub-acc-unit",
            &json!({
                "harness": "claude-code",
                "model": "claude-sonnet-5-5",
                "authMode": "vault_ref",
                "vaultRef": "vault:sub_placeholder",
                "accountId": "acc-sub-unit"
            }),
        )
        .expect("subscription_cli account binding");
        db.upsert_provider_binding(
            "bind-api-unit",
            &json!({
                "harness": "codex",
                "model": "gpt-6.2",
                "authMode": "vault_ref",
                "vaultRef": "vault:codex_api",
                "accountId": "acc-api-unit"
            }),
        )
        .expect("api_key binding");
        db.upsert_provider_binding(
            "bind-vault-only-unit",
            &json!({
                "harness": "codex",
                "model": "gpt-6.2",
                "authMode": "vault_ref",
                "vaultRef": "vault:codex_only"
            }),
        )
        .expect("vault_ref only binding");
        db.upsert_provider_binding(
            "bind-local-unit",
            &json!({
                "harness": "ollama",
                "model": "llama3",
                "authMode": "none",
                "endpoint": "http://127.0.0.1:11434",
                "accountId": "acc-local-unit"
            }),
        )
        .expect("local_none binding");

        for bot_input in [
            json!({
                "botId": "b-host",
                "slug": "b-host",
                "displayName": "b-host",
                "bindingId": "bind-host-unit",
                "agentHarness": "agy",
                "subagentConfig": { "mode": "off" }
            }),
            json!({
                "botId": "b-sub-acc",
                "slug": "b-sub-acc",
                "displayName": "b-sub-acc",
                "bindingId": "bind-sub-acc-unit",
                "agentHarness": "claude",
                "accountId": "acc-sub-unit",
                "subagentConfig": { "mode": "off" }
            }),
            json!({
                "botId": "b-binding-only-no-pref",
                "slug": "b-binding-only-no-pref",
                "displayName": "b-binding-only-no-pref",
                "bindingId": "bind-api-unit",
                "subagentConfig": { "mode": "off" }
            }),
            json!({
                "botId": "b-ollama-fallback",
                "slug": "b-ollama-fallback",
                "displayName": "b-ollama-fallback",
                "bindingId": "bind-local-unit",
                "agentHarness": "ollama",
                "accountId": "acc-local-unit",
                "subagentConfig": { "mode": "off" }
            }),
            json!({
                "botId": "b-auto-subagent-default",
                "slug": "b-auto-subagent-default",
                "displayName": "b-auto-subagent-default",
                "bindingId": "bind-api-unit",
                "agentHarness": "codex",
                "accountId": "acc-api-unit",
                "subagentConfig": {
                    "mode": "auto",
                    "failoverOnLimit": false,
                    "subAgents": []
                }
            }),
            json!({
                "botId": "b-manual-failover-sub",
                "slug": "b-manual-failover-sub",
                "displayName": "b-manual-failover-sub",
                "bindingId": "bind-api-unit",
                "agentHarness": "codex",
                "accountId": "acc-api-unit",
                "subagentConfig": {
                    "mode": "manual",
                    "failoverOnLimit": true,
                    "subAgents": []
                }
            }),
            json!({
                "botId": "b-route-sub",
                "slug": "b-route-sub",
                "displayName": "b-route-sub",
                "bindingId": "bind-api-unit",
                "agentHarness": "codex",
                "accountId": "acc-api-unit",
                "subagentConfig": { "mode": "off" }
            }),
            json!({
                "botId": "b-unbound",
                "slug": "b-unbound",
                "displayName": "b-unbound"
            }),
            json!({
                "botId": "b-api",
                "slug": "b-api",
                "displayName": "b-api",
                "bindingId": "bind-api-unit",
                "agentHarness": "codex",
                "accountId": "acc-api-unit",
                "subagentConfig": { "mode": "off" }
            }),
            json!({
                "botId": "b-api-manual",
                "slug": "b-api-manual",
                "displayName": "b-api-manual",
                "bindingId": "bind-vault-only-unit",
                "agentHarness": "codex",
                "accountId": "acc-api-unit",
                "subagentConfig": {
                    "mode": "manual",
                    "failoverOnLimit": false,
                    "subAgents": [
                        { "harness": "claude", "accountId": "acc-api-claude-unit" }
                    ]
                }
            }),
        ] {
            db.create_bot(&bot_input).expect("create bot");
        }

        db.replace_bot_route_steps(
            "b-route-sub",
            "default",
            &[json!({
                "seq": 1,
                "stepKey": "review",
                "slot": "bot_polish",
                "bindingId": "bind-sub-acc-unit"
            })],
        )
        .expect("add subscription route step");

        for sub_bot in [
            "b-host",
            "b-sub-acc",
            "b-binding-only-no-pref",
            "b-ollama-fallback",
            "b-auto-subagent-default",
            "b-manual-failover-sub",
            "b-route-sub",
            "b-unbound",
        ] {
            assert!(
                db.bot_requires_owner_only_chat(sub_bot)
                    .expect("check requires owner only"),
                "{sub_bot} must require ownerOnlyChat"
            );

            let err = db
                .upsert_bot_channel_binding(
                    sub_bot,
                    "conn-slack-unit",
                    "owner_chat",
                    false,
                    &json!({}),
                )
                .expect_err("subscription bot must reject ownerOnlyChat=false");
            assert!(
                matches!(
                    err,
                    af_desk_db::DbError::ForbiddenForBot {
                        code: "subscription_owner_only_required",
                        ..
                    }
                ),
                "unexpected error for {sub_bot}: {err:?}"
            );

            let err = db
                .upsert_bot_channel_binding(
                    sub_bot,
                    "conn-slack-unit",
                    "owner_chat",
                    true,
                    &json!({ "ownerOnlyChat": false }),
                )
                .expect_err("subscription bot must reject allowlist.ownerOnlyChat=false");
            assert!(matches!(
                err,
                af_desk_db::DbError::ForbiddenForBot {
                    code: "subscription_owner_only_required",
                    ..
                }
            ));

            let saved = db
                .upsert_bot_channel_binding(
                    sub_bot,
                    "conn-slack-unit",
                    "read_only",
                    true,
                    &json!({}),
                )
                .expect("subscription bot accepts ownerOnlyChat=true");
            assert_eq!(saved["ownerOnlyChat"], true);
            assert_eq!(saved["allowlist"]["ownerOnlyChat"], true);
        }

        for non_sub_bot in ["b-api", "b-api-manual"] {
            assert!(
                !db.bot_requires_owner_only_chat(non_sub_bot)
                    .expect("check non-subscription"),
                "{non_sub_bot} must not require ownerOnlyChat"
            );

            let saved_open = db
                .upsert_bot_channel_binding(
                    non_sub_bot,
                    "conn-slack-unit",
                    "owner_chat",
                    false,
                    &json!({}),
                )
                .expect("non-subscription bot accepts explicit ownerOnlyChat=false");
            assert_eq!(saved_open["ownerOnlyChat"], false);
            assert_eq!(saved_open["allowlist"]["ownerOnlyChat"], false);
        }

        let err = db
            .switch_bot_binding("b-api", "bind-host-unit", 1)
            .expect_err("switching open channel bot to subscription binding must fail");
        assert!(matches!(
            err,
            af_desk_db::DbError::ForbiddenForBot {
                code: "subscription_owner_only_required",
                ..
            }
        ));
        assert_eq!(
            db.get_bot("b-api").expect("bot")["bindingId"],
            "bind-api-unit"
        );

        let err = db
            .upsert_provider_binding(
                "bind-vault-only-unit",
                &json!({
                    "harness": "codex",
                    "model": "gpt-6.2",
                    "authMode": "host_cli_login"
                }),
            )
            .expect_err("mutating provider binding to host_cli_login for open bot must fail");
        assert!(matches!(
            err,
            af_desk_db::DbError::ForbiddenForBot {
                code: "subscription_owner_only_required",
                ..
            }
        ));
        assert!(
            !db.bot_requires_owner_only_chat("b-api-manual")
                .expect("rolled back")
        );

        let err = db
            .replace_bot_route_steps(
                "b-api",
                "default",
                &[json!({
                    "seq": 1,
                    "stepKey": "draft",
                    "slot": "bot_draft",
                    "bindingId": "bind-host-unit"
                })],
            )
            .expect_err("adding subscription route step to open bot must fail");
        assert!(matches!(
            err,
            af_desk_db::DbError::ForbiddenForBot {
                code: "subscription_owner_only_required",
                ..
            }
        ));

        let err = db
            .update_bot(
                "b-api",
                &json!({
                    "subagentConfig": {
                        "mode": "manual",
                        "failoverOnLimit": false,
                        "subAgents": [
                            { "harness": "claude", "accountId": "acc-sub-unit" }
                        ]
                    }
                }),
            )
            .expect_err("adding subscription subagent to open bot must fail");
        assert!(matches!(
            err,
            af_desk_db::DbError::ForbiddenForBot {
                code: "subscription_owner_only_required",
                ..
            }
        ));

        let err = db
            .update_bot("b-api", &json!({ "agentHarness": "agy" }))
            .expect_err("switching open bot harness preference to agy host CLI must fail");
        assert!(matches!(
            err,
            af_desk_db::DbError::ForbiddenForBot {
                code: "subscription_owner_only_required",
                ..
            }
        ));

        let err = db
            .update_bot("b-api", &json!({ "accountId": null }))
            .expect_err("clearing open bot accountId must fail");
        assert!(matches!(
            err,
            af_desk_db::DbError::ForbiddenForBot {
                code: "subscription_owner_only_required",
                ..
            }
        ));

        let err = db
            .update_provider_account("acc-api-unit", &json!({ "enabled": false }))
            .expect_err("disabling api_key account backing open channel bot must fail");
        assert!(matches!(
            err,
            af_desk_db::DbError::ForbiddenForBot {
                code: "subscription_owner_only_required",
                ..
            }
        ));
        assert_eq!(
            db.get_provider_account("acc-api-unit").expect("acc")["enabled"],
            true
        );

        let err = db
            .delete_provider_account("acc-api-claude-unit")
            .expect_err("deleting api_key subagent account backing open bot must fail");
        assert!(matches!(
            err,
            af_desk_db::DbError::ForbiddenForBot {
                code: "subscription_owner_only_required",
                ..
            }
        ));
        assert!(db.get_provider_account("acc-api-claude-unit").is_ok());

        db.create_bot(&json!({
            "botId": "bot-id-distinct",
            "slug": "bot-slug-distinct",
            "displayName": "Distinct Slug Bot",
            "agentHarness": "codex",
            "accountId": "acc-api-unit",
            "subagentConfig": { "mode": "off" }
        }))
        .expect("create distinct slug bot");
        db.with_conn(|conn| {
            conn.execute_batch("PRAGMA foreign_keys = OFF;")?;
            conn.execute(
                "INSERT INTO bot_channel_bindings \
                 (bot_id, connector_id, mode, owner_only_chat, allowlist_json, created_at, updated_at) \
                 VALUES ('bot-slug-distinct', 'conn-slack-unit', 'owner_chat', 0, '{\"ownerOnlyChat\":false}', 1, 1)",
                [],
            )?;
            conn.execute_batch("PRAGMA foreign_keys = ON;")?;
            Ok(())
        })
        .expect("seed legacy slug-keyed open binding");
        let err = db
            .update_bot("bot-id-distinct", &json!({ "accountId": null }))
            .expect_err("legacy slug-keyed open binding must block downgrade");
        assert!(matches!(
            err,
            af_desk_db::DbError::ForbiddenForBot {
                code: "subscription_owner_only_required",
                ..
            }
        ));
        db.with_conn(|conn| {
            conn.execute(
                "DELETE FROM bot_channel_bindings WHERE bot_id = 'bot-slug-distinct'",
                [],
            )?;
            Ok(())
        })
        .expect("cleanup legacy slug binding");

        let err = db
            .patch_settings_json(&dir, &json!({ "providers": { "disabled": ["codex"] } }))
            .expect_err("disabling primary provider of open channel bot must fail");
        assert!(matches!(
            err,
            af_desk_db::DbError::ForbiddenForBot {
                code: "subscription_owner_only_required",
                ..
            }
        ));
        let err = db
            .toggle_provider_disabled_for_actor(&dir, "codex", false, false)
            .expect_err("toggling off primary provider of open channel bot must fail");
        assert!(matches!(
            err,
            af_desk_db::DbError::ForbiddenForBot {
                code: "subscription_owner_only_required",
                ..
            }
        ));
        db.patch_settings_json(&dir, &json!({ "providers": { "disabled": ["agy"] } }))
            .expect("disabling unrelated provider must succeed");
        db.patch_settings_json(&dir, &json!({ "providers": { "disabled": [] } }))
            .expect("clear disabled providers");

        db.upsert_bot_channel_binding("b-api", "conn-slack-unit", "owner_chat", true, &json!({}))
            .expect("tighten channel binding to ownerOnlyChat=true");
        db.upsert_bot_channel_binding(
            "b-api-manual",
            "conn-slack-unit",
            "owner_chat",
            true,
            &json!({}),
        )
        .expect("tighten manual bot binding");
        db.patch_settings_json(&dir, &json!({ "providers": { "disabled": ["codex"] } }))
            .expect("disabling codex succeeds once open bindings are tightened");
        assert!(
            db.bot_requires_owner_only_chat("b-api")
                .expect("disabled primary harness falls back and requires owner-only")
        );
        db.patch_settings_json(&dir, &json!({ "providers": { "disabled": [] } }))
            .expect("re-enable codex provider");
        db.switch_bot_binding("b-api", "bind-host-unit", 1)
            .expect("switch succeeds once all channel bindings are ownerOnlyChat=true");
        assert!(
            db.bot_requires_owner_only_chat("b-api")
                .expect("now requires owner only")
        );

        db.update_provider_account("acc-sub-unit", &json!({ "enabled": false }))
            .expect("disable subscription account");
        db.update_bot(
            "b-auto-subagent-default",
            &json!({ "subagentConfig": { "mode": "auto" } }),
        )
        .expect("auto mode allowed when no enabled subscription accounts exist");
        db.upsert_bot_channel_binding(
            "b-auto-subagent-default",
            "conn-slack-unit",
            "owner_chat",
            false,
            &json!({}),
        )
        .expect("open channel binding allowed while no active subscription account exists");
        let err = db
            .create_provider_account(&json!({
                "id": "acc-sub-new",
                "providerKind": "codex",
                "label": "New Sub",
                "authMode": "subscription_cli"
            }))
            .expect_err(
                "creating enabled subscription account must fail while open auto bot exists",
            );
        assert!(matches!(
            err,
            af_desk_db::DbError::ForbiddenForBot {
                code: "subscription_owner_only_required",
                ..
            }
        ));
        assert!(db.get_provider_account("acc-sub-new").is_err());

        drop(db);
        fs::remove_dir_all(dir).expect("cleanup temp dir");
    }

    #[test]
    fn set_estop_rolls_back_atomically_on_injected_trigger_failure_and_expires_non_af_atomically_after_drop()
     {
        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open memory db");
        let bot = db
            .create_bot(&json!({ "displayName": "Atomic Estop Bot", "role": "ops" }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("bot id").to_string();
        let run = db
            .create_bot_run(
                &bot_id,
                &json!({ "domain": "custom", "prompt": "atomic" }),
                af_desk_db::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create run");
        let run_id = run["runId"].as_str().expect("run id").to_string();
        let approval = db
            .create_bot_approval(&bot_id, &run_id, "step-atomic", "write_external", None)
            .expect("create bot approval");
        let approval_id = approval["approvalId"]
            .as_str()
            .expect("approval id")
            .to_string();
        let payload_sha = approval["payloadSha256"]
            .as_str()
            .expect("payload sha")
            .to_string();
        let policy_epoch = approval["policyEpoch"].as_i64().expect("epoch");
        db.attach_pending_approval_meta(
            &af_desk_db::bot_approvals::AttachPendingApprovalMetaInput {
                approval_id: &approval_id,
                bot_id: &bot_id,
                run_id: &run_id,
                action_id: "step-atomic",
                action_class: "write_external",
                payload_sha256: &payload_sha,
                policy_epoch,
                tool_name: Some("write_external"),
                target: Some("ext-atomic"),
                question_options: &[],
                prompt: Some("approve atomic write"),
            },
        )
        .expect("attach pending action");

        let conn_rec = db
            .upsert_connector(&json!({
                "id": "conn-atomic-estop",
                "kind": "slack",
                "label": "atomic-slack",
                "transportMode": "webhook"
            }))
            .expect("upsert connector");
        let conn_id = conn_rec["id"].as_str().expect("conn id").to_string();
        db.upsert_bot_channel_binding(&bot_id, &conn_id, "send_with_approval", true, &json!({}))
            .expect("bind bot channel");
        let (outbound_rec, _) = db
            .create_outbound_send_approval(
                &af_desk_db::connectors::CreateOutboundSendApprovalInput {
                    bot_id: bot_id.clone(),
                    run_id: run_id.clone(),
                    action_id: Some("send-atomic-1".to_string()),
                    action_class: "send".to_string(),
                    preview: af_desk_db::connectors::OutboundSendPreviewData {
                        connector_id: conn_id,
                        kind: "slack".to_string(),
                        account_label: "atomic-slack".to_string(),
                        recipients_or_target: vec!["#ops".to_string()],
                        subject: None,
                        body_preview: "atomic rollback check".to_string(),
                        attachment_count: 0,
                        attachment_sha256s: Vec::new(),
                        thread_id: None,
                    },
                    ttl_ms: Some(300_000),
                },
            )
            .expect("create outbound approval");

        let (normal_sess, _) = db
            .create_session(
                &json!({ "provider": "claude", "cwd": "/tmp" }),
                af_desk_db::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create normal session");
        let (af_sess, _) = db
            .create_session(
                &json!({ "provider": "claude", "cwd": "/tmp" }),
                af_desk_db::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create af session");
        db.with_write_tx(|tx| {
            tx.execute(
                "UPDATE sessions SET af_run = 'run-atomic-af-1' WHERE id = ?1",
                params![af_sess.id],
            )?;
            Ok(())
        })
        .expect("bind af_run");

        let now_utc = chrono::Utc::now();
        let created_at = now_utc.to_rfc3339();
        let expires_at = (now_utc + chrono::Duration::seconds(300)).to_rfc3339();
        let normal_hash = af_desk_db::compute_tool_action_hash(
            &normal_sess.id,
            "turn-n",
            "claude",
            "req-n",
            "Bash",
            &json!({ "command": "echo n" }),
        );
        let af_hash = af_desk_db::compute_tool_action_hash(
            &af_sess.id,
            "turn-a",
            "claude",
            "req-a",
            "Edit",
            &json!({ "file_path": "src/lib.rs" }),
        );
        db.create_session_tool_approval(&af_desk_db::CreateSessionToolApprovalInput {
            approval_id: "tapp-atomic-normal",
            session_id: &normal_sess.id,
            turn_id: "turn-n",
            provider: "claude",
            request_id: "req-n",
            tool_name: "Bash",
            tool_input: &json!({ "command": "echo n" }),
            risk_level: af_desk_db::ToolApprovalRiskLevel::High,
            security_warning: None,
            action_hash: &normal_hash,
            created_at: &created_at,
            expires_at: &expires_at,
        })
        .expect("create normal tool approval");
        db.create_session_tool_approval(&af_desk_db::CreateSessionToolApprovalInput {
            approval_id: "tapp-atomic-af",
            session_id: &af_sess.id,
            turn_id: "turn-a",
            provider: "claude",
            request_id: "req-a",
            tool_name: "Edit",
            tool_input: &json!({ "file_path": "src/lib.rs" }),
            risk_level: af_desk_db::ToolApprovalRiskLevel::Medium,
            security_warning: None,
            action_hash: &af_hash,
            created_at: &created_at,
            expires_at: &expires_at,
        })
        .expect("create af tool approval");

        let (estop_before, _, epoch_before) = db.get_estop_state().expect("estop before");
        assert!(!estop_before);

        db.with_write_tx(|tx| {
            tx.execute_batch(
                "CREATE TRIGGER fail_estop_outbound_update \
                 BEFORE UPDATE ON outbound_send_approvals \
                 BEGIN SELECT RAISE(ABORT, 'injected_estop_failure'); END;",
            )?;
            Ok(())
        })
        .expect("install abort trigger");

        let err = db
            .set_estop_with_expired_approvals(true)
            .expect_err("injected trigger failure must abort atomic estop tx");
        assert!(format!("{err}").contains("injected_estop_failure"));

        let (estop_after_fail, _, epoch_after_fail) =
            db.get_estop_state().expect("estop after rollback");
        assert!(!estop_after_fail);
        assert_eq!(epoch_after_fail, epoch_before);
        assert_eq!(
            db.get_bot(&bot_id)
                .expect("bot")
                .get("state")
                .and_then(Value::as_str),
            Some("active")
        );
        assert_eq!(
            db.get_session_tool_approval("tapp-atomic-normal")
                .expect("normal tapp")
                .expect("exists")
                .status,
            af_desk_db::TOOL_APPROVAL_STATUS_PENDING
        );
        assert_eq!(
            db.get_session_tool_approval("tapp-atomic-af")
                .expect("af tapp")
                .expect("exists")
                .status,
            af_desk_db::TOOL_APPROVAL_STATUS_PENDING
        );
        let (ba_st, bpa_st, osa_st): (String, String, String) = db
            .with_conn(|conn| {
                let ba: String = conn.query_row(
                    "SELECT status FROM bot_approvals WHERE approval_id = ?1",
                    [&approval_id],
                    |r| r.get(0),
                )?;
                let bpa: String = conn.query_row(
                    "SELECT status FROM bot_pending_actions WHERE approval_id = ?1",
                    [&approval_id],
                    |r| r.get(0),
                )?;
                let osa: String = conn.query_row(
                    "SELECT status FROM outbound_send_approvals WHERE approval_id = ?1",
                    [&outbound_rec.approval_id],
                    |r| r.get(0),
                )?;
                Ok((ba, bpa, osa))
            })
            .expect("query statuses after rollback");
        assert_eq!(ba_st, "pending");
        assert_eq!(bpa_st, "waiting");
        assert_eq!(osa_st, "pending");

        db.with_write_tx(|tx| {
            tx.execute_batch("DROP TRIGGER fail_estop_outbound_update;")?;
            Ok(())
        })
        .expect("drop abort trigger");

        let (res, expired_ids) = db
            .set_estop_with_expired_approvals(true)
            .expect("atomic estop commit succeeds after dropping trigger");
        assert_eq!(res["estop"], true);
        assert_eq!(res["estopEpoch"], epoch_before + 1);
        assert_eq!(expired_ids, vec!["tapp-atomic-normal".to_string()]);

        let (estop_after_ok, _, epoch_after_ok) = db.get_estop_state().expect("estop after commit");
        assert!(estop_after_ok);
        assert_eq!(epoch_after_ok, epoch_before + 1);
        assert_eq!(
            db.get_session_tool_approval("tapp-atomic-normal")
                .expect("normal tapp after")
                .expect("exists")
                .status,
            af_desk_db::TOOL_APPROVAL_STATUS_EXPIRED
        );
        assert_eq!(
            db.get_session_tool_approval("tapp-atomic-af")
                .expect("af tapp after")
                .expect("exists")
                .status,
            af_desk_db::TOOL_APPROVAL_STATUS_PENDING
        );
        let (ba_st2, bpa_st2, osa_st2): (String, String, String) = db
            .with_conn(|conn| {
                let ba: String = conn.query_row(
                    "SELECT status FROM bot_approvals WHERE approval_id = ?1",
                    [&approval_id],
                    |r| r.get(0),
                )?;
                let bpa: String = conn.query_row(
                    "SELECT status FROM bot_pending_actions WHERE approval_id = ?1",
                    [&approval_id],
                    |r| r.get(0),
                )?;
                let osa: String = conn.query_row(
                    "SELECT status FROM outbound_send_approvals WHERE approval_id = ?1",
                    [&outbound_rec.approval_id],
                    |r| r.get(0),
                )?;
                Ok((ba, bpa, osa))
            })
            .expect("query statuses after commit");
        assert_eq!(ba_st2, "void");
        assert_eq!(bpa_st2, "denied");
        assert_eq!(osa_st2, "rejected");
    }

    #[test]
    fn update_bot_pause_rolls_back_atomically_on_pending_action_trigger_failure() {
        let db = DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
            .expect("open memory db");
        let bot = db
            .create_bot(&json!({ "displayName": "Pause Rollback Bot", "role": "ops" }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("bot id").to_string();
        let run = db
            .create_bot_run(
                &bot_id,
                &json!({ "domain": "custom", "prompt": "pause" }),
                af_desk_db::write_usage::UsageInitiatorKind::Unknown,
            )
            .expect("create run");
        let run_id = run["runId"].as_str().expect("run id").to_string();
        let approval = db
            .create_bot_approval(&bot_id, &run_id, "step-pause", "write_external", None)
            .expect("create approval");
        let approval_id = approval["approvalId"]
            .as_str()
            .expect("approval id")
            .to_string();
        let payload_sha = approval["payloadSha256"]
            .as_str()
            .expect("payload sha")
            .to_string();
        let policy_epoch = approval["policyEpoch"].as_i64().expect("epoch");
        db.attach_pending_approval_meta(
            &af_desk_db::bot_approvals::AttachPendingApprovalMetaInput {
                approval_id: &approval_id,
                bot_id: &bot_id,
                run_id: &run_id,
                action_id: "step-pause",
                action_class: "write_external",
                payload_sha256: &payload_sha,
                policy_epoch,
                tool_name: Some("write_external"),
                target: Some("ext-pause"),
                question_options: &[],
                prompt: Some("approve pause write"),
            },
        )
        .expect("attach pending action");

        db.with_write_tx(|tx| {
            tx.execute_batch(
                "CREATE TRIGGER fail_pause_pending_action_update \
                 BEFORE UPDATE ON bot_pending_actions \
                 BEGIN SELECT RAISE(ABORT, 'injected_pause_failure'); END;",
            )?;
            Ok(())
        })
        .expect("install pause trigger");

        let err = db
            .update_bot(&bot_id, &json!({ "state": "paused" }))
            .expect_err("pause must fail and roll back when bot_pending_actions update fails");
        assert!(format!("{err}").contains("injected_pause_failure"));
        assert_eq!(
            db.get_bot(&bot_id)
                .expect("bot")
                .get("state")
                .and_then(Value::as_str),
            Some("active")
        );
        let ba_st: String = db
            .with_conn(|conn| {
                Ok(conn.query_row(
                    "SELECT status FROM bot_approvals WHERE approval_id = ?1",
                    [&approval_id],
                    |r| r.get(0),
                )?)
            })
            .expect("query bot_approvals");
        assert_eq!(ba_st, "pending");
    }

    #[test]
    fn duplicate_explicit_bot_id_returns_conflict_without_sqlite_leak() {
        let dir =
            std::env::temp_dir().join(format!("af-dup-bot-id-{}", af_desk_db::write::new_uuid()));
        fs::create_dir_all(&dir).expect("create temp dir");
        let db = DeskDb::open(
            &dir.join("desk.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("open db");

        let created = db
            .create_bot(&json!({
                "botId": "c09-dup-bot",
                "slug": "c09-dup-bot",
                "displayName": "C09 First"
            }))
            .expect("create initial bot");
        assert_eq!(created["botId"], "c09-dup-bot");

        let active_err = db
            .create_bot(&json!({
                "botId": "c09-dup-bot",
                "slug": "c09-dup-bot-other",
                "displayName": "C09 Second"
            }))
            .expect_err("duplicate active botId must return Conflict");
        match active_err {
            af_desk_db::DbError::Conflict { code, message } => {
                assert_eq!(code, "bot_already_exists");
                assert!(!message.contains("UNIQUE"));
                assert!(!message.contains("SQLite"));
            }
            other => panic!("expected Conflict, got {other:?}"),
        }
        assert_eq!(db.list_bots().expect("list bots").len(), 1);

        db.archive_bot("c09-dup-bot").expect("archive bot");
        let archived_err = db
            .create_bot(&json!({
                "botId": "c09-dup-bot",
                "slug": "c09-dup-bot-recreate",
                "displayName": "C09 Recreate"
            }))
            .expect_err("duplicate archived botId must return Conflict");
        assert!(matches!(
            archived_err,
            af_desk_db::DbError::Conflict {
                code: "bot_already_exists",
                ..
            }
        ));

        let auto_a = db
            .create_bot(&json!({ "slug": "auto-dup", "displayName": "Auto Dup" }))
            .expect("auto bot a");
        let auto_b = db
            .create_bot(&json!({ "slug": "auto-dup", "displayName": "Auto Dup" }))
            .expect("auto bot b");
        assert_ne!(auto_a["botId"], auto_b["botId"]);
        assert_eq!(auto_b["slug"], "auto-dup-2");

        let pk_mapped = af_desk_db::write_bots::insert_bot_conflict(
            rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error {
                    code: rusqlite::ErrorCode::ConstraintViolation,
                    extended_code: rusqlite::ffi::SQLITE_CONSTRAINT_PRIMARYKEY,
                },
                Some("UNIQUE constraint failed: bots.bot_id".to_string()),
            ),
            "bot-x",
            "slug-x",
        );
        assert!(matches!(
            pk_mapped,
            af_desk_db::DbError::Conflict {
                code: "bot_already_exists",
                ..
            }
        ));
        let slug_mapped = af_desk_db::write_bots::insert_bot_conflict(
            rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error {
                    code: rusqlite::ErrorCode::ConstraintViolation,
                    extended_code: rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE,
                },
                Some("UNIQUE constraint failed: bots.slug".to_string()),
            ),
            "bot-y",
            "slug-y",
        );
        assert!(matches!(
            slug_mapped,
            af_desk_db::DbError::Conflict {
                code: "bot_slug_already_exists",
                ..
            }
        ));

        db.create_bot(&json!({
            "botId": "c09-primary-1",
            "slug": "c09-primary-1",
            "displayName": "Primary One",
            "kind": "primary"
        }))
        .expect("create first active primary bot");
        let second_primary_err = db
            .create_bot(&json!({
                "botId": "c09-primary-2",
                "slug": "c09-primary-2",
                "displayName": "Primary Two",
                "kind": "primary"
            }))
            .expect_err("second active primary bot must return Conflict");
        match second_primary_err {
            af_desk_db::DbError::Conflict { code, message } => {
                assert_eq!(code, "primary_bot_already_exists");
                assert!(!message.contains("UNIQUE"));
                assert!(!message.contains("SQLite"));
                assert!(!message.contains("bots.kind"));
            }
            other => panic!("expected primary_bot_already_exists, got {other:?}"),
        }

        db.archive_bot("c09-primary-1")
            .expect("archive first primary bot");
        let replacement_primary = db
            .create_bot(&json!({
                "botId": "c09-primary-3",
                "slug": "c09-primary-3",
                "displayName": "Primary Replacement",
                "kind": "primary"
            }))
            .expect("recreating active primary bot after archiving prior primary must succeed");
        assert_eq!(replacement_primary["botId"], "c09-primary-3");
        assert_eq!(replacement_primary["kind"], "primary");

        let primary_mapped = af_desk_db::write_bots::insert_bot_conflict(
            rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error {
                    code: rusqlite::ErrorCode::ConstraintViolation,
                    extended_code: rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE,
                },
                Some("UNIQUE constraint failed: bots.kind".to_string()),
            ),
            "bot-p",
            "slug-p",
        );
        assert!(matches!(
            primary_mapped,
            af_desk_db::DbError::Conflict {
                code: "primary_bot_already_exists",
                ..
            }
        ));
        let generic_mapped = af_desk_db::write_bots::insert_bot_conflict(
            rusqlite::Error::SqliteFailure(
                rusqlite::ffi::Error {
                    code: rusqlite::ErrorCode::ConstraintViolation,
                    extended_code: rusqlite::ffi::SQLITE_CONSTRAINT_UNIQUE,
                },
                Some("UNIQUE constraint failed: bots.future_unique_col".to_string()),
            ),
            "bot-z",
            "slug-z",
        );
        assert!(matches!(
            generic_mapped,
            af_desk_db::DbError::Conflict {
                code: "bot_conflict",
                ..
            }
        ));

        drop(db);
        fs::remove_dir_all(dir).expect("cleanup temp dir");
    }

    #[test]
    fn bot_instructions_keep_json_examples_and_still_reject_secrets_and_broken_json() {
        let (dir, db) = open_temp_db();
        let token = format!("ghp_{}", "a1B2".repeat(9));
        let saved = "출력 예시: {\"ok\": true}\n{\"ok\": true}\n그리고 짧게 답해요.";

        let bot = db
            .create_bot(&json!({ "displayName": "예시 봇", "instructionsMd": saved }))
            .expect("create with JSON examples followed by text");
        let bot_id = bot["botId"].as_str().expect("bot id").to_string();
        let stored = || {
            db.get_bot_instructions_md(&bot_id)
                .expect("read instructions")
        };
        assert_eq!(stored().as_deref(), Some(saved));

        let updated = "{\"count\": 1} 뒤에 설명이 있어요.";
        db.update_bot(&bot_id, &json!({ "instructionsMd": updated }))
            .expect("update with a JSON example followed by text");
        assert_eq!(stored().as_deref(), Some(updated));
        let bots_before = db.list_bots().expect("list bots").len();

        for (instructions, expected) in [
            (
                format!("예시: {{\"note\": \"{token}\"}} 뒤의 글"),
                "secret_detected",
            ),
            (
                r#"예시: {"token": "test-only-value"} 뒤의 글"#.to_string(),
                "secret_detected",
            ),
            (
                format!("예시: {{\"ok\": true}}\n토큰: {token}"),
                "secret_detected",
            ),
            (
                format!("{{\"ok\": true}}\n{{\"ok\": true}}\n토큰: {token}"),
                "secret_detected",
            ),
            (
                r#"{"ok": true} Bearer test_only_credential"#.to_string(),
                "secret_detected",
            ),
            (
                r#"예시: {"ok": true} 뒤 {"next": "unfinished"#.to_string(),
                "secret_inspection_indeterminate",
            ),
            (
                r#"{"next": "unfinished"#.to_string(),
                "secret_inspection_indeterminate",
            ),
        ] {
            let input = json!({ "displayName": "거절 봇", "instructionsMd": instructions });
            for result in [db.create_bot(&input), db.update_bot(&bot_id, &input)] {
                match result {
                    Err(af_desk_db::DbError::InvalidInput { code, .. }) => {
                        assert_eq!(code, expected, "{instructions}");
                    }
                    other => panic!("{instructions} must be rejected, got {other:?}"),
                }
            }
        }

        for field in ["projectId", "model"] {
            let input = json!({ "displayName": "다른 칸", (field): updated });
            match db.create_bot(&input) {
                Err(af_desk_db::DbError::InvalidInput { code, .. }) => {
                    assert_eq!(code, "secret_inspection_indeterminate", "{field}");
                }
                other => panic!("{field} keeps the plain text check, got {other:?}"),
            }
        }

        assert_eq!(stored().as_deref(), Some(updated));
        assert_eq!(db.list_bots().expect("list bots").len(), bots_before);

        drop(db);
        fs::remove_dir_all(dir).expect("cleanup temp dir");
    }

    #[test]
    fn bot_write_mode_defaults_read_only_persists_workspace_write_and_rejects_invalid() {
        let (dir, db) = open_temp_db();
        let created = db
            .create_bot(&json!({
                "displayName": "Writer Bot",
                "role": "coder"
            }))
            .expect("create default bot");
        let bot_id = created["botId"].as_str().expect("botId");
        assert_eq!(created["writeMode"], "read_only");

        let updated = db
            .update_bot(bot_id, &json!({ "writeMode": "workspace_write" }))
            .expect("patch writeMode");
        assert_eq!(updated["writeMode"], "workspace_write");

        let detail = db.get_bot_detail_payload(bot_id).expect("detail");
        assert_eq!(detail["writeMode"], "workspace_write");

        let err = db
            .update_bot(bot_id, &json!({ "writeMode": "full_bypass" }))
            .expect_err("invalid writeMode must be rejected");
        assert!(matches!(
            err,
            af_desk_db::DbError::InvalidInput {
                code: "invalid_bot_write_mode",
                ..
            }
        ));

        let imported_bot = db
            .create_bot(&json!({
                "displayName": "Imported Bot",
                "role": "coder",
                "origin": "imported",
                "writeMode": "workspace_write"
            }))
            .expect("create imported bot");
        assert_eq!(imported_bot["writeMode"], "read_only");

        let first_party_preset_bot = db
            .create_bot(&json!({
                "displayName": "MVP App Builder",
                "role": "coder",
                "originTemplateId": "mvp-app-builder"
            }))
            .expect("create first-party preset bot");
        assert_eq!(first_party_preset_bot["writeMode"], "read_only");
        let first_party_id = first_party_preset_bot["botId"]
            .as_str()
            .expect("first-party id");
        let first_party_patched = db
            .update_bot(first_party_id, &json!({ "writeMode": "workspace_write" }))
            .expect("owner must be able to toggle first-party preset to workspace_write");
        assert_eq!(first_party_patched["writeMode"], "workspace_write");

        let trusted_tpl_bot = db
            .create_bot(&json!({
                "displayName": "UI Preset Bot",
                "role": "ui-designer",
                "originTemplateId": "ui-design",
                "writeMode": "workspace_write"
            }))
            .expect("create trusted preset bot");
        assert_eq!(trusted_tpl_bot["writeMode"], "workspace_write");

        let coding_lead_bot = db
            .create_bot(&json!({
                "displayName": "Coding Lead Bot",
                "role": "coder",
                "originTemplateId": "coding-lead",
                "writeMode": "workspace_write"
            }))
            .expect("create coding-lead preset bot");
        assert_eq!(coding_lead_bot["writeMode"], "workspace_write");

        for (label, payload) in [
            (
                "imported",
                json!({
                    "displayName": "Imported Flag Bot",
                    "role": "coder",
                    "imported": true,
                    "writeMode": "workspace_write"
                }),
            ),
            (
                "externalTemplate",
                json!({
                    "displayName": "External Template Bot",
                    "role": "coder",
                    "externalTemplate": true,
                    "writeMode": "workspace_write"
                }),
            ),
            (
                "lockSafeTier",
                json!({
                    "displayName": "Safe Tier Locked Bot",
                    "role": "coder",
                    "lockSafeTier": true,
                    "writeMode": "workspace_write"
                }),
            ),
        ] {
            let locked_bot = db.create_bot(&payload).expect(label);
            assert_eq!(
                locked_bot["writeMode"], "read_only",
                "{label} must default read_only"
            );
            let locked_id = locked_bot["botId"].as_str().expect("locked id");
            let locked_patch_err = db
                .update_bot(locked_id, &json!({ "writeMode": "workspace_write" }))
                .expect_err("locked bot must not elevate to workspace_write via PATCH");
            assert!(
                matches!(
                    locked_patch_err,
                    af_desk_db::DbError::Forbidden {
                        code: "bot_write_mode_locked",
                        ..
                    }
                ),
                "{label} PATCH must return bot_write_mode_locked"
            );
        }

        let imported_id = imported_bot["botId"].as_str().expect("imported id");
        let locked_patch_err = db
            .update_bot(imported_id, &json!({ "writeMode": "workspace_write" }))
            .expect_err("imported origin bot must not elevate to workspace_write via PATCH");
        assert!(matches!(
            locked_patch_err,
            af_desk_db::DbError::Forbidden {
                code: "bot_write_mode_locked",
                ..
            }
        ));

        drop(db);
        fs::remove_dir_all(dir).expect("cleanup temp dir");
    }

    #[test]
    fn bot_chat_message_events_emit_spilled_tool_events_and_preserve_small_ones() {
        let dir =
            std::env::temp_dir().join(format!("af-bot-spill-ev-{}", af_desk_db::write::new_uuid()));
        fs::create_dir_all(&dir).expect("create temp dir");
        let db = DeskDb::open(
            &dir.join("desk.db"),
            Some(&af_desk_db::test_support::migrations_dir()),
        )
        .expect("open db");
        let bot = db
            .create_bot(&json!({
                "displayName": "Spill Event Bot",
                "role": "researcher"
            }))
            .expect("create bot");
        let bot_id = bot["botId"].as_str().expect("bot id");

        let read_stored_and_event = |message_id: &str| -> (Value, Value, i64) {
            db.with_conn(|conn| {
                let tools_raw: String = conn.query_row(
                    "SELECT tool_events_json FROM bot_chat_messages WHERE message_id = ?1",
                    [message_id],
                    |r| r.get(0),
                )?;
                let event_raw: String = conn.query_row(
                    "SELECT payload FROM events
                     WHERE type = 'bot.chat.message'
                       AND json_extract(payload, '$.messageId') = ?1
                     ORDER BY seq DESC LIMIT 1",
                    [message_id],
                    |r| r.get(0),
                )?;
                let blob_count: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM tool_output_blobs
                     WHERE owner_kind = 'bot_chat_message' AND owner_id = ?1",
                    [message_id],
                    |r| r.get(0),
                )?;
                let stored: Value = serde_json::from_str(&tools_raw)?;
                let event_payload: Value = serde_json::from_str(&event_raw)?;
                Ok((stored, event_payload["toolEvents"].clone(), blob_count))
            })
            .expect("read stored message and event")
        };

        let turn1 = db
            .upsert_checked_bot_chat_turn(
                bot_id,
                &json!({ "conversationId": "conv-spill-1", "content": "first" }),
                None,
                Ok(()),
            )
            .expect("turn1");
        let mid1 = turn1["assistantMessage"]["messageId"]
            .as_str()
            .expect("mid1");
        let oversized_output = format!(
            "prefix sk-ant-api03-abcdefghijklmnopqrstuvwxyz0123456789ABCDEF {}",
            "X".repeat(af_desk_db::history_paging::TOOL_OUTPUT_PREVIEW_MAX_BYTES + 10_000)
        );
        db.update_bot_chat_message_with_phase_reason_and_tool_events(
            mid1,
            "done",
            af_desk_db::types::BotMessagePhase::Done,
            None,
            &[json!({ "tool": "shell", "output": oversized_output })],
        )
        .expect("update with oversized tool output");
        let (stored1, event1, blobs1) = read_stored_and_event(mid1);
        assert_eq!(blobs1, 1);
        assert_eq!(event1, stored1);
        assert_eq!(event1[0]["truncated"], true);
        assert!(event1[0]["toolOutputBlobId"].as_str().is_some());
        let preview1 = event1[0]["output"].as_str().expect("preview1");
        assert_eq!(
            preview1.len(),
            af_desk_db::history_paging::TOOL_OUTPUT_PREVIEW_MAX_BYTES
        );
        assert!(!preview1.contains("sk-ant-api03"));

        let turn2 = db
            .upsert_checked_bot_chat_turn(
                bot_id,
                &json!({ "conversationId": "conv-spill-2", "content": "second" }),
                None,
                Ok(()),
            )
            .expect("turn2");
        let mid2 = turn2["assistantMessage"]["messageId"]
            .as_str()
            .expect("mid2");
        let oversized_stdout =
            "Y".repeat(af_desk_db::history_paging::TOOL_OUTPUT_PREVIEW_MAX_BYTES + 4096);
        let estop_epoch = db.get_estop_epoch().expect("estop epoch");
        db.complete_bot_chat_message_and_rotate_resume(
            mid2,
            "done",
            &[json!({ "tool": "shell", "stdout": oversized_stdout })],
            None,
            estop_epoch,
        )
        .expect("complete with oversized stdout");
        let (stored2, event2, blobs2) = read_stored_and_event(mid2);
        assert_eq!(blobs2, 1);
        assert_eq!(event2, stored2);
        assert_eq!(event2[0]["truncated"], true);
        assert!(event2[0]["toolOutputBlobId"].as_str().is_some());
        assert_eq!(
            event2[0]["stdout"].as_str().expect("stdout2").len(),
            af_desk_db::history_paging::TOOL_OUTPUT_PREVIEW_MAX_BYTES
        );

        let turn3 = db
            .upsert_checked_bot_chat_turn(
                bot_id,
                &json!({ "conversationId": "conv-small", "content": "third" }),
                None,
                Ok(()),
            )
            .expect("turn3");
        let mid3 = turn3["assistantMessage"]["messageId"]
            .as_str()
            .expect("mid3");
        let small = vec![json!({ "tool": "shell", "output": "short ok" })];
        db.update_bot_chat_message_with_phase_reason_and_tool_events(
            mid3,
            "done",
            af_desk_db::types::BotMessagePhase::Done,
            None,
            &small,
        )
        .expect("update with small tool output");
        let (stored3, event3, blobs3) = read_stored_and_event(mid3);
        assert_eq!(blobs3, 0);
        assert_eq!(event3, Value::Array(small.clone()));
        assert_eq!(stored3, Value::Array(small));

        drop(db);
        fs::remove_dir_all(dir).expect("cleanup temp dir");
    }
}
