#![forbid(unsafe_code)]

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use af_desk_db::channel_tickets::RecordSignedWebhookDeliveryInput;
use af_desk_db::rusqlite::Connection;
use af_desk_db::write::sha256_lower_hex;
use af_desk_db::{
    ConfirmChannelPairingInput, CreateChannelPairingRequestInput, DbError, DeskDb, ct_eq_hex_64,
};

static TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

fn unique_temp_dir(label: &str) -> PathBuf {
    let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "af-desk-db-pairings-{label}-{}-{seq}-{nanos}",
        std::process::id()
    ));
    fs::create_dir_all(&dir).expect("create temp dir");
    dir
}

fn confirm_input(
    pairing_id: &str,
    code_hash: &str,
    token_hash: &str,
) -> ConfirmChannelPairingInput {
    ConfirmChannelPairingInput {
        pairing_id: pairing_id.to_string(),
        candidate_code_hash: code_hash.to_string(),
        granted_scopes: None,
        granted_projects: None,
        is_owner: false,
        token_hash: token_hash.to_string(),
        ttl_ms: None,
    }
}

#[test]
fn channel_pairings_persist_across_reopen_and_enforce_hashed_code_and_token() {
    let mig_dir = af_desk_db::test_support::migrations_dir();
    let dir = unique_temp_dir("reopen");
    let db_path = dir.join("agentflow.db");
    let code_hash = sha256_lower_hex(b"ABCD2345");
    let token_hash = sha256_lower_hex(b"cdc_0123456789abcdef");

    let (pairing_id, record_id) = {
        let db = DeskDb::open(&db_path, Some(&mig_dir)).expect("open db");
        let pending = db
            .create_channel_pairing_request(&CreateChannelPairingRequestInput {
                provider: "telegram".to_string(),
                sender_id: "tg_db_1".to_string(),
                display_name: "Ops DB".to_string(),
                requested_scopes: vec!["board:read".to_string(), "action:approve".to_string()],
                allowed_projects: Some(vec!["proj-core".to_string()]),
                confirmation_code_hash: code_hash.clone(),
                ttl_ms: None,
            })
            .expect("create pending");
        let bad = db
            .confirm_channel_pairing(&confirm_input(
                &pending.pairing_id,
                &sha256_lower_hex(b"WRONG999"),
                &token_hash,
            ))
            .expect_err("wrong code");
        assert!(matches!(
            bad,
            DbError::InvalidInput {
                code: "invalid_confirmation_code",
                ..
            }
        ));
        let mut ok_in = confirm_input(&pending.pairing_id, &code_hash, &token_hash);
        ok_in.granted_scopes = Some(vec!["board:read".to_string()]);
        ok_in.granted_projects = Some(vec!["proj-core".to_string()]);
        ok_in.is_owner = true;
        let confirmed = db.confirm_channel_pairing(&ok_in).expect("confirm");
        assert!(confirmed.is_owner);
        assert_eq!(confirmed.scopes, vec!["board:read"]);
        db.close().expect("close db");
        (pending.pairing_id, confirmed.id)
    };

    let db = DeskDb::open(&db_path, Some(&mig_dir)).expect("reopen db");
    let listed = db.list_channel_pairings().expect("list after reopen");
    assert!(listed.pending.is_empty());
    assert_eq!(listed.pairings.len(), 1);
    assert_eq!(listed.pairings[0].id, record_id);
    assert_eq!(
        db.verify_channel_pairing_token_hash(&token_hash)
            .expect("verify")
            .expect("active")
            .id,
        record_id
    );
    let replay = db
        .confirm_channel_pairing(&confirm_input(
            &pairing_id,
            &code_hash,
            &sha256_lower_hex(b"other"),
        ))
        .expect_err("replay");
    assert!(matches!(
        replay,
        DbError::Conflict {
            code: "pairing_already_confirmed",
            ..
        }
    ));
    assert!(db.revoke_channel_pairing(&record_id).expect("revoke"));
    assert!(!db.revoke_channel_pairing(&record_id).expect("revoke2"));
    assert!(
        db.verify_channel_pairing_token_hash(&token_hash)
            .expect("verify revoked")
            .is_none()
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn failed_attempts_persist_across_reopen_and_lock_after_five_failures() {
    let mig_dir = af_desk_db::test_support::migrations_dir();
    let dir = unique_temp_dir("lockout");
    let db_path = dir.join("agentflow.db");
    let code_hash = sha256_lower_hex(b"REALCODE");
    let wrong_hash = sha256_lower_hex(b"WRONGCOD");
    let token_hash = sha256_lower_hex(b"token-1");

    let pairing_id = {
        let db = DeskDb::open(&db_path, Some(&mig_dir)).expect("open db");
        let pending = db
            .create_channel_pairing_request(&CreateChannelPairingRequestInput {
                provider: "slack".to_string(),
                sender_id: "U_LOCK_DB".to_string(),
                display_name: "Lock DB".to_string(),
                requested_scopes: vec!["board:read".to_string()],
                allowed_projects: None,
                confirmation_code_hash: code_hash.clone(),
                ttl_ms: None,
            })
            .expect("create pending");
        for _ in 0..3 {
            let err = db
                .confirm_channel_pairing(&confirm_input(
                    &pending.pairing_id,
                    &wrong_hash,
                    &token_hash,
                ))
                .expect_err("wrong");
            assert!(matches!(
                err,
                DbError::InvalidInput {
                    code: "invalid_confirmation_code",
                    ..
                }
            ));
        }
        db.close().expect("close db");
        pending.pairing_id
    };

    let db = DeskDb::open(&db_path, Some(&mig_dir)).expect("reopen db");
    assert!(matches!(
        db.confirm_channel_pairing(&confirm_input(&pairing_id, &wrong_hash, &token_hash))
            .expect_err("4th"),
        DbError::InvalidInput {
            code: "invalid_confirmation_code",
            ..
        }
    ));
    assert!(matches!(
        db.confirm_channel_pairing(&confirm_input(&pairing_id, &wrong_hash, &token_hash))
            .expect_err("5th"),
        DbError::Conflict {
            code: "pairing_locked",
            ..
        }
    ));
    assert!(matches!(
        db.confirm_channel_pairing(&confirm_input(&pairing_id, &code_hash, &token_hash))
            .expect_err("locked"),
        DbError::Conflict {
            code: "pairing_locked",
            ..
        }
    ));
    assert!(ct_eq_hex_64(&code_hash, &code_hash));
    assert!(!ct_eq_hex_64(&code_hash, &wrong_hash));
    assert!(!ct_eq_hex_64("short", "short"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn project_escalation_is_forbidden_and_expired_token_hash_fails_verification() {
    let mig_dir = af_desk_db::test_support::migrations_dir();
    let dir = unique_temp_dir("proj-exp");
    let db_path = dir.join("agentflow.db");
    let code_hash = sha256_lower_hex(b"PROJ1234");
    let token_hash = sha256_lower_hex(b"cdc_expired_test_token_0123456789abcdef");

    let db = DeskDb::open(&db_path, Some(&mig_dir)).expect("open db");
    let pending = db
        .create_channel_pairing_request(&CreateChannelPairingRequestInput {
            provider: "telegram".to_string(),
            sender_id: "tg_proj_1".to_string(),
            display_name: "Proj Guard".to_string(),
            requested_scopes: vec!["board:read".to_string()],
            allowed_projects: Some(vec!["proj-core".to_string()]),
            confirmation_code_hash: code_hash.clone(),
            ttl_ms: None,
        })
        .expect("create pending");

    let mut esc_in = confirm_input(&pending.pairing_id, &code_hash, &token_hash);
    esc_in.granted_projects = Some(vec!["proj-core".to_string(), "proj-secret".to_string()]);
    let esc_err = db
        .confirm_channel_pairing(&esc_in)
        .expect_err("project escalation must fail");
    assert!(matches!(
        esc_err,
        DbError::Forbidden {
            code: "channel_project_escalation",
            ..
        }
    ));

    let ok_in = confirm_input(&pending.pairing_id, &code_hash, &token_hash);
    let confirmed = db.confirm_channel_pairing(&ok_in).expect("confirm");
    assert_eq!(
        db.verify_channel_pairing_token_hash(&token_hash)
            .expect("verify active")
            .expect("some")
            .id,
        confirmed.id
    );

    let conn = Connection::open(&db_path).expect("raw sqlite");
    conn.execute(
        "UPDATE channel_pairings SET expires_at = '2020-01-01T00:00:00.000Z' WHERE id = ?1",
        [&confirmed.id],
    )
    .expect("backdate expires_at");
    assert!(
        db.verify_channel_pairing_token_hash(&token_hash)
            .expect("verify expired")
            .is_none()
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn revoking_pairing_revokes_pending_tickets_and_webhook_dedup_persists_across_reopen() {
    let mig_dir = af_desk_db::test_support::migrations_dir();
    let dir = unique_temp_dir("c16-db");
    let db_path = dir.join("agentflow.db");
    let code_hash = sha256_lower_hex(b"C16REVOK");
    let token_hash = sha256_lower_hex(b"cdc_c16_revoke_test_token_0123456789abcdef");

    let (record_id, ticket_by_rec, ticket_by_pid) = {
        let db = DeskDb::open(&db_path, Some(&mig_dir)).expect("open db");
        let pending = db
            .create_channel_pairing_request(&CreateChannelPairingRequestInput {
                provider: "slack".to_string(),
                sender_id: "U_C16_REV".to_string(),
                display_name: "C16 Revoke".to_string(),
                requested_scopes: vec!["board:read".to_string(), "action:approve".to_string()],
                allowed_projects: Some(vec!["proj-c16".to_string()]),
                confirmation_code_hash: code_hash.clone(),
                ttl_ms: None,
            })
            .expect("create pending");
        let confirmed = db
            .confirm_channel_pairing(&confirm_input(&pending.pairing_id, &code_hash, &token_hash))
            .expect("confirm");
        let t1 = db
            .create_channel_ticket(&af_desk_db::CreateChannelTicketInput {
                record_id: confirmed.id.clone(),
                provider: "slack".to_string(),
                channel_id: "C_OPS".to_string(),
                project: "proj-c16".to_string(),
                run: "run-1".to_string(),
                action_key: "approve-1".to_string(),
                op: "approve".to_string(),
                choice_index: None,
                choice_key: None,
                ttl_ms: None,
            })
            .expect("ticket by record id");
        let t2 = db
            .create_channel_ticket(&af_desk_db::CreateChannelTicketInput {
                record_id: pending.pairing_id.clone(),
                provider: "slack".to_string(),
                channel_id: "C_OPS".to_string(),
                project: "proj-c16".to_string(),
                run: "run-2".to_string(),
                action_key: "approve-2".to_string(),
                op: "approve".to_string(),
                choice_index: None,
                choice_key: None,
                ttl_ms: None,
            })
            .expect("ticket by pairing id");

        let body_1 = br#"{"id":"evt-1"}"#;
        let body_2 = br#"{"id":"evt-2"}"#;
        let body_1_digest = sha256_lower_hex(body_1);
        let body_2_digest = sha256_lower_hex(body_2);
        let env_1 = sha256_lower_hex(b"1700000001.{\"id\":\"evt-1\"}");
        let env_1_ts2 = sha256_lower_hex(b"1700000002.{\"id\":\"evt-1\"}");
        let env_2 = sha256_lower_hex(b"1700000003.{\"id\":\"evt-2\"}");
        assert!(
            db.record_signed_webhook_delivery(RecordSignedWebhookDeliveryInput {
                provider: "slack",
                connector_id: "slack-conn-1",
                envelope_digest: &env_1,
                body_digest: &body_1_digest,
                explicit_delivery_id: Some("deliv-persist-1"),
                body_event_id: Some("id:str:evt-1"),
                ttl_ms: 660_000,
            })
            .expect("first delivery")
        );
        assert!(
            !db.record_signed_webhook_delivery(RecordSignedWebhookDeliveryInput {
                provider: "slack",
                connector_id: "slack-conn-1",
                envelope_digest: &env_1,
                body_digest: &body_1_digest,
                explicit_delivery_id: None,
                body_event_id: Some("id:str:evt-1"),
                ttl_ms: 660_000,
            })
            .expect("same envelope without delivery-id header must dedup")
        );
        assert!(
            !db.record_signed_webhook_delivery(RecordSignedWebhookDeliveryInput {
                provider: "slack",
                connector_id: "slack-conn-1",
                envelope_digest: &env_1_ts2,
                body_digest: &body_1_digest,
                explicit_delivery_id: Some("deliv-persist-1"),
                body_event_id: Some("id:str:evt-1"),
                ttl_ms: 660_000,
            })
            .expect("same delivery-id with new timestamp must dedup")
        );
        assert!(
            db.record_signed_webhook_delivery(RecordSignedWebhookDeliveryInput {
                provider: "slack",
                connector_id: "slack-conn-1",
                envelope_digest: &env_2,
                body_digest: &body_2_digest,
                explicit_delivery_id: None,
                body_event_id: Some("id:str:evt-2"),
                ttl_ms: 660_000,
            })
            .expect("distinct event must be accepted")
        );

        let shared_open_body = br#"{"id":"ent-42","action":"opened"}"#;
        let shared_close_body = br#"{"id":"ent-42","action":"closed"}"#;
        let open_digest = sha256_lower_hex(shared_open_body);
        let close_digest = sha256_lower_hex(shared_close_body);
        let open_env = sha256_lower_hex(b"1700000010.{\"id\":\"ent-42\",\"action\":\"opened\"}");
        let close_env = sha256_lower_hex(b"1700000011.{\"id\":\"ent-42\",\"action\":\"closed\"}");
        assert!(
            db.record_signed_webhook_delivery(RecordSignedWebhookDeliveryInput {
                provider: "slack",
                connector_id: "slack-conn-1",
                envelope_digest: &open_env,
                body_digest: &open_digest,
                explicit_delivery_id: Some("deliv-shared-open"),
                body_event_id: Some("id:str:ent-42"),
                ttl_ms: 660_000,
            })
            .expect("first shared-id event with explicit delivery header")
        );
        assert!(
            db.record_signed_webhook_delivery(RecordSignedWebhookDeliveryInput {
                provider: "slack",
                connector_id: "slack-conn-1",
                envelope_digest: &close_env,
                body_digest: &close_digest,
                explicit_delivery_id: Some("deliv-shared-close"),
                body_event_id: Some("id:str:ent-42"),
                ttl_ms: 660_000,
            })
            .expect("second distinct shared-id event with different explicit delivery header must not be dropped")
        );

        let ns_cases = [
            (br#"{"id":42}"#.as_slice(), "id:num:42", "1700000020"),
            (br#"{"id":"42"}"#.as_slice(), "id:str:42", "1700000021"),
            (
                br#"{"event_id":"42"}"#.as_slice(),
                "event_id:str:42",
                "1700000022",
            ),
            (
                br#"{"update_id":42}"#.as_slice(),
                "update_id:num:42",
                "1700000023",
            ),
        ];
        for (payload, body_id, ts) in ns_cases {
            let env =
                sha256_lower_hex(format!("{ts}.{}", String::from_utf8_lossy(payload)).as_bytes());
            let bdig = sha256_lower_hex(payload);
            assert!(
                db.record_signed_webhook_delivery(RecordSignedWebhookDeliveryInput {
                    provider: "slack",
                    connector_id: "slack-conn-1",
                    envelope_digest: &env,
                    body_digest: &bdig,
                    explicit_delivery_id: None,
                    body_event_id: Some(body_id),
                    ttl_ms: 660_000,
                })
                .expect("typed/namespaced body id must not collide"),
                "collision for {body_id}"
            );
        }

        assert!(db.revoke_channel_pairing(&confirmed.id).expect("revoke"));
        db.close().expect("close");
        (confirmed.id, t1.action_id, t2.action_id)
    };

    let db = DeskDb::open(&db_path, Some(&mig_dir)).expect("reopen db");
    let body_1_reopen = sha256_lower_hex(br#"{"id":"evt-1"}"#);
    let env_1_reopen = sha256_lower_hex(b"1700000001.{\"id\":\"evt-1\"}");
    assert!(
        !db.record_signed_webhook_delivery(RecordSignedWebhookDeliveryInput {
            provider: "slack",
            connector_id: "slack-conn-1",
            envelope_digest: &env_1_reopen,
            body_digest: &body_1_reopen,
            explicit_delivery_id: Some("deliv-persist-1"),
            body_event_id: Some("id:str:evt-1"),
            ttl_ms: 660_000,
        })
        .expect("duplicate persists across reopen")
    );
    assert!(
        !db.record_signed_webhook_delivery(RecordSignedWebhookDeliveryInput {
            provider: "slack",
            connector_id: "slack-conn-1",
            envelope_digest: &env_1_reopen,
            body_digest: &body_1_reopen,
            explicit_delivery_id: None,
            body_event_id: Some("id:str:evt-1"),
            ttl_ms: 660_000,
        })
        .expect("headerless duplicate persists across reopen")
    );
    for tid in [&ticket_by_rec, &ticket_by_pid] {
        let err = db
            .consume_channel_ticket(tid)
            .expect_err("revoked pairing ticket must not consume");
        assert!(
            matches!(
                err,
                DbError::Conflict {
                    code: "ticket_revoked",
                    ..
                }
            ),
            "unexpected err: {err:?}"
        );
    }
    let new_err = db
        .create_channel_ticket(&af_desk_db::CreateChannelTicketInput {
            record_id,
            provider: "slack".to_string(),
            channel_id: "C_OPS".to_string(),
            project: "proj-c16".to_string(),
            run: "run-3".to_string(),
            action_key: "approve-3".to_string(),
            op: "approve".to_string(),
            choice_index: None,
            choice_key: None,
            ttl_ms: None,
        })
        .expect_err("cannot issue ticket for revoked pairing");
    assert!(matches!(
        new_err,
        DbError::Conflict {
            code: "pairing_revoked",
            ..
        }
    ));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn consume_channel_ticket_rejects_when_revoked_at_is_set() {
    let mig_dir = af_desk_db::test_support::migrations_dir();
    let dir = unique_temp_dir("ticket-revoked-at");
    let db = DeskDb::open(&dir.join("agentflow.db"), Some(&mig_dir)).expect("open db");
    let code_hash = sha256_lower_hex(b"REVOKAT1");
    let token_hash = sha256_lower_hex(b"cdc_revoked_at_test_token_0123456789abcdef");
    let pending = db
        .create_channel_pairing_request(&CreateChannelPairingRequestInput {
            provider: "slack".to_string(),
            sender_id: "U_REV_AT".to_string(),
            display_name: "Revoked At".to_string(),
            requested_scopes: vec!["board:read".to_string(), "action:approve".to_string()],
            allowed_projects: Some(vec!["proj-rev".to_string()]),
            confirmation_code_hash: code_hash.clone(),
            ttl_ms: None,
        })
        .expect("create pending");
    let confirmed = db
        .confirm_channel_pairing(&confirm_input(&pending.pairing_id, &code_hash, &token_hash))
        .expect("confirm");
    let ticket = db
        .create_channel_ticket(&af_desk_db::CreateChannelTicketInput {
            record_id: confirmed.id,
            provider: "slack".to_string(),
            channel_id: "C_OPS".to_string(),
            project: "proj-rev".to_string(),
            run: "run-rev".to_string(),
            action_key: "approve-rev".to_string(),
            op: "approve".to_string(),
            choice_index: None,
            choice_key: None,
            ttl_ms: None,
        })
        .expect("create ticket");
    let revoked_at = "2026-12-21T00:00:00Z";
    db.with_conn(|conn| {
        conn.execute(
            "UPDATE channel_action_tickets SET revoked_at = ?2 WHERE action_id = ?1",
            rusqlite::params![ticket.action_id, revoked_at],
        )?;
        Ok(())
    })
    .expect("set revoked_at");
    let err = db
        .consume_channel_ticket(&ticket.action_id)
        .expect_err("ticket with revoked_at must be rejected");
    assert!(matches!(
        err,
        DbError::Conflict {
            code: "ticket_revoked",
            ..
        }
    ));
    assert!(
        err.to_string().contains(revoked_at),
        "expected revoked_at timestamp in error, got: {err}"
    );
    let _ = fs::remove_dir_all(&dir);
}
