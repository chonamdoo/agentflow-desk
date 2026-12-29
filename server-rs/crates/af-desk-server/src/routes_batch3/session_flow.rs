use af_desk_db::DeskDb;
use af_desk_db::session_flow::validate_session_flow_steps;
use af_protocol::session_flow::{PatchSessionFlowRequest, SessionFlowStep};
use af_redact::{SecretVerdict, inspect_text_for_persistence};
use bytes::Bytes;
use http::{Method, StatusCode};
use http_body_util::Full;
use hyper::Response;

use crate::event_hub::sync_db_events_and_notify;
use crate::features::read_api::registry::Registry;
use crate::http_primitives::{
    SCOPE_MOBILE_READONLY, SCOPE_MOBILE_STANDARD, db_error_response_opts, is_owner_approval_actor,
    run_db,
};
use crate::mobile_project_scope::session_in_scope;
use crate::recall_scope::RecallProjectScope;
use crate::routes_batch3::{Batch3Context, recall_scope_for_request};
use crate::routes_wave0::{json_error_opts, json_response_opts};

fn is_mobile_readonly(actor: &str) -> bool {
    actor == SCOPE_MOBILE_READONLY || actor.starts_with("mobile:readonly:")
}

fn is_mobile_standard(actor: &str) -> bool {
    actor == SCOPE_MOBILE_STANDARD || actor.starts_with("mobile:standard:")
}

fn can_read_flow(actor: &str) -> bool {
    is_owner_approval_actor(actor) || is_mobile_standard(actor) || is_mobile_readonly(actor)
}

fn can_write_flow(actor: &str) -> bool {
    is_owner_approval_actor(actor) || is_mobile_standard(actor)
}

fn check_actor_and_scope(
    ctx: &Batch3Context<'_>,
    write: bool,
) -> Result<RecallProjectScope, Box<Response<Full<Bytes>>>> {
    if ctx.actor == "anonymous" || ctx.actor.trim().is_empty() {
        return Err(Box::new(json_error_opts(
            StatusCode::UNAUTHORIZED,
            "unauthorized",
            "Authentication required",
            ctx.csp_host,
            ctx.skip_csp,
        )));
    }
    if write {
        if is_mobile_readonly(ctx.actor) {
            return Err(Box::new(json_error_opts(
                StatusCode::FORBIDDEN,
                "readonly_forbidden",
                "Read-only sessions cannot modify session flow",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        }
        if !can_write_flow(ctx.actor) {
            return Err(Box::new(json_error_opts(
                StatusCode::FORBIDDEN,
                "forbidden",
                "This actor cannot modify session flow",
                ctx.csp_host,
                ctx.skip_csp,
            )));
        }
    } else if !can_read_flow(ctx.actor) {
        return Err(Box::new(json_error_opts(
            StatusCode::FORBIDDEN,
            "forbidden",
            "This actor cannot view session flow",
            ctx.csp_host,
            ctx.skip_csp,
        )));
    }
    recall_scope_for_request(ctx)
        .map_err(|err| Box::new(err.into_response(ctx.csp_host, ctx.skip_csp)))
}

fn ensure_session_visible(
    db: &DeskDb,
    scope: &RecallProjectScope,
    sid: &str,
) -> Result<(), af_desk_db::DbError> {
    if scope.is_restricted() {
        let aliases = Registry::aliases(db)?;
        if !session_in_scope(db, &aliases, scope, sid)? {
            return Err(af_desk_db::DbError::NotFound {
                code: "session_not_found",
                message: format!("No such session {sid}"),
            });
        }
    }
    Ok(())
}

fn contains_secret_text(steps: &[SessionFlowStep]) -> bool {
    for step in steps {
        if inspect_text_for_persistence(&step.id) != SecretVerdict::Clean
            || inspect_text_for_persistence(&step.label) != SecretVerdict::Clean
            || inspect_text_for_persistence(&step.owner_name) != SecretVerdict::Clean
        {
            return true;
        }
        if let Some(provider_id) = step.provider_id.as_deref()
            && inspect_text_for_persistence(provider_id) != SecretVerdict::Clean
        {
            return true;
        }
    }
    false
}

pub async fn handle_session_flow_route(
    method: &Method,
    sid: String,
    action: &str,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    if action != "flow" {
        return None;
    }
    match *method {
        Method::GET => Some(handle_get_session_flow(ctx, sid).await),
        Method::PATCH => Some(handle_patch_session_flow(ctx, sid).await),
        _ => None,
    }
}

async fn handle_get_session_flow(ctx: &Batch3Context<'_>, sid: String) -> Response<Full<Bytes>> {
    let scope = match check_actor_and_scope(ctx, false) {
        Ok(s) => s,
        Err(resp) => return *resp,
    };
    let editable = can_write_flow(ctx.actor);
    let sid_read = sid.clone();
    let res = run_db(ctx.db, move |db| {
        ensure_session_visible(db, &scope, &sid_read)?;
        let allowed = scope.allowed_in(db)?;
        db.get_session_flow(&sid_read, editable, allowed.as_deref())
    })
    .await;
    match res {
        Ok(flow) => json_response_opts(StatusCode::OK, &flow, ctx.csp_host, ctx.skip_csp),
        Err(err) => db_error_response_opts(err, ctx.csp_host, ctx.skip_csp),
    }
}

async fn handle_patch_session_flow(ctx: &Batch3Context<'_>, sid: String) -> Response<Full<Bytes>> {
    let scope = match check_actor_and_scope(ctx, true) {
        Ok(s) => s,
        Err(resp) => return *resp,
    };
    let parsed: PatchSessionFlowRequest = match serde_json::from_slice(ctx.body) {
        Ok(body) => body,
        Err(err) => {
            return json_error_opts(
                StatusCode::BAD_REQUEST,
                "invalid_flow_payload",
                &format!("Invalid flow payload: {err}"),
                ctx.csp_host,
                ctx.skip_csp,
            );
        }
    };
    if contains_secret_text(&parsed.steps) {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "secret_detected",
            "Flow step text must not contain secrets",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    let normalized = match validate_session_flow_steps(&parsed.steps) {
        Ok(steps) => steps,
        Err(err) => return db_error_response_opts(err, ctx.csp_host, ctx.skip_csp),
    };
    if contains_secret_text(&normalized) {
        return json_error_opts(
            StatusCode::BAD_REQUEST,
            "secret_detected",
            "Flow step text must not contain secrets",
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    let sid_write = sid.clone();
    let res = run_db(ctx.db, move |db| {
        ensure_session_visible(db, &scope, &sid_write)?;
        let allowed = scope.allowed_in(db)?;
        db.set_session_flow(&sid_write, &normalized, allowed.as_deref())
    })
    .await;
    match res {
        Ok((flow, _)) => {
            sync_db_events_and_notify(ctx.db, ctx.realtime).await;
            json_response_opts(StatusCode::OK, &flow, ctx.csp_host, ctx.skip_csp)
        }
        Err(err) => db_error_response_opts(err, ctx.csp_host, ctx.skip_csp),
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::sync::Arc;

    use af_desk_db::DeskDb;
    use af_desk_db::work_items::{UpsertSessionWorkItemInput, WorkItemActor};
    use http::{Method, StatusCode};
    use http_body_util::BodyExt;
    use serde_json::{Value, json};

    use crate::auth::IngressMode;
    use crate::batch2_state::{Batch2State, PairExchangeInput, QaNodeGrantScope};
    use crate::config::HostMode;
    use crate::event_hub::Batch4State;
    use crate::model_discovery::ModelDiscoveryCache;
    use crate::routes_batch3::{Batch3Context, Batch3State, try_handle_batch3};
    use crate::routes_wave0::HostRuntimeState;

    const OWNER: &str = "desktop_owner:local-human";

    struct Bench {
        dir: PathBuf,
        db: Arc<DeskDb>,
        project_a: String,
        project_b: String,
        session_a: String,
        session_b: String,
        b2: Arc<Batch2State>,
        b3: Arc<Batch3State>,
        b4: Arc<Batch4State>,
        model_discovery: ModelDiscoveryCache,
        host_state: HostRuntimeState,
    }

    impl Drop for Bench {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    impl Bench {
        fn new() -> Self {
            let dir =
                std::env::temp_dir().join(format!("af-session-flow-{}", uuid::Uuid::new_v4()));
            std::fs::create_dir_all(&dir).expect("dir");
            let db = Arc::new(
                DeskDb::open(
                    &dir.join("desk.db"),
                    Some(&af_desk_db::test_support::migrations_dir()),
                )
                .expect("db"),
            );
            let project_a = db
                .create_project(
                    &json!({ "name": "Alpha", "path": dir.join("a").display().to_string() }),
                )
                .expect("proj a")
                .0
                .id;
            let project_b = db
                .create_project(
                    &json!({ "name": "Beta", "path": dir.join("b").display().to_string() }),
                )
                .expect("proj b")
                .0
                .id;
            let (session_a, _) = db
                .create_session(
                    &json!({ "projectId": project_a, "role": "worker", "provider": "claude" }),
                    af_desk_db::UsageInitiatorKind::Owner,
                )
                .expect("sess a");
            let (session_b, _) = db
                .create_session(
                    &json!({ "projectId": project_b, "role": "worker", "provider": "codex" }),
                    af_desk_db::UsageInitiatorKind::Owner,
                )
                .expect("sess b");
            Self {
                dir,
                db,
                project_a,
                project_b,
                session_a: session_a.id,
                session_b: session_b.id,
                b2: Arc::new(Batch2State::default()),
                b3: Arc::new(Batch3State::default()),
                b4: Arc::new(Batch4State::default()),
                model_discovery: ModelDiscoveryCache::new(None),
                host_state: HostRuntimeState::new(HostMode::Normal),
            }
        }

        fn pair_mobile(&self, scope: &str, project_ids: Vec<String>) -> String {
            let issued = self.b2.issue_pair_code_with_qa_grant(
                "host.local".to_string(),
                "env-1".to_string(),
                scope.to_string(),
                QaNodeGrantScope {
                    node_id: None,
                    project_ids,
                    platforms: vec![],
                },
            );
            let exchanged = self
                .b2
                .exchange_pair_code(PairExchangeInput {
                    code: issued.code,
                    device_name: "Phone".to_string(),
                    platform: Some("ios".to_string()),
                    requested_scope: Some(scope.to_string()),
                    env: Some("env-1".to_string()),
                    host: Some("host.local".to_string()),
                    biometric_public_key: None,
                    node_id: None,
                    requested_project_ids: None,
                    requested_platforms: None,
                })
                .expect("exchange");
            exchanged.session_token
        }

        async fn call(
            &self,
            actor: &str,
            bearer_token: Option<&str>,
            method: Method,
            path: &str,
            body: Option<&Value>,
        ) -> (StatusCode, Value) {
            let body = body.map(Value::to_string).unwrap_or_default();
            let ingress = IngressMode::Local;
            let ctx = Batch3Context {
                model_discovery: &self.model_discovery,
                db: &self.db,
                b2: &self.b2,
                state: &self.b3,
                realtime: &self.b4,
                data_dir: &self.dir,
                host_state: &self.host_state,
                ingress_mode: &ingress,
                actor,
                install_token: "install",
                version: "0.0.0",
                port: 0,
                csp_host: None,
                skip_csp: true,
                bearer_token,
                raw_query: None,
                body: body.as_bytes(),
            };
            let reply = try_handle_batch3(&method, path, &ctx)
                .await
                .expect("handled");
            let status = reply.status();
            let raw = reply.into_body().collect().await.expect("body").to_bytes();
            (status, serde_json::from_slice(&raw).expect("json body"))
        }
    }

    #[tokio::test]
    async fn session_flow_get_derives_and_hides_single_step() {
        let bench = Bench::new();
        let path = format!("/api/sessions/{}/flow", bench.session_a);

        let (status, empty) = bench.call(OWNER, None, Method::GET, &path, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(empty["sessionId"], bench.session_a);
        assert_eq!(empty["editable"], true);
        assert_eq!(empty["steps"], json!([]));

        bench
            .db
            .upsert_session_work_item(
                &bench.session_a,
                UpsertSessionWorkItemInput {
                    id: Some("w1".to_string()),
                    project_id: Some(bench.project_a.clone()),
                    origin_turn_seq: Some(1),
                    title: "원인 찾기".to_string(),
                    assignee: Some(Some("claude".to_string())),
                    depends_on: None,
                    verbatim_constraint: None,
                    status: Some("in_progress".to_string()),
                    evidence_ref: None,
                    expected_revision: Some(0),
                    idempotency_key: None,
                    pinned: None,
                    human_protected: None,
                    ai_edit_allowed: None,
                    actor: WorkItemActor::UserHost,
                },
            )
            .expect("w1");

        let (status, single) = bench.call(OWNER, None, Method::GET, &path, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(single["steps"], json!([]));

        bench
            .db
            .upsert_session_work_item(
                &bench.session_a,
                UpsertSessionWorkItemInput {
                    id: Some("w2".to_string()),
                    project_id: Some(bench.project_a.clone()),
                    origin_turn_seq: Some(2),
                    title: "패치 적용".to_string(),
                    assignee: Some(Some("codex".to_string())),
                    depends_on: None,
                    verbatim_constraint: None,
                    status: Some("open".to_string()),
                    evidence_ref: None,
                    expected_revision: Some(0),
                    idempotency_key: None,
                    pinned: None,
                    human_protected: None,
                    ai_edit_allowed: None,
                    actor: WorkItemActor::UserHost,
                },
            )
            .expect("w2");

        let (status, derived) = bench.call(OWNER, None, Method::GET, &path, None).await;
        assert_eq!(status, StatusCode::OK);
        let steps = derived["steps"].as_array().expect("steps array");
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0]["id"], "w1");
        assert_eq!(steps[0]["label"], "원인 찾기");
        assert_eq!(steps[0]["status"], "active");
        assert_eq!(steps[0]["ownerKind"], "provider");
        assert_eq!(steps[0]["ownerName"], "claude");
        assert_eq!(steps[0]["providerId"], "claude");
        assert_eq!(steps[1]["id"], "w2");
        assert_eq!(steps[1]["status"], "pending");
    }

    #[tokio::test]
    async fn session_flow_patch_persists_and_enforces_validation_and_secret_guard() {
        let bench = Bench::new();
        let path = format!("/api/sessions/{}/flow", bench.session_a);
        let payload = json!({
            "steps": [
                {
                    "id": "step-2",
                    "label": "검토",
                    "status": "waiting_human",
                    "ownerKind": "human",
                    "ownerName": "나",
                    "providerId": null
                },
                {
                    "id": "step-1",
                    "label": "구현",
                    "status": "done",
                    "ownerKind": "provider",
                    "ownerName": "claude",
                    "providerId": "claude"
                }
            ]
        });

        let (status, updated) = bench
            .call(OWNER, None, Method::PATCH, &path, Some(&payload))
            .await;
        assert_eq!(status, StatusCode::OK, "{updated}");
        assert_eq!(updated["steps"], payload["steps"]);

        let (status, fetched) = bench.call(OWNER, None, Method::GET, &path, None).await;
        assert_eq!(status, StatusCode::OK);
        assert_eq!(fetched["steps"], payload["steps"]);

        let unknown_field = json!({ "steps": [], "extra": true });
        let (status, err) = bench
            .call(OWNER, None, Method::PATCH, &path, Some(&unknown_field))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{err}");
        assert_eq!(err["error"]["code"], "invalid_flow_payload");

        let bad_status = json!({
            "steps": [{
                "id": "s1",
                "label": "테스트",
                "status": "bogus",
                "ownerKind": "provider",
                "ownerName": "claude",
                "providerId": "claude"
            }]
        });
        let (status, err) = bench
            .call(OWNER, None, Method::PATCH, &path, Some(&bad_status))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{err}");

        let empty_label = json!({
            "steps": [{
                "id": "s1",
                "label": "   ",
                "status": "pending",
                "ownerKind": "human",
                "ownerName": "나",
                "providerId": null
            }]
        });
        let (status, err) = bench
            .call(OWNER, None, Method::PATCH, &path, Some(&empty_label))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{err}");
        assert_eq!(err["error"]["code"], "invalid_flow_step_label");

        let secret_payload = json!({
            "steps": [{
                "id": "s1",
                "label": format!("key {}abc123def456ghi789jkl012mno345pqr678stu901", "sk-proj-"),
                "status": "pending",
                "ownerKind": "human",
                "ownerName": "나",
                "providerId": null
            }]
        });
        let (status, err) = bench
            .call(OWNER, None, Method::PATCH, &path, Some(&secret_payload))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{err}");
        assert_eq!(err["error"]["code"], "secret_detected");

        let upper_provider_secret = json!({
            "steps": [{
                "id": "s1",
                "label": "연결",
                "status": "pending",
                "ownerKind": "provider",
                "ownerName": "provider",
                "providerId": format!("{}ABC123DEF456GHI789JKL012", "SK-PROJ-")
            }]
        });
        let (status, err) = bench
            .call(
                OWNER,
                None,
                Method::PATCH,
                &path,
                Some(&upper_provider_secret),
            )
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{err}");
        assert_eq!(err["error"]["code"], "secret_detected");

        let too_many = json!({
            "steps": (0..33).map(|i| json!({
                "id": format!("s-{i}"),
                "label": "단계",
                "status": "pending",
                "ownerKind": "provider",
                "ownerName": "claude",
                "providerId": "claude"
            })).collect::<Vec<_>>()
        });
        let (status, err) = bench
            .call(OWNER, None, Method::PATCH, &path, Some(&too_many))
            .await;
        assert_eq!(status, StatusCode::BAD_REQUEST, "{err}");
        assert_eq!(err["error"]["code"], "too_many_flow_steps");
    }

    #[tokio::test]
    async fn session_flow_enforces_auth_readonly_and_project_scope() {
        let bench = Bench::new();
        let path_a = format!("/api/sessions/{}/flow", bench.session_a);
        let path_b = format!("/api/sessions/{}/flow", bench.session_b);
        let empty_patch = json!({ "steps": [] });

        let (status, _) = bench
            .call("anonymous", None, Method::GET, &path_a, None)
            .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);
        let (status, _) = bench
            .call(
                "anonymous",
                None,
                Method::PATCH,
                &path_a,
                Some(&empty_patch),
            )
            .await;
        assert_eq!(status, StatusCode::UNAUTHORIZED);

        let ro_tok = bench.pair_mobile("mobile:readonly", vec![bench.project_a.clone()]);
        let (status, body) = bench
            .call("mobile:readonly", Some(&ro_tok), Method::GET, &path_a, None)
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["editable"], false);

        let (status, _) = bench
            .call(
                "mobile:readonly",
                Some(&ro_tok),
                Method::PATCH,
                &path_a,
                Some(&empty_patch),
            )
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN);

        let (status, _) = bench
            .call("mobile:readonly", Some(&ro_tok), Method::GET, &path_b, None)
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND);

        let std_tok = bench.pair_mobile("mobile:standard", vec![bench.project_a.clone()]);
        let (status, body) = bench
            .call(
                "mobile:standard",
                Some(&std_tok),
                Method::PATCH,
                &path_a,
                Some(&empty_patch),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["editable"], true);

        let (status, _) = bench
            .call(
                "mobile:standard",
                Some(&std_tok),
                Method::PATCH,
                &path_b,
                Some(&empty_patch),
            )
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND);

        let (status, _) = bench
            .call(
                OWNER,
                None,
                Method::GET,
                "/api/sessions/nonexistent-session/flow",
                None,
            )
            .await;
        assert_eq!(status, StatusCode::NOT_FOUND);

        let (status, _) = bench
            .call("qa:node", None, Method::GET, &path_a, None)
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN);
    }

    #[tokio::test]
    async fn session_flow_excludes_foreign_project_child_for_scoped_mobile() {
        let bench = Bench::new();
        let path_a = format!("/api/sessions/{}/flow", bench.session_a);

        let (in_scope_child, _) = bench
            .db
            .create_session(
                &json!({
                    "projectId": bench.project_a,
                    "role": "worker",
                    "parentSessionId": bench.session_a,
                    "provider": "codex",
                    "title": "같은 프로젝트 자식"
                }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("in scope child");
        let (foreign_child, _) = bench
            .db
            .create_session(
                &json!({
                    "projectId": bench.project_b,
                    "role": "worker",
                    "parentSessionId": bench.session_a,
                    "provider": "codex",
                    "title": "다른 프로젝트 비밀"
                }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("foreign child");
        bench
            .db
            .handle()
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE sessions SET project_id = ?1 WHERE id = ?2",
                    [&bench.project_b, &foreign_child.id],
                )?;
                Ok(())
            })
            .expect("assign foreign project");

        let (status, owner_flow) = bench.call(OWNER, None, Method::GET, &path_a, None).await;
        assert_eq!(status, StatusCode::OK, "{owner_flow}");
        assert_eq!(owner_flow["steps"].as_array().expect("steps").len(), 2);

        bench
            .db
            .upsert_session_work_item(
                &bench.session_a,
                UpsertSessionWorkItemInput {
                    id: Some("w-a".to_string()),
                    project_id: Some(bench.project_a.clone()),
                    origin_turn_seq: Some(1),
                    title: "허용된 작업".to_string(),
                    assignee: Some(Some("claude".to_string())),
                    depends_on: None,
                    verbatim_constraint: None,
                    status: Some("in_progress".to_string()),
                    evidence_ref: None,
                    expected_revision: Some(0),
                    idempotency_key: None,
                    pinned: None,
                    human_protected: None,
                    ai_edit_allowed: None,
                    actor: WorkItemActor::UserHost,
                },
            )
            .expect("w-a");

        let ro_tok = bench.pair_mobile("mobile:readonly", vec![bench.project_a.clone()]);
        let (status, mobile_flow) = bench
            .call("mobile:readonly", Some(&ro_tok), Method::GET, &path_a, None)
            .await;
        assert_eq!(status, StatusCode::OK, "{mobile_flow}");
        let steps = mobile_flow["steps"].as_array().expect("steps");
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0]["id"], "w-a");
        assert_eq!(steps[1]["id"], format!("delegation-{}", in_scope_child.id));
        let serialized = mobile_flow.to_string();
        assert!(!serialized.contains(&foreign_child.id));
        assert!(!serialized.contains("다른 프로젝트 비밀"));
    }

    #[tokio::test]
    async fn session_flow_persisted_foreign_steps_filtered_and_patch_guarded_for_scoped_mobile() {
        let bench = Bench::new();
        let path_a = format!("/api/sessions/{}/flow", bench.session_a);

        bench
            .db
            .upsert_session_work_item(
                &bench.session_a,
                UpsertSessionWorkItemInput {
                    id: Some("w-a".to_string()),
                    project_id: Some(bench.project_a.clone()),
                    origin_turn_seq: Some(1),
                    title: "허용된 작업".to_string(),
                    assignee: Some(Some("claude".to_string())),
                    depends_on: None,
                    verbatim_constraint: None,
                    status: Some("in_progress".to_string()),
                    evidence_ref: None,
                    expected_revision: Some(0),
                    idempotency_key: None,
                    pinned: None,
                    human_protected: None,
                    ai_edit_allowed: None,
                    actor: WorkItemActor::UserHost,
                },
            )
            .expect("w-a");
        let (in_scope_child, _) = bench
            .db
            .create_session(
                &json!({
                    "projectId": bench.project_a,
                    "role": "worker",
                    "parentSessionId": bench.session_a,
                    "provider": "codex",
                    "title": "같은 프로젝트 자식"
                }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("in scope child");
        let (foreign_child, _) = bench
            .db
            .create_session(
                &json!({
                    "projectId": bench.project_b,
                    "role": "worker",
                    "parentSessionId": bench.session_a,
                    "provider": "codex",
                    "title": "다른 프로젝트 비밀"
                }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("foreign child");
        bench
            .db
            .handle()
            .with_conn(|conn| {
                conn.execute(
                    "UPDATE sessions SET project_id = ?1 WHERE id = ?2",
                    [&bench.project_b, &foreign_child.id],
                )?;
                Ok(())
            })
            .expect("assign foreign project");

        let (status, owner_flow) = bench.call(OWNER, None, Method::GET, &path_a, None).await;
        assert_eq!(status, StatusCode::OK, "{owner_flow}");
        let mut persisted_steps = owner_flow["steps"].as_array().expect("steps").clone();
        assert_eq!(persisted_steps.len(), 3);
        persisted_steps.push(json!({
            "id": format!("child:{}", foreign_child.id),
            "label": "별도 접두사 비밀",
            "status": "active",
            "ownerKind": "provider",
            "ownerName": "codex",
            "providerId": "codex"
        }));
        persisted_steps.push(json!({
            "id": format!("child:{}", bench.session_b),
            "label": "외부 프로젝트 세션 비밀",
            "status": "pending",
            "ownerKind": "provider",
            "ownerName": "codex",
            "providerId": "codex"
        }));

        let (status, saved) = bench
            .call(
                OWNER,
                None,
                Method::PATCH,
                &path_a,
                Some(&json!({ "steps": persisted_steps })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{saved}");
        assert_eq!(saved["steps"].as_array().expect("steps").len(), 5);

        let std_tok = bench.pair_mobile("mobile:standard", vec![bench.project_a.clone()]);
        let (status, mobile_flow) = bench
            .call(
                "mobile:standard",
                Some(&std_tok),
                Method::GET,
                &path_a,
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{mobile_flow}");
        assert_eq!(mobile_flow["editable"], false);
        let steps = mobile_flow["steps"].as_array().expect("steps");
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[0]["id"], "w-a");
        assert_eq!(steps[1]["id"], format!("delegation-{}", in_scope_child.id));
        let serialized = mobile_flow.to_string();
        assert!(!serialized.contains(&foreign_child.id));
        assert!(!serialized.contains(&bench.session_b));
        assert!(!serialized.contains("다른 프로젝트 비밀"));
        assert!(!serialized.contains("별도 접두사 비밀"));
        assert!(!serialized.contains("외부 프로젝트 세션 비밀"));

        let (status, err) = bench
            .call(
                "mobile:standard",
                Some(&std_tok),
                Method::PATCH,
                &path_a,
                Some(&json!({ "steps": steps })),
            )
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{err}");
        assert_eq!(err["error"]["code"], "flow_contains_out_of_scope_steps");
        assert!(!err.to_string().contains(&foreign_child.id));

        let (status, owner_after) = bench.call(OWNER, None, Method::GET, &path_a, None).await;
        assert_eq!(status, StatusCode::OK, "{owner_after}");
        assert_eq!(owner_after["steps"].as_array().expect("steps").len(), 5);

        let (status, cleared) = bench
            .call(
                OWNER,
                None,
                Method::PATCH,
                &path_a,
                Some(&json!({ "steps": [] })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{cleared}");

        let (status, err) = bench
            .call(
                "mobile:standard",
                Some(&std_tok),
                Method::PATCH,
                &path_a,
                Some(&json!({
                    "steps": [{
                        "id": format!("child:{}", foreign_child.id),
                        "label": "주입 시도",
                        "status": "pending",
                        "ownerKind": "provider",
                        "ownerName": "codex",
                        "providerId": "codex"
                    }]
                })),
            )
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{err}");
        assert_eq!(err["error"]["code"], "flow_step_out_of_scope");
        assert!(!err.to_string().contains(&foreign_child.id));

        let (status, err) = bench
            .call(
                "mobile:standard",
                Some(&std_tok),
                Method::PATCH,
                &path_a,
                Some(&json!({
                    "steps": [{
                        "id": format!("delegation-{}", bench.session_b),
                        "label": "주입 시도",
                        "status": "pending",
                        "ownerKind": "provider",
                        "ownerName": "codex",
                        "providerId": "codex"
                    }]
                })),
            )
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{err}");
        assert_eq!(err["error"]["code"], "flow_step_out_of_scope");
        assert!(!err.to_string().contains(&bench.session_b));

        let (status, ok_patch) = bench
            .call(
                "mobile:standard",
                Some(&std_tok),
                Method::PATCH,
                &path_a,
                Some(&json!({
                    "steps": [{
                        "id": format!("delegation-{}", in_scope_child.id),
                        "label": "허용 자식 단계",
                        "status": "active",
                        "ownerKind": "provider",
                        "ownerName": "codex",
                        "providerId": "codex"
                    }]
                })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{ok_patch}");
        assert_eq!(ok_patch["steps"].as_array().expect("steps").len(), 1);
    }

    #[tokio::test]
    async fn session_flow_archived_returns_not_editable_and_conflict() {
        let bench = Bench::new();
        let path_a = format!("/api/sessions/{}/flow", bench.session_a);
        bench
            .db
            .set_session_archived(&bench.session_a, true)
            .expect("archive");

        let (status, body) = bench.call(OWNER, None, Method::GET, &path_a, None).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        assert_eq!(body["editable"], false);

        let (status, err) = bench
            .call(
                OWNER,
                None,
                Method::PATCH,
                &path_a,
                Some(&json!({ "steps": [] })),
            )
            .await;
        assert_eq!(status, StatusCode::CONFLICT, "{err}");
        assert_eq!(err["error"]["code"], "session_archived");
    }

    #[tokio::test]
    async fn session_flow_derived_multiline_round_trips_via_patch() {
        let bench = Bench::new();
        let path_a = format!("/api/sessions/{}/flow", bench.session_a);
        bench
            .db
            .upsert_session_work_item(
                &bench.session_a,
                UpsertSessionWorkItemInput {
                    id: Some("w-ml".to_string()),
                    project_id: Some(bench.project_a.clone()),
                    origin_turn_seq: Some(1),
                    title: "첫줄\n둘째줄\t셋째줄".to_string(),
                    assignee: Some(Some("Bot:Helper".to_string())),
                    depends_on: None,
                    verbatim_constraint: None,
                    status: Some("in_progress".to_string()),
                    evidence_ref: None,
                    expected_revision: Some(0),
                    idempotency_key: None,
                    pinned: None,
                    human_protected: None,
                    ai_edit_allowed: None,
                    actor: WorkItemActor::UserHost,
                },
            )
            .expect("work item");
        bench
            .db
            .create_session(
                &json!({
                    "projectId": bench.project_a,
                    "role": "worker",
                    "parentSessionId": bench.session_a,
                    "provider": "codex",
                    "title": ""
                }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("empty title child");

        let (status, fetched) = bench.call(OWNER, None, Method::GET, &path_a, None).await;
        assert_eq!(status, StatusCode::OK, "{fetched}");
        let steps = fetched["steps"].clone();
        assert_eq!(steps.as_array().expect("steps").len(), 2);
        assert_eq!(steps[0]["label"], "첫줄 둘째줄 셋째줄");
        assert_eq!(steps[0]["ownerKind"], "bot");
        assert_eq!(steps[0]["ownerName"], "Helper");

        let (status, patched) = bench
            .call(
                OWNER,
                None,
                Method::PATCH,
                &path_a,
                Some(&json!({ "steps": steps })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{patched}");
        assert_eq!(patched["steps"], steps);
    }

    #[tokio::test]
    async fn session_flow_fail_closed_blocks_non_child_dedup_truncated_and_unknown_steps() {
        let bench = Bench::new();
        let path_a = format!("/api/sessions/{}/flow", bench.session_a);
        let (allowed_other, _) = bench
            .db
            .create_session(
                &json!({
                    "projectId": bench.project_a,
                    "role": "worker",
                    "provider": "codex",
                    "title": "허용 비자식 세션"
                }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("allowed other");
        let long_foreign = format!("nonchild-foreign-{}", "q".repeat(64));
        bench
            .db
            .handle()
            .with_conn(|conn| {
                conn.execute(
                    "INSERT INTO sessions (
                        id, project_id, parent_session_id, role, started_by, purpose,
                        work_key, scope, provider, autonomy, status, cwd, title,
                        created_at, updated_at
                    ) VALUES (
                        ?1, ?2, NULL, 'worker', 'user', 'work_task',
                        ?1, 'write', 'codex', 'standard', 'idle', '/tmp/b', '긴 비자식 비밀',
                        ?3, ?3
                    )",
                    af_desk_db::rusqlite::params![
                        &long_foreign,
                        &bench.project_b,
                        chrono::Utc::now().to_rfc3339()
                    ],
                )?;
                Ok(())
            })
            .expect("seed long non-child foreign");

        let max_len = af_protocol::session_flow::MAX_SESSION_FLOW_STEP_ID_LEN;
        let trunc_deleg: String = format!("delegation-{long_foreign}")
            .chars()
            .take(max_len)
            .collect();
        let trunc_deleg_dedup = format!(
            "{}-2",
            format!("delegation-{long_foreign}")
                .chars()
                .take(max_len - 2)
                .collect::<String>()
        );
        let trunc_child: String = format!("child:{long_foreign}")
            .chars()
            .take(max_len)
            .collect();
        let trunc_child_dedup = format!(
            "{}-2",
            format!("child:{long_foreign}")
                .chars()
                .take(max_len - 2)
                .collect::<String>()
        );

        let blocked = vec![
            (
                format!("child:{}-2", bench.session_b),
                "비자식 child dedup 비밀",
            ),
            (
                format!("delegation-{}-2", bench.session_b),
                "비자식 delegation dedup 비밀",
            ),
            (trunc_deleg.clone(), "긴 비자식 delegation 비밀"),
            (trunc_deleg_dedup.clone(), "긴 비자식 delegation dedup 비밀"),
            (trunc_child.clone(), "긴 비자식 child 비밀"),
            (trunc_child_dedup.clone(), "긴 비자식 child dedup 비밀"),
            ("child:unknown-999".to_string(), "미확인 child 비밀"),
            (
                "delegation-unknown-999".to_string(),
                "미확인 delegation 비밀",
            ),
        ];
        let allowed = vec![
            json!({
                "id": format!("child:{}-2", allowed_other.id),
                "label": "허용 비자식 dedup",
                "status": "active",
                "ownerKind": "provider",
                "ownerName": "codex",
                "providerId": "codex"
            }),
            json!({
                "id": "step-custom-1",
                "label": "수동 단계",
                "status": "pending",
                "ownerKind": "human",
                "ownerName": "나",
                "providerId": null
            }),
        ];

        let mut owner_steps: Vec<Value> = blocked
            .iter()
            .map(|(id, label)| {
                json!({
                    "id": id,
                    "label": label,
                    "status": "pending",
                    "ownerKind": "provider",
                    "ownerName": "codex",
                    "providerId": "codex"
                })
            })
            .collect();
        owner_steps.extend(allowed.clone());

        let (status, saved) = bench
            .call(
                OWNER,
                None,
                Method::PATCH,
                &path_a,
                Some(&json!({ "steps": owner_steps })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{saved}");

        let std_tok = bench.pair_mobile("mobile:standard", vec![bench.project_a.clone()]);
        let (status, scoped) = bench
            .call(
                "mobile:standard",
                Some(&std_tok),
                Method::GET,
                &path_a,
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{scoped}");
        assert_eq!(scoped["editable"], false);
        assert_eq!(scoped["steps"], json!(allowed));
        let serialized = scoped.to_string();
        assert!(!serialized.contains(&bench.session_b));
        assert!(!serialized.contains(&trunc_deleg));
        assert!(!serialized.contains(&trunc_child));
        assert!(!serialized.contains("unknown-999"));
        for (_, label) in &blocked {
            assert!(!serialized.contains(label));
        }

        let (status, cleared) = bench
            .call(
                OWNER,
                None,
                Method::PATCH,
                &path_a,
                Some(&json!({ "steps": [] })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{cleared}");

        for (step_id, label) in &blocked {
            let (status, err) = bench
                .call(
                    "mobile:standard",
                    Some(&std_tok),
                    Method::PATCH,
                    &path_a,
                    Some(&json!({
                        "steps": [{
                            "id": step_id,
                            "label": label,
                            "status": "pending",
                            "ownerKind": "provider",
                            "ownerName": "codex",
                            "providerId": "codex"
                        }]
                    })),
                )
                .await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{step_id}: {err}");
            assert_eq!(err["error"]["code"], "flow_step_out_of_scope");
            let err_str = err.to_string();
            assert!(!err_str.contains(&bench.session_b));
            assert!(!err_str.contains(&long_foreign));
            assert!(!err_str.contains("unknown-999"));
        }

        let (status, ok_patch) = bench
            .call(
                "mobile:standard",
                Some(&std_tok),
                Method::PATCH,
                &path_a,
                Some(&json!({ "steps": allowed })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{ok_patch}");
        assert_eq!(ok_patch["editable"], true);
        assert_eq!(ok_patch["steps"], json!(allowed));

        let (status, ok_get) = bench
            .call(
                "mobile:standard",
                Some(&std_tok),
                Method::GET,
                &path_a,
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{ok_get}");
        assert_eq!(ok_get["editable"], true);
        assert_eq!(ok_get["steps"], json!(allowed));
    }

    #[tokio::test]
    async fn session_flow_http_blocks_whitespace_symmetric_derived_work_items_and_empty_reserved() {
        let bench = Bench::new();
        let path_a = format!("/api/sessions/{}/flow", bench.session_a);
        bench
            .db
            .create_session(
                &json!({ "id": "http-col", "projectId": bench.project_a, "role": "worker", "provider": "codex" }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("allowed plain");
        let (allowed_space, _) = bench
            .db
            .create_session(
                &json!({ "id": "foreign a", "projectId": bench.project_a, "role": "worker", "provider": "codex" }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("allowed space");
        let (foreign_lead, _) = bench
            .db
            .create_session(
                &json!({ "id": " http-col", "projectId": bench.project_b, "role": "worker", "provider": "codex" }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("foreign lead");
        bench
            .db
            .create_session(
                &json!({ "id": "foreign  a", "projectId": bench.project_b, "role": "worker", "provider": "codex" }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("foreign double space");
        let (foreign_sym, _) = bench
            .db
            .create_session(
                &json!({ "id": "sym-http", "projectId": bench.project_b, "role": "worker", "provider": "codex" }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("foreign sym");
        let (allowed_sym_dedup, _) = bench
            .db
            .create_session(
                &json!({ "id": "sym-http-2", "projectId": bench.project_a, "role": "worker", "provider": "codex" }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("allowed sym dedup");

        for (id, seq, title) in [
            (format!("child:{}", foreign_sym.id), 1i64, "비밀 자식 작업"),
            ("wi-ok".to_string(), 2i64, "공개 작업"),
        ] {
            bench
                .db
                .upsert_session_work_item(
                    &bench.session_a,
                    af_desk_db::work_items::UpsertSessionWorkItemInput {
                        id: Some(id),
                        project_id: Some(bench.project_a.clone()),
                        origin_turn_seq: Some(seq),
                        title: title.to_string(),
                        assignee: None,
                        depends_on: None,
                        verbatim_constraint: None,
                        status: Some("in_progress".to_string()),
                        evidence_ref: None,
                        expected_revision: Some(0),
                        idempotency_key: None,
                        pinned: None,
                        human_protected: None,
                        ai_edit_allowed: None,
                        actor: af_desk_db::work_items::WorkItemActor::UserHost,
                    },
                )
                .expect("work item");
        }

        let std_tok = bench.pair_mobile("mobile:standard", vec![bench.project_a.clone()]);
        let (status, derived) = bench
            .call(
                "mobile:standard",
                Some(&std_tok),
                Method::GET,
                &path_a,
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{derived}");
        assert_eq!(derived["editable"], false);
        assert_eq!(derived["steps"].as_array().expect("steps").len(), 1);
        assert_eq!(derived["steps"][0]["id"], "wi-ok");
        assert!(!derived.to_string().contains("비밀 자식 작업"));
        assert!(!derived.to_string().contains(&foreign_sym.id));

        let blocked = vec![
            (format!("child:{}", foreign_lead.id), "공백 충돌 child"),
            (
                format!("delegation-{}", foreign_lead.id),
                "공백 충돌 delegation",
            ),
            (format!("child:{}", allowed_space.id), "이중 공백 child"),
            (
                format!("delegation-{}", allowed_space.id),
                "이중 공백 delegation",
            ),
            (
                format!("child: {}", allowed_sym_dedup.id),
                "대칭 충돌 child",
            ),
            (
                format!("delegation- {}", allowed_sym_dedup.id),
                "대칭 충돌 delegation",
            ),
            ("child:".to_string(), "빈 child"),
            ("child:   ".to_string(), "공백 child"),
            ("delegation-".to_string(), "빈 delegation"),
            ("delegation-   ".to_string(), "공백 delegation"),
        ];
        let manual = json!({
            "id": "step-custom-1",
            "label": "수동 단계",
            "status": "active",
            "ownerKind": "human",
            "ownerName": "나",
            "providerId": null
        });
        bench
            .db
            .handle()
            .with_conn(|conn| {
                let mut rows: Vec<Value> = blocked
                    .iter()
                    .map(|(id, label)| {
                        json!({
                            "id": id,
                            "label": label,
                            "status": "pending",
                            "ownerKind": "provider",
                            "ownerName": "codex",
                            "providerId": "codex"
                        })
                    })
                    .collect();
                rows.push(manual.clone());
                conn.execute(
                    "INSERT INTO session_flows (session_id, steps_json)
                     VALUES (?1, ?2)
                     ON CONFLICT(session_id) DO UPDATE SET steps_json = excluded.steps_json",
                    af_desk_db::rusqlite::params![&bench.session_a, &serde_json::to_string(&rows)?],
                )?;
                Ok(())
            })
            .expect("seed raw steps");

        let (status, scoped) = bench
            .call(
                "mobile:standard",
                Some(&std_tok),
                Method::GET,
                &path_a,
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{scoped}");
        assert_eq!(scoped["editable"], false);
        assert_eq!(scoped["steps"], json!([manual]));

        let (status, cleared) = bench
            .call(
                OWNER,
                None,
                Method::PATCH,
                &path_a,
                Some(&json!({ "steps": [] })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{cleared}");

        for (step_id, label) in &blocked {
            let (status, err) = bench
                .call(
                    "mobile:standard",
                    Some(&std_tok),
                    Method::PATCH,
                    &path_a,
                    Some(&json!({
                        "steps": [{
                            "id": step_id,
                            "label": label,
                            "status": "pending",
                            "ownerKind": "provider",
                            "ownerName": "codex",
                            "providerId": "codex"
                        }]
                    })),
                )
                .await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{step_id}: {err}");
            assert_eq!(err["error"]["code"], "flow_step_out_of_scope");
        }

        let (status, ok_patch) = bench
            .call(
                "mobile:standard",
                Some(&std_tok),
                Method::PATCH,
                &path_a,
                Some(&json!({ "steps": [manual] })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{ok_patch}");
        assert_eq!(ok_patch["editable"], true);
        assert_eq!(ok_patch["steps"], json!([manual]));
    }

    #[tokio::test]
    async fn session_flow_http_blocks_blank_foreign_session_dedup_collision() {
        let bench = Bench::new();
        let path_a = format!("/api/sessions/{}/flow", bench.session_a);
        bench
            .db
            .create_session(
                &json!({ "id": " ", "projectId": bench.project_b, "role": "worker", "provider": "codex" }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("foreign blank session");
        bench
            .db
            .create_session(
                &json!({ "id": "-2", "projectId": bench.project_a, "role": "worker", "provider": "codex" }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("allowed dash two session");

        let colliding = vec![
            ("delegation--2", "충돌 위임"),
            ("child:-2", "충돌 자식"),
            ("delegation- -2", "공백 충돌 위임"),
        ];
        let manual = json!({
            "id": "step-safe",
            "label": "안전 단계",
            "status": "active",
            "ownerKind": "human",
            "ownerName": "나",
            "providerId": null
        });
        bench
            .db
            .handle()
            .with_conn(|conn| {
                let mut rows: Vec<Value> = colliding
                    .iter()
                    .map(|(id, label)| {
                        json!({
                            "id": id,
                            "label": label,
                            "status": "pending",
                            "ownerKind": "provider",
                            "ownerName": "codex",
                            "providerId": "codex"
                        })
                    })
                    .collect();
                rows.push(manual.clone());
                conn.execute(
                    "INSERT INTO session_flows (session_id, steps_json)
                     VALUES (?1, ?2)
                     ON CONFLICT(session_id) DO UPDATE SET steps_json = excluded.steps_json",
                    af_desk_db::rusqlite::params![&bench.session_a, &serde_json::to_string(&rows)?],
                )?;
                Ok(())
            })
            .expect("seed raw colliding steps");

        let std_tok = bench.pair_mobile("mobile:standard", vec![bench.project_a.clone()]);
        let (status, scoped) = bench
            .call(
                "mobile:standard",
                Some(&std_tok),
                Method::GET,
                &path_a,
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{scoped}");
        assert_eq!(scoped["editable"], false);
        assert_eq!(scoped["steps"], json!([manual]));

        let (status, cleared) = bench
            .call(
                OWNER,
                None,
                Method::PATCH,
                &path_a,
                Some(&json!({ "steps": [] })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{cleared}");

        for (step_id, label) in &colliding {
            let (status, err) = bench
                .call(
                    "mobile:standard",
                    Some(&std_tok),
                    Method::PATCH,
                    &path_a,
                    Some(&json!({
                        "steps": [{
                            "id": step_id,
                            "label": label,
                            "status": "pending",
                            "ownerKind": "provider",
                            "ownerName": "codex",
                            "providerId": "codex"
                        }]
                    })),
                )
                .await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{step_id}: {err}");
            assert_eq!(err["error"]["code"], "flow_step_out_of_scope");
        }
    }

    #[tokio::test]
    async fn session_flow_http_patch_rejects_hidden_unpersisted_derived_flow() {
        let bench = Bench::new();
        let path_a = format!("/api/sessions/{}/flow", bench.session_a);
        let std_tok = bench.pair_mobile("mobile:standard", vec![bench.project_a.clone()]);

        bench
            .db
            .upsert_session_work_item(
                &bench.session_a,
                UpsertSessionWorkItemInput {
                    id: Some(format!("child:{}", bench.session_b)),
                    project_id: Some(bench.project_a.clone()),
                    origin_turn_seq: Some(1),
                    title: "비밀 작업".to_string(),
                    assignee: None,
                    depends_on: None,
                    verbatim_constraint: None,
                    status: Some("in_progress".to_string()),
                    evidence_ref: None,
                    expected_revision: Some(0),
                    idempotency_key: None,
                    pinned: None,
                    human_protected: None,
                    ai_edit_allowed: None,
                    actor: WorkItemActor::UserHost,
                },
            )
            .expect("foreign reserved work item");
        bench
            .db
            .upsert_session_work_item(
                &bench.session_a,
                UpsertSessionWorkItemInput {
                    id: Some("wi-visible".to_string()),
                    project_id: Some(bench.project_a.clone()),
                    origin_turn_seq: Some(2),
                    title: "공개 작업".to_string(),
                    assignee: None,
                    depends_on: None,
                    verbatim_constraint: None,
                    status: Some("open".to_string()),
                    evidence_ref: None,
                    expected_revision: Some(0),
                    idempotency_key: None,
                    pinned: None,
                    human_protected: None,
                    ai_edit_allowed: None,
                    actor: WorkItemActor::UserHost,
                },
            )
            .expect("visible work item");

        let (status, scoped) = bench
            .call(
                "mobile:standard",
                Some(&std_tok),
                Method::GET,
                &path_a,
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{scoped}");
        assert_eq!(scoped["editable"], false);
        assert_eq!(scoped["steps"].as_array().expect("steps").len(), 1);
        assert_eq!(scoped["steps"][0]["id"], "wi-visible");

        let (status, err) = bench
            .call(
                "mobile:standard",
                Some(&std_tok),
                Method::PATCH,
                &path_a,
                Some(&json!({ "steps": [] })),
            )
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{err}");
        assert_eq!(err["error"]["code"], "flow_contains_out_of_scope_steps");
        assert!(!err.to_string().contains(&bench.session_b));

        let (status, owner_after) = bench.call(OWNER, None, Method::GET, &path_a, None).await;
        assert_eq!(status, StatusCode::OK, "{owner_after}");
        assert_eq!(owner_after["steps"].as_array().expect("steps").len(), 2);

        let (session_c, _) = bench
            .db
            .create_session(
                &json!({ "projectId": bench.project_a, "role": "worker", "provider": "claude" }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("sess c");
        let path_c = format!("/api/sessions/{}/flow", session_c.id);
        bench
            .db
            .upsert_session_work_item(
                &session_c.id,
                UpsertSessionWorkItemInput {
                    id: Some("wi-c".to_string()),
                    project_id: Some(bench.project_a.clone()),
                    origin_turn_seq: Some(1),
                    title: "허용 작업".to_string(),
                    assignee: None,
                    depends_on: None,
                    verbatim_constraint: None,
                    status: Some("in_progress".to_string()),
                    evidence_ref: None,
                    expected_revision: Some(0),
                    idempotency_key: None,
                    pinned: None,
                    human_protected: None,
                    ai_edit_allowed: None,
                    actor: WorkItemActor::UserHost,
                },
            )
            .expect("wi-c");
        let (foreign_child, _) = bench
            .db
            .create_session(
                &json!({
                    "projectId": bench.project_b,
                    "role": "worker",
                    "parentSessionId": session_c.id,
                    "provider": "codex",
                    "title": "외부 자식"
                }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("foreign child");

        let (status, scoped_c) = bench
            .call(
                "mobile:standard",
                Some(&std_tok),
                Method::GET,
                &path_c,
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{scoped_c}");
        assert_eq!(scoped_c["editable"], false);
        assert_eq!(scoped_c["steps"].as_array().expect("steps").len(), 1);
        assert_eq!(scoped_c["steps"][0]["id"], "wi-c");

        let (status, err_c) = bench
            .call(
                "mobile:standard",
                Some(&std_tok),
                Method::PATCH,
                &path_c,
                Some(&json!({ "steps": [] })),
            )
            .await;
        assert_eq!(status, StatusCode::FORBIDDEN, "{err_c}");
        assert_eq!(err_c["error"]["code"], "flow_contains_out_of_scope_steps");
        assert!(!err_c.to_string().contains(&foreign_child.id));

        let (status, owner_c) = bench.call(OWNER, None, Method::GET, &path_c, None).await;
        assert_eq!(status, StatusCode::OK, "{owner_c}");
        assert_eq!(owner_c["steps"].as_array().expect("steps").len(), 2);
    }

    #[tokio::test]
    async fn session_flow_http_blocks_unicode_whitespace_and_control_char_foreign_collisions() {
        let manual = json!({
            "id": "step-safe",
            "label": "안전 단계",
            "status": "active",
            "ownerKind": "human",
            "ownerName": "나",
            "providerId": null
        });
        let colliding = vec![
            ("delegation--2", "충돌 위임"),
            ("child:-2", "충돌 자식"),
            ("delegation- -2", "공백 충돌 위임"),
        ];

        for foreign_blank_id in ["\u{3000}", "\u{00A0}", "\u{0007}"] {
            let bench = Bench::new();
            let path_a = format!("/api/sessions/{}/flow", bench.session_a);
            bench
                .db
                .create_session(
                    &json!({ "id": foreign_blank_id, "projectId": bench.project_b, "role": "worker", "provider": "codex" }),
                    af_desk_db::UsageInitiatorKind::Owner,
                )
                .expect("foreign invisible session");
            bench
                .db
                .create_session(
                    &json!({ "id": "-2", "projectId": bench.project_a, "role": "worker", "provider": "codex" }),
                    af_desk_db::UsageInitiatorKind::Owner,
                )
                .expect("allowed dash two session");

            bench
                .db
                .handle()
                .with_conn(|conn| {
                    let mut rows: Vec<Value> = colliding
                        .iter()
                        .map(|(id, label)| {
                            json!({
                                "id": id,
                                "label": label,
                                "status": "pending",
                                "ownerKind": "provider",
                                "ownerName": "codex",
                                "providerId": "codex"
                            })
                        })
                        .collect();
                    rows.push(manual.clone());
                    conn.execute(
                        "INSERT INTO session_flows (session_id, steps_json)
                         VALUES (?1, ?2)
                         ON CONFLICT(session_id) DO UPDATE SET steps_json = excluded.steps_json",
                        af_desk_db::rusqlite::params![
                            &bench.session_a,
                            &serde_json::to_string(&rows)?
                        ],
                    )?;
                    Ok(())
                })
                .expect("seed raw colliding steps");

            let std_tok = bench.pair_mobile("mobile:standard", vec![bench.project_a.clone()]);
            let (status, scoped) = bench
                .call(
                    "mobile:standard",
                    Some(&std_tok),
                    Method::GET,
                    &path_a,
                    None,
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{foreign_blank_id:?}: {scoped}");
            assert_eq!(scoped["editable"], false, "{foreign_blank_id:?}: {scoped}");
            assert_eq!(scoped["steps"], json!([manual]));

            let (status, cleared) = bench
                .call(
                    OWNER,
                    None,
                    Method::PATCH,
                    &path_a,
                    Some(&json!({ "steps": [] })),
                )
                .await;
            assert_eq!(status, StatusCode::OK, "{cleared}");

            for (step_id, label) in &colliding {
                let (status, err) = bench
                    .call(
                        "mobile:standard",
                        Some(&std_tok),
                        Method::PATCH,
                        &path_a,
                        Some(&json!({
                            "steps": [{
                                "id": step_id,
                                "label": label,
                                "status": "pending",
                                "ownerKind": "provider",
                                "ownerName": "codex",
                                "providerId": "codex"
                            }]
                        })),
                    )
                    .await;
                assert_eq!(
                    status,
                    StatusCode::FORBIDDEN,
                    "{foreign_blank_id:?} {step_id}: {err}"
                );
                assert_eq!(err["error"]["code"], "flow_step_out_of_scope");
            }
        }
    }

    #[tokio::test]
    async fn session_flow_http_allows_dash_two_when_no_blank_foreign_session_exists() {
        let bench = Bench::new();
        let path_a = format!("/api/sessions/{}/flow", bench.session_a);
        bench
            .db
            .create_session(
                &json!({ "id": "normal-foreign", "projectId": bench.project_b, "role": "worker", "provider": "codex" }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("normal foreign");
        bench
            .db
            .create_session(
                &json!({ "id": "-2", "projectId": bench.project_a, "role": "worker", "provider": "codex" }),
                af_desk_db::UsageInitiatorKind::Owner,
            )
            .expect("allowed dash two");

        let steps = json!([
            {
                "id": "delegation--2",
                "label": "허용 위임",
                "status": "pending",
                "ownerKind": "provider",
                "ownerName": "codex",
                "providerId": "codex"
            },
            {
                "id": "child:-2",
                "label": "허용 자식",
                "status": "active",
                "ownerKind": "provider",
                "ownerName": "codex",
                "providerId": "codex"
            }
        ]);
        let std_tok = bench.pair_mobile("mobile:standard", vec![bench.project_a.clone()]);
        let (status, saved) = bench
            .call(
                "mobile:standard",
                Some(&std_tok),
                Method::PATCH,
                &path_a,
                Some(&json!({ "steps": steps })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{saved}");
        assert_eq!(saved["editable"], true);
        assert_eq!(saved["steps"], steps);

        let (status, fetched) = bench
            .call(
                "mobile:standard",
                Some(&std_tok),
                Method::GET,
                &path_a,
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{fetched}");
        assert_eq!(fetched["editable"], true);
        assert_eq!(fetched["steps"], steps);
    }

    #[tokio::test]
    async fn session_flow_http_allows_distinct_64_char_boundary_ids_and_blocks_real_truncation() {
        let bench = Bench::new();
        let path_a = format!("/api/sessions/{}/flow", bench.session_a);
        let p_deleg = "a".repeat(52);
        let p_child = "a".repeat(57);
        let p_deleg_trunc = "a".repeat(53);
        let p_child_trunc = "a".repeat(58);
        let allowed_deleg_space = format!(" {p_deleg}");
        let allowed_child_space = format!(" {p_child}");

        for sid in [
            allowed_deleg_space.as_str(),
            p_deleg.as_str(),
            allowed_child_space.as_str(),
            p_child.as_str(),
        ] {
            bench
                .db
                .create_session(
                    &json!({ "id": sid, "projectId": bench.project_a, "role": "worker", "provider": "codex" }),
                    af_desk_db::UsageInitiatorKind::Owner,
                )
                .expect("allowed boundary session");
        }
        for sid in [
            format!("{p_deleg}b"),
            format!("{p_child}b"),
            format!("{p_deleg_trunc}b"),
            format!("{p_child_trunc}b"),
        ] {
            bench
                .db
                .create_session(
                    &json!({ "id": sid, "projectId": bench.project_b, "role": "worker", "provider": "codex" }),
                    af_desk_db::UsageInitiatorKind::Owner,
                )
                .expect("foreign boundary session");
        }

        let allowed_steps = json!([
            {
                "id": format!("delegation-{allowed_deleg_space}"),
                "label": "허용 공백 위임",
                "status": "pending",
                "ownerKind": "provider",
                "ownerName": "codex",
                "providerId": "codex"
            },
            {
                "id": format!("delegation-{p_deleg}"),
                "label": "허용 63자 위임",
                "status": "pending",
                "ownerKind": "provider",
                "ownerName": "codex",
                "providerId": "codex"
            },
            {
                "id": format!("child:{allowed_child_space}"),
                "label": "허용 공백 자식",
                "status": "active",
                "ownerKind": "provider",
                "ownerName": "codex",
                "providerId": "codex"
            },
            {
                "id": format!("child:{p_child}"),
                "label": "허용 63자 자식",
                "status": "active",
                "ownerKind": "provider",
                "ownerName": "codex",
                "providerId": "codex"
            }
        ]);
        let std_tok = bench.pair_mobile("mobile:standard", vec![bench.project_a.clone()]);
        let (status, saved) = bench
            .call(
                "mobile:standard",
                Some(&std_tok),
                Method::PATCH,
                &path_a,
                Some(&json!({ "steps": allowed_steps })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{saved}");
        assert_eq!(saved["editable"], true);
        assert_eq!(saved["steps"], allowed_steps);

        let (status, fetched) = bench
            .call(
                "mobile:standard",
                Some(&std_tok),
                Method::GET,
                &path_a,
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{fetched}");
        assert_eq!(fetched["editable"], true);
        assert_eq!(fetched["steps"], allowed_steps);

        let blocked = [
            (format!("delegation-{p_deleg_trunc}"), "절단 위임"),
            (format!("delegation-{}-2", "a".repeat(51)), "중복 절단 위임"),
            (format!("child:{p_child_trunc}"), "절단 자식"),
            (format!("child:{}-2", "a".repeat(56)), "중복 절단 자식"),
        ];
        let manual = json!({
            "id": "step-safe",
            "label": "안전 단계",
            "status": "active",
            "ownerKind": "human",
            "ownerName": "나",
            "providerId": null
        });
        bench
            .db
            .handle()
            .with_conn(|conn| {
                let mut rows: Vec<Value> = blocked
                    .iter()
                    .map(|(id, label)| {
                        json!({
                            "id": id,
                            "label": label,
                            "status": "pending",
                            "ownerKind": "provider",
                            "ownerName": "codex",
                            "providerId": "codex"
                        })
                    })
                    .collect();
                rows.push(manual.clone());
                conn.execute(
                    "INSERT INTO session_flows (session_id, steps_json)
                     VALUES (?1, ?2)
                     ON CONFLICT(session_id) DO UPDATE SET steps_json = excluded.steps_json",
                    af_desk_db::rusqlite::params![&bench.session_a, &serde_json::to_string(&rows)?],
                )?;
                Ok(())
            })
            .expect("seed truncation collisions");

        let (status, scoped) = bench
            .call(
                "mobile:standard",
                Some(&std_tok),
                Method::GET,
                &path_a,
                None,
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{scoped}");
        assert_eq!(scoped["editable"], false);
        assert_eq!(scoped["steps"], json!([manual]));

        let (status, cleared) = bench
            .call(
                OWNER,
                None,
                Method::PATCH,
                &path_a,
                Some(&json!({ "steps": [] })),
            )
            .await;
        assert_eq!(status, StatusCode::OK, "{cleared}");

        for (step_id, label) in &blocked {
            let (status, err) = bench
                .call(
                    "mobile:standard",
                    Some(&std_tok),
                    Method::PATCH,
                    &path_a,
                    Some(&json!({
                        "steps": [{
                            "id": step_id,
                            "label": label,
                            "status": "pending",
                            "ownerKind": "provider",
                            "ownerName": "codex",
                            "providerId": "codex"
                        }]
                    })),
                )
                .await;
            assert_eq!(status, StatusCode::FORBIDDEN, "{step_id}: {err}");
            assert_eq!(err["error"]["code"], "flow_step_out_of_scope");
        }
    }
}
