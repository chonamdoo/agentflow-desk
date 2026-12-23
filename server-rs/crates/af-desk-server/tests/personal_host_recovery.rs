#![forbid(unsafe_code)]

#[path = "common/personal_host.rs"]
mod personal_host_helper;

use std::fs;
use std::path::Path;
use std::sync::Arc;

use af_desk_db::DeskDb;
use af_desk_db::personal_web_sessions::NewPersonalWebSession;
use af_desk_db::rusqlite::{Connection, params};
use af_desk_server::host_adopt::{
    AdoptGlobalHold, AdoptRestoredHostOptions, OfflineBackupRestoreOptions, adopt_restored_host,
    restore_backup_offline,
};
use af_desk_server::personal_host::HostBoundaryOverrides;
use af_desk_server::server::RunningServer;
use af_desk_server::vault::{
    AFDESK_VAULT_KEY_ENV, InMemoryKeyStore, KeyStoreBackendKind, KeyStoreError, MapEnvLookup,
    MasterKeyStore, ServerVault, UnavailableKeyStore,
};
use af_vault::VaultMasterKey;
use bytes::Bytes;
use chrono::{Duration as ChronoDuration, SecondsFormat, Utc};
use http_body_util::{BodyExt, Full};
use hyper::{Method, Request, StatusCode};
use hyper_util::rt::TokioIo;
use serde_json::{Value, json};
use tokio::net::TcpStream;

use personal_host_helper::{TOKEN, spawn_test_server, temp_root};

fn utc_slot(offset_secs: i64) -> String {
    (Utc::now() + ChronoDuration::seconds(offset_secs)).to_rfc3339_opts(SecondsFormat::Secs, true)
}

struct LockedKeyStore;

impl MasterKeyStore for LockedKeyStore {
    fn load_master_key(&self, _s: &str, _a: &str) -> Result<Option<VaultMasterKey>, KeyStoreError> {
        Err(KeyStoreError::AccessFailed(
            "OS keyring is locked".to_string(),
        ))
    }

    fn store_master_key(
        &self,
        _s: &str,
        _a: &str,
        _k: &VaultMasterKey,
    ) -> Result<(), KeyStoreError> {
        Err(KeyStoreError::AccessFailed(
            "OS keyring is locked".to_string(),
        ))
    }

    fn delete_master_key(&self, _s: &str, _a: &str) -> Result<(), KeyStoreError> {
        Err(KeyStoreError::AccessFailed(
            "OS keyring is locked".to_string(),
        ))
    }

    fn backend_kind(&self) -> KeyStoreBackendKind {
        KeyStoreBackendKind::OsKeyring
    }
}

async fn send_json(
    server: &RunningServer,
    method: Method,
    path: &str,
    body: Option<Value>,
) -> (StatusCode, Value) {
    let stream = TcpStream::connect(("127.0.0.1", server.port()))
        .await
        .expect("connect server");
    let io = TokioIo::new(stream);
    let (mut sender, conn) = hyper::client::conn::http1::handshake(io)
        .await
        .expect("handshake");
    tokio::spawn(async move {
        let _ = conn.await;
    });
    let payload = body
        .map(|v| serde_json::to_vec(&v).expect("serialize body"))
        .unwrap_or_default();
    let mut req = Request::builder()
        .method(method)
        .uri(path)
        .header("host", format!("127.0.0.1:{}", server.port()))
        .header("authorization", format!("Bearer {TOKEN}"));
    if !payload.is_empty() {
        req = req.header("content-type", "application/json");
    }
    let resp = sender
        .send_request(
            req.body(Full::new(Bytes::from(payload)))
                .expect("build req"),
        )
        .await
        .expect("send req");
    let status = resp.status();
    let bytes = resp
        .into_body()
        .collect()
        .await
        .expect("read body")
        .to_bytes();
    let parsed = serde_json::from_slice(&bytes).unwrap_or_else(|_| json!({}));
    (status, parsed)
}

fn seed_personal_connection_and_permission(
    data_dir: &Path,
    conn_id: &str,
    bot_id: &str,
    workflow_id: &str,
) -> (String, String) {
    let db = DeskDb::open(
        &data_dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db");
    let (owner, binding) = db
        .personal_install_owner(true)
        .expect("owner query")
        .expect("owner provisioned");
    db.with_write_tx(|tx| {
        tx.execute(
            "INSERT OR IGNORE INTO personal_connections(id, owner, binding, connector, account, version, status)
             VALUES (?1, ?2, ?3, ?4, ?5, 1, 'active')",
            params![
                conn_id,
                owner,
                binding,
                format!("src-{conn_id}"),
                format!("acct-{conn_id}")
            ],
        )?;
        tx.execute(
            "INSERT OR IGNORE INTO personal_read_permissions(
                connection_id, device, bot, policy_epoch, binding_generation,
                context_kind, context_id, operation
             ) VALUES (?1, 'local:test', ?2, 1, 1, 'workflow', ?3, 'mail.list')",
            params![conn_id, bot_id, workflow_id],
        )?;
        Ok(())
    })
    .expect("seed personal connection and permission");
    (owner, binding)
}

fn seed_personal_action_approval(
    data_dir: &Path,
    owner: &str,
    binding: &str,
    conn_id: &str,
    action_id: &str,
    state: &str,
    fingerprint_byte: char,
) {
    let db = DeskDb::open(
        &data_dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db");
    let sha = std::iter::repeat_n(fingerprint_byte, 64).collect::<String>();
    db.with_write_tx(|tx| {
        tx.execute(
            "INSERT INTO personal_action_approvals(
                action_id, approval_id, owner, binding, device_scope, bot_id, conversation_id,
                connection_id, connector_id, service_kind, account_id, action_kind, state,
                canonical_payload_sha256, effect_fingerprint, effect_id, permission_version,
                policy_epoch, binding_generation, estop_epoch, expires_at, confirm_repeat,
                target_ref, reconcile_scope, payload_json, created_at, updated_at
             ) VALUES (
                ?1, ?2, ?3, ?4, 'local', 'bot-1', 'conv-1',
                ?5, 'src-1', 'gmail', 'acct-1', 'mail.send', ?6,
                ?7, ?7, ?8, 1,
                1, 1, 0, 9999999999999, 0,
                'target-1', 'scope-1', '{\"to\":\"a@example.com\"}', 1000, 1000
             )",
            params![
                action_id,
                format!("appr-{action_id}"),
                owner,
                binding,
                conn_id,
                state,
                sha,
                format!("eff-{action_id}"),
            ],
        )?;
        Ok(())
    })
    .expect("seed personal action approval");
}

fn stored_run(data_dir: &Path, job_id: &str, slot_key: &str) -> (String, Option<String>) {
    Connection::open(data_dir.join("agentflow.db"))
        .expect("open db")
        .query_row(
            "SELECT status, error_code FROM personal_scheduled_read_runs \
             WHERE job_id = ?1 AND slot_key = ?2",
            [job_id, slot_key],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("stored run")
}

#[tokio::test]
async fn startup_boundaries_fail_closed_only_affected_features() {
    let root = temp_root("pa19-boundaries");
    let ks = Arc::new(InMemoryKeyStore::new());
    let (server, _vault, data_dir) = spawn_test_server(&root, ks).await;
    seed_personal_connection_and_permission(&data_dir, "conn-b1", "bot-b1", "wf-b1");

    let (st, claim) = send_json(
        &server,
        Method::POST,
        "/api/personal-connections/host/claim",
        Some(json!({ "hostId": "vm-boundary-1", "hostKind": "dedicated_vm" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "claim failed: {claim}");
    let epoch = claim["lease"]["hostEpoch"].as_i64().expect("hostEpoch");

    let (st, _) = send_json(
        &server,
        Method::POST,
        "/api/personal-connections/host/schedules",
        Some(json!({
            "jobId": "job-b1",
            "botId": "bot-b1",
            "workflowId": "wf-b1",
            "connectionId": "conn-b1",
            "operation": "mail.list",
            "intervalSecs": 300,
            "missedRunPolicy": "skip"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    server.set_test_live_browser_bin(None).await;
    let (st, status_json) = send_json(
        &server,
        Method::GET,
        "/api/personal-connections/host/status",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert!(status_json["startupBoundaries"]["network"]["available"].is_boolean());
    assert_eq!(status_json["boundaries"]["chrome"]["available"], false);
    assert_eq!(
        status_json["boundaries"]["chrome"]["reasonCode"],
        "chrome_missing"
    );
    assert_eq!(status_json["features"]["webRead"]["available"], false);
    assert_eq!(status_json["features"]["webHandoff"]["available"], false);
    assert_eq!(status_json["features"]["connectorRead"]["available"], true);
    assert_eq!(status_json["features"]["scheduledReads"]["available"], true);

    let locked_vault = Arc::new(ServerVault::with_backends(
        Some(data_dir.clone()),
        Arc::new(LockedKeyStore),
        Arc::new(MapEnvLookup::empty()),
    ));
    server.replace_test_vault(locked_vault);
    let (st, status_json) = send_json(
        &server,
        Method::GET,
        "/api/personal-connections/host/status",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(status_json["boundaries"]["keystore"]["available"], false);
    assert_eq!(
        status_json["boundaries"]["keystore"]["reasonCode"],
        "keystore_locked"
    );
    assert_eq!(
        status_json["features"]["persistedCredentials"]["available"],
        false
    );
    assert_eq!(status_json["features"]["connectorRead"]["available"], true);

    let slot_now = utc_slot(-30);
    let (st, err) = send_json(
        &server,
        Method::POST,
        "/api/personal-connections/host/schedules/run",
        Some(json!({
            "jobId": "job-b1",
            "slotKey": slot_now,
            "hostId": "vm-boundary-1",
            "hostEpoch": epoch
        })),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(err["error"]["code"], "keystore_locked");

    let env_fallback_vault = Arc::new(ServerVault::with_backends(
        Some(data_dir.clone()),
        Arc::new(UnavailableKeyStore),
        Arc::new(MapEnvLookup::from_pairs([(
            AFDESK_VAULT_KEY_ENV,
            "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
        )])),
    ));
    server.replace_test_vault(env_fallback_vault);
    let (st, err) = send_json(
        &server,
        Method::POST,
        "/api/personal-connections/host/schedules/run",
        Some(json!({
            "jobId": "job-b1",
            "slotKey": slot_now,
            "hostId": "vm-boundary-1",
            "hostEpoch": epoch
        })),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(err["error"]["code"], "plaintext_env_fallback_forbidden");

    let healthy_vault = Arc::new(ServerVault::with_backends(
        Some(data_dir.clone()),
        Arc::new(InMemoryKeyStore::new()),
        Arc::new(MapEnvLookup::empty()),
    ));
    server.replace_test_vault(healthy_vault);

    server.set_test_host_boundary_overrides(HostBoundaryOverrides {
        network_unreachable: true,
        free_space_bytes_override: None,
        bind_host_override: None,
    });
    let (st, err) = send_json(
        &server,
        Method::POST,
        "/api/personal-connections/host/schedules/run",
        Some(json!({
            "jobId": "job-b1",
            "slotKey": slot_now,
            "hostId": "vm-boundary-1",
            "hostEpoch": epoch
        })),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(err["error"]["code"], "network_unreachable");

    server.set_test_host_boundary_overrides(HostBoundaryOverrides {
        network_unreachable: false,
        free_space_bytes_override: None,
        bind_host_override: Some("0.0.0.0".to_string()),
    });
    let (st, err) = send_json(
        &server,
        Method::POST,
        "/api/personal-connections/host/schedules/run",
        Some(json!({
            "jobId": "job-b1",
            "slotKey": slot_now,
            "hostId": "vm-boundary-1",
            "hostEpoch": epoch
        })),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(err["error"]["code"], "unsafe_bind_scope");

    server.set_test_host_boundary_overrides(HostBoundaryOverrides {
        network_unreachable: false,
        free_space_bytes_override: Some(1024),
        bind_host_override: None,
    });
    let (st, err) = send_json(
        &server,
        Method::POST,
        "/api/personal-connections/host/schedules/run",
        Some(json!({
            "jobId": "job-b1",
            "slotKey": slot_now,
            "hostId": "vm-boundary-1",
            "hostEpoch": epoch
        })),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(err["error"]["code"], "storage_low_space");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        server.set_test_host_boundary_overrides(HostBoundaryOverrides::default());
        fs::set_permissions(&data_dir, fs::Permissions::from_mode(0o777)).expect("chmod 777");
        let (st, err) = send_json(
            &server,
            Method::POST,
            "/api/personal-connections/host/schedules/run",
            Some(json!({
                "jobId": "job-b1",
                "slotKey": slot_now,
                "hostId": "vm-boundary-1",
                "hostEpoch": epoch
            })),
        )
        .await;
        fs::set_permissions(&data_dir, fs::Permissions::from_mode(0o700)).expect("chmod 700");
        assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE);
        assert_eq!(err["error"]["code"], "storage_permissions_unsafe");
    }

    server.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn host_switch_mac_to_vm_at_most_once_and_reconcile_gate() {
    let root = temp_root("pa19-handoff");
    let ks = Arc::new(InMemoryKeyStore::new());
    let (server, _vault, data_dir) = spawn_test_server(&root, ks).await;
    let (owner, binding) =
        seed_personal_connection_and_permission(&data_dir, "conn-h1", "bot-h1", "wf-h1");

    let (st, err) = send_json(
        &server,
        Method::POST,
        "/api/personal-connections/host/schedules",
        Some(json!({
            "jobId": "job-write-denied",
            "botId": "bot-h1",
            "workflowId": "wf-h1",
            "connectionId": "conn-h1",
            "operation": "mail.send",
            "intervalSecs": 300
        })),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(err["error"]["code"], "read_only_schedule_required");

    let (st, _) = send_json(
        &server,
        Method::POST,
        "/api/personal-connections/host/schedules",
        Some(json!({
            "jobId": "job-inbox-poll",
            "botId": "bot-h1",
            "workflowId": "wf-h1",
            "connectionId": "conn-h1",
            "operation": "mail.list",
            "intervalSecs": 300,
            "missedRunPolicy": "skip"
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    let (st, mac_claim) = send_json(
        &server,
        Method::POST,
        "/api/personal-connections/host/claim",
        Some(json!({ "hostId": "mac-primary", "hostKind": "mac" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let mac_epoch = mac_claim["lease"]["hostEpoch"].as_i64().expect("mac epoch");
    assert_eq!(mac_epoch, 1);

    let (st, mac_reclaim) = send_json(
        &server,
        Method::POST,
        "/api/personal-connections/host/claim",
        Some(json!({ "hostId": "mac-primary", "hostKind": "mac" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(mac_reclaim["lease"]["hostEpoch"], mac_epoch);

    let (st, not_paused) = send_json(
        &server,
        Method::POST,
        "/api/personal-connections/host/resume-after-restore",
        Some(json!({
            "hostId": "mac-primary",
            "hostKind": "mac",
            "confirmOwner": true,
            "resumeJobIds": []
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(not_paused["error"]["code"], "not_restore_paused");

    let slot_stale = utc_slot(-900);
    let slot_1 = utc_slot(-60);
    let slot_2 = utc_slot(-30);
    let slot_3 = utc_slot(-10);

    let (st, bad_slot) = send_json(
        &server,
        Method::POST,
        "/api/personal-connections/host/schedules/run",
        Some(json!({
            "jobId": "job-inbox-poll",
            "slotKey": "not-a-timestamp",
            "hostId": "mac-primary",
            "hostEpoch": mac_epoch
        })),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(bad_slot["error"]["code"], "invalid_slot_key");

    let (st, stale_skipped) = send_json(
        &server,
        Method::POST,
        "/api/personal-connections/host/schedules/run",
        Some(json!({
            "jobId": "job-inbox-poll",
            "slotKey": slot_stale,
            "hostId": "mac-primary",
            "hostEpoch": mac_epoch
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(stale_skipped["error"]["code"], "missed_slot_skipped");

    let (st, run1) = send_json(
        &server,
        Method::POST,
        "/api/personal-connections/host/schedules/run",
        Some(json!({
            "jobId": "job-inbox-poll",
            "slotKey": slot_1,
            "hostId": "mac-primary",
            "hostEpoch": mac_epoch
        })),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(run1["error"]["code"], "scheduled_read_reader_unavailable");
    assert_eq!(
        stored_run(&data_dir, "job-inbox-poll", &slot_1),
        (
            "failed".to_string(),
            Some("scheduled_read_reader_unavailable".to_string())
        )
    );

    let (st, dup) = send_json(
        &server,
        Method::POST,
        "/api/personal-connections/host/schedules/run",
        Some(json!({
            "jobId": "job-inbox-poll",
            "slotKey": slot_1,
            "hostId": "mac-primary",
            "hostEpoch": mac_epoch
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(dup["error"]["code"], "duplicate_scheduled_read");
    let message = dup["error"]["message"].as_str().expect("duplicate message");
    assert!(
        message.contains("failed (scheduled_read_reader_unavailable)"),
        "{message}"
    );

    let (st, inflight) = send_json(
        &server,
        Method::POST,
        "/api/personal-connections/host/schedules/run",
        Some(json!({
            "jobId": "job-inbox-poll",
            "slotKey": slot_2,
            "hostId": "mac-primary",
            "hostEpoch": mac_epoch,
            "holdInFlight": true
        })),
    )
    .await;
    assert_eq!(st, StatusCode::ACCEPTED);
    assert_eq!(inflight["status"], "running");

    let (st, blocked) = send_json(
        &server,
        Method::POST,
        "/api/personal-connections/host/claim",
        Some(json!({ "hostId": "vm-seoul-1", "hostKind": "dedicated_vm" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(blocked["error"]["code"], "host_handoff_reconcile_required");

    let (st, rec) = send_json(
        &server,
        Method::POST,
        "/api/personal-connections/host/reconcile",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(rec["reconcile"]["reconciledRuns"], 1);
    assert_eq!(rec["reconcile"]["remainingInFlightRuns"], 0);

    seed_personal_action_approval(
        &data_dir,
        &owner,
        &binding,
        "conn-h1",
        "act-uncertain-1",
        "outcome_uncertain",
        'a',
    );
    let (st, blocked_eff) = send_json(
        &server,
        Method::POST,
        "/api/personal-connections/host/claim",
        Some(json!({ "hostId": "vm-seoul-1", "hostKind": "dedicated_vm" })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(
        blocked_eff["error"]["code"],
        "host_handoff_reconcile_required"
    );

    let db = DeskDb::open(
        &data_dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db");
    db.with_write_tx(|tx| {
        tx.execute(
            "UPDATE personal_action_approvals SET state = 'failed_confirmed' WHERE action_id = 'act-uncertain-1'",
            [],
        )?;
        Ok(())
    })
    .expect("reconcile action");
    drop(db);

    let (st, vm_claim) = send_json(
        &server,
        Method::POST,
        "/api/personal-connections/host/claim",
        Some(json!({ "hostId": "vm-seoul-1", "hostKind": "dedicated_vm" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    let vm_epoch = vm_claim["lease"]["hostEpoch"].as_i64().expect("vm epoch");
    assert_eq!(vm_epoch, 2);

    let (st, stale_mac) = send_json(
        &server,
        Method::POST,
        "/api/personal-connections/host/schedules/run",
        Some(json!({
            "jobId": "job-inbox-poll",
            "slotKey": slot_3,
            "hostId": "mac-primary",
            "hostEpoch": mac_epoch
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(stale_mac["error"]["code"], "host_lock_mismatch");

    let (st, vm_dup_slot) = send_json(
        &server,
        Method::POST,
        "/api/personal-connections/host/schedules/run",
        Some(json!({
            "jobId": "job-inbox-poll",
            "slotKey": slot_1,
            "hostId": "vm-seoul-1",
            "hostEpoch": vm_epoch
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(vm_dup_slot["error"]["code"], "duplicate_scheduled_read");

    let (st, vm_run) = send_json(
        &server,
        Method::POST,
        "/api/personal-connections/host/schedules/run",
        Some(json!({
            "jobId": "job-inbox-poll",
            "slotKey": slot_3,
            "hostId": "vm-seoul-1",
            "hostEpoch": vm_epoch
        })),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(vm_run["error"]["code"], "scheduled_read_reader_unavailable");

    server.shutdown().await;

    let (restarted, _v2, _d2) = spawn_test_server(&root, Arc::new(InMemoryKeyStore::new())).await;
    let (st, status_after_restart) = send_json(
        &restarted,
        Method::GET,
        "/api/personal-connections/host/status",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(status_after_restart["lease"]["activeHostId"], "vm-seoul-1");
    assert_eq!(status_after_restart["lease"]["hostEpoch"], 2);

    restarted.shutdown().await;
    let _ = fs::remove_dir_all(&root);
}

#[tokio::test]
async fn backup_restore_pauses_automation_and_blocks_revoked_reuse() {
    let root = temp_root("pa19-restore");
    let ks = Arc::new(InMemoryKeyStore::new());
    let (server, _vault, data_dir) = spawn_test_server(&root, ks).await;
    let (owner, binding) =
        seed_personal_connection_and_permission(&data_dir, "conn-keep", "bot-r1", "wf-keep");
    seed_personal_connection_and_permission(&data_dir, "conn-revoked", "bot-r1", "wf-revoked");

    let (st, _) = send_json(
        &server,
        Method::POST,
        "/api/personal-connections/host/claim",
        Some(json!({ "hostId": "mac-orig", "hostKind": "mac" })),
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    for (job_id, wf_id, conn_id) in [
        ("job-keep", "wf-keep", "conn-keep"),
        ("job-unselected", "wf-keep", "conn-keep"),
        ("job-revoked", "wf-revoked", "conn-revoked"),
    ] {
        let (st, _) = send_json(
            &server,
            Method::POST,
            "/api/personal-connections/host/schedules",
            Some(json!({
                "jobId": job_id,
                "botId": "bot-r1",
                "workflowId": wf_id,
                "connectionId": conn_id,
                "operation": "mail.list",
                "intervalSecs": 300
            })),
        )
        .await;
        assert_eq!(st, StatusCode::OK);
    }

    let db = DeskDb::open(
        &data_dir.join("agentflow.db"),
        Some(&af_desk_db::test_support::migrations_dir()),
    )
    .expect("open db");
    db.create_personal_web_session(&NewPersonalWebSession {
        session_id: "ws-before-backup".to_string(),
        owner: owner.clone(),
        bot_id: "bot-r1".to_string(),
        site_id: "site-1".to_string(),
        origin: "https://example.org".to_string(),
        account_id: "acct-web-1".to_string(),
        persistence_mode: "retain".to_string(),
        bot_policy_epoch: 1,
        bot_binding_generation: 1,
        estop_epoch: 0,
        server_boot_id: "boot-1".to_string(),
        expires_at_ms: Some(9_999_999_999_999),
    })
    .expect("create web session");
    drop(db);

    seed_personal_action_approval(
        &data_dir,
        &owner,
        &binding,
        "conn-keep",
        "act-unused",
        "pending_approval",
        'b',
    );
    seed_personal_action_approval(
        &data_dir,
        &owner,
        &binding,
        "conn-keep",
        "act-inflight",
        "claimed",
        'c',
    );

    let web_blob_dir = data_dir.join("personal-web-sessions");
    fs::create_dir_all(&web_blob_dir).expect("mkdir web blob dir");
    fs::write(web_blob_dir.join("ws-before-backup.blob"), b"prior-session").expect("write blob");

    let backup_path = root.join("pre-revoke-backup.sqlite");
    {
        let conn = Connection::open(data_dir.join("agentflow.db")).expect("open sqlite for backup");
        conn.execute("VACUUM INTO ?1", [backup_path.to_str().expect("utf8 path")])
            .expect("vacuum into backup");
    }

    let (st, _) = send_json(
        &server,
        Method::DELETE,
        "/api/personal-connections/revoke/conn-revoked",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);

    server.shutdown().await;

    let mut restore_opts = OfflineBackupRestoreOptions::new(data_dir.clone(), backup_path);
    restore_opts.lock_home = Some(root.join("home"));
    restore_opts.migrations_dir = Some(af_desk_db::test_support::migrations_dir());
    let restored = restore_backup_offline(restore_opts).expect("offline backup restore");
    assert!(restored.ok);
    assert!(restored.sqlite_sanitization.personal_restore_paused);
    assert!(restored.sqlite_sanitization.revoked_personal_web_sessions >= 1);
    assert!(
        restored
            .sqlite_sanitization
            .voided_personal_action_approvals
            >= 1
    );
    assert!(restored.sqlite_sanitization.uncertain_personal_actions >= 1);
    assert!(restored.sqlite_sanitization.revoked_personal_connections >= 1);
    assert!(!data_dir.join("personal-web-sessions").exists());

    let (server2, _v2, data_dir2) =
        spawn_test_server(&root, Arc::new(InMemoryKeyStore::new())).await;

    let (st, status_json) = send_json(
        &server2,
        Method::GET,
        "/api/personal-connections/host/status",
        None,
    )
    .await;
    assert_eq!(st, StatusCode::OK);
    assert_eq!(status_json["lease"]["restorePaused"], true);
    assert!(status_json["lease"]["activeHostId"].is_null());
    assert_eq!(status_json["reconcile"]["uncertainEffects"], 1);

    let post_restore_slot = utc_slot(-15);
    let (st, err) = send_json(
        &server2,
        Method::POST,
        "/api/personal-connections/host/schedules/run",
        Some(json!({
            "jobId": "job-keep",
            "slotKey": post_restore_slot,
            "hostId": "mac-orig",
            "hostEpoch": 1
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(err["error"]["code"], "restore_paused");

    {
        let conn = Connection::open(data_dir2.join("agentflow.db")).expect("inspect restored db");
        let ws_status: String = conn
            .query_row(
                "SELECT status FROM personal_web_sessions WHERE session_id = 'ws-before-backup'",
                [],
                |r| r.get(0),
            )
            .expect("query web session");
        assert_eq!(ws_status, "revoked");

        let revoked_conn_status: String = conn
            .query_row(
                "SELECT status FROM personal_connections WHERE id = 'conn-revoked'",
                [],
                |r| r.get(0),
            )
            .expect("query revoked conn");
        assert_eq!(revoked_conn_status, "removed");

        let (unused_state, unused_code, unused_payload): (String, Option<String>, Option<String>) =
            conn.query_row(
                "SELECT state, outcome_code, payload_json FROM personal_action_approvals WHERE action_id = 'act-unused'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .expect("query unused approval");
        assert_eq!(unused_state, "revoked");
        assert_eq!(unused_code.as_deref(), Some("restore_voided"));
        assert!(unused_payload.is_none());

        let (inflight_state, inflight_code): (String, Option<String>) = conn
            .query_row(
                "SELECT state, outcome_code FROM personal_action_approvals WHERE action_id = 'act-inflight'",
                [],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .expect("query inflight approval");
        assert_eq!(inflight_state, "outcome_uncertain");
        assert_eq!(inflight_code.as_deref(), Some("restore_uncertain"));
    }

    let (st, blocked_resume) = send_json(
        &server2,
        Method::POST,
        "/api/personal-connections/host/resume-after-restore",
        Some(json!({
            "hostId": "vm-seoul-restored",
            "hostKind": "dedicated_vm",
            "confirmOwner": true,
            "resumeJobIds": ["job-keep"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(blocked_resume["error"]["code"], "reconcile_required");

    {
        let conn = Connection::open(data_dir2.join("agentflow.db")).expect("reconcile uncertain");
        conn.execute(
            "UPDATE personal_action_approvals SET state = 'failed_confirmed' WHERE action_id = 'act-inflight'",
            [],
        )
        .expect("mark reconciled");
    }

    let (st, no_confirm) = send_json(
        &server2,
        Method::POST,
        "/api/personal-connections/host/resume-after-restore",
        Some(json!({
            "hostId": "vm-seoul-restored",
            "hostKind": "dedicated_vm",
            "confirmOwner": false,
            "resumeJobIds": ["job-keep"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(no_confirm["error"]["code"], "owner_confirmation_required");

    let (st, revoked_resume) = send_json(
        &server2,
        Method::POST,
        "/api/personal-connections/host/resume-after-restore",
        Some(json!({
            "hostId": "vm-seoul-restored",
            "hostKind": "dedicated_vm",
            "confirmOwner": true,
            "resumeJobIds": ["job-revoked"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(revoked_resume["error"]["code"], "connection_revoked");

    let (st, resumed) = send_json(
        &server2,
        Method::POST,
        "/api/personal-connections/host/resume-after-restore",
        Some(json!({
            "hostId": "vm-seoul-restored",
            "hostKind": "dedicated_vm",
            "confirmOwner": true,
            "resumeJobIds": ["job-keep"]
        })),
    )
    .await;
    assert_eq!(st, StatusCode::OK, "resume failed: {resumed}");
    let new_epoch = resumed["resume"]["lease"]["hostEpoch"]
        .as_i64()
        .expect("new epoch");
    assert_eq!(resumed["resume"]["resumedJobIds"], json!(["job-keep"]));

    let (st, run_ok) = send_json(
        &server2,
        Method::POST,
        "/api/personal-connections/host/schedules/run",
        Some(json!({
            "jobId": "job-keep",
            "slotKey": post_restore_slot,
            "hostId": "vm-seoul-restored",
            "hostEpoch": new_epoch
        })),
    )
    .await;
    assert_eq!(st, StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(run_ok["error"]["code"], "scheduled_read_reader_unavailable");

    let (st, unselected_paused) = send_json(
        &server2,
        Method::POST,
        "/api/personal-connections/host/schedules/run",
        Some(json!({
            "jobId": "job-unselected",
            "slotKey": post_restore_slot,
            "hostId": "vm-seoul-restored",
            "hostEpoch": new_epoch
        })),
    )
    .await;
    assert_eq!(st, StatusCode::CONFLICT);
    assert_eq!(unselected_paused["error"]["code"], "job_restore_paused");

    server2.shutdown().await;

    let adopt_web_dir = data_dir2.join("personal-web-sessions");
    fs::create_dir_all(&adopt_web_dir).expect("mkdir adopt web dir");
    fs::write(adopt_web_dir.join("stale.vault"), b"stale").expect("write stale blob");
    let mut adopt_opts = AdoptRestoredHostOptions::new(
        data_dir2.clone(),
        Some(AdoptGlobalHold {
            mode: Some("pause".to_string()),
            drained: Some(true),
        }),
    );
    adopt_opts.lock_home = Some(root.join("home"));
    adopt_opts.migrations_dir = Some(af_desk_db::test_support::migrations_dir());
    let adopt_res = adopt_restored_host(adopt_opts).expect("adopt restored host");
    assert!(adopt_res.ok);
    assert!(
        adopt_res
            .sqlite_sanitization
            .as_ref()
            .is_some_and(|s| s.personal_restore_paused)
    );
    assert!(!adopt_web_dir.exists());

    let _ = fs::remove_dir_all(&root);
}

async fn start_server_binary(root: &Path, migrations: &Path) -> (Option<i32>, String, bool) {
    use std::process::Stdio;
    use tokio::io::{AsyncBufReadExt, AsyncReadExt, BufReader};

    let token_path = root.join("token.txt");
    fs::write(&token_path, format!("{TOKEN}\n")).expect("write token");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&token_path, fs::Permissions::from_mode(0o600)).expect("chmod token");
    }
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_af-desk-server"))
        .env("AFDESK_DISABLE_LIVE_MODEL_DISCOVERY", "1")
        .args(["--host", "127.0.0.1", "--port", "0", "--token-file"])
        .arg(&token_path)
        .arg("--lock-home")
        .arg(root.join("lock"))
        .arg("--data-dir")
        .arg(root.join("data"))
        .arg("--migrations-dir")
        .arg(migrations)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .expect("spawn af-desk-server");
    let mut ready = String::new();
    BufReader::new(child.stdout.take().expect("stdout"))
        .read_line(&mut ready)
        .await
        .expect("read ready line");
    if !ready.is_empty() {
        child.kill().await.expect("stop server");
        return (None, String::new(), true);
    }
    let mut stderr = String::new();
    child
        .stderr
        .take()
        .expect("stderr")
        .read_to_string(&mut stderr)
        .await
        .expect("read stderr");
    let status = child.wait().await.expect("wait for server");
    (status.code(), stderr, false)
}

#[tokio::test]
async fn unknown_migration_stops_the_server_binary_before_any_database_write() {
    use af_desk_db::test_support::{
        FUTURE_MIGRATION, db_file_bytes, future_rows, migrations_dir, seed_crashed_newer_db,
    };

    let root = temp_root("unknown-migration-boot");
    fs::create_dir_all(root.join("lock")).expect("lock dir");
    fs::create_dir_all(root.join("data")).expect("data dir");
    let db_path = root.join("data").join("agentflow.db");
    let newer = seed_crashed_newer_db(&root, &db_path);
    let before = db_file_bytes(&db_path);
    assert!(before.1.as_ref().is_some_and(|wal| !wal.is_empty()));

    for _ in 0..2 {
        let (code, stderr, ready) = start_server_binary(&root, &migrations_dir()).await;
        assert!(!ready, "older server must not become ready");
        assert_eq!(
            code,
            Some(i32::from(af_protocol::host_mode::EXIT_UNKNOWN_MIGRATIONS)),
            "{stderr}"
        );
        assert!(stderr.contains(FUTURE_MIGRATION), "{stderr}");
        assert!(
            before == db_file_bytes(&db_path),
            "refused database changed"
        );
    }

    let (_, _, ready) = start_server_binary(&root, &newer).await;
    assert!(
        ready,
        "the server version that made the database must start"
    );
    assert_eq!(future_rows(&db_path, &newer), 3);

    fs::write(&db_path, b"not a sqlite database").expect("corrupt database");
    for suffix in ["-wal", "-shm"] {
        let _ = fs::remove_file(format!("{}{suffix}", db_path.display()));
    }
    let (code, stderr, _) = start_server_binary(&root, &newer).await;
    assert_eq!(code, Some(1), "other failures stay retryable: {stderr}");
    let _ = fs::remove_dir_all(&root);
}

#[test]
fn unknown_migration_backup_is_refused_and_a_matching_backup_recovers_the_host() {
    use af_desk_db::storage_maintenance::vacuum_into_verified_from_path;
    use af_desk_db::test_support::{
        FUTURE_MIGRATION, db_file_bytes, future_rows, migrations_dir, seed_crashed_newer_db,
    };

    let root = temp_root("unknown-migration-restore");
    let home = root.join("home");
    fs::create_dir_all(&home).expect("home");
    let live = home.join("agentflow.db");
    let newer = seed_crashed_newer_db(&root, &live);
    let newer_backup = root.join("newer-backup.db");
    vacuum_into_verified_from_path(&root.join("newer-live.sqlite"), &newer_backup)
        .expect("newer backup");
    let own = root.join("own.db");
    drop(DeskDb::open(&own, Some(&migrations_dir())).expect("own database"));
    let own_backup = root.join("own-backup.db");
    vacuum_into_verified_from_path(&own, &own_backup).expect("own backup");

    let live_before = db_file_bytes(&live);
    let mut adopt = AdoptRestoredHostOptions::new(
        home.clone(),
        Some(AdoptGlobalHold {
            mode: Some("pause".to_string()),
            drained: Some(true),
        }),
    );
    adopt.lock_home = Some(root.join("lock"));
    adopt.migrations_dir = Some(migrations_dir());
    let err = adopt_restored_host(adopt).expect_err("adopt must refuse a newer database");
    assert!(err.message.contains(FUTURE_MIGRATION), "{}", err.message);
    assert!(
        live_before == db_file_bytes(&live),
        "adopt changed the database"
    );

    let restore = |backup: &Path| {
        let mut opts = OfflineBackupRestoreOptions::new(home.clone(), backup.to_path_buf());
        opts.lock_home = Some(root.join("lock"));
        opts.migrations_dir = Some(migrations_dir());
        restore_backup_offline(opts)
    };
    let backup_before = db_file_bytes(&newer_backup);
    let err = restore(&newer_backup).expect_err("a newer backup must be refused");
    assert!(err.message.contains(FUTURE_MIGRATION), "{}", err.message);
    assert!(
        backup_before == db_file_bytes(&newer_backup),
        "refused backup changed"
    );
    assert_eq!(future_rows(&live, &newer), 3);

    restore(&own_backup).expect("a matching backup replaces the newer database");
    DeskDb::open(&live, Some(&migrations_dir())).expect("older server opens the restored database");
    let _ = fs::remove_dir_all(&root);
}
