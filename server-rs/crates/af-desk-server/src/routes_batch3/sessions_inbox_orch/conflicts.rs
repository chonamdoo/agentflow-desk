use crate::features::read_api::registry::Registry;
use af_desk_db::{DbError, DeskDb, write_sessions::conflicts::Force};
use serde::Deserialize;
use serde_json::{Value, json};

fn deserialize_non_null_start<'de, D>(deserializer: D) -> Result<Option<Value>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    let value = Value::deserialize(deserializer)?;
    if value.is_null() {
        return Err(serde::de::Error::custom("start must not be null"));
    }
    Ok(Some(value))
}

#[derive(Deserialize)]
#[serde(tag = "resolution", rename_all = "lowercase", deny_unknown_fields)]
enum ResolveConflictBody {
    Skip {},
    Force {
        #[serde(default)]
        reason: Option<String>,
        #[serde(default, deserialize_with = "deserialize_non_null_start")]
        start: Option<Value>,
    },
    Wait {
        #[serde(rename = "behindId", default)]
        _behind_id: Option<String>,
        #[serde(rename = "start", default)]
        _start: Option<Value>,
    },
    Join {
        #[serde(rename = "sessionId", default)]
        _session_id: Option<String>,
        #[serde(rename = "start", default)]
        _start: Option<Value>,
    },
}

pub(super) fn owner(actor: &str) -> Result<(), DbError> {
    if crate::http_primitives::is_owner_approval_actor(actor) {
        Ok(())
    } else {
        Err(DbError::Forbidden {
            code: "owner_required",
            message: "Only an owner can review work conflicts.".into(),
        })
    }
}

pub(super) fn public_record(registry: &Registry, record: &mut Value) {
    if let Some(Value::String(project)) = record.get_mut("projectId") {
        registry.public_id(project);
    }
    if let Some(Value::String(project)) = record.pointer_mut("/start/projectId") {
        registry.public_id(project);
    }
    if let Some(existing) = record.get_mut("existing").and_then(Value::as_array_mut) {
        registry.public_rows(existing);
        for work in existing {
            if let Some(Value::String(project)) = work.pointer_mut("/scope/projectId") {
                registry.public_id(project);
            }
        }
    }
}

pub(super) fn reply(db: &DeskDb, mut record: Value) -> Result<Value, DbError> {
    public_record(&Registry::aliases(db)?, &mut record);
    Ok(json!({"result":record["outcome"], "conflict":record}))
}

pub(super) enum Decision {
    Respond(Value),
    Retry(Value, Force),
}

fn execution_options(start: &Value) -> Value {
    let mut options = start.clone();
    if let Some(fields) = options.as_object_mut() {
        for field in [
            "input",
            "text",
            "content",
            "attachments",
            "quoteRefs",
            "excludeMemoryIds",
            "replacesConflict",
        ] {
            fields.remove(field);
        }
    }
    options
}

pub(super) fn decide(db: &DeskDb, id: &str, actor: &str, body: Value) -> Result<Decision, DbError> {
    owner(actor)?;
    let record = db.session_conflict(id, actor)?;
    let parsed: ResolveConflictBody =
        serde_json::from_value(body).map_err(|_| DbError::InvalidInput {
            code: "invalid_conflict_resolution",
            message: "Skip or supply a reason to start anyway.".into(),
        })?;
    let (reason, start_override) = match parsed {
        ResolveConflictBody::Skip {} => {
            return reply(db, db.skip_session_conflict(id, actor)?).map(Decision::Respond);
        }
        ResolveConflictBody::Wait { .. } | ResolveConflictBody::Join { .. } => {
            return Err(DbError::Conflict {
                code: "unsupported_conflict_resolution",
                message: "Waiting and joining are not supported.".into(),
            });
        }
        ResolveConflictBody::Force { reason, start } => {
            if record["supportedResolutions"]
                .as_array()
                .is_some_and(|allowed| !allowed.iter().any(|entry| entry == "force"))
            {
                return Err(DbError::Conflict {
                    code: "unsupported_conflict_resolution",
                    message: "Only skipping is supported for this historical conflict.".into(),
                });
            }
            let reason = reason
                .as_deref()
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .ok_or_else(|| DbError::InvalidInput {
                    code: "invalid_conflict_resolution",
                    message: "Skip or supply a reason to start anyway.".into(),
                })?
                .to_owned();
            (reason, start)
        }
    };
    let mut start = start_override.as_ref().unwrap_or(&record["start"]).clone();
    let changed = || DbError::Conflict {
        code: "work_key_changed",
        message: "Start again to check the current project and work key.".into(),
    };
    let project = start
        .get_mut("projectId")
        .and_then(|v| {
            if let Value::String(s) = v {
                Some(s)
            } else {
                None
            }
        })
        .ok_or_else(changed)?;
    Registry::aliases(db)?.storage_id(project);
    if record["projectId"].as_str() != Some(project.as_str())
        || start
            .get("workKey")
            .is_some_and(|key| key != &record["request"]["workKey"])
    {
        return Err(changed());
    }
    start["workKey"] = record["request"]["workKey"].clone();
    if execution_options(&start) != execution_options(&record["start"])
        || (super::extract_prompt_text(&record["start"]).is_some()
            && super::extract_prompt_text(&start).is_none())
    {
        return Err(DbError::Conflict {
            code: "conflict_start_changed",
            message: "Send the draft again to check changed execution options.".into(),
        });
    }
    if record["status"] != "open" {
        if record["resolution"]["resolution"] == "force"
            && record["resolution"]["reason"] == reason
            && record["start"] == start
        {
            return reply(db, record).map(Decision::Respond);
        }
        return Err(DbError::Conflict {
            code: "conflict_already_resolved",
            message: "This conflict has already been resolved.".into(),
        });
    }
    Ok(Decision::Retry(
        start.clone(),
        Force {
            start,
            id: id.to_owned(),
            actor: actor.to_owned(),
            reason: reason.to_owned(),
        },
    ))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::net::{IpAddr, Ipv4Addr};
    use std::path::{Path, PathBuf};
    use std::sync::Arc;
    use std::time::Duration;

    use af_desk_db::rusqlite::params;
    use af_desk_db::{DeskDb, UsageInitiatorKind};
    use http::{Method, Request, StatusCode, header};
    use http_body_util::BodyExt;
    use serde_json::{Value, json};

    use crate::auth::{
        AuthConfig, AuthDecision, AuthVerifiers, IngressMode,
        authorize_request_with_verifiers_and_mode,
    };
    use crate::batch2_state::Batch2State;
    use crate::config::HostMode;
    use crate::event_hub::Batch4State;
    use crate::model_discovery::ModelDiscoveryCache;
    use crate::routes_batch3::{Batch3Context, Batch3State};
    use crate::routes_wave0::HostRuntimeState;
    use crate::ssh_attach::{DeviceExchangeInput, SshAttachManager};

    struct TempDirGuard(PathBuf);

    impl Drop for TempDirGuard {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    struct TestHarness {
        _dir_guard: TempDirGuard,
        data_dir: PathBuf,
        db: Arc<DeskDb>,
        model_discovery: ModelDiscoveryCache,
        b2: Arc<Batch2State>,
        b3: Arc<Batch3State>,
        b4: Arc<Batch4State>,
        host_state: HostRuntimeState,
        ingress: IngressMode,
    }

    impl TestHarness {
        pub fn new(label: &str) -> Self {
            let data_dir = std::env::temp_dir().join(format!(
                "af-2222-{label}-{}-{}",
                std::process::id(),
                uuid::Uuid::new_v4()
            ));
            fs::create_dir_all(&data_dir).expect("create temp dir");
            let db = Arc::new(
                DeskDb::open_in_memory(Some(&af_desk_db::test_support::migrations_dir()))
                    .expect("open in-memory db"),
            );
            Self {
                _dir_guard: TempDirGuard(data_dir.clone()),
                data_dir,
                db,
                model_discovery: ModelDiscoveryCache::new(None),
                b2: Arc::new(Batch2State::default()),
                b3: Arc::new(Batch3State::default()),
                b4: Arc::new(Batch4State::default()),
                host_state: HostRuntimeState::new(HostMode::Normal),
                ingress: IngressMode::Local,
            }
        }

        fn data_dir(&self) -> &Path {
            &self.data_dir
        }

        async fn call(
            &self,
            method: Method,
            path: &str,
            raw_query: Option<&str>,
            actor: &str,
            body: &[u8],
        ) -> (StatusCode, Value) {
            let ctx = Batch3Context {
                model_discovery: &self.model_discovery,
                db: &self.db,
                b2: &self.b2,
                state: &self.b3,
                realtime: &self.b4,
                data_dir: &self.data_dir,
                host_state: &self.host_state,
                ingress_mode: &self.ingress,
                actor,
                install_token: "tok",
                version: "0.1.0",
                port: 0,
                csp_host: None,
                skip_csp: true,
                bearer_token: None,
                raw_query,
                body,
            };
            let resp = super::super::handle(&method, path, &ctx)
                .await
                .expect("route matched");
            let status = resp.status();
            let bytes = resp.into_body().collect().await.expect("body").to_bytes();
            let parsed: Value = serde_json::from_slice(&bytes).expect("json response");
            (status, parsed)
        }
    }

    fn issue_and_authorize_ssh_attach(
        manager: &SshAttachManager,
        attach_port: u16,
        device_label: &str,
    ) -> String {
        let origin = format!("http://127.0.0.1:{attach_port}");
        let host = format!("127.0.0.1:{attach_port}");
        let issued = manager
            .issue_code(HostMode::Normal, Some(device_label.to_owned()), None)
            .expect("issue attach code");
        let exchanged = manager
            .exchange_code(DeviceExchangeInput {
                code: &issued.code,
                device_label: Some(device_label),
                instance_id: Some("inst-2222"),
                origin: Some(&origin),
                peer_key: Some("127.0.0.1"),
            })
            .expect("exchange attach code");
        let cookie_pair = exchanged
            .set_cookie
            .split(';')
            .next()
            .expect("cookie pair")
            .to_owned();
        let req = Request::builder()
            .method(Method::GET)
            .uri("/api/conflicts")
            .header(header::HOST, &host)
            .header(header::ORIGIN, &origin)
            .header(header::COOKIE, &cookie_pair)
            .body(())
            .expect("request");
        let (parts, ()) = req.into_parts();
        let auth_config = AuthConfig::new("install-tok".to_owned(), 4327, &[]);
        let verifier = |token: &str| manager.verify_cookie_token(token);
        let decision = authorize_request_with_verifiers_and_mode(
            &parts,
            Some(IpAddr::V4(Ipv4Addr::LOCALHOST)),
            &auth_config,
            false,
            AuthVerifiers {
                ws_ticket: None,
                live_surface_ticket: None,
                cds_bearer: None,
                attach_cookie: Some(&verifier),
                mobile_account_management: None,
                encrypted_remote_check: None,
            },
            &IngressMode::SshAttach { attach_port },
        );
        match decision {
            AuthDecision::Allow {
                actor,
                attach_session,
                ..
            } => {
                let verified = attach_session.expect("verified attach session");
                assert_eq!(verified.label, device_label);
                assert_eq!(actor, format!("ssh_attach:{}", verified.session_id));
                actor
            }
            _ => panic!("expected ssh attach authorization to allow"),
        }
    }

    #[test]
    fn work_key_conflicts_are_for_owner_connections_only() {
        for actor in ["desktop_owner:local-human", "ssh_attach:session"] {
            assert!(super::owner(actor).is_ok());
        }
        for actor in ["mobile_device:device", "mobile:owner", "session:worker", ""] {
            assert!(super::owner(actor).is_err());
        }
    }

    #[tokio::test]
    async fn ssh_attach_same_label_is_isolated_and_resubmit_lists_own_conflict() {
        let harness = TestHarness::new("ssh-isolation");
        let (project, _) = harness
            .db
            .create_project(&json!({
                "name": "ssh-iso",
                "path": harness.data_dir().to_string_lossy()
            }))
            .expect("project");
        let _ = harness
            .db
            .create_session(
                &json!({
                    "projectId": project.id,
                    "role": "agent",
                    "provider": "claude",
                    "cwd": harness.data_dir().to_string_lossy(),
                    "purpose": "Existing active session",
                    "workKey": "issue:2222",
                    "status": "running"
                }),
                UsageInitiatorKind::Unknown,
            )
            .expect("active session");

        let manager = SshAttachManager::new(true, "inst-2222".to_owned(), "0.1.0".to_owned());
        let (stop_tx, mut stop_rx) = tokio::sync::watch::channel(false);
        let task = tokio::spawn(async move {
            let _ = stop_rx.wait_for(|stopped| *stopped).await;
        });
        manager.set_listener_handle(54327, stop_tx, task);

        let actor_a = issue_and_authorize_ssh_attach(&manager, 54327, "MacBook Pro");
        let actor_b = issue_and_authorize_ssh_attach(&manager, 54327, "MacBook Pro");
        assert_ne!(actor_a, actor_b);
        let local_owner = "desktop_owner:local-human";

        let submit_body = serde_json::to_vec(&json!({
            "projectId": project.id,
            "role": "agent",
            "provider": "claude",
            "cwd": harness.data_dir().to_string_lossy(),
            "purpose": "Submit work key 2222",
            "workKey": "issue:2222"
        }))
        .expect("submit body");

        let (status_a, conflict_a) = harness
            .call(Method::POST, "/sessions", None, &actor_a, &submit_body)
            .await;
        assert_eq!(status_a, StatusCode::CONFLICT);
        let conflict_a_id = conflict_a["conflictId"]
            .as_str()
            .expect("conflict_a id")
            .to_owned();

        let (status_local, conflict_local) = harness
            .call(Method::POST, "/sessions", None, local_owner, &submit_body)
            .await;
        assert_eq!(status_local, StatusCode::CONFLICT);
        let conflict_local_id = conflict_local["conflictId"]
            .as_str()
            .expect("conflict_local id")
            .to_owned();
        assert_ne!(conflict_a_id, conflict_local_id);

        let (list_b_before_status, list_b_before) = harness
            .call(Method::GET, "/conflicts", None, &actor_b, b"")
            .await;
        assert_eq!(list_b_before_status, StatusCode::OK);
        assert_eq!(list_b_before["conflicts"], json!([]));

        let skip_body = br#"{"resolution":"skip"}"#;
        let force_body = br#"{"resolution":"force","reason":"takeover"}"#;
        for other_id in [&conflict_a_id, &conflict_local_id] {
            let (get_status, _) = harness
                .call(
                    Method::GET,
                    &format!("/conflicts/{other_id}"),
                    None,
                    &actor_b,
                    b"",
                )
                .await;
            assert_eq!(get_status, StatusCode::NOT_FOUND);
            let (skip_status, _) = harness
                .call(
                    Method::POST,
                    &format!("/conflicts/{other_id}/resolve"),
                    None,
                    &actor_b,
                    skip_body,
                )
                .await;
            assert_eq!(skip_status, StatusCode::NOT_FOUND);
            let (force_status, _) = harness
                .call(
                    Method::POST,
                    &format!("/conflicts/{other_id}/resolve"),
                    None,
                    &actor_b,
                    force_body,
                )
                .await;
            assert_eq!(force_status, StatusCode::NOT_FOUND);
        }

        let (status_b, conflict_b) = harness
            .call(Method::POST, "/sessions", None, &actor_b, &submit_body)
            .await;
        assert_eq!(status_b, StatusCode::CONFLICT);
        let conflict_b_id = conflict_b["conflictId"]
            .as_str()
            .expect("conflict_b id")
            .to_owned();
        assert_ne!(conflict_b_id, conflict_a_id);
        assert_ne!(conflict_b_id, conflict_local_id);

        let (list_b_status, list_b) = harness
            .call(Method::GET, "/conflicts", None, &actor_b, b"")
            .await;
        assert_eq!(list_b_status, StatusCode::OK);
        let list_b_items = list_b["conflicts"].as_array().expect("conflicts array");
        assert_eq!(list_b_items.len(), 1);
        assert_eq!(list_b_items[0]["id"], conflict_b_id);

        let (list_a_status, list_a) = harness
            .call(Method::GET, "/conflicts", None, &actor_a, b"")
            .await;
        assert_eq!(list_a_status, StatusCode::OK);
        let list_a_items = list_a["conflicts"].as_array().expect("conflicts array");
        assert_eq!(list_a_items.len(), 1);
        assert_eq!(list_a_items[0]["id"], conflict_a_id);

        let (list_local_status, list_local) = harness
            .call(Method::GET, "/conflicts", None, local_owner, b"")
            .await;
        assert_eq!(list_local_status, StatusCode::OK);
        let list_local_items = list_local["conflicts"].as_array().expect("conflicts array");
        assert_eq!(list_local_items.len(), 1);
        assert_eq!(list_local_items[0]["id"], conflict_local_id);

        tokio::time::timeout(Duration::from_secs(5), manager.shutdown())
            .await
            .expect("ssh attach manager shutdown");
        assert!(!manager.is_enabled());
    }

    #[tokio::test]
    async fn legacy_conflict_allows_local_owner_skip_without_raw_body_or_force() {
        let harness = TestHarness::new("legacy-http");
        let (project, _) = harness
            .db
            .create_project(&json!({
                "name": "legacy-http-proj",
                "path": harness.data_dir().to_string_lossy()
            }))
            .expect("project");
        let (active_session, _) = harness
            .db
            .create_session(
                &json!({
                    "projectId": project.id,
                    "role": "agent",
                    "provider": "claude",
                    "cwd": harness.data_dir().to_string_lossy(),
                    "purpose": "Active legacy work",
                    "workKey": "issue:2222",
                    "status": "running"
                }),
                UsageInitiatorKind::Unknown,
            )
            .expect("active session");

        let legacy_id = "legacy-http-conflict-1";
        let raw_legacy = json!({
            "id": legacy_id,
            "projectId": project.id,
            "status": "open",
            "createdAt": "2026-11-07T10:25:00.000Z",
            "resolvedAt": null,
            "request": {
                "purpose": "Legacy request summary",
                "workKey": "issue:2222",
                "startedBy": { "kind": "user", "id": "SECRET_HTTP_USER" },
                "rawRequestNote": "SECRET_HTTP_REQ_NOTE"
            },
            "existing": [{
                "kind": "session",
                "id": active_session.id,
                "sessionId": active_session.id,
                "projectId": project.id,
                "startedBy": { "kind": "user" },
                "purpose": "Active legacy work",
                "workKey": "issue:2222",
                "scope": { "projectId": project.id },
                "progress": null,
                "status": "running",
                "startedAt": "2026-11-07T10:24:00.000Z"
            }],
            "start": {
                "projectId": project.id,
                "workKey": "issue:2222",
                "provider": "claude",
                "input": { "text": "SECRET_HTTP_START_BODY" }
            },
            "legacyBody": "SECRET_HTTP_LEGACY_BODY",
            "resolution": null,
            "outcome": null
        });
        harness
            .db
            .with_conn(|conn| {
                conn.execute(
                    "INSERT INTO conflicts (id, project_id, record, created_at) VALUES (?1, ?2, ?3, ?4)",
                    params![
                        legacy_id,
                        project.id,
                        serde_json::to_string(&raw_legacy)?,
                        "2026-11-07T10:25:00.000Z",
                    ],
                )?;
                conn.execute(
                    "INSERT INTO inbox_items (id, kind, status, priority, notify, title, project_id, attempts, created_at, updated_at)
                     VALUES (?1, 'conflict', 'open', 'normal', 'needs_you', 'Already running', ?2, 1, ?3, ?3)",
                    params![legacy_id, project.id, "2026-11-07T10:25:00.000Z"],
                )?;
                Ok(())
            })
            .expect("seed legacy conflict");

        let skip_body = br#"{"resolution":"skip"}"#;
        for other_actor in ["ssh_attach:session-1", "desktop_owner:other-human"] {
            let (list_status, list_json) = harness
                .call(Method::GET, "/conflicts", None, other_actor, b"")
                .await;
            assert_eq!(list_status, StatusCode::OK);
            assert_eq!(list_json["conflicts"], json!([]));

            let (get_status, _) = harness
                .call(
                    Method::GET,
                    &format!("/conflicts/{legacy_id}"),
                    None,
                    other_actor,
                    b"",
                )
                .await;
            assert_eq!(get_status, StatusCode::NOT_FOUND);

            let (skip_status, _) = harness
                .call(
                    Method::POST,
                    &format!("/conflicts/{legacy_id}/resolve"),
                    None,
                    other_actor,
                    skip_body,
                )
                .await;
            assert_eq!(skip_status, StatusCode::NOT_FOUND);
        }

        let local_owner = "desktop_owner:local-human";
        let (list_status, list_json) = harness
            .call(Method::GET, "/conflicts", None, local_owner, b"")
            .await;
        assert_eq!(list_status, StatusCode::OK);
        let items = list_json["conflicts"].as_array().expect("conflicts array");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["id"], legacy_id);
        assert_eq!(items[0]["supportedResolutions"], json!(["skip"]));
        assert!(items[0]["start"].is_null());

        let (get_status, get_json) = harness
            .call(
                Method::GET,
                &format!("/conflicts/{legacy_id}"),
                None,
                local_owner,
                b"",
            )
            .await;
        assert_eq!(get_status, StatusCode::OK);
        assert_eq!(get_json, items[0]);
        let serialized = serde_json::to_string(&get_json).expect("serialize");
        for secret in [
            "SECRET_HTTP_START_BODY",
            "SECRET_HTTP_LEGACY_BODY",
            "SECRET_HTTP_REQ_NOTE",
            "SECRET_HTTP_USER",
            "legacyBody",
        ] {
            assert!(!serialized.contains(secret), "leaked {secret}");
        }

        let force_body = serde_json::to_vec(&json!({
            "resolution": "force",
            "reason": "must reject legacy force",
            "start": {
                "projectId": project.id,
                "role": "agent",
                "provider": "claude",
                "cwd": harness.data_dir().to_string_lossy(),
                "workKey": "issue:2222"
            }
        }))
        .expect("force body");
        let (force_status, force_json) = harness
            .call(
                Method::POST,
                &format!("/conflicts/{legacy_id}/resolve"),
                None,
                local_owner,
                &force_body,
            )
            .await;
        assert_eq!(force_status, StatusCode::CONFLICT);
        assert_eq!(
            force_json["error"]["code"],
            "unsupported_conflict_resolution"
        );
        assert_eq!(
            harness
                .db
                .list_sessions(Some(&project.id), None, None, true)
                .expect("sessions")
                .len(),
            1
        );

        let (bad_field_status, bad_field_json) = harness
            .call(
                Method::POST,
                &format!("/conflicts/{legacy_id}/resolve"),
                None,
                local_owner,
                br#"{"resolution":"force","reason":"ok","strt":{}}"#,
            )
            .await;
        assert_eq!(bad_field_status, StatusCode::BAD_REQUEST);
        assert_eq!(
            bad_field_json["error"]["code"],
            "invalid_conflict_resolution"
        );

        let (null_start_status, null_start_json) = harness
            .call(
                Method::POST,
                &format!("/conflicts/{legacy_id}/resolve"),
                None,
                local_owner,
                br#"{"resolution":"force","reason":"ok","start":null}"#,
            )
            .await;
        assert_eq!(null_start_status, StatusCode::BAD_REQUEST);
        assert_eq!(
            null_start_json["error"]["code"],
            "invalid_conflict_resolution"
        );

        let (wait_start_status, wait_start_json) = harness
            .call(
                Method::POST,
                &format!("/conflicts/{legacy_id}/resolve"),
                None,
                local_owner,
                br#"{"resolution":"wait","start":{}}"#,
            )
            .await;
        assert_eq!(wait_start_status, StatusCode::CONFLICT);
        assert_eq!(
            wait_start_json["error"]["code"],
            "unsupported_conflict_resolution"
        );

        let (skip_status, skip_json) = harness
            .call(
                Method::POST,
                &format!("/conflicts/{legacy_id}/resolve"),
                None,
                local_owner,
                skip_body,
            )
            .await;
        assert_eq!(skip_status, StatusCode::OK);
        assert_eq!(skip_json["result"], json!({ "status": "skipped" }));
        assert_eq!(skip_json["conflict"]["id"], legacy_id);
        assert_eq!(skip_json["conflict"]["status"], "resolved");
        assert_eq!(
            skip_json["conflict"]["resolution"],
            json!({ "resolution": "skip" })
        );
        assert_eq!(
            skip_json["conflict"]["outcome"],
            json!({ "status": "skipped" })
        );
        assert_eq!(
            skip_json["conflict"]["supportedResolutions"],
            json!(["skip"])
        );
        assert!(skip_json["conflict"]["start"].is_null());

        let (inbox_status, inbox_updated_at, event_count): (String, String, i64) = harness
            .db
            .with_conn(|conn| {
                let (inbox_status, inbox_updated_at): (String, String) = conn.query_row(
                    "SELECT status, updated_at FROM inbox_items WHERE id = ?1",
                    [legacy_id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )?;
                let event_count: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM events WHERE type = 'conflict.resolved'",
                    [],
                    |r| r.get(0),
                )?;
                Ok((inbox_status, inbox_updated_at, event_count))
            })
            .expect("inspect db");
        assert_eq!(inbox_status, "resolved");
        assert_eq!(event_count, 1);

        let (skip_again_status, skip_again_json) = harness
            .call(
                Method::POST,
                &format!("/conflicts/{legacy_id}/resolve"),
                None,
                local_owner,
                skip_body,
            )
            .await;
        assert_eq!(skip_again_status, StatusCode::OK);
        assert_eq!(skip_again_json["conflict"], skip_json["conflict"]);

        let (inbox_updated_after, event_count_after): (String, i64) = harness
            .db
            .with_conn(|conn| {
                let inbox_updated_after: String = conn.query_row(
                    "SELECT updated_at FROM inbox_items WHERE id = ?1",
                    [legacy_id],
                    |r| r.get(0),
                )?;
                let event_count_after: i64 = conn.query_row(
                    "SELECT COUNT(*) FROM events WHERE type = 'conflict.resolved'",
                    [],
                    |r| r.get(0),
                )?;
                Ok((inbox_updated_after, event_count_after))
            })
            .expect("inspect after second skip");
        assert_eq!(inbox_updated_after, inbox_updated_at);
        assert_eq!(event_count_after, 1);
    }
}
