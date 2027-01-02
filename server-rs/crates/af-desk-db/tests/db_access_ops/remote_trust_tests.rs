use std::path::PathBuf;

use af_desk_db::DbError;
use af_desk_db::migrate::DeskDb;
use af_desk_db::remote_trust::{
    ConsumeRemoteResumptionTicketInput, REMOTE_EVENT_WORK_LEASE_EXPIRED,
    REMOTE_EVENT_WORK_LEASE_RESULT, REMOTE_EVENT_WORK_LEASE_UNKNOWN,
    RecordRemoteResumptionTicketInput, RemoteLeaseResultDisposition,
    SubmitRemoteWorkLeaseResultInput, UpdateRemoteDevicePermissionsInput, ticket_id_sha256_hex,
};
use af_protocol::hybrid_worker::{FixedMacExecutor, OwnerApprovedPlan, WorkerTaskLease};
use af_protocol::remote::{
    ApprovedDeviceRecord, KeyProtectionLevel, REMOTE_P256_PUBKEY_LEN, REMOTE_P256_SIG_LEN,
    REMOTE_X25519_KEY_LEN, RedactedArray, RedactedBytes, RemoteRole,
};

fn migrations_dir() -> PathBuf {
    af_desk_db::test_support::migrations_dir()
}

fn temp_db_path(label: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!(
        "af-remote-trust-{label}-{}-{}",
        std::process::id(),
        uuid::Uuid::new_v4()
    ));
    std::fs::create_dir_all(&dir).expect("create temp dir");
    dir.join("desk.sqlite")
}

fn remove_temp_db(path: &PathBuf) {
    if let Some(parent) = path.parent() {
        let _ = std::fs::remove_dir_all(parent);
    }
}

fn sample_identity_key(seed: u8) -> [u8; REMOTE_P256_PUBKEY_LEN] {
    let mut key = [seed; REMOTE_P256_PUBKEY_LEN];
    key[0] = 0x04;
    key
}

fn sample_noise_key(seed: u8) -> [u8; REMOTE_X25519_KEY_LEN] {
    [seed; REMOTE_X25519_KEY_LEN]
}

fn sample_sig(seed: u8) -> RedactedBytes {
    RedactedBytes(vec![seed; REMOTE_P256_SIG_LEN])
}

fn sample_sha256(ch: char) -> String {
    std::iter::repeat_n(ch, 64).collect()
}

fn sample_commit(ch: char) -> String {
    std::iter::repeat_n(ch, 40).collect()
}

fn make_device(
    device_id: &str,
    seed: u8,
    scope: &str,
    projects: Vec<String>,
    protection: KeyProtectionLevel,
    now_ms: u64,
) -> ApprovedDeviceRecord {
    ApprovedDeviceRecord {
        device_id: device_id.to_owned(),
        device_key_epoch: 1,
        device_identity_pubkey: RedactedArray(sample_identity_key(seed)),
        device_noise_pubkey: RedactedArray(sample_noise_key(seed.wrapping_add(0x40))),
        key_protection_level: protection,
        permission_scope: scope.to_owned(),
        can_approve_enrollments: false,
        project_scope_restricted: !projects.is_empty(),
        allowed_project_ids: projects,
        approved_by: "qr:test-invite".to_owned(),
        approved_at_ms: now_ms.saturating_sub(1_000),
        expires_at_ms: None,
        revoked_at_ms: None,
    }
}

fn make_plan(
    plan_id: &str,
    project_id: &str,
    owner_device_id: &str,
    owner_key_epoch: u64,
    executors: Vec<FixedMacExecutor>,
    estop_epoch: u64,
    now_ms: u64,
) -> OwnerApprovedPlan {
    OwnerApprovedPlan {
        plan_id: plan_id.to_owned(),
        project_id: project_id.to_owned(),
        plan_sha: sample_sha256('a'),
        estop_epoch,
        allowed_executors: executors,
        allowed_commit_sha: sample_commit('1'),
        owner_device_id: owner_device_id.to_owned(),
        owner_key_epoch,
        issued_at_ms: now_ms.saturating_sub(500),
        expires_at_ms: now_ms + 120_000,
        signature: sample_sig(0x21),
    }
}

fn make_lease(
    lease_id: &str,
    host_id: &str,
    target_node_id: &str,
    request_id: &str,
    platform: &str,
    attempt: i64,
    plan_id: &str,
    slice_id: &str,
    executor: FixedMacExecutor,
    issued_at_ms: u64,
    expires_at_ms: u64,
) -> WorkerTaskLease {
    WorkerTaskLease {
        lease_id: lease_id.to_owned(),
        coordinator_host_id: host_id.to_owned(),
        coordinator_key_epoch: 1,
        target_node_id: target_node_id.to_owned(),
        request_id: request_id.to_owned(),
        platform: platform.to_owned(),
        attempt,
        plan_id: plan_id.to_owned(),
        plan_sha: sample_sha256('a'),
        slice_id: slice_id.to_owned(),
        executor,
        commit_sha: sample_commit('1'),
        bundle_sha256: sample_sha256('b'),
        bundle_max_bytes: 1_024,
        issued_at_ms,
        expires_at_ms,
        pm_host_signature: sample_sig(0x33),
    }
}

fn count_events(db: &DeskDb, event_type: &str, session_id: Option<&str>) -> i64 {
    db.with_conn(|conn| match session_id {
        Some(sid) => Ok(conn.query_row(
            "SELECT COUNT(*) FROM events WHERE type = ?1 AND session_id = ?2",
            rusqlite::params![event_type, sid],
            |r| r.get::<_, i64>(0),
        )?),
        None => Ok(conn.query_row(
            "SELECT COUNT(*) FROM events WHERE type = ?1",
            [event_type],
            |r| r.get::<_, i64>(0),
        )?),
    })
    .expect("count events")
}

fn seed_session(db: &DeskDb, session_id: &str, project_id: Option<&str>) {
    db.with_conn(|conn| {
        conn.execute(
            "INSERT OR IGNORE INTO sessions(
                id, project_id, role, started_by, purpose, work_key, scope, provider,
                autonomy, status, cwd, created_at, updated_at
             ) VALUES (?1, ?2, 'pm', 'human', 'remote-test', ?1, 'project', 'claude',
                       'assisted', 'running', '/tmp/test', '2026-12-29T00:00:00Z', '2026-12-29T00:00:00Z')",
            rusqlite::params![session_id, project_id],
        )?;
        Ok(())
    })
    .expect("seed session");
}

fn set_estop(db: &DeskDb, enabled: bool, epoch: i64) {
    db.with_conn(|conn| {
        conn.execute(
            "INSERT INTO desk_flags(key, value, updated_at) VALUES ('estop', ?1, '2026-12-29T00:00:00Z')
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            [if enabled { "1" } else { "0" }],
        )?;
        conn.execute(
            "INSERT INTO desk_flags(key, value, updated_at) VALUES ('estop_epoch', ?1, '2026-12-29T00:00:00Z')
             ON CONFLICT(key) DO UPDATE SET value = excluded.value, updated_at = excluded.updated_at",
            [epoch.to_string()],
        )?;
        Ok(())
    })
    .expect("set estop");
}

#[test]
fn durable_permissions_epochs_and_tickets_survive_restart_without_secrets() {
    let path = temp_db_path("restart-tickets");
    let now_ms = 1_700_000_000_000u64;
    let host_id = "host-seoul-1";
    let ticket_a = [0x11u8; 16];
    let ticket_b = [0x22u8; 16];
    let ticket_c = [0x33u8; 16];
    let forged_ticket = [0x99u8; 16];

    {
        let db = DeskDb::open(&path, Some(&migrations_dir())).expect("open db");
        let host = db
            .ensure_remote_host_identity(
                host_id,
                1,
                Some(&sample_identity_key(0x01)),
                Some(&sample_noise_key(0x02)),
                now_ms,
            )
            .expect("init host");
        assert_eq!(host.host_key_epoch, 1);

        let unprotected = make_device(
            "dev-bad",
            0x09,
            "mobile:readonly",
            vec!["proj-a".to_owned()],
            KeyProtectionLevel::UnprotectedSoftware,
            now_ms,
        );
        assert!(
            db.upsert_approved_remote_device(host_id, &unprotected, now_ms)
                .is_err()
        );

        let bad_scope = make_device(
            "dev-owner-scope",
            0x0a,
            "owner",
            vec!["proj-a".to_owned()],
            KeyProtectionLevel::HardwareSecureEnclave,
            now_ms,
        );
        assert!(matches!(
            db.upsert_approved_remote_device(host_id, &bad_scope, now_ms),
            Err(DbError::Forbidden {
                code: "forbidden_remote_scope",
                ..
            })
        ));

        let bad_web = make_device(
            "dev-web-write",
            0x0b,
            "mobile:standard",
            vec!["proj-a".to_owned()],
            KeyProtectionLevel::WebNonExtractableSubtle,
            now_ms,
        );
        assert!(matches!(
            db.upsert_approved_remote_device(host_id, &bad_web, now_ms),
            Err(DbError::Forbidden {
                code: "web_scope_restricted",
                ..
            })
        ));

        let phone = make_device(
            "dev-phone-1",
            0x10,
            "mobile:standard",
            vec!["proj-a".to_owned()],
            KeyProtectionLevel::HardwareSecureEnclave,
            now_ms,
        );
        let row = db
            .upsert_approved_remote_device(host_id, &phone, now_ms)
            .expect("enroll phone");
        assert_eq!(row.device_key_epoch, 1);
        assert_eq!(row.permission_epoch, 1);

        let dup_replay = db
            .upsert_approved_remote_device(host_id, &phone, now_ms + 10)
            .expect("idempotent enroll");
        assert_eq!(dup_replay.device_id, "dev-phone-1");

        let dup_key = make_device(
            "dev-phone-clone",
            0x10,
            "mobile:readonly",
            vec!["proj-a".to_owned()],
            KeyProtectionLevel::HardwareStrongBoxTee,
            now_ms,
        );
        assert!(matches!(
            db.upsert_approved_remote_device(host_id, &dup_key, now_ms),
            Err(DbError::Conflict {
                code: "duplicate_identity_key",
                ..
            })
        ));

        db.record_remote_resumption_ticket_issued(RecordRemoteResumptionTicketInput {
            host_id,
            ticket_id: &ticket_a,
            host_key_epoch: 1,
            device_id: "dev-phone-1",
            device_key_epoch: 1,
            permission_epoch: 1,
            role: RemoteRole::MobileStandard,
            issued_at_ms: now_ms,
            expires_at_ms: now_ms + 60_000,
        })
        .expect("issue ticket a");

        db.record_remote_resumption_ticket_issued(RecordRemoteResumptionTicketInput {
            host_id,
            ticket_id: &ticket_b,
            host_key_epoch: 1,
            device_id: "dev-phone-1",
            device_key_epoch: 1,
            permission_epoch: 1,
            role: RemoteRole::MobileStandard,
            issued_at_ms: now_ms,
            expires_at_ms: now_ms + 5_000,
        })
        .expect("issue ticket b");

        let consumed = db
            .consume_remote_resumption_ticket(ConsumeRemoteResumptionTicketInput {
                host_id,
                ticket_id: &ticket_a,
                host_key_epoch: 1,
                device_id: "dev-phone-1",
                device_key_epoch: 1,
                permission_epoch: 1,
                role: RemoteRole::MobileStandard,
                now_ms: now_ms + 1_000,
            })
            .expect("consume ticket a once");
        assert_eq!(consumed.state, "consumed");
        assert_eq!(consumed.ticket_id_sha256, ticket_id_sha256_hex(&ticket_a));

        db.with_conn(|conn| {
            let mut stmt = conn.prepare(
                "SELECT name FROM sqlite_master WHERE type = 'table' AND name LIKE 'remote_%'",
            )?;
            let tables: Vec<String> = stmt
                .query_map([], |r| r.get(0))?
                .collect::<Result<Vec<_>, _>>()?;
            for table in tables {
                let mut col_stmt = conn.prepare(&format!("PRAGMA table_info({table})"))?;
                let cols: Vec<String> = col_stmt
                    .query_map([], |r| r.get::<_, String>(1))?
                    .collect::<Result<Vec<_>, _>>()?;
                for col in cols {
                    assert!(
                        !col.contains("private")
                            && !col.contains("secret")
                            && !col.contains("ciphertext")
                            && !col.contains("nonce")
                            && !col.contains("ticket_key"),
                        "forbidden secret column {col} found in {table}"
                    );
                }
            }
            Ok(())
        })
        .expect("inspect schema");
    }

    {
        let db = DeskDb::open(&path, Some(&migrations_dir())).expect("reopen db");
        let replay = db.consume_remote_resumption_ticket(ConsumeRemoteResumptionTicketInput {
            host_id,
            ticket_id: &ticket_a,
            host_key_epoch: 1,
            device_id: "dev-phone-1",
            device_key_epoch: 1,
            permission_epoch: 1,
            role: RemoteRole::MobileStandard,
            now_ms: now_ms + 2_000,
        });
        assert!(matches!(
            replay,
            Err(DbError::Conflict {
                code: "ticket_replayed",
                ..
            })
        ));

        let expired = db.consume_remote_resumption_ticket(ConsumeRemoteResumptionTicketInput {
            host_id,
            ticket_id: &ticket_b,
            host_key_epoch: 1,
            device_id: "dev-phone-1",
            device_key_epoch: 1,
            permission_epoch: 1,
            role: RemoteRole::MobileStandard,
            now_ms: now_ms + 5_000,
        });
        assert!(matches!(
            expired,
            Err(DbError::Gone {
                code: "ticket_expired",
                ..
            })
        ));

        let unknown = db.consume_remote_resumption_ticket(ConsumeRemoteResumptionTicketInput {
            host_id,
            ticket_id: &forged_ticket,
            host_key_epoch: 1,
            device_id: "dev-phone-1",
            device_key_epoch: 1,
            permission_epoch: 1,
            role: RemoteRole::MobileStandard,
            now_ms: now_ms + 1_000,
        });
        assert!(matches!(
            unknown,
            Err(DbError::NotFound {
                code: "ticket_not_found",
                ..
            })
        ));

        let (updated, invalidated) = db
            .update_remote_device_permissions(UpdateRemoteDevicePermissionsInput {
                host_id,
                device_id: "dev-phone-1",
                permission_scope: "mobile:readonly",
                allowed_project_ids: &["proj-a".to_owned()],
                project_scope_restricted: true,
                can_approve_enrollments: false,
                actor: "owner-local",
                now_ms: now_ms + 2_500,
            })
            .expect("narrow permissions");
        assert_eq!(updated.permission_epoch, 2);
        assert_eq!(invalidated, 1);

        db.record_remote_resumption_ticket_issued(RecordRemoteResumptionTicketInput {
            host_id,
            ticket_id: &ticket_c,
            host_key_epoch: 1,
            device_id: "dev-phone-1",
            device_key_epoch: 1,
            permission_epoch: 2,
            role: RemoteRole::MobileReadonly,
            issued_at_ms: now_ms + 3_000,
            expires_at_ms: now_ms + 30_000,
        })
        .expect("issue ticket c");

        let downgrade =
            db.advance_remote_host_key_epoch(host_id, 1, None, None, false, now_ms + 4_000);
        assert!(matches!(
            downgrade,
            Err(DbError::Conflict {
                code: "host_epoch_downgrade",
                ..
            })
        ));

        let (rotated, invalidated_on_restore) = db
            .advance_remote_host_key_epoch(host_id, 2, None, None, true, now_ms + 4_000)
            .expect("advance host epoch on restore");
        assert_eq!(rotated.host_key_epoch, 2);
        assert_eq!(rotated.restore_invalidated_at_ms, Some(now_ms + 4_000));
        assert_eq!(invalidated_on_restore, 1);

        let revoked_after_restore =
            db.consume_remote_resumption_ticket(ConsumeRemoteResumptionTicketInput {
                host_id,
                ticket_id: &ticket_c,
                host_key_epoch: 2,
                device_id: "dev-phone-1",
                device_key_epoch: 1,
                permission_epoch: 2,
                role: RemoteRole::MobileReadonly,
                now_ms: now_ms + 5_000,
            });
        assert!(matches!(
            revoked_after_restore,
            Err(DbError::Forbidden {
                code: "ticket_revoked",
                ..
            })
        ));

        let history = db
            .list_remote_device_permission_history(host_id, "dev-phone-1")
            .expect("list history");
        assert_eq!(history.len(), 2);
        assert_eq!(history[0].event_kind, "approved");
        assert_eq!(history[1].event_kind, "scope_updated");

        let (enroll_updated, _) = db
            .update_remote_device_permissions(UpdateRemoteDevicePermissionsInput {
                host_id,
                device_id: "dev-phone-1",
                permission_scope: "mobile:standard",
                allowed_project_ids: &["proj-a".to_owned()],
                project_scope_restricted: true,
                can_approve_enrollments: true,
                actor: "owner-local",
                now_ms: now_ms + 5_500,
            })
            .expect("promote to standard");
        assert_eq!(enroll_updated.permission_epoch, 3);
        let (enroll_only, _) = db
            .update_remote_device_permissions(UpdateRemoteDevicePermissionsInput {
                host_id,
                device_id: "dev-phone-1",
                permission_scope: "mobile:standard",
                allowed_project_ids: &["proj-a".to_owned()],
                project_scope_restricted: true,
                can_approve_enrollments: false,
                actor: "owner-local",
                now_ms: now_ms + 5_600,
            })
            .expect("toggle enrollment authority only");
        assert_eq!(enroll_only.permission_epoch, 4);
        let history = db
            .list_remote_device_permission_history(host_id, "dev-phone-1")
            .expect("list history after authority change");
        assert_eq!(
            history.last().unwrap().event_kind,
            "enrollment_authority_changed"
        );
    }

    remove_temp_db(&path);
}

#[test]
fn work_lease_duplicate_responses_expiry_revocation_and_restart_isolation() {
    let path = temp_db_path("lease-lifecycle");
    let now_ms = 1_700_000_100_000u64;
    let host_a = "host-seoul-a";
    let host_b = "host-seoul-b";
    let session_id = "sess-orig-1";
    let result_sha = sample_sha256('d');
    let conflict_sha = sample_sha256('e');

    {
        let db = DeskDb::open(&path, Some(&migrations_dir())).expect("open db");
        seed_session(&db, session_id, Some("proj-1"));
        seed_session(&db, "sess-other-proj", Some("proj-other"));
        db.ensure_remote_host_identity(host_a, 1, None, None, now_ms)
            .expect("host a");
        db.ensure_remote_host_identity(host_b, 1, None, None, now_ms)
            .expect("host b");

        let owner_dev = make_device(
            "dev-owner",
            0x05,
            "desktop:attach",
            vec!["proj-1".to_owned()],
            KeyProtectionLevel::HardwareSecureEnclave,
            now_ms,
        );
        let qa_node = make_device(
            "node-qa-1",
            0x06,
            "qa:node",
            vec!["proj-1".to_owned()],
            KeyProtectionLevel::HardwareSecureEnclave,
            now_ms,
        );
        let worker_node = make_device(
            "node-build-1",
            0x07,
            "worker:build",
            vec!["proj-1".to_owned()],
            KeyProtectionLevel::HardwareSecureEnclave,
            now_ms,
        );
        let other_host_node = make_device(
            "node-qa-1",
            0x08,
            "qa:node",
            vec!["proj-1".to_owned()],
            KeyProtectionLevel::HardwareSecureEnclave,
            now_ms,
        );
        db.upsert_approved_remote_device(host_a, &owner_dev, now_ms)
            .unwrap();
        db.upsert_approved_remote_device(host_a, &qa_node, now_ms)
            .unwrap();
        db.upsert_approved_remote_device(host_a, &worker_node, now_ms)
            .unwrap();
        db.upsert_approved_remote_device(host_b, &other_host_node, now_ms)
            .unwrap();

        let plan = make_plan(
            "plan-1",
            "proj-1",
            "dev-owner",
            1,
            vec![
                FixedMacExecutor::IosSimulatorQa,
                FixedMacExecutor::MacosGpuiBuild,
            ],
            0,
            now_ms,
        );
        db.record_remote_approved_plan(host_a, &plan, now_ms)
            .unwrap();

        let wrong_exec = make_lease(
            "lease-wrong-exec",
            host_a,
            "node-qa-1",
            "req-1",
            "ios",
            1,
            "plan-1",
            "slice-wrong",
            FixedMacExecutor::MacosGpuiBuild,
            now_ms,
            now_ms + 30_000,
        );
        assert!(matches!(
            db.issue_remote_work_lease(host_a, &wrong_exec, "proj-1", session_id, now_ms),
            Err(DbError::Forbidden {
                code: "executor_not_allowed_for_scope",
                ..
            })
        ));

        let lease_missing_session = make_lease(
            "lease-missing-sess",
            host_a,
            "node-qa-1",
            "req-miss",
            "ios",
            1,
            "plan-1",
            "slice-miss",
            FixedMacExecutor::IosSimulatorQa,
            now_ms,
            now_ms + 30_000,
        );
        assert!(matches!(
            db.issue_remote_work_lease(
                host_a,
                &lease_missing_session,
                "proj-1",
                "sess-nope",
                now_ms
            ),
            Err(DbError::NotFound {
                code: "session_not_found",
                ..
            })
        ));
        assert!(matches!(
            db.issue_remote_work_lease(
                host_a,
                &lease_missing_session,
                "proj-1",
                "sess-other-proj",
                now_ms
            ),
            Err(DbError::Forbidden {
                code: "session_project_mismatch",
                ..
            })
        ));

        let lease1 = make_lease(
            "lease-1",
            host_a,
            "node-qa-1",
            "req-1",
            "ios",
            1,
            "plan-1",
            "slice-1",
            FixedMacExecutor::IosSimulatorQa,
            now_ms,
            now_ms + 30_000,
        );
        db.issue_remote_work_lease(host_a, &lease1, "proj-1", session_id, now_ms)
            .expect("issue lease 1");
        let idempotent = db
            .issue_remote_work_lease(host_a, &lease1, "proj-1", session_id, now_ms + 100)
            .expect("idempotent lease issue");
        assert_eq!(idempotent.lease_id, "lease-1");

        let dup_slot = make_lease(
            "lease-1-dup",
            host_a,
            "node-qa-1",
            "req-1",
            "ios",
            1,
            "plan-1",
            "slice-other",
            FixedMacExecutor::IosSimulatorQa,
            now_ms,
            now_ms + 30_000,
        );
        assert!(matches!(
            db.issue_remote_work_lease(host_a, &dup_slot, "proj-1", session_id, now_ms),
            Err(DbError::Conflict {
                code: "lease_slot_unavailable",
                ..
            })
        ));

        let cross_host =
            db.start_remote_work_lease(host_b, "lease-1", "node-qa-1", 1, now_ms + 500);
        assert!(matches!(
            cross_host,
            Err(DbError::NotFound {
                code: "lease_not_found",
                ..
            })
        ));

        let started = db
            .start_remote_work_lease(host_a, "lease-1", "node-qa-1", 1, now_ms + 500)
            .expect("start lease 1");
        assert_eq!(started.state, "running");

        let wrong_sess_res = db.submit_remote_work_lease_result(SubmitRemoteWorkLeaseResultInput {
            host_id: host_a,
            lease_id: "lease-1",
            expected_session_id: "sess-other-proj",
            node_id: "node-qa-1",
            node_key_epoch: 1,
            response_id: "resp-wrong-sess",
            result_sha256: &result_sha,
            passed: true,
            is_af_run_done: false,
            now_ms: now_ms + 900,
        });
        assert!(matches!(
            wrong_sess_res,
            Err(DbError::Forbidden {
                code: "lease_session_mismatch",
                ..
            })
        ));

        let forbidden_done = db.submit_remote_work_lease_result(SubmitRemoteWorkLeaseResultInput {
            host_id: host_a,
            lease_id: "lease-1",
            expected_session_id: session_id,
            node_id: "node-qa-1",
            node_key_epoch: 1,
            response_id: "resp-bad-done",
            result_sha256: &result_sha,
            passed: true,
            is_af_run_done: true,
            now_ms: now_ms + 1_000,
        });
        assert!(matches!(
            forbidden_done,
            Err(DbError::Forbidden {
                code: "qa_run_done_forbidden",
                ..
            })
        ));

        let accepted = db
            .submit_remote_work_lease_result(SubmitRemoteWorkLeaseResultInput {
                host_id: host_a,
                lease_id: "lease-1",
                expected_session_id: session_id,
                node_id: "node-qa-1",
                node_key_epoch: 1,
                response_id: "resp-1",
                result_sha256: &result_sha,
                passed: true,
                is_af_run_done: false,
                now_ms: now_ms + 1_000,
            })
            .expect("accept result");
        assert_eq!(accepted.disposition, RemoteLeaseResultDisposition::Accepted);
        assert!(!accepted.lease.is_af_run_done);
        assert!(accepted.event_seq.is_some());
        assert_eq!(
            count_events(&db, REMOTE_EVENT_WORK_LEASE_RESULT, Some(session_id)),
            1
        );

        let lease_pre_expire = make_lease(
            "lease-pre-exp",
            host_a,
            "node-build-1",
            "req-2",
            "macos",
            1,
            "plan-1",
            "slice-2",
            FixedMacExecutor::MacosGpuiBuild,
            now_ms,
            now_ms + 10_000,
        );
        db.issue_remote_work_lease(host_a, &lease_pre_expire, "proj-1", session_id, now_ms)
            .expect("issue pre-start expire lease");

        let lease_run_expire = make_lease(
            "lease-run-exp",
            host_a,
            "node-build-1",
            "req-3",
            "macos",
            1,
            "plan-1",
            "slice-3",
            FixedMacExecutor::MacosGpuiBuild,
            now_ms,
            now_ms + 10_000,
        );
        db.issue_remote_work_lease(host_a, &lease_run_expire, "proj-1", session_id, now_ms)
            .expect("issue running expire lease");
        db.start_remote_work_lease(host_a, "lease-run-exp", "node-build-1", 1, now_ms + 1_000)
            .expect("start running expire lease");
    }

    {
        let db = DeskDb::open(&path, Some(&migrations_dir())).expect("reopen db");

        let dup_same_resp = db
            .submit_remote_work_lease_result(SubmitRemoteWorkLeaseResultInput {
                host_id: host_a,
                lease_id: "lease-1",
                expected_session_id: session_id,
                node_id: "node-qa-1",
                node_key_epoch: 1,
                response_id: "resp-1",
                result_sha256: &result_sha,
                passed: true,
                is_af_run_done: false,
                now_ms: now_ms + 2_000,
            })
            .expect("duplicate same response id");
        assert_eq!(
            dup_same_resp.disposition,
            RemoteLeaseResultDisposition::Duplicate
        );
        assert_eq!(dup_same_resp.event_seq, None);

        let dup_new_resp = db
            .submit_remote_work_lease_result(SubmitRemoteWorkLeaseResultInput {
                host_id: host_a,
                lease_id: "lease-1",
                expected_session_id: session_id,
                node_id: "node-qa-1",
                node_key_epoch: 1,
                response_id: "resp-2",
                result_sha256: &result_sha,
                passed: true,
                is_af_run_done: false,
                now_ms: now_ms + 2_100,
            })
            .expect("duplicate new response id");
        assert_eq!(
            dup_new_resp.disposition,
            RemoteLeaseResultDisposition::Duplicate
        );
        assert_eq!(dup_new_resp.event_seq, None);

        let conflict_resp = db.submit_remote_work_lease_result(SubmitRemoteWorkLeaseResultInput {
            host_id: host_a,
            lease_id: "lease-1",
            expected_session_id: session_id,
            node_id: "node-qa-1",
            node_key_epoch: 1,
            response_id: "resp-conflict",
            result_sha256: &conflict_sha,
            passed: false,
            is_af_run_done: false,
            now_ms: now_ms + 2_200,
        });
        assert!(matches!(
            conflict_resp,
            Err(DbError::Conflict {
                code: "lease_result_conflict",
                ..
            })
        ));
        assert_eq!(
            count_events(&db, REMOTE_EVENT_WORK_LEASE_RESULT, Some(session_id)),
            1
        );

        let sweep = db
            .sweep_expired_remote_work_leases(host_a, now_ms + 10_000)
            .expect("sweep expired");
        assert_eq!(sweep.requeued, 1);
        assert_eq!(sweep.cancelled, 0);
        assert_eq!(sweep.marked_unknown, 1);
        assert_eq!(
            count_events(&db, REMOTE_EVENT_WORK_LEASE_EXPIRED, Some(session_id)),
            1
        );

        let pre_row = db
            .get_remote_work_lease(host_a, "lease-pre-exp")
            .unwrap()
            .unwrap();
        assert_eq!(pre_row.state, "queued");
        let run_row = db
            .get_remote_work_lease(host_a, "lease-run-exp")
            .unwrap()
            .unwrap();
        assert_eq!(run_row.state, "unknown");
        assert!(!run_row.is_af_run_done);

        let retry_unknown = make_lease(
            "lease-run-exp-retry",
            host_a,
            "node-build-1",
            "req-3",
            "macos",
            1,
            "plan-1",
            "slice-3",
            FixedMacExecutor::MacosGpuiBuild,
            now_ms + 10_500,
            now_ms + 40_000,
        );
        assert!(matches!(
            db.issue_remote_work_lease(
                host_a,
                &retry_unknown,
                "proj-1",
                session_id,
                now_ms + 11_000
            ),
            Err(DbError::Conflict {
                code: "lease_slot_unavailable",
                ..
            })
        ));

        let late_result = db.submit_remote_work_lease_result(SubmitRemoteWorkLeaseResultInput {
            host_id: host_a,
            lease_id: "lease-run-exp",
            expected_session_id: session_id,
            node_id: "node-build-1",
            node_key_epoch: 1,
            response_id: "resp-late",
            result_sha256: &result_sha,
            passed: true,
            is_af_run_done: false,
            now_ms: now_ms + 11_500,
        });
        assert!(matches!(
            late_result,
            Err(DbError::Conflict {
                code: "stale_lease",
                ..
            })
        ));

        let retry_pre = make_lease(
            "lease-pre-exp-retry",
            host_a,
            "node-build-1",
            "req-2",
            "macos",
            1,
            "plan-1",
            "slice-2",
            FixedMacExecutor::MacosGpuiBuild,
            now_ms + 10_500,
            now_ms + 40_000,
        );
        db.issue_remote_work_lease(host_a, &retry_pre, "proj-1", session_id, now_ms + 11_000)
            .expect("re-lease pre-start expired slot");
        db.start_remote_work_lease(
            host_a,
            "lease-pre-exp-retry",
            "node-build-1",
            1,
            now_ms + 11_500,
        )
        .expect("start re-leased slot");

        let ticket_node = [0x44u8; 16];
        db.record_remote_resumption_ticket_issued(RecordRemoteResumptionTicketInput {
            host_id: host_a,
            ticket_id: &ticket_node,
            host_key_epoch: 1,
            device_id: "node-build-1",
            device_key_epoch: 1,
            permission_epoch: 1,
            role: RemoteRole::WorkerBuild,
            issued_at_ms: now_ms + 11_500,
            expires_at_ms: now_ms + 50_000,
        })
        .expect("issue node ticket");

        let rev = db
            .revoke_remote_device(host_a, "node-build-1", "owner-local", now_ms + 12_000)
            .expect("revoke worker node");
        assert_eq!(rev.new_device_key_epoch, 2);
        assert_eq!(rev.revocation_seq, 1);
        assert_eq!(rev.invalidated_tickets, 1);
        assert_eq!(rev.unknown_leases, 1);
        let rev_idempotent = db
            .revoke_remote_device(host_a, "node-build-1", "owner-local", now_ms + 12_100)
            .expect("idempotent revoke worker node");
        assert_eq!(rev_idempotent.new_device_key_epoch, 2);
        assert_eq!(rev_idempotent.revocation_seq, 1);
        assert_eq!(
            db.list_remote_device_permission_history(host_a, "node-build-1")
                .unwrap()
                .len(),
            2
        );
        assert_eq!(
            count_events(&db, REMOTE_EVENT_WORK_LEASE_UNKNOWN, Some(session_id)),
            1
        );

        let after_rev = db.submit_remote_work_lease_result(SubmitRemoteWorkLeaseResultInput {
            host_id: host_a,
            lease_id: "lease-pre-exp-retry",
            expected_session_id: session_id,
            node_id: "node-build-1",
            node_key_epoch: 1,
            response_id: "resp-after-rev",
            result_sha256: &result_sha,
            passed: true,
            is_af_run_done: false,
            now_ms: now_ms + 12_500,
        });
        assert!(matches!(
            after_rev,
            Err(DbError::Forbidden {
                code: "device_revoked",
                ..
            })
        ));

        let lease_check_constraint = db.with_conn(|conn| {
            Ok(conn.execute(
                "UPDATE remote_work_leases SET is_af_run_done = 1 WHERE lease_id = 'lease-1'",
                [],
            )?)
        });
        assert!(lease_check_constraint.is_err());

        let responses = db
            .list_remote_work_lease_responses(host_a, "lease-1")
            .expect("list lease 1 responses");
        assert_eq!(responses.len(), 3);
        assert_eq!(responses[0].disposition, "accepted");
        assert_eq!(responses[1].disposition, "duplicate");
        assert_eq!(responses[2].disposition, "rejected_conflict");
        assert_eq!(
            db.list_remote_work_lease_history(host_a, "lease-pre-exp-retry")
                .unwrap()
                .len(),
            3
        );
    }

    remove_temp_db(&path);
}

#[test]
fn authority_revocation_estop_host_rotation_owner_scope_and_failure_retry() {
    let path = temp_db_path("authority-invalidation");
    let now_ms = 1_700_000_200_000u64;
    let host_a = "host-auth-a";
    let host_b = "host-auth-b";
    let session_id = "sess-auth-1";
    let fail_sha = sample_sha256('f');

    let db = DeskDb::open(&path, Some(&migrations_dir())).expect("open db");
    seed_session(&db, session_id, Some("proj-1"));
    db.ensure_remote_host_identity(host_a, 1, None, None, now_ms)
        .unwrap();
    db.ensure_remote_host_identity(host_b, 1, None, None, now_ms)
        .unwrap();

    let readonly_dev = make_device(
        "dev-readonly",
        0x21,
        "mobile:readonly",
        vec!["proj-1".to_owned()],
        KeyProtectionLevel::HardwareSecureEnclave,
        now_ms,
    );
    let owner_dev = make_device(
        "dev-owner",
        0x22,
        "desktop:attach",
        vec!["proj-1".to_owned()],
        KeyProtectionLevel::HardwareSecureEnclave,
        now_ms,
    );
    let qa_node_a = make_device(
        "node-qa-a",
        0x23,
        "qa:node",
        vec!["proj-1".to_owned()],
        KeyProtectionLevel::HardwareSecureEnclave,
        now_ms,
    );
    let qa_node_b = make_device(
        "node-qa-a",
        0x24,
        "qa:node",
        vec!["proj-1".to_owned()],
        KeyProtectionLevel::HardwareSecureEnclave,
        now_ms,
    );
    let owner_b = make_device(
        "dev-owner-b",
        0x25,
        "desktop:attach",
        vec!["proj-1".to_owned()],
        KeyProtectionLevel::HardwareSecureEnclave,
        now_ms,
    );
    db.upsert_approved_remote_device(host_a, &readonly_dev, now_ms)
        .unwrap();
    db.upsert_approved_remote_device(host_a, &owner_dev, now_ms)
        .unwrap();
    db.upsert_approved_remote_device(host_a, &qa_node_a, now_ms)
        .unwrap();
    db.upsert_approved_remote_device(host_b, &owner_b, now_ms)
        .unwrap();
    db.upsert_approved_remote_device(host_b, &qa_node_b, now_ms)
        .unwrap();

    let bad_owner_plan = make_plan(
        "plan-ro",
        "proj-1",
        "dev-readonly",
        1,
        vec![FixedMacExecutor::IosSimulatorQa],
        0,
        now_ms,
    );
    assert!(matches!(
        db.record_remote_approved_plan(host_a, &bad_owner_plan, now_ms),
        Err(DbError::Forbidden {
            code: "owner_scope_not_allowed",
            ..
        })
    ));

    let plan_a = make_plan(
        "plan-a",
        "proj-1",
        "dev-owner",
        1,
        vec![FixedMacExecutor::IosSimulatorQa],
        0,
        now_ms,
    );
    let plan_b = make_plan(
        "plan-b",
        "proj-1",
        "dev-owner-b",
        1,
        vec![FixedMacExecutor::IosSimulatorQa],
        0,
        now_ms,
    );
    db.record_remote_approved_plan(host_a, &plan_a, now_ms)
        .unwrap();
    db.record_remote_approved_plan(host_b, &plan_b, now_ms)
        .unwrap();

    let shared_lease_a = make_lease(
        "same-lease-id",
        host_a,
        "node-qa-a",
        "req-fail",
        "ios",
        1,
        "plan-a",
        "slice-fail",
        FixedMacExecutor::IosSimulatorQa,
        now_ms,
        now_ms + 60_000,
    );
    let shared_lease_b = make_lease(
        "same-lease-id",
        host_b,
        "node-qa-a",
        "req-b",
        "ios",
        1,
        "plan-b",
        "slice-b",
        FixedMacExecutor::IosSimulatorQa,
        now_ms,
        now_ms + 60_000,
    );
    db.issue_remote_work_lease(host_a, &shared_lease_a, "proj-1", session_id, now_ms)
        .unwrap();
    db.issue_remote_work_lease(host_b, &shared_lease_b, "proj-1", session_id, now_ms)
        .unwrap();

    db.start_remote_work_lease(host_a, "same-lease-id", "node-qa-a", 1, now_ms + 100)
        .unwrap();
    db.submit_remote_work_lease_result(SubmitRemoteWorkLeaseResultInput {
        host_id: host_a,
        lease_id: "same-lease-id",
        expected_session_id: session_id,
        node_id: "node-qa-a",
        node_key_epoch: 1,
        response_id: "resp-fail-1",
        result_sha256: &fail_sha,
        passed: false,
        is_af_run_done: false,
        now_ms: now_ms + 200,
    })
    .unwrap();

    let retry_attempt5 = make_lease(
        "lease-retry-5",
        host_a,
        "node-qa-a",
        "req-fail",
        "ios",
        5,
        "plan-a",
        "slice-fail",
        FixedMacExecutor::IosSimulatorQa,
        now_ms + 250,
        now_ms + 60_000,
    );
    assert!(matches!(
        db.issue_remote_work_lease(host_a, &retry_attempt5, "proj-1", session_id, now_ms + 250),
        Err(DbError::Conflict {
            code: "lease_attempt_sequence_invalid",
            ..
        })
    ));

    let retry_attempt2 = make_lease(
        "lease-retry-2",
        host_a,
        "node-qa-a",
        "req-fail",
        "ios",
        2,
        "plan-a",
        "slice-fail",
        FixedMacExecutor::IosSimulatorQa,
        now_ms + 300,
        now_ms + 60_000,
    );
    db.issue_remote_work_lease(host_a, &retry_attempt2, "proj-1", session_id, now_ms + 300)
        .expect("attempt 2 after reported failure should be allowed");

    let stop_running = db
        .start_remote_work_lease(host_a, "lease-retry-2", "node-qa-a", 1, now_ms + 350)
        .unwrap();
    assert_eq!(stop_running.state, "running");
    db.request_remote_work_lease_stop(host_a, "lease-retry-2", "owner-local", now_ms + 400)
        .unwrap();
    assert!(
        db.list_remote_work_lease_history(host_a, "lease-retry-2")
            .unwrap()
            .iter()
            .any(|h| h.from_state.as_deref() == Some("running")
                && h.to_state == "running"
                && h.reason_code == "stop_requested")
    );
    assert!(matches!(
        db.start_remote_work_lease(host_a, "lease-retry-2", "node-qa-a", 1, now_ms + 410),
        Err(DbError::Conflict {
            code: "stop_requested",
            ..
        })
    ));
    assert_eq!(
        db.get_remote_work_lease(host_a, "lease-retry-2")
            .unwrap()
            .unwrap()
            .state,
        "unknown"
    );
    assert!(matches!(
        db.submit_remote_work_lease_result(SubmitRemoteWorkLeaseResultInput {
            host_id: host_a,
            lease_id: "lease-retry-2",
            expected_session_id: session_id,
            node_id: "node-qa-a",
            node_key_epoch: 1,
            response_id: "resp-after-stop",
            result_sha256: &fail_sha,
            passed: false,
            is_af_run_done: false,
            now_ms: now_ms + 420,
        }),
        Err(DbError::Conflict {
            code: "stale_lease",
            ..
        })
    ));
    let retry_after_stop = make_lease(
        "lease-retry-3",
        host_a,
        "node-qa-a",
        "req-fail",
        "ios",
        3,
        "plan-a",
        "slice-fail",
        FixedMacExecutor::IosSimulatorQa,
        now_ms + 430,
        now_ms + 60_000,
    );
    assert!(matches!(
        db.issue_remote_work_lease(
            host_a,
            &retry_after_stop,
            "proj-1",
            session_id,
            now_ms + 430
        ),
        Err(DbError::Conflict {
            code: "lease_slice_stopped",
            ..
        })
    ));

    let lease_for_estop = make_lease(
        "lease-estop",
        host_a,
        "node-qa-a",
        "req-estop",
        "ios",
        1,
        "plan-a",
        "slice-estop",
        FixedMacExecutor::IosSimulatorQa,
        now_ms + 500,
        now_ms + 60_000,
    );
    db.issue_remote_work_lease(host_a, &lease_for_estop, "proj-1", session_id, now_ms + 500)
        .unwrap();
    set_estop(&db, true, 1);
    assert!(matches!(
        db.start_remote_work_lease(host_a, "lease-estop", "node-qa-a", 1, now_ms + 600),
        Err(DbError::Forbidden {
            code: "estop_active",
            ..
        })
    ));
    assert_eq!(
        db.get_remote_work_lease(host_a, "lease-estop")
            .unwrap()
            .unwrap()
            .state,
        "cancelled"
    );
    set_estop(&db, false, 0);

    let lease_for_plan_revoke = make_lease(
        "lease-plan-rev",
        host_a,
        "node-qa-a",
        "req-prev",
        "ios",
        1,
        "plan-a",
        "slice-prev",
        FixedMacExecutor::IosSimulatorQa,
        now_ms + 700,
        now_ms + 60_000,
    );
    db.issue_remote_work_lease(
        host_a,
        &lease_for_plan_revoke,
        "proj-1",
        session_id,
        now_ms + 700,
    )
    .unwrap();
    db.revoke_remote_approved_plan(host_a, "plan-a", now_ms + 800)
        .unwrap();
    assert_eq!(
        db.get_remote_work_lease(host_a, "lease-plan-rev")
            .unwrap()
            .unwrap()
            .state,
        "cancelled"
    );
    assert!(matches!(
        db.start_remote_work_lease(host_a, "lease-plan-rev", "node-qa-a", 1, now_ms + 850),
        Err(DbError::Conflict {
            code: "stale_lease",
            ..
        })
    ));

    let plan_c = make_plan(
        "plan-c",
        "proj-1",
        "dev-owner",
        1,
        vec![FixedMacExecutor::IosSimulatorQa],
        0,
        now_ms + 900,
    );
    db.record_remote_approved_plan(host_a, &plan_c, now_ms + 900)
        .unwrap();
    let lease_owner_rev = make_lease(
        "lease-owner-rev",
        host_a,
        "node-qa-a",
        "req-orev",
        "ios",
        1,
        "plan-c",
        "slice-orev",
        FixedMacExecutor::IosSimulatorQa,
        now_ms + 900,
        now_ms + 60_000,
    );
    db.issue_remote_work_lease(host_a, &lease_owner_rev, "proj-1", session_id, now_ms + 900)
        .unwrap();
    db.revoke_remote_device(host_a, "dev-owner", "owner-local", now_ms + 1_000)
        .unwrap();
    assert_eq!(
        db.get_remote_work_lease(host_a, "lease-owner-rev")
            .unwrap()
            .unwrap()
            .state,
        "cancelled"
    );

    let (rotated, _) = db
        .advance_remote_host_key_epoch(host_b, 2, None, None, true, now_ms + 1_100)
        .unwrap();
    assert_eq!(rotated.restore_invalidated_at_ms, Some(now_ms + 1_100));
    assert_eq!(
        db.get_remote_work_lease(host_b, "same-lease-id")
            .unwrap()
            .unwrap()
            .state,
        "cancelled"
    );
    assert!(matches!(
        db.upsert_approved_remote_device(host_a, &owner_dev, now_ms + 1_200),
        Err(DbError::Conflict {
            code: "device_already_registered",
            ..
        })
    ));

    let bad_scope = db.update_remote_device_permissions(UpdateRemoteDevicePermissionsInput {
        host_id: host_a,
        device_id: "node-qa-a",
        permission_scope: "mobile:limited",
        allowed_project_ids: &["proj-1".to_owned()],
        project_scope_restricted: true,
        can_approve_enrollments: false,
        actor: "owner-local",
        now_ms: now_ms + 1_250,
    });
    assert!(matches!(
        bad_scope,
        Err(DbError::InvalidInput {
            code: "invalid_permission_scope",
            ..
        })
    ));

    let owner_d = make_device(
        "dev-owner-d",
        0x26,
        "desktop:attach",
        vec!["proj-1".to_owned()],
        KeyProtectionLevel::HardwareSecureEnclave,
        now_ms + 1_300,
    );
    let mut expiring_node = make_device(
        "node-qa-exp",
        0x27,
        "qa:node",
        vec!["proj-1".to_owned()],
        KeyProtectionLevel::HardwareSecureEnclave,
        now_ms + 1_300,
    );
    expiring_node.expires_at_ms = Some(now_ms + 2_000);
    db.upsert_approved_remote_device(host_a, &owner_d, now_ms + 1_300)
        .unwrap();
    db.upsert_approved_remote_device(host_a, &expiring_node, now_ms + 1_300)
        .unwrap();
    let plan_d = make_plan(
        "plan-d",
        "proj-1",
        "dev-owner-d",
        1,
        vec![FixedMacExecutor::IosSimulatorQa],
        0,
        now_ms + 1_300,
    );
    db.record_remote_approved_plan(host_a, &plan_d, now_ms + 1_300)
        .unwrap();

    let lease_dup_pk = make_lease(
        "lease-dup-pk",
        host_a,
        "node-qa-a",
        "req-dup-pk",
        "ios",
        1,
        "plan-d",
        "slice-dup-pk",
        FixedMacExecutor::IosSimulatorQa,
        now_ms + 1_300,
        now_ms + 1_600,
    );
    db.issue_remote_work_lease(host_a, &lease_dup_pk, "proj-1", session_id, now_ms + 1_300)
        .unwrap();
    assert!(matches!(
        db.submit_remote_work_lease_result(SubmitRemoteWorkLeaseResultInput {
            host_id: host_a,
            lease_id: "lease-dup-pk",
            expected_session_id: session_id,
            node_id: "node-qa-a",
            node_key_epoch: 1,
            response_id: "r1",
            result_sha256: &fail_sha,
            passed: false,
            is_af_run_done: false,
            now_ms: now_ms + 1_350,
        }),
        Err(DbError::Conflict {
            code: "stale_lease",
            ..
        })
    ));
    db.start_remote_work_lease(host_a, "lease-dup-pk", "node-qa-a", 1, now_ms + 1_400)
        .unwrap();
    assert!(matches!(
        db.submit_remote_work_lease_result(SubmitRemoteWorkLeaseResultInput {
            host_id: host_a,
            lease_id: "lease-dup-pk",
            expected_session_id: session_id,
            node_id: "node-qa-a",
            node_key_epoch: 1,
            response_id: "r1",
            result_sha256: &fail_sha,
            passed: false,
            is_af_run_done: false,
            now_ms: now_ms + 1_700,
        }),
        Err(DbError::Conflict {
            code: "lease_expired",
            ..
        })
    ));
    assert_eq!(
        db.get_remote_work_lease(host_a, "lease-dup-pk")
            .unwrap()
            .unwrap()
            .state,
        "unknown"
    );

    let lease_exp_node = make_lease(
        "lease-exp-node",
        host_a,
        "node-qa-exp",
        "req-exp-node",
        "ios",
        1,
        "plan-d",
        "slice-exp-node",
        FixedMacExecutor::IosSimulatorQa,
        now_ms + 1_300,
        now_ms + 10_000,
    );
    db.issue_remote_work_lease(
        host_a,
        &lease_exp_node,
        "proj-1",
        session_id,
        now_ms + 1_300,
    )
    .unwrap();
    assert!(matches!(
        db.start_remote_work_lease(host_a, "lease-exp-node", "node-qa-exp", 1, now_ms + 2_100),
        Err(DbError::Gone {
            code: "device_expired",
            ..
        })
    ));
    assert_eq!(
        db.get_remote_work_lease(host_a, "lease-exp-node")
            .unwrap()
            .unwrap()
            .state,
        "cancelled"
    );

    let lease_stop_submit = make_lease(
        "lease-stop-submit",
        host_a,
        "node-qa-a",
        "req-stop-submit",
        "ios",
        1,
        "plan-d",
        "slice-stop-submit",
        FixedMacExecutor::IosSimulatorQa,
        now_ms + 1_300,
        now_ms + 10_000,
    );
    db.issue_remote_work_lease(
        host_a,
        &lease_stop_submit,
        "proj-1",
        session_id,
        now_ms + 1_300,
    )
    .unwrap();
    db.start_remote_work_lease(host_a, "lease-stop-submit", "node-qa-a", 1, now_ms + 1_400)
        .unwrap();
    db.request_remote_work_lease_stop(host_a, "lease-stop-submit", "owner-local", now_ms + 1_450)
        .unwrap();
    assert!(matches!(
        db.submit_remote_work_lease_result(SubmitRemoteWorkLeaseResultInput {
            host_id: host_a,
            lease_id: "lease-stop-submit",
            expected_session_id: session_id,
            node_id: "node-qa-a",
            node_key_epoch: 1,
            response_id: "resp-stopped-ok",
            result_sha256: &fail_sha,
            passed: true,
            is_af_run_done: false,
            now_ms: now_ms + 1_500,
        }),
        Err(DbError::Conflict {
            code: "stop_requested",
            ..
        })
    ));
    assert_eq!(
        db.get_remote_work_lease(host_a, "lease-stop-submit")
            .unwrap()
            .unwrap()
            .state,
        "unknown"
    );

    remove_temp_db(&path);
}

#[test]
fn r2_schema_migration_and_atomic_evidence_guards() {
    let path = temp_db_path("r2-mig-evidence");
    let db = DeskDb::open(&path, Some(&migrations_dir())).expect("open db");
    let host_id = "host-r2";
    let session_id = "sess-r2";
    let now_ms = 1_800_000_000_000u64;
    let commit_sha = sample_commit('1');
    let bundle_sha = sample_sha256('b');
    let ev_sha = sample_sha256('c');
    let ev_sha_2 = sample_sha256('d');

    seed_session(&db, session_id, Some("proj-1"));
    db.ensure_remote_host_identity(
        host_id,
        1,
        Some(&sample_identity_key(0x11)),
        Some(&sample_noise_key(0x21)),
        now_ms,
    )
    .unwrap();
    db.upsert_approved_remote_device(
        host_id,
        &make_device(
            "owner-r2",
            0x31,
            "desktop:attach",
            vec!["proj-1".to_owned()],
            KeyProtectionLevel::HardwareSecureEnclave,
            now_ms,
        ),
        now_ms,
    )
    .unwrap();
    db.upsert_approved_remote_device(
        host_id,
        &make_device(
            "qa-r2",
            0x32,
            "qa:node",
            vec!["proj-1".to_owned()],
            KeyProtectionLevel::HardwareSecureEnclave,
            now_ms,
        ),
        now_ms,
    )
    .unwrap();
    db.upsert_approved_remote_device(
        host_id,
        &make_device(
            "cloud-r2",
            0x33,
            "cloud:web_check",
            vec!["proj-1".to_owned()],
            KeyProtectionLevel::HardwareSecureEnclave,
            now_ms,
        ),
        now_ms,
    )
    .unwrap();

    db.record_remote_resumption_ticket_issued(RecordRemoteResumptionTicketInput {
        host_id,
        ticket_id: &[0x01; 16],
        host_key_epoch: 1,
        device_id: "qa-r2",
        device_key_epoch: 1,
        permission_epoch: 1,
        role: RemoteRole::QaNode,
        issued_at_ms: now_ms,
        expires_at_ms: now_ms + 30_000,
    })
    .unwrap();

    db.with_conn(|conn| {
        conn.execute_batch(
            "CREATE TABLE remote_resumption_tickets_old (
                host_id TEXT NOT NULL,
                ticket_id_sha256 TEXT NOT NULL CHECK (
                    length(ticket_id_sha256) = 64 AND ticket_id_sha256 NOT GLOB '*[^0-9a-f]*'
                ),
                host_key_epoch INTEGER NOT NULL CHECK (host_key_epoch >= 1),
                device_id TEXT NOT NULL,
                device_key_epoch INTEGER NOT NULL CHECK (device_key_epoch >= 1),
                permission_epoch INTEGER NOT NULL CHECK (permission_epoch >= 1),
                role TEXT NOT NULL CHECK (
                    role IN (
                        'mobile_readonly',
                        'mobile_standard',
                        'desktop_attach',
                        'qa_node',
                        'worker_build'
                    )
                ),
                issued_at_ms INTEGER NOT NULL,
                expires_at_ms INTEGER NOT NULL CHECK (expires_at_ms > issued_at_ms),
                state TEXT NOT NULL CHECK (state IN ('issued', 'consumed', 'revoked')),
                consumed_at_ms INTEGER,
                revoked_at_ms INTEGER,
                updated_at_ms INTEGER NOT NULL,
                PRIMARY KEY (host_id, ticket_id_sha256),
                FOREIGN KEY (host_id, device_id) REFERENCES remote_device_permissions(host_id, device_id) ON DELETE RESTRICT
            );
            INSERT INTO remote_resumption_tickets_old SELECT * FROM remote_resumption_tickets;
            DROP TABLE remote_resumption_tickets;
            ALTER TABLE remote_resumption_tickets_old RENAME TO remote_resumption_tickets;",
        )?;
        Ok(())
    })
    .unwrap();
    drop(db);

    let db = DeskDb::open(&path, Some(&migrations_dir())).expect("reopen upgraded db");
    let preserved = db
        .consume_remote_resumption_ticket(ConsumeRemoteResumptionTicketInput {
            host_id,
            ticket_id: &[0x01; 16],
            host_key_epoch: 1,
            device_id: "qa-r2",
            device_key_epoch: 1,
            permission_epoch: 1,
            role: RemoteRole::QaNode,
            now_ms: now_ms + 1_000,
        })
        .unwrap();
    assert_eq!(preserved.state, "consumed");

    let cloud_ticket = db
        .record_remote_resumption_ticket_issued(RecordRemoteResumptionTicketInput {
            host_id,
            ticket_id: &[0x02; 16],
            host_key_epoch: 1,
            device_id: "cloud-r2",
            device_key_epoch: 1,
            permission_epoch: 1,
            role: RemoteRole::CloudWebCheck,
            issued_at_ms: now_ms,
            expires_at_ms: now_ms + 30_000,
        })
        .unwrap();
    assert_eq!(cloud_ticket.role, "cloud_web_check");

    let plan = make_plan(
        "plan-r2",
        "proj-1",
        "owner-r2",
        1,
        vec![FixedMacExecutor::IosSimulatorQa],
        0,
        now_ms,
    );
    let lease = make_lease(
        "lease-r2-ev",
        host_id,
        "qa-r2",
        "req-r2-ev",
        "ios",
        1,
        "plan-r2",
        "slice-r2-ev",
        FixedMacExecutor::IosSimulatorQa,
        now_ms + 100,
        now_ms + 10_000,
    );
    db.record_remote_approved_plan_and_issue_lease_with_paths(
        host_id,
        &plan,
        &lease,
        "proj-1",
        session_id,
        &["src/r2/**".to_owned()],
        now_ms + 100,
    )
    .unwrap();

    let ev_input =
        |upload_id: &'static str, rel_path: &'static str, alt_sha: bool, bytes: u64, at_ms: u64| {
            af_desk_db::remote_trust::RecordRemoteWorkLeaseEvidenceInput {
                host_id,
                lease_id: "lease-r2-ev",
                upload_id,
                coordinator_host_id: host_id,
                auth_session_id: "conn-r2",
                node_id: "qa-r2",
                node_key_epoch: 1,
                artifact_rel_path: rel_path,
                file_bytes: bytes,
                file_sha256: if alt_sha { &ev_sha_2 } else { &ev_sha },
                chunk_count: 1,
                commit_sha: &commit_sha,
                bundle_sha256: &bundle_sha,
                reservation_job_used_bytes: 0,
                reservation_total_used_bytes: 0,
                available_free_bytes: af_protocol::hybrid_worker::HYBRID_EVIDENCE_MIN_FREE_BYTES
                    + 1024,
                recorded_at_ms: at_ms,
            }
        };

    let first = db
        .record_remote_work_lease_evidence(ev_input("u1", "a.png", false, 128, now_ms + 200))
        .unwrap();
    let dup = db
        .record_remote_work_lease_evidence(ev_input("u2", "a.png", false, 128, now_ms + 250))
        .unwrap();
    assert_eq!(dup.upload_id, first.upload_id);

    assert!(matches!(
        db.record_remote_work_lease_evidence(ev_input("u3", "a.png", true, 128, now_ms + 300)),
        Err(DbError::Conflict {
            code: "artifact_conflict",
            ..
        })
    ));

    assert!(matches!(
        db.record_remote_work_lease_evidence_with_clock(
            ev_input("u-late", "late.png", false, 128, now_ms + 300),
            || now_ms + 15_000,
        ),
        Err(DbError::Conflict {
            code: "lease_expired",
            ..
        })
    ));

    let lease_estop = make_lease(
        "lease-r2-estop",
        host_id,
        "qa-r2",
        "req-r2-estop",
        "ios",
        1,
        "plan-r2",
        "slice-r2-estop",
        FixedMacExecutor::IosSimulatorQa,
        now_ms + 100,
        now_ms + 10_000,
    );
    db.issue_remote_work_lease_with_paths(
        host_id,
        &lease_estop,
        "proj-1",
        session_id,
        &["src/r2-estop/**".to_owned()],
        now_ms + 100,
    )
    .unwrap();
    set_estop(&db, true, 1);
    let mut estop_ev = ev_input("u-estop", "estop.png", false, 128, now_ms + 200);
    estop_ev.lease_id = "lease-r2-estop";
    assert!(matches!(
        db.record_remote_work_lease_evidence(estop_ev),
        Err(DbError::Forbidden {
            code: "estop_active",
            ..
        })
    ));

    set_estop(&db, false, 0);

    let lease_plan_rev = make_lease(
        "lease-r2-plan-rev",
        host_id,
        "qa-r2",
        "req-r2-plan-rev",
        "ios",
        1,
        "plan-r2",
        "slice-r2-plan-rev",
        FixedMacExecutor::IosSimulatorQa,
        now_ms + 100,
        now_ms + 10_000,
    );
    db.issue_remote_work_lease_with_paths(
        host_id,
        &lease_plan_rev,
        "proj-1",
        session_id,
        &["src/r2-plan-rev/**".to_owned()],
        now_ms + 100,
    )
    .unwrap();
    db.revoke_remote_approved_plan(host_id, "plan-r2", now_ms + 150)
        .unwrap();
    let mut plan_rev_ev = ev_input("u-plan-rev", "rev.png", false, 128, now_ms + 200);
    plan_rev_ev.lease_id = "lease-r2-plan-rev";
    assert!(matches!(
        db.record_remote_work_lease_evidence(plan_rev_ev),
        Err(DbError::Conflict {
            code: "stale_lease",
            ..
        })
    ));

    let plan_owner_rev = make_plan(
        "plan-r2-owner",
        "proj-1",
        "owner-r2",
        1,
        vec![FixedMacExecutor::IosSimulatorQa],
        0,
        now_ms,
    );
    let lease_owner_rev = make_lease(
        "lease-r2-owner-rev",
        host_id,
        "qa-r2",
        "req-r2-owner-rev",
        "ios",
        1,
        "plan-r2-owner",
        "slice-r2-owner-rev",
        FixedMacExecutor::IosSimulatorQa,
        now_ms + 100,
        now_ms + 10_000,
    );
    db.record_remote_approved_plan_and_issue_lease_with_paths(
        host_id,
        &plan_owner_rev,
        &lease_owner_rev,
        "proj-1",
        session_id,
        &["src/r2-owner-rev/**".to_owned()],
        now_ms + 100,
    )
    .unwrap();
    let mut over_budget = ev_input("u-over", "over.bin", false, 128, now_ms + 200);
    over_budget.lease_id = "lease-r2-owner-rev";
    over_budget.reservation_job_used_bytes =
        af_protocol::hybrid_worker::HYBRID_EVIDENCE_MAX_JOB_BYTES;
    assert!(matches!(
        db.record_remote_work_lease_evidence(over_budget),
        Err(DbError::InsufficientStorage {
            code: "evidence_budget_exceeded",
            ..
        })
    ));
    db.revoke_remote_device(host_id, "owner-r2", "admin", now_ms + 220)
        .unwrap();
    let mut owner_rev_ev = ev_input("u-owner-rev", "owner.png", false, 128, now_ms + 250);
    owner_rev_ev.lease_id = "lease-r2-owner-rev";
    let owner_rev_res = db.record_remote_work_lease_evidence(owner_rev_ev);
    assert!(
        matches!(
            owner_rev_res,
            Err(DbError::Forbidden { .. })
                | Err(DbError::Conflict {
                    code: "stale_lease",
                    ..
                })
        ),
        "unexpected owner_rev_res: {owner_rev_res:?}"
    );
    assert!(!matches!(
        db.get_remote_work_lease(host_id, "lease-r2-owner-rev")
            .unwrap()
            .unwrap()
            .state
            .as_str(),
        "leased" | "running"
    ));

    let order_plan = make_plan(
        "plan-r2-stop-order",
        "proj-1",
        "owner-r2-order",
        1,
        vec![FixedMacExecutor::IosSimulatorQa],
        0,
        now_ms,
    );
    db.upsert_approved_remote_device(
        host_id,
        &make_device(
            "owner-r2-order",
            0x41,
            "desktop:attach",
            vec!["proj-1".to_owned()],
            KeyProtectionLevel::HardwareSecureEnclave,
            now_ms,
        ),
        now_ms,
    )
    .unwrap();
    db.record_remote_approved_plan(host_id, &order_plan, now_ms)
        .unwrap();

    let l_same_1 = make_lease(
        "lease-same-ms-1",
        host_id,
        "qa-r2",
        "req-same-ms",
        "ios",
        1,
        "plan-r2-stop-order",
        "slice-same-ms",
        FixedMacExecutor::IosSimulatorQa,
        now_ms + 900,
        now_ms + 1_500,
    );
    let l_same_2 = make_lease(
        "lease-same-ms-2",
        host_id,
        "qa-r2",
        "req-same-ms",
        "ios",
        2,
        "plan-r2-stop-order",
        "slice-same-ms",
        FixedMacExecutor::IosSimulatorQa,
        now_ms + 900,
        now_ms + 1_500,
    );
    db.issue_remote_work_lease(host_id, &l_same_1, "proj-1", session_id, now_ms + 1_000)
        .unwrap();
    db.sweep_expired_remote_work_leases(host_id, now_ms + 1_500)
        .unwrap();
    db.issue_remote_work_lease(host_id, &l_same_2, "proj-1", session_id, now_ms + 1_000)
        .unwrap();
    db.sweep_expired_remote_work_leases(host_id, now_ms + 1_500)
        .unwrap();
    assert!(matches!(
        db.request_remote_work_lease_stop(
            host_id,
            "lease-same-ms-1",
            "owner-local",
            now_ms + 1_600
        ),
        Err(DbError::Conflict {
            code: "stale_lease",
            ..
        })
    ));
    let same_2_stopped = db
        .request_remote_work_lease_stop(host_id, "lease-same-ms-2", "owner-local", now_ms + 1_600)
        .unwrap();
    assert_eq!(same_2_stopped.state, "cancelled");
    assert!(same_2_stopped.stop_requested);

    let l_rb_1 = make_lease(
        "lease-rollback-1",
        host_id,
        "qa-r2",
        "req-rollback",
        "ios",
        1,
        "plan-r2-stop-order",
        "slice-rollback",
        FixedMacExecutor::IosSimulatorQa,
        now_ms + 4_900,
        now_ms + 5_500,
    );
    let l_rb_2 = make_lease(
        "lease-rollback-2",
        host_id,
        "qa-r2",
        "req-rollback",
        "ios",
        2,
        "plan-r2-stop-order",
        "slice-rollback",
        FixedMacExecutor::IosSimulatorQa,
        now_ms + 1_900,
        now_ms + 2_500,
    );
    db.issue_remote_work_lease(host_id, &l_rb_1, "proj-1", session_id, now_ms + 5_000)
        .unwrap();
    db.sweep_expired_remote_work_leases(host_id, now_ms + 5_500)
        .unwrap();
    db.issue_remote_work_lease(host_id, &l_rb_2, "proj-1", session_id, now_ms + 2_000)
        .unwrap();
    db.sweep_expired_remote_work_leases(host_id, now_ms + 2_500)
        .unwrap();
    db.with_conn(|conn| {
        conn.execute_batch("VACUUM;")?;
        Ok(())
    })
    .unwrap();
    assert!(matches!(
        db.request_remote_work_lease_stop(
            host_id,
            "lease-rollback-1",
            "owner-local",
            now_ms + 2_600,
        ),
        Err(DbError::Conflict {
            code: "stale_lease",
            ..
        })
    ));
    let rb_2_stopped = db
        .request_remote_work_lease_stop(host_id, "lease-rollback-2", "owner-local", now_ms + 2_600)
        .expect("latest queued lease must stop even after clock rollback");
    assert_eq!(rb_2_stopped.state, "cancelled");
    assert!(rb_2_stopped.stop_requested);

    let l_rep_1 = make_lease(
        "lease-rep-1",
        host_id,
        "qa-r2",
        "req-rep",
        "ios",
        1,
        "plan-r2-stop-order",
        "slice-rep",
        FixedMacExecutor::IosSimulatorQa,
        now_ms + 5_900,
        now_ms + 6_500,
    );
    let l_rep_2 = make_lease(
        "lease-rep-2",
        host_id,
        "qa-r2",
        "req-rep",
        "ios",
        2,
        "plan-r2-stop-order",
        "slice-rep",
        FixedMacExecutor::IosSimulatorQa,
        now_ms + 2_900,
        now_ms + 3_500,
    );
    let l_rep_3 = make_lease(
        "lease-rep-3",
        host_id,
        "qa-r2",
        "req-rep",
        "ios",
        3,
        "plan-r2-stop-order",
        "slice-rep",
        FixedMacExecutor::IosSimulatorQa,
        now_ms + 3_250,
        now_ms + 4_000,
    );
    db.issue_remote_work_lease(host_id, &l_rep_1, "proj-1", session_id, now_ms + 6_000)
        .unwrap();
    db.sweep_expired_remote_work_leases(host_id, now_ms + 6_500)
        .unwrap();
    db.issue_remote_work_lease(host_id, &l_rep_2, "proj-1", session_id, now_ms + 3_000)
        .unwrap();
    db.start_remote_work_lease(host_id, "lease-rep-2", "qa-r2", 1, now_ms + 3_100)
        .unwrap();
    db.submit_remote_work_lease_result(SubmitRemoteWorkLeaseResultInput {
        host_id,
        lease_id: "lease-rep-2",
        expected_session_id: session_id,
        node_id: "qa-r2",
        node_key_epoch: 1,
        response_id: "resp-rep-2-fail",
        result_sha256: &ev_sha_2,
        passed: false,
        is_af_run_done: false,
        now_ms: now_ms + 3_200,
    })
    .unwrap();
    assert!(matches!(
        db.request_remote_work_lease_stop(host_id, "lease-rep-1", "owner-local", now_ms + 3_250),
        Err(DbError::Conflict {
            code: "stale_lease",
            ..
        })
    ));
    assert_eq!(
        db.get_remote_work_lease(host_id, "lease-rep-1")
            .unwrap()
            .unwrap()
            .state,
        "queued"
    );
    db.issue_remote_work_lease(host_id, &l_rep_3, "proj-1", session_id, now_ms + 3_300)
        .expect("retry after failed L2 must not be blocked by stale queued L1");

    let all_leases = db.list_remote_work_leases(host_id, None).unwrap();
    let counts = db.count_remote_work_leases(host_id).unwrap();
    assert_eq!(counts.total, all_leases.len());
    assert_eq!(
        counts.active,
        all_leases
            .iter()
            .filter(|l| matches!(l.state.as_str(), "leased" | "running"))
            .count()
    );
    assert_eq!(
        counts.queued,
        all_leases.iter().filter(|l| l.state == "queued").count()
    );
    assert_eq!(
        counts.unknown,
        all_leases.iter().filter(|l| l.state == "unknown").count()
    );

    let active_only = db.list_active_remote_work_leases(host_id).unwrap();
    assert_eq!(active_only.len(), counts.active);
    assert!(
        active_only
            .iter()
            .all(|l| matches!(l.state.as_str(), "leased" | "running"))
    );
    assert!(active_only.iter().any(|l| l.lease_id == "lease-rep-3"));

    let for_node = db
        .list_remote_work_leases_for_target_node(host_id, "qa-r2")
        .unwrap();
    assert_eq!(
        for_node.len(),
        all_leases
            .iter()
            .filter(|l| l.target_node_id == "qa-r2")
            .count()
    );
    assert!(for_node.iter().all(|l| l.target_node_id == "qa-r2"));
    let for_other = db
        .list_remote_work_leases_for_target_node(host_id, "qa-other")
        .unwrap();
    assert!(for_other.is_empty());

    let explain: String = db
        .with_conn(|conn| {
            Ok(conn.query_row(
                "EXPLAIN QUERY PLAN SELECT state, COUNT(*) FROM remote_work_leases WHERE host_id = ?1 GROUP BY state",
                [host_id],
                |row| row.get::<_, String>(3),
            )?)
        })
        .unwrap();
    assert!(
        explain.contains("COVERING INDEX idx_remote_work_leases_expiry"),
        "expected covering index scan, got: {explain}"
    );

    remove_temp_db(&path);
}
