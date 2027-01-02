#![forbid(unsafe_code)]

include!("personal_reply_fixture.rs");

async fn grant_read(port: u16, conn_id: &str, bot_id: &str, conv_id: &str, op: &str) {
    let (st, body) = owner_req(
        port,
        "PUT",
        "/api/personal-connections/chat-permission",
        Some(json!({
            "botId": bot_id,
            "connectorId": conn_id,
            "conversationId": conv_id,
            "operation": op,
            "allow": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "grant_read({op}): {body}");
}

#[tokio::test]
async fn read_only_local_drafts_cancel_and_prompt_injection_trigger_zero_sends() {
    let provider = SyntheticProvider::start(ProviderMode::Normal).await;
    let h = TestHarness::start("ro-drafts").await;
    let env = seed_env(&h, provider.addr).await;

    grant_read(
        h.port(),
        &env.gmail_conn_1,
        &env.bot_id,
        &env.conversation_id,
        "mail.list",
    )
    .await;
    grant_read(
        h.port(),
        &env.gmail_conn_1,
        &env.bot_id,
        &env.conversation_id,
        "mail.read",
    )
    .await;
    grant_read(
        h.port(),
        &env.slack_conn_id,
        &env.bot_id,
        &env.conversation_id,
        "channel.history",
    )
    .await;

    let (st, slack_read) = owner_req(
        h.port(),
        "POST",
        &format!("/api/bots/{}/messages", env.bot_id),
        Some(json!({
            "conversationId": env.conversation_id,
            "content": "Show recent Slack messages",
            "personalRead": {
                "connectorId": env.slack_conn_id,
                "operation": "channel.history",
                "requestId": "req-slack-inj-1",
                "args": {
                    "workspaceId": "T_WS1",
                    "channelId": "C_REPLY",
                    "start": "2025-01-01T00:00:00Z",
                    "end": "2025-01-02T00:00:00Z",
                    "limit": 5,
                    "cursor": null,
                    "threadTs": null
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{slack_read}");
    assert_eq!(provider.total_writes(), 0);

    let (st, gmail_draft_resp) = owner_req(
        h.port(),
        "POST",
        &format!("/api/bots/{}/messages", env.bot_id),
        Some(json!({
            "conversationId": env.conversation_id,
            "content": "Draft a reply to Alice",
            "personalReplyDraft": {
                "op": "create",
                "connectionId": env.gmail_conn_1,
                "actionKind": "mail.send",
                "payload": {
                    "to": ["alice@example.com"],
                    "cc": [],
                    "subject": "Re: Quarterly update",
                    "body": "Thanks Alice, I reviewed the numbers.",
                    "replyToMessageId": "msg-inj-1",
                    "threadId": "thread-inj-1"
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{gmail_draft_resp}");
    let gmail_draft_id = gmail_draft_resp["draft"]["draftId"]
        .as_str()
        .expect("gmail draftId")
        .to_string();
    assert_eq!(gmail_draft_resp["draft"]["state"], "draft");
    assert_eq!(provider.total_writes(), 0);

    let (st, edited_draft) = owner_req(
        h.port(),
        "POST",
        &format!("/api/bots/{}/messages", env.bot_id),
        Some(json!({
            "conversationId": env.conversation_id,
            "content": "Update draft text",
            "personalReplyDraft": {
                "op": "edit",
                "draftId": gmail_draft_id,
                "payload": {
                    "to": ["alice@example.com"],
                    "cc": [],
                    "subject": "Re: Quarterly update",
                    "body": "Thanks Alice, looks good to me.",
                    "replyToMessageId": "msg-inj-1",
                    "threadId": "thread-inj-1"
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{edited_draft}");
    assert_eq!(edited_draft["draft"]["revision"], 2);
    assert_eq!(provider.total_writes(), 0);

    let (st, send_denied) = owner_req(
        h.port(),
        "POST",
        &format!("/api/bots/{}/messages", env.bot_id),
        Some(json!({
            "conversationId": env.conversation_id,
            "content": "Request send approval without send permission",
            "personalReplyDraft": {
                "op": "request_send",
                "draftId": gmail_draft_id,
                "deviceScope": "local_only"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{send_denied}");
    assert_eq!(send_denied["error"]["code"], "personal_action_denied");
    assert_eq!(provider.total_writes(), 0);

    let (st, direct_send_err) = owner_req(
        h.port(),
        "POST",
        &format!("/api/bots/{}/messages", env.bot_id),
        Some(json!({
            "conversationId": env.conversation_id,
            "content": "Attempt direct send op",
            "personalReplyDraft": {
                "op": "send",
                "draftId": gmail_draft_id
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{direct_send_err}");
    assert_eq!(provider.total_writes(), 0);

    let (st, suggestion_err) = owner_req(
        h.port(),
        "POST",
        "/api/personal-assist/suggestions/evaluate",
        Some(json!({
            "accountId": "owner-1",
            "deviceId": "desktop_owner:local-human",
            "requestId": "req-s47-1"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE, "{suggestion_err}");
    assert_eq!(provider.total_writes(), 0);

    let (st, cancelled) = owner_req(
        h.port(),
        "POST",
        &format!("/api/bots/{}/messages", env.bot_id),
        Some(json!({
            "conversationId": env.conversation_id,
            "content": "Cancel draft",
            "personalReplyDraft": {
                "op": "cancel",
                "draftId": gmail_draft_id
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{cancelled}");
    assert_eq!(cancelled["cancelled"], true);
    assert_eq!(cancelled["draft"]["state"], "cancelled");
    assert!(cancelled["draft"]["payload"].is_null());
    assert_eq!(provider.total_writes(), 0);

    let (st, legacy_gmail_req) = owner_req(
        h.port(),
        "POST",
        "/api/connectors/gmail-pa15-2/send-request",
        Some(json!({
            "botId": env.bot_id,
            "runId": "run-legacy-1",
            "preview": {
                "connectorId": "gmail-pa15-2",
                "recipientsOrTarget": ["alice@example.com"],
                "subject": "Bypass attempt",
                "bodyPreview": "Should be blocked"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{legacy_gmail_req}");
    assert_eq!(
        legacy_gmail_req["error"]["code"],
        "personal_action_approval_required"
    );

    let (st, legacy_slack_exec) = owner_req(
        h.port(),
        "POST",
        "/api/connectors/slack-pa15-1/send-execute",
        Some(json!({
            "approvalId": "pa_appr_fake",
            "botId": env.bot_id,
            "runId": "run-legacy-2",
            "policyEpoch": 1,
            "preview": {
                "connectorId": "slack-pa15-1",
                "recipientsOrTarget": ["C_REPLY"],
                "bodyPreview": "Should be blocked"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{legacy_slack_exec}");
    assert_eq!(
        legacy_slack_exec["error"]["code"],
        "personal_action_approval_required"
    );

    let db = h.db();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO channel_pairings \
             (id, pairing_id, provider, sender_id, display_name, provenance, scopes_json, is_owner, token_hash, created_at, expires_at) \
             VALUES ('rec-bypass-1', 'pair-bypass-1', 'slack', 'U_OWNER', 'Owner', 'local', '[\"approve\"]', 1, '1111111111111111111111111111111111111111111111111111111111111111', '2025-01-01T00:00:00Z', '2099-01-01T00:00:00Z')",
            [],
        )?;
        Ok(())
    })
    .expect("seed channel pairing");

    let (st, ticket_err) = owner_req(
        h.port(),
        "POST",
        "/api/channels/tickets",
        Some(json!({
            "recordId": "rec-bypass-1",
            "provider": "slack",
            "channelId": "C_REPLY",
            "project": "proj-pa15",
            "run": "run-pa15",
            "actionKey": "act-pa15",
            "connectorId": "slack-pa15-1"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{ticket_err}");
    assert_eq!(
        ticket_err["error"]["code"],
        "personal_action_approval_required"
    );

    let (st, implicit_ticket_err) = owner_req(
        h.port(),
        "POST",
        "/api/channels/tickets",
        Some(json!({
            "recordId": "rec-bypass-1",
            "provider": "slack",
            "channelId": "C_REPLY",
            "project": "proj-pa15",
            "run": "run-pa15",
            "actionKey": "act-pa15-implicit"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{implicit_ticket_err}");
    assert_eq!(
        implicit_ticket_err["error"]["code"],
        "personal_action_approval_required"
    );
    assert_eq!(provider.total_writes(), 0);

    h.shutdown().await;
    provider.stop();
}

#[tokio::test]
async fn strict_provider_targeting_rejects_attachments_reply_all_broadcast_oversized_scope_and_suspended()
 {
    let provider = SyntheticProvider::start(ProviderMode::Normal).await;
    let h = TestHarness::start("strict-targeting").await;
    let env = seed_env(&h, provider.addr).await;

    grant_send(
        h.port(),
        &env.gmail_conn_1,
        &env.bot_id,
        &env.conversation_id,
        "mail.send",
    )
    .await;
    grant_send(
        h.port(),
        &env.slack_conn_id,
        &env.bot_id,
        &env.conversation_id,
        "channel.send",
    )
    .await;

    let (st, att_gmail) = owner_req(
        h.port(),
        "POST",
        "/api/personal-connections/reply-drafts",
        Some(json!({
            "connectionId": env.gmail_conn_1,
            "botId": env.bot_id,
            "conversationId": env.conversation_id,
            "actionKind": "mail.send",
            "payload": {
                "to": ["alice@example.com"],
                "subject": "With attachment",
                "body": "See attached",
                "attachments": [{ "name": "report.pdf" }]
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{att_gmail}");
    assert_eq!(att_gmail["error"]["code"], "attachments_unsupported");

    let (st, reply_all_err) = owner_req(
        h.port(),
        "POST",
        "/api/personal-connections/reply-drafts",
        Some(json!({
            "connectionId": env.gmail_conn_1,
            "botId": env.bot_id,
            "conversationId": env.conversation_id,
            "actionKind": "mail.send",
            "payload": {
                "to": ["alice@example.com"],
                "subject": "Reply all",
                "body": "Hello all",
                "replyAll": true
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{reply_all_err}");
    assert_eq!(reply_all_err["error"]["code"], "reply_all_not_allowed");

    let (st, bcc_err) = owner_req(
        h.port(),
        "POST",
        "/api/personal-connections/reply-drafts",
        Some(json!({
            "connectionId": env.gmail_conn_1,
            "botId": env.bot_id,
            "conversationId": env.conversation_id,
            "actionKind": "mail.send",
            "payload": {
                "to": ["alice@example.com"],
                "bcc": ["hidden@example.com"],
                "subject": "Hidden copy",
                "body": "Hello"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{bcc_err}");
    assert_eq!(bcc_err["error"]["code"], "bcc_not_supported");

    let oversized_mail = "x".repeat(33_000);
    let (st, oversize_gmail) = owner_req(
        h.port(),
        "POST",
        "/api/personal-connections/reply-drafts",
        Some(json!({
            "connectionId": env.gmail_conn_1,
            "botId": env.bot_id,
            "conversationId": env.conversation_id,
            "actionKind": "mail.send",
            "payload": {
                "to": ["alice@example.com"],
                "subject": "Too big",
                "body": oversized_mail
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{oversize_gmail}");
    assert_eq!(oversize_gmail["error"]["code"], "payload_too_large");

    let (st, att_slack) = owner_req(
        h.port(),
        "POST",
        "/api/personal-connections/reply-drafts",
        Some(json!({
            "connectionId": env.slack_conn_id,
            "botId": env.bot_id,
            "conversationId": env.conversation_id,
            "actionKind": "channel.send",
            "payload": {
                "workspaceId": "T_WS1",
                "channelId": "C_REPLY",
                "threadTs": "1700000500.000100",
                "botId": "B_BOT1",
                "text": "Here is a file",
                "attachments": [{ "name": "deck.pdf" }]
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{att_slack}");
    assert_eq!(att_slack["error"]["code"], "attachments_unsupported");

    let (st, bcast_slack) = owner_req(
        h.port(),
        "POST",
        "/api/personal-connections/reply-drafts",
        Some(json!({
            "connectionId": env.slack_conn_id,
            "botId": env.bot_id,
            "conversationId": env.conversation_id,
            "actionKind": "channel.send",
            "payload": {
                "workspaceId": "T_WS1",
                "channelId": "C_REPLY",
                "threadTs": "1700000500.000100",
                "botId": "B_BOT1",
                "text": "Broadcast attempt",
                "replyBroadcast": true
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{bcast_slack}");
    assert_eq!(bcast_slack["error"]["code"], "reply_broadcast_forbidden");

    let (st, ws_mismatch) = owner_req(
        h.port(),
        "POST",
        "/api/personal-connections/reply-drafts",
        Some(json!({
            "connectionId": env.slack_conn_id,
            "botId": env.bot_id,
            "conversationId": env.conversation_id,
            "actionKind": "channel.send",
            "payload": {
                "workspaceId": "T_OTHER_WS",
                "channelId": "C_REPLY",
                "botId": "B_BOT1",
                "text": "Wrong workspace"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{ws_mismatch}");
    assert_eq!(ws_mismatch["error"]["code"], "workspace_mismatch");

    let (st, ch_denied) = owner_req(
        h.port(),
        "POST",
        "/api/personal-connections/reply-drafts",
        Some(json!({
            "connectionId": env.slack_conn_id,
            "botId": env.bot_id,
            "conversationId": env.conversation_id,
            "actionKind": "channel.send",
            "payload": {
                "workspaceId": "T_WS1",
                "channelId": "C_UNLISTED",
                "botId": "B_BOT1",
                "text": "Unlisted channel"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{ch_denied}");
    assert_eq!(ch_denied["error"]["code"], "channel_not_allowlisted");

    let (st, bot_mismatch) = owner_req(
        h.port(),
        "POST",
        "/api/personal-connections/reply-drafts",
        Some(json!({
            "connectionId": env.slack_conn_id,
            "botId": env.bot_id,
            "conversationId": env.conversation_id,
            "actionKind": "channel.send",
            "payload": {
                "workspaceId": "T_WS1",
                "channelId": "C_REPLY",
                "botId": "B_WRONG_BOT",
                "text": "Wrong bot"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{bot_mismatch}");
    assert_eq!(bot_mismatch["error"]["code"], "slack_bot_mismatch");

    let oversized_slack = "y".repeat(17_000);
    let (st, oversize_slack) = owner_req(
        h.port(),
        "POST",
        "/api/personal-connections/reply-drafts",
        Some(json!({
            "connectionId": env.slack_conn_id,
            "botId": env.bot_id,
            "conversationId": env.conversation_id,
            "actionKind": "channel.send",
            "payload": {
                "workspaceId": "T_WS1",
                "channelId": "C_REPLY",
                "botId": "B_BOT1",
                "text": oversized_slack
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY, "{oversize_slack}");
    assert_eq!(oversize_slack["error"]["code"], "payload_too_large");

    h.vault
        .set_secret(
            &format!("personal.{}", env.gmail_conn_1),
            &json!({
                "accessToken": "gmail-readonly-only-token",
                "scopes": ["openid", "https://www.googleapis.com/auth/gmail.readonly"]
            })
            .to_string(),
            PersistenceMode::MemoryOnly,
        )
        .expect("set readonly gmail scope");
    let (st, ro_draft) = owner_req(
        h.port(),
        "POST",
        "/api/personal-connections/reply-drafts",
        Some(json!({
            "connectionId": env.gmail_conn_1,
            "botId": env.bot_id,
            "conversationId": env.conversation_id,
            "actionKind": "mail.send",
            "payload": {
                "to": ["alice@example.com"],
                "subject": "Scope test",
                "body": "Should fail on missing gmail.send scope"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{ro_draft}");
    let ro_draft_id = ro_draft["draft"]["draftId"].as_str().unwrap();
    let (st, ro_req) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/reply-drafts/{ro_draft_id}/request-send"),
        Some(json!({ "deviceScope": "local_only" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{ro_req}");
    let ro_action = &ro_req["action"];
    let ro_aid = ro_action["actionId"].as_str().unwrap();
    let proof = bound_proof(ro_action);
    let (st, _) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{ro_aid}/approve"),
        Some(proof.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, scope_err) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{ro_aid}/execute"),
        Some(proof),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{scope_err}");
    assert_eq!(scope_err["error"]["code"], "insufficient_scope");

    let db = h.db();
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO personal_oauth_suspended (connection_id) VALUES (?1)",
            [&env.gmail_conn_1],
        )?;
        Ok(())
    })
    .expect("suspend gmail account");

    let (st, susp_err) = owner_req(
        h.port(),
        "POST",
        "/api/personal-connections/reply-drafts",
        Some(json!({
            "connectionId": env.gmail_conn_1,
            "botId": env.bot_id,
            "conversationId": env.conversation_id,
            "actionKind": "mail.send",
            "payload": {
                "to": ["alice@example.com"],
                "subject": "Suspended account",
                "body": "Must fail cleanly"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{susp_err}");
    assert_eq!(susp_err["error"]["code"], "account_suspended");

    let (owner_id, _) = db
        .personal_install_owner(false)
        .expect("owner lookup")
        .expect("owner exists");
    db.upsert_connector_with_vault_meta(
        &json!({
            "id": "slack-pa15-empty-allow",
            "kind": "slack",
            "label": "Slack Empty Allowlist",
            "transportMode": "webhook",
            "state": "connected",
            "config": {
                "apiBaseUrl": "http://slack-pa15.test/api",
                "slackBotId": "B_BOT2"
            },
            "allowlist": {
                "allowlistedChannels": []
            }
        }),
        Some("vault:connector.slack-pa15-empty-allow"),
        None,
        None,
    )
    .expect("seed empty allowlist slack");
    let empty_allow_conn = db
        .link_verified_personal_account(&owner_id, "slack-pa15-empty-allow", "T_WS2")
        .expect("link empty allowlist slack");
    grant_send(
        h.port(),
        &empty_allow_conn,
        &env.bot_id,
        &env.conversation_id,
        "channel.send",
    )
    .await;
    let (st, empty_allow_err) = owner_req(
        h.port(),
        "POST",
        "/api/personal-connections/reply-drafts",
        Some(json!({
            "connectionId": empty_allow_conn,
            "botId": env.bot_id,
            "conversationId": env.conversation_id,
            "actionKind": "channel.send",
            "payload": {
                "workspaceId": "T_WS2",
                "channelId": "C_ANY",
                "botId": "B_BOT2",
                "text": "Must fail closed when allowlistedChannels is empty"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::FORBIDDEN, "{empty_allow_err}");
    assert_eq!(empty_allow_err["error"]["code"], "channel_not_allowlisted");
    assert_eq!(provider.total_writes(), 0);

    h.shutdown().await;
    provider.stop();
}

#[tokio::test]
async fn edit_recipient_change_and_account_switch_invalidate_approval_and_deliver_exact_single_send()
 {
    let provider = SyntheticProvider::start(ProviderMode::Normal).await;
    let h = TestHarness::start("invalidation-and-send").await;
    let env = seed_env(&h, provider.addr).await;

    grant_send(
        h.port(),
        &env.gmail_conn_1,
        &env.bot_id,
        &env.conversation_id,
        "mail.send",
    )
    .await;
    grant_send(
        h.port(),
        &env.gmail_conn_2,
        &env.bot_id,
        &env.conversation_id,
        "mail.send",
    )
    .await;
    grant_send(
        h.port(),
        &env.slack_conn_id,
        &env.bot_id,
        &env.conversation_id,
        "channel.send",
    )
    .await;

    let (st, created) = owner_req(
        h.port(),
        "POST",
        &format!("/api/bots/{}/messages", env.bot_id),
        Some(json!({
            "conversationId": env.conversation_id,
            "content": "Create Gmail reply draft",
            "personalReplyDraft": {
                "op": "create",
                "connectionId": env.gmail_conn_1,
                "actionKind": "mail.send",
                "payload": {
                    "to": ["alice@example.com"],
                    "cc": [],
                    "subject": "Re: Project Sync",
                    "body": "Initial draft body",
                    "replyToMessageId": "orig-msg-42",
                    "threadId": "thread-42"
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{created}");
    let draft_id = created["draft"]["draftId"].as_str().unwrap().to_string();

    let (st, req1) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/reply-drafts/{draft_id}/request-send"),
        Some(json!({ "deviceScope": "local_only" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{req1}");
    let action1 = req1["action"].clone();
    let aid1 = action1["actionId"].as_str().unwrap().to_string();
    let proof1 = bound_proof(&action1);

    let (st, _) = owner_req(
        h.port(),
        "PUT",
        &format!("/api/personal-connections/reply-drafts/{draft_id}"),
        Some(json!({
            "payload": {
                "to": ["alice@example.com"],
                "cc": ["bob@example.com"],
                "subject": "Re: Project Sync",
                "body": "Edited body with Bob in CC",
                "replyToMessageId": "orig-msg-42",
                "threadId": "thread-42"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, stale_appr1) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid1}/approve"),
        Some(proof1.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{stale_appr1}");
    let (st, stale_exec1) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid1}/execute"),
        Some(proof1),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{stale_exec1}");
    assert_eq!(provider.total_writes(), 0);

    let (st, req2) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/reply-drafts/{draft_id}/request-send"),
        Some(json!({ "deviceScope": "local_only" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{req2}");
    let action2 = req2["action"].clone();
    let aid2 = action2["actionId"].as_str().unwrap().to_string();
    let proof2 = bound_proof(&action2);

    let (st, switched) = owner_req(
        h.port(),
        "PUT",
        &format!("/api/personal-connections/reply-drafts/{draft_id}"),
        Some(json!({
            "connectionId": env.gmail_conn_2,
            "payload": {
                "to": ["alice@example.com"],
                "cc": ["bob@example.com"],
                "subject": "Re: Project Sync",
                "body": "Final approved body from work account",
                "replyToMessageId": "orig-msg-42",
                "threadId": "thread-42"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{switched}");
    assert_eq!(switched["draft"]["connectionId"], env.gmail_conn_2);
    assert_eq!(switched["draft"]["accountId"], "alice.work@example.com");

    let (st, stale_appr2) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid2}/approve"),
        Some(proof2),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{stale_appr2}");
    assert_eq!(provider.total_writes(), 0);

    let (st, req3) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/reply-drafts/{draft_id}/request-send"),
        Some(json!({ "deviceScope": "local_only" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{req3}");
    let action3 = req3["action"].clone();
    let aid3 = action3["actionId"].as_str().unwrap().to_string();
    let proof3 = bound_proof(&action3);
    assert_eq!(action3["connectionId"], env.gmail_conn_2);

    let (st, approved3) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid3}/approve"),
        Some(proof3.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{approved3}");

    let (st, executed3) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid3}/execute"),
        Some(proof3.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{executed3}");
    assert_eq!(executed3["ok"], true);
    assert_eq!(executed3["state"], "succeeded");
    assert_eq!(provider.gmail_writes(), 1);

    let (st, replay3) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{aid3}/execute"),
        Some(proof3),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{replay3}");
    assert_eq!(provider.gmail_writes(), 1);

    let (st, sent_draft) = owner_req(
        h.port(),
        "GET",
        &format!("/api/personal-connections/reply-drafts/{draft_id}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{sent_draft}");
    assert_eq!(sent_draft["draft"]["state"], "sent");
    assert!(sent_draft["draft"]["payload"].is_null());

    let (st, edit_after_send) = owner_req(
        h.port(),
        "PUT",
        &format!("/api/personal-connections/reply-drafts/{draft_id}"),
        Some(json!({
            "payload": {
                "to": ["alice@example.com"],
                "subject": "Re: Project Sync",
                "body": "Second send attempt via same draft"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{edit_after_send}");
    assert_eq!(provider.gmail_writes(), 1);

    {
        let rec = provider.records.lock().unwrap();
        assert_eq!(rec.gmail_sends.len(), 1);
        let sent = &rec.gmail_sends[0];
        assert_eq!(sent.auth, "Bearer gmail-token-acct-2");
        assert_eq!(sent.thread_id.as_deref(), Some("thread-42"));
        assert!(sent.raw_mime.contains("To: alice@example.com\r\n"));
        assert!(sent.raw_mime.contains("Cc: bob@example.com\r\n"));
        assert!(sent.raw_mime.contains("Subject: Re: Project Sync\r\n"));
        assert!(sent.raw_mime.contains("In-Reply-To: <orig-msg-42>\r\n"));
        assert!(
            sent.raw_mime
                .contains("Final approved body from work account")
        );
    }

    let (st, audit) = owner_req(
        h.port(),
        "GET",
        &format!("/api/personal-connections/actions/{aid3}/audit"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{audit}");
    let audit_str = audit.to_string();
    assert!(!audit_str.contains("Final approved body from work account"));
    assert!(!audit_str.contains("alice@example.com"));
    assert!(!audit_str.contains("Re: Project Sync"));

    let (st, slack_draft) = owner_req(
        h.port(),
        "POST",
        &format!("/api/bots/{}/messages", env.bot_id),
        Some(json!({
            "conversationId": env.conversation_id,
            "content": "Create Slack thread reply draft",
            "personalReplyDraft": {
                "op": "create",
                "connectionId": env.slack_conn_id,
                "actionKind": "channel.send",
                "payload": {
                    "workspaceId": "T_WS1",
                    "channelId": "C_REPLY",
                    "threadTs": "1700000500.000100",
                    "botId": "B_BOT1",
                    "text": "Confirmed Slack thread reply"
                }
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{slack_draft}");
    let slack_did = slack_draft["draft"]["draftId"].as_str().unwrap();

    let (st, slack_req) = owner_req(
        h.port(),
        "POST",
        &format!("/api/bots/{}/messages", env.bot_id),
        Some(json!({
            "conversationId": env.conversation_id,
            "content": "Request Slack send approval",
            "personalReplyDraft": {
                "op": "request_send",
                "draftId": slack_did,
                "deviceScope": "local_only"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{slack_req}");
    let slack_action = &slack_req["action"];
    let slack_aid = slack_action["actionId"].as_str().unwrap();
    let slack_proof = bound_proof(slack_action);
    assert_eq!(provider.slack_writes(), 0);

    let (st, _) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{slack_aid}/approve"),
        Some(slack_proof.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, slack_exec) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/actions/{slack_aid}/execute"),
        Some(slack_proof),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{slack_exec}");
    assert_eq!(slack_exec["ok"], true);
    assert_eq!(provider.slack_writes(), 1);

    {
        let rec = provider.records.lock().unwrap();
        assert_eq!(rec.slack_sends.len(), 1);
        let sent = &rec.slack_sends[0];
        assert_eq!(sent.channel, "C_REPLY");
        assert_eq!(sent.thread_ts.as_deref(), Some("1700000500.000100"));
        assert_eq!(sent.text, "Confirmed Slack thread reply");
        assert!(sent.raw_payload.get("reply_broadcast").is_none());
        assert_eq!(
            sent.raw_payload
                .pointer("/metadata/event_payload/effect_id")
                .and_then(Value::as_str),
            Some(sent.effect_id.as_str())
        );
    }

    h.shutdown().await;
    provider.stop();
}

#[tokio::test]
async fn offline_uncertain_concurrent_double_approve_and_reconnect_reconcile_prevent_extra_sends() {
    let provider = SyntheticProvider::start(ProviderMode::DropAfterWrite).await;
    let h = TestHarness::start("reconcile-safety").await;
    let env = seed_env(&h, provider.addr).await;

    grant_send(
        h.port(),
        &env.gmail_conn_1,
        &env.bot_id,
        &env.conversation_id,
        "mail.send",
    )
    .await;
    grant_send(
        h.port(),
        &env.slack_conn_id,
        &env.bot_id,
        &env.conversation_id,
        "channel.send",
    )
    .await;

    let (st, gmail_draft) = owner_req(
        h.port(),
        "POST",
        "/api/personal-connections/reply-drafts",
        Some(json!({
            "connectionId": env.gmail_conn_1,
            "botId": env.bot_id,
            "conversationId": env.conversation_id,
            "actionKind": "mail.send",
            "payload": {
                "to": ["alice@example.com"],
                "subject": "Re: Uncertain Delivery",
                "body": "Single delivery under network drop",
                "replyToMessageId": "orig-99",
                "threadId": "thread-99"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{gmail_draft}");
    let did = gmail_draft["draft"]["draftId"].as_str().unwrap();
    let (st, req) = owner_req(
        h.port(),
        "POST",
        &format!("/api/personal-connections/reply-drafts/{did}/request-send"),
        Some(json!({ "deviceScope": "local_only" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{req}");
    let action = req["action"].clone();
    let aid = action["actionId"].as_str().unwrap().to_string();
    let proof = bound_proof(&action);

    let p1 = proof.clone();
    let p2 = proof.clone();
    let port = h.port();
    let approve_path = format!("/api/personal-connections/actions/{aid}/approve");
    let ap1 = approve_path.clone();
    let ap2 = approve_path.clone();
    let ((s1, _), (s2, _)) = tokio::join!(
        owner_req(port, "POST", &ap1, Some(p1)),
        owner_req(port, "POST", &ap2, Some(p2)),
    );
    let ok_approvals = usize::from(s1 == StatusCode::OK) + usize::from(s2 == StatusCode::OK);
    let conflict_approvals =
        usize::from(s1 == StatusCode::CONFLICT) + usize::from(s2 == StatusCode::CONFLICT);
    assert_eq!(ok_approvals, 1, "s1={s1} s2={s2}");
    assert_eq!(conflict_approvals, 1, "s1={s1} s2={s2}");

    let ep = format!("/api/personal-connections/actions/{aid}/execute");
    let ((es1, eb1), (es2, eb2)) = tokio::join!(
        owner_req(port, "POST", &ep, Some(proof.clone())),
        owner_req(port, "POST", &ep, Some(proof.clone())),
    );
    assert_eq!(provider.gmail_writes(), 1, "es1={es1} es2={es2}");
    assert!(
        (es1 == StatusCode::BAD_GATEWAY && eb1["state"] == "outcome_uncertain")
            || (es2 == StatusCode::BAD_GATEWAY && eb2["state"] == "outcome_uncertain"),
        "eb1={eb1} eb2={eb2}"
    );
    assert!(
        es1 == StatusCode::CONFLICT || es2 == StatusCode::CONFLICT,
        "es1={es1} es2={es2}"
    );

    let (st, retry_err) = owner_req(port, "POST", &ep, Some(proof)).await;
    assert_eq!(st, StatusCode::CONFLICT, "{retry_err}");
    assert_eq!(provider.gmail_writes(), 1);

    let (st, edit_uncertain_err) = owner_req(
        port,
        "PUT",
        &format!("/api/personal-connections/reply-drafts/{did}"),
        Some(json!({
            "payload": {
                "to": ["alice@example.com"],
                "subject": "Re: Uncertain Delivery",
                "body": "Attempt to detach during uncertain state"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{edit_uncertain_err}");
    assert_eq!(
        edit_uncertain_err["error"]["code"],
        "draft_send_in_flight_or_uncertain"
    );

    provider.set_mode(ProviderMode::Normal);
    let lookups_before = provider.lookups();
    let (st, reconciled) = owner_req(
        port,
        "POST",
        &format!("/api/personal-connections/actions/{aid}/reconcile"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{reconciled}");
    assert_eq!(reconciled["reconciled"], true);
    assert_eq!(reconciled["state"], "succeeded");
    assert_eq!(reconciled["externalRef"], "gmail_sent_1");
    assert_eq!(provider.gmail_writes(), 1);
    assert!(provider.lookups() > lookups_before);

    let (st, reconciled_draft) = owner_req(
        port,
        "GET",
        &format!("/api/personal-connections/reply-drafts/{did}"),
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{reconciled_draft}");
    assert_eq!(reconciled_draft["draft"]["state"], "sent");
    assert!(reconciled_draft["draft"]["payload"].is_null());

    provider.set_mode(ProviderMode::DropAfterWrite);
    let (st, slack_draft) = owner_req(
        port,
        "POST",
        "/api/personal-connections/reply-drafts",
        Some(json!({
            "connectionId": env.slack_conn_id,
            "botId": env.bot_id,
            "conversationId": env.conversation_id,
            "actionKind": "channel.send",
            "payload": {
                "workspaceId": "T_WS1",
                "channelId": "C_REPLY",
                "threadTs": "1700000600.000100",
                "botId": "B_BOT1",
                "text": "Slack uncertain reply"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{slack_draft}");
    let sdid = slack_draft["draft"]["draftId"].as_str().unwrap();
    let (st, sreq) = owner_req(
        port,
        "POST",
        &format!("/api/personal-connections/reply-drafts/{sdid}/request-send"),
        Some(json!({ "deviceScope": "local_only" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{sreq}");
    let sact = sreq["action"].clone();
    let said = sact["actionId"].as_str().unwrap();
    let sproof = bound_proof(&sact);
    let (st, _) = owner_req(
        port,
        "POST",
        &format!("/api/personal-connections/actions/{said}/approve"),
        Some(sproof.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, sexec) = owner_req(
        port,
        "POST",
        &format!("/api/personal-connections/actions/{said}/execute"),
        Some(sproof),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_GATEWAY, "{sexec}");
    assert_eq!(sexec["state"], "outcome_uncertain");
    assert_eq!(provider.slack_writes(), 1);

    provider.set_mode(ProviderMode::Normal);
    let (st, sreconciled) = owner_req(
        port,
        "POST",
        &format!("/api/personal-connections/actions/{said}/reconcile"),
        Some(json!({})),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{sreconciled}");
    assert_eq!(sreconciled["reconciled"], true);
    assert_eq!(sreconciled["state"], "succeeded");
    assert_eq!(provider.slack_writes(), 1);

    let dead_listener = TcpListener::bind("127.0.0.1:0").await.expect("bind");
    let dead_addr = dead_listener.local_addr().expect("dead addr");
    drop(dead_listener);
    h.server
        .set_connector_egress_override("connector.test.example:80", dead_addr);

    let (st, off_draft) = owner_req(
        port,
        "POST",
        "/api/personal-connections/reply-drafts",
        Some(json!({
            "connectionId": env.gmail_conn_1,
            "botId": env.bot_id,
            "conversationId": env.conversation_id,
            "actionKind": "mail.send",
            "payload": {
                "to": ["alice@example.com"],
                "subject": "Offline send",
                "body": "Must not duplicate when offline"
            }
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CREATED, "{off_draft}");
    let odid = off_draft["draft"]["draftId"].as_str().unwrap();
    let (st, oreq) = owner_req(
        port,
        "POST",
        &format!("/api/personal-connections/reply-drafts/{odid}/request-send"),
        Some(json!({ "deviceScope": "local_only" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "{oreq}");
    let oact = oreq["action"].clone();
    let oaid = oact["actionId"].as_str().unwrap();
    let oproof = bound_proof(&oact);
    let (st, _) = owner_req(
        port,
        "POST",
        &format!("/api/personal-connections/actions/{oaid}/approve"),
        Some(oproof.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let (st, oexec) = owner_req(
        port,
        "POST",
        &format!("/api/personal-connections/actions/{oaid}/execute"),
        Some(oproof.clone()),
    )
    .await;
    assert_eq!(st, StatusCode::BAD_GATEWAY, "{oexec}");
    assert_eq!(oexec["state"], "outcome_uncertain");
    let (st, oretry) = owner_req(
        port,
        "POST",
        &format!("/api/personal-connections/actions/{oaid}/execute"),
        Some(oproof),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT, "{oretry}");
    assert_eq!(provider.gmail_writes(), 1);

    h.shutdown().await;
    provider.stop();
}
