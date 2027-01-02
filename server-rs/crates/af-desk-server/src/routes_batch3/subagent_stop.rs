use std::sync::{Arc, Weak};

use af_desk_db::rusqlite::OptionalExtension;
use af_desk_db::{DbError, DeskDb, SubagentStopRecord, SubagentStopState};
use bytes::Bytes;
use http::{Method, Response, StatusCode};
use http_body_util::Full;
use serde::Deserialize;
use serde_json::json;

use crate::approved_recall::{RecallProjectScope, RecallScope};
use crate::auth::IngressMode;
use crate::batch2_state::Batch2State;
use crate::features::read_api::registry::Registry;
use crate::http_primitives::run_db;
use crate::routes_batch3::Batch3Context;
use crate::routes_wave0::{json_error_opts, json_response_opts};
use crate::ssh_attach::SshAttachManager;
use crate::subagent_control::{
    ActiveGenerationMeta, PrincipalKey, ReserveStopInput, ReserveStopOutcome, StopTaskWireOutcome,
    SubagentControlCoordinator, SubagentTargetBinding, WinningGrantCheck,
};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct StopRequest {
    item_id: String,
    control_id: String,
}

pub fn parent_id<'a>(method: &Method, path: &'a str) -> Option<&'a str> {
    let id = path
        .strip_prefix("/api/sessions/")?
        .strip_suffix("/subagents/stop")?;
    (*method == Method::POST && !id.is_empty() && !id.contains('/')).then_some(id)
}

const NOT_FOUND: (StatusCode, &str) = (StatusCode::NOT_FOUND, "subagent_not_found");
const INVALID: (StatusCode, &str) = (StatusCode::BAD_REQUEST, "invalid_request");
const FORBIDDEN: (StatusCode, &str) = (StatusCode::FORBIDDEN, "forbidden");
const STALE: (StatusCode, &str) = (StatusCode::CONFLICT, "subagent_stale");
const NOT_CONTROLLABLE: (StatusCode, &str) = (StatusCode::CONFLICT, "subagent_not_controllable");
const RUNNER_UNAVAILABLE: (StatusCode, &str) =
    (StatusCode::SERVICE_UNAVAILABLE, "runner_unavailable");
const DB_ERROR: (StatusCode, &str) = (StatusCode::INTERNAL_SERVER_ERROR, "database_error");
const UNAUTHORIZED: (StatusCode, &str) = (StatusCode::UNAUTHORIZED, "unauthorized");

struct VerifiedTarget {
    binding: SubagentTargetBinding,
    control_id: String,
    persisted_stop: Option<SubagentStopRecord>,
}

enum TargetInspection {
    Denied((StatusCode, &'static str)),
    Verified(Box<VerifiedTarget>),
}

fn inspect_target_on_db(
    db: &DeskDb,
    parent: &str,
    scope: &RecallProjectScope,
    writable_body: Option<&[u8]>,
    active_gen: Option<&ActiveGenerationMeta>,
) -> Result<TargetInspection, DbError> {
    let session = db.get_session(parent)?;
    if session.wire_role().is_none()
        || !scope.allows(session.project_id.as_deref(), &Registry::aliases(db)?)
    {
        return Ok(TargetInspection::Denied(NOT_FOUND));
    }
    let Some(body) = writable_body else {
        return Ok(TargetInspection::Denied(FORBIDDEN));
    };
    if session.archived_at.is_some()
        || session.status == "archived"
        || session
            .project_id
            .as_deref()
            .map(|id| db.get_project(id))
            .transpose()?
            .is_some_and(|p| p.archived_at.is_some())
        || db.data_dir().is_none_or(|dir| {
            crate::session_runner::effective_session_autonomy_on_db(db, dir, &session)
                == "read_only"
        })
    {
        return Ok(TargetInspection::Denied(FORBIDDEN));
    }
    let Ok(request) = serde_json::from_slice::<StopRequest>(body) else {
        return Ok(TargetInspection::Denied(INVALID));
    };
    if !body.trim_ascii_start().starts_with(b"{")
        || request.item_id.trim().is_empty()
        || request.control_id.trim().is_empty()
        || request.control_id.trim() != request.control_id
    {
        return Ok(TargetInspection::Denied(INVALID));
    }
    let item_row: Option<(String, String, Option<String>, bool)> = db.with_conn(|conn| {
        Ok(conn
            .query_row(
                "SELECT i.thread_id, i.turn_id, json_extract(i.data, '$.childThreadId'),
                        i.status = 'in_progress' AND EXISTS (
                            SELECT 1 FROM threads child
                            WHERE child.session_id = i.session_id
                              AND child.id = json_extract(i.data, '$.childThreadId')
                              AND child.parent_thread_id = i.thread_id
                              AND child.parent_item_id = i.id
                        )
                 FROM items i
                 WHERE i.session_id = ?1 AND i.id = ?2 AND i.kind = 'subagent'",
                [parent, request.item_id.as_str()],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?)
    })?;
    let Some((parent_thread_id, item_turn_id, child_thread_id, current_binding)) = item_row else {
        return Ok(TargetInspection::Denied(NOT_FOUND));
    };
    let Some(child_thread_id) = child_thread_id.filter(|s| !s.is_empty()) else {
        return Ok(TargetInspection::Denied(STALE));
    };
    if !current_binding {
        return Ok(TargetInspection::Denied(STALE));
    }
    let (turn_id, task_id, execution_gen, persisted_stop) = match active_gen {
        Some(meta) => (
            meta.turn_id.clone(),
            meta.task_id.clone(),
            meta.execution_gen,
            db.get_subagent_stop_request_for_generation(
                parent,
                &request.item_id,
                &meta.turn_id,
                &meta.task_id,
            )?,
        ),
        None => (
            item_turn_id,
            String::new(),
            0,
            db.get_subagent_stop_request(parent, &request.item_id)?,
        ),
    };
    Ok(TargetInspection::Verified(Box::new(VerifiedTarget {
        binding: SubagentTargetBinding {
            project_id: session.project_id,
            session_id: session.id,
            parent_thread_id,
            turn_id,
            item_id: request.item_id,
            child_thread_id,
            provider: session.provider,
            task_id,
            execution_gen,
        },
        control_id: request.control_id,
        persisted_stop,
    })))
}

fn error_response(
    status: StatusCode,
    code: &str,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Response<Full<Bytes>> {
    json_error_opts(
        status,
        code,
        "Cannot stop this subagent.",
        csp_host,
        skip_csp,
    )
}

fn accepted_response(
    state: SubagentStopState,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Response<Full<Bytes>> {
    let wire_status = match state {
        SubagentStopState::Requested => "requested",
        SubagentStopState::InFlight | SubagentStopState::Unknown => "unknown",
    };
    json_response_opts(
        StatusCode::ACCEPTED,
        &json!({ "status": wire_status }),
        csp_host,
        skip_csp,
    )
}

struct LiveCallerAuth {
    principal: Option<PrincipalKey>,
    scope: RecallProjectScope,
    writable: bool,
}

#[derive(Clone)]
struct CallerCredentials {
    b2: Arc<Batch2State>,
    attach: Option<Weak<SshAttachManager>>,
    ingress_mode: IngressMode,
    actor: String,
    bearer_token: Option<String>,
    caller_connection_id: Option<String>,
    csp_host: Option<String>,
    skip_csp: bool,
}

impl CallerCredentials {
    pub fn resolve(&self) -> Result<LiveCallerAuth, Box<Response<Full<Bytes>>>> {
        let scope = match crate::mobile_project_guard::ingress_session_scope(
            &self.ingress_mode,
            &self.actor,
            self.bearer_token.as_deref(),
            |token| self.b2.verify_cds_token(token),
        ) {
            Ok(scope) => scope,
            Err(err) => {
                return Err(Box::new(
                    err.into_response(self.csp_host.as_deref(), self.skip_csp),
                ));
            }
        };
        if self.actor == crate::http_primitives::SCOPE_MOBILE_STANDARD {
            let Some(verified) = self
                .bearer_token
                .as_deref()
                .and_then(|token| self.b2.verify_cds_token(token))
                .filter(|sess| sess.scope == crate::http_primitives::SCOPE_MOBILE_STANDARD)
            else {
                return Err(Box::new(error_response(
                    UNAUTHORIZED.0,
                    UNAUTHORIZED.1,
                    self.csp_host.as_deref(),
                    self.skip_csp,
                )));
            };
            return Ok(LiveCallerAuth {
                principal: Some(PrincipalKey::Mobile(verified.session_id)),
                scope,
                writable: true,
            });
        }
        if self.actor == crate::http_primitives::SCOPE_MOBILE_READONLY {
            return Ok(LiveCallerAuth {
                principal: None,
                scope,
                writable: false,
            });
        }
        if let IngressMode::SshAttach { .. } = self.ingress_mode {
            let Some(attach_id) = self.actor.strip_prefix("ssh_attach:") else {
                return Err(Box::new(error_response(
                    UNAUTHORIZED.0,
                    UNAUTHORIZED.1,
                    self.csp_host.as_deref(),
                    self.skip_csp,
                )));
            };
            let active = self
                .attach
                .as_ref()
                .and_then(Weak::upgrade)
                .and_then(|mgr| mgr.session_subscription(attach_id))
                .is_some_and(|sub| sub.is_active());
            if !active {
                return Err(Box::new(error_response(
                    UNAUTHORIZED.0,
                    UNAUTHORIZED.1,
                    self.csp_host.as_deref(),
                    self.skip_csp,
                )));
            }
            return Ok(LiveCallerAuth {
                principal: Some(PrincipalKey::Attach(attach_id.to_string())),
                scope,
                writable: true,
            });
        }
        if crate::http_primitives::is_owner_approval_actor(&self.actor) {
            return Ok(LiveCallerAuth {
                principal: Some(PrincipalKey::Local),
                scope,
                writable: true,
            });
        }
        Ok(LiveCallerAuth {
            principal: None,
            scope,
            writable: false,
        })
    }
}

async fn run_target_inspection(
    db: &Arc<DeskDb>,
    parent: &str,
    scope: RecallProjectScope,
    body: Option<Vec<u8>>,
    active_gen: Option<ActiveGenerationMeta>,
) -> Result<TargetInspection, (StatusCode, &'static str)> {
    let parent = parent.to_owned();
    match run_db(db, move |d| {
        inspect_target_on_db(d, &parent, &scope, body.as_deref(), active_gen.as_ref())
    })
    .await
    {
        Ok(res) => Ok(res),
        Err(DbError::NotFound { .. }) => Err(NOT_FOUND),
        Err(_) => Err(DB_ERROR),
    }
}

enum CriticalSectionOutcome {
    Immediate(Box<Response<Full<Bytes>>>),
    AwaitOutcome(tokio::sync::watch::Receiver<Option<SubagentStopState>>),
}

async fn execute_stop_critical_section(
    db: Arc<DeskDb>,
    coordinator: Arc<SubagentControlCoordinator>,
    creds: CallerCredentials,
    parent: String,
    item_id_for_lock: String,
    body: Vec<u8>,
) -> CriticalSectionOutcome {
    let child_lock = coordinator.child_lock(&parent, &item_id_for_lock);
    let guard = child_lock.lock_owned().await;

    let csp_host = creds.csp_host.as_deref();
    let skip_csp = creds.skip_csp;

    let active_gen = coordinator.current_generation_meta(&parent, &item_id_for_lock);
    let atomic_db = Arc::clone(&db);
    let atomic_coord = Arc::clone(&coordinator);
    let atomic_creds = creds.clone();
    let atomic_parent = parent.clone();
    let atomic_body = body.clone();

    enum AtomicDecision {
        Immediate(Box<Response<Full<Bytes>>>),
        DuplicateInFlight {
            rx: Option<tokio::sync::watch::Receiver<Option<SubagentStopState>>>,
            turn_id: String,
            task_id: String,
        },
        Reserved {
            item_id: String,
            dispatch: crate::subagent_control::ReservedStopDispatch,
        },
    }

    let decision = tokio::task::spawn_blocking(move || {
        atomic_creds.b2.with_remote_access_lock(|| {
            let caller = match atomic_creds.resolve() {
                Ok(c) => c,
                Err(resp) => return AtomicDecision::Immediate(resp),
            };
            let Some(principal) = caller.principal else {
                return AtomicDecision::Immediate(Box::new(error_response(
                    FORBIDDEN.0,
                    FORBIDDEN.1,
                    atomic_creds.csp_host.as_deref(),
                    atomic_creds.skip_csp,
                )));
            };
            let inspected = match inspect_target_on_db(
                &atomic_db,
                &atomic_parent,
                &caller.scope,
                caller.writable.then_some(atomic_body.as_slice()),
                active_gen.as_ref(),
            ) {
                Ok(TargetInspection::Verified(v)) => *v,
                Ok(TargetInspection::Denied((status, code))) => {
                    return AtomicDecision::Immediate(Box::new(error_response(
                        status,
                        code,
                        atomic_creds.csp_host.as_deref(),
                        atomic_creds.skip_csp,
                    )));
                }
                Err(DbError::NotFound { .. }) => {
                    return AtomicDecision::Immediate(Box::new(error_response(
                        NOT_FOUND.0,
                        NOT_FOUND.1,
                        atomic_creds.csp_host.as_deref(),
                        atomic_creds.skip_csp,
                    )));
                }
                Err(_) => {
                    return AtomicDecision::Immediate(Box::new(error_response(
                        DB_ERROR.0,
                        DB_ERROR.1,
                        atomic_creds.csp_host.as_deref(),
                        atomic_creds.skip_csp,
                    )));
                }
            };

            let provider_supported = provider_allows_subagent_stop(
                &inspected.binding.provider,
                atomic_coord.is_turn_version_supported(&atomic_parent, &inspected.binding.turn_id),
                inspected.persisted_stop.is_some(),
            );
            if !provider_supported {
                return AtomicDecision::Immediate(Box::new(error_response(
                    NOT_CONTROLLABLE.0,
                    NOT_CONTROLLABLE.1,
                    atomic_creds.csp_host.as_deref(),
                    atomic_creds.skip_csp,
                )));
            }

            if let Some(record) = inspected.persisted_stop {
                if !atomic_coord.matches_winning_grant(WinningGrantCheck {
                    session_id: &atomic_parent,
                    item_id: &inspected.binding.item_id,
                    control_id: &inspected.control_id,
                    principal: &principal,
                    caller_connection_id: atomic_creds.caller_connection_id.as_deref(),
                    expected: &inspected.binding,
                    expected_sha256: &record.control_id_sha256,
                }) {
                    return AtomicDecision::Immediate(Box::new(error_response(
                        STALE.0,
                        STALE.1,
                        atomic_creds.csp_host.as_deref(),
                        atomic_creds.skip_csp,
                    )));
                }
                if record.state == SubagentStopState::InFlight {
                    let rx =
                        atomic_coord.in_flight_receiver(&atomic_parent, &inspected.binding.item_id);
                    return AtomicDecision::DuplicateInFlight {
                        rx,
                        turn_id: record.turn_id,
                        task_id: record.task_id,
                    };
                }
                return AtomicDecision::Immediate(Box::new(accepted_response(
                    record.state,
                    atomic_creds.csp_host.as_deref(),
                    atomic_creds.skip_csp,
                )));
            }

            match atomic_coord.reserve_and_persist_stop(ReserveStopInput {
                db: &atomic_db,
                principal: &principal,
                caller_connection_id: atomic_creds.caller_connection_id.as_deref(),
                control_id: &inspected.control_id,
                binding: &inspected.binding,
            }) {
                ReserveStopOutcome::Reserved(dispatch) => AtomicDecision::Reserved {
                    item_id: inspected.binding.item_id,
                    dispatch,
                },
                ReserveStopOutcome::Stale => AtomicDecision::Immediate(Box::new(error_response(
                    STALE.0,
                    STALE.1,
                    atomic_creds.csp_host.as_deref(),
                    atomic_creds.skip_csp,
                ))),
                ReserveStopOutcome::NotFound => {
                    AtomicDecision::Immediate(Box::new(error_response(
                        NOT_FOUND.0,
                        NOT_FOUND.1,
                        atomic_creds.csp_host.as_deref(),
                        atomic_creds.skip_csp,
                    )))
                }
                ReserveStopOutcome::NotControllable => {
                    AtomicDecision::Immediate(Box::new(error_response(
                        NOT_CONTROLLABLE.0,
                        NOT_CONTROLLABLE.1,
                        atomic_creds.csp_host.as_deref(),
                        atomic_creds.skip_csp,
                    )))
                }
                ReserveStopOutcome::RunnerUnavailable => {
                    AtomicDecision::Immediate(Box::new(error_response(
                        RUNNER_UNAVAILABLE.0,
                        RUNNER_UNAVAILABLE.1,
                        atomic_creds.csp_host.as_deref(),
                        atomic_creds.skip_csp,
                    )))
                }
                ReserveStopOutcome::DatabaseError => {
                    AtomicDecision::Immediate(Box::new(error_response(
                        DB_ERROR.0,
                        DB_ERROR.1,
                        atomic_creds.csp_host.as_deref(),
                        atomic_creds.skip_csp,
                    )))
                }
            }
        })
    })
    .await;

    let decision = match decision {
        Ok(d) => d,
        Err(_) => {
            return CriticalSectionOutcome::Immediate(Box::new(error_response(
                DB_ERROR.0, DB_ERROR.1, csp_host, skip_csp,
            )));
        }
    };

    match decision {
        AtomicDecision::Immediate(resp) => {
            drop(guard);
            CriticalSectionOutcome::Immediate(resp)
        }
        AtomicDecision::DuplicateInFlight {
            rx,
            turn_id,
            task_id,
        } => {
            drop(guard);
            let settled = if let Some(mut receiver) = rx {
                let waited = receiver
                    .wait_for(|v| v.is_some())
                    .await
                    .ok()
                    .and_then(|v| *v);
                if let Some(state) = waited {
                    state
                } else {
                    read_settled_stop_state(&db, &parent, &item_id_for_lock, &turn_id, &task_id)
                        .await
                }
            } else {
                read_settled_stop_state(&db, &parent, &item_id_for_lock, &turn_id, &task_id).await
            };
            CriticalSectionOutcome::Immediate(Box::new(accepted_response(
                settled, csp_host, skip_csp,
            )))
        }
        AtomicDecision::Reserved { item_id, dispatch } => {
            let timeout = coordinator.response_timeout();
            let dispatch_res =
                dispatch
                    .channel
                    .dispatch(dispatch.request_id.clone(), dispatch.task_id, timeout);
            let settle_db = Arc::clone(&db);
            let settle_coord = Arc::clone(&coordinator);
            let settle_sid = parent;
            let settle_iid = item_id;
            let req_id = dispatch.request_id;
            let outcome_tx = dispatch.outcome_tx;
            let outcome_rx = dispatch.outcome_rx;
            tokio::spawn(async move {
                let raw_state = match dispatch_res {
                    Ok(reply_rx) => match tokio::time::timeout(timeout, reply_rx).await {
                        Ok(Ok(StopTaskWireOutcome::Success)) => SubagentStopState::Requested,
                        Ok(Ok(
                            StopTaskWireOutcome::AlreadyFinished
                            | StopTaskWireOutcome::NotFound
                            | StopTaskWireOutcome::Error
                            | StopTaskWireOutcome::Disconnected,
                        ))
                        | Ok(Err(_))
                        | Err(_) => SubagentStopState::Unknown,
                    },
                    Err(_) => SubagentStopState::Unknown,
                };
                let sid_for_db = settle_sid.clone();
                let iid_for_db = settle_iid.clone();
                let settled_ok = run_db(&settle_db, move |d| {
                    d.settle_subagent_stop_request(&sid_for_db, &iid_for_db, &req_id, raw_state)
                })
                .await
                .unwrap_or(false);
                let final_state = if raw_state == SubagentStopState::Requested && settled_ok {
                    SubagentStopState::Requested
                } else {
                    SubagentStopState::Unknown
                };
                let _ = outcome_tx.send(Some(final_state));
                settle_coord.clear_in_flight_watcher(&settle_sid, &settle_iid);
            });
            drop(guard);
            CriticalSectionOutcome::AwaitOutcome(outcome_rx)
        }
    }
}

async fn read_settled_stop_state(
    db: &Arc<DeskDb>,
    session_id: &str,
    item_id: &str,
    turn_id: &str,
    task_id: &str,
) -> SubagentStopState {
    let sid = session_id.to_owned();
    let iid = item_id.to_owned();
    let tid = turn_id.to_owned();
    let task = task_id.to_owned();
    run_db(db, move |d| {
        d.get_subagent_stop_request_for_generation(&sid, &iid, &tid, &task)
    })
    .await
    .ok()
    .flatten()
    .map(|r| r.state)
    .unwrap_or(SubagentStopState::Unknown)
}

pub(crate) async fn handle(parent: &str, ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    let creds = CallerCredentials {
        b2: Arc::clone(ctx.b2),
        attach: ctx.state.bot.room_attach.get().cloned(),
        ingress_mode: ctx.ingress_mode.clone(),
        actor: ctx.actor.to_string(),
        bearer_token: ctx.bearer_token.map(ToString::to_string),
        caller_connection_id: crate::subagent_control::current_request_connection_id(),
        csp_host: ctx.csp_host.map(ToString::to_string),
        skip_csp: ctx.skip_csp,
    };
    let caller = match creds.resolve() {
        Ok(c) => c,
        Err(resp) => return *resp,
    };
    let intake = match run_target_inspection(
        ctx.db,
        parent,
        caller.scope,
        caller.writable.then(|| ctx.body.to_vec()),
        None,
    )
    .await
    {
        Ok(TargetInspection::Verified(v)) => *v,
        Ok(TargetInspection::Denied((status, code))) => {
            return error_response(status, code, ctx.csp_host, ctx.skip_csp);
        }
        Err((status, code)) => return error_response(status, code, ctx.csp_host, ctx.skip_csp),
    };

    let (reply_tx, reply_rx) = tokio::sync::oneshot::channel();
    let db = Arc::clone(ctx.db);
    let coordinator = Arc::clone(&ctx.state.session.subagent_control);
    let owned_parent = parent.to_owned();
    let owned_item_id = intake.binding.item_id;
    let owned_body = ctx.body.to_vec();
    tokio::spawn(async move {
        let outcome = execute_stop_critical_section(
            db,
            coordinator,
            creds,
            owned_parent,
            owned_item_id,
            owned_body,
        )
        .await;
        let _ = reply_tx.send(outcome);
    });

    match reply_rx.await {
        Ok(CriticalSectionOutcome::Immediate(resp)) => *resp,
        Ok(CriticalSectionOutcome::AwaitOutcome(mut outcome_rx)) => {
            let settled = outcome_rx
                .wait_for(|v| v.is_some())
                .await
                .ok()
                .and_then(|v| *v)
                .unwrap_or(SubagentStopState::Unknown);
            accepted_response(settled, ctx.csp_host, ctx.skip_csp)
        }
        Err(_) => error_response(DB_ERROR.0, DB_ERROR.1, ctx.csp_host, ctx.skip_csp),
    }
}

fn provider_allows_subagent_stop(
    provider: &str,
    turn_supported: bool,
    has_persisted: bool,
) -> bool {
    crate::providers::feature_flags::supports_subagent_stop(provider)
        && (turn_supported || has_persisted)
}

pub async fn reject(
    db: &Arc<DeskDb>,
    parent: &str,
    scope: RecallScope,
    writable_body: Option<&[u8]>,
    csp_host: Option<&str>,
    skip_csp: bool,
) -> Response<Full<Bytes>> {
    let scope = match scope {
        Ok(scope) => scope,
        Err(err) => return err.into_response(csp_host, skip_csp),
    };
    let (status, code) =
        match run_target_inspection(db, parent, scope, writable_body.map(<[u8]>::to_vec), None)
            .await
        {
            Ok(TargetInspection::Denied(denial)) => denial,
            Ok(TargetInspection::Verified(_)) => NOT_CONTROLLABLE,
            Err(err) => err,
        };
    error_response(status, code, csp_host, skip_csp)
}

#[cfg(test)]
mod tests {
    use super::provider_allows_subagent_stop;
    use crate::providers::SupportedProvider;

    #[test]
    fn subagent_stop_gate_follows_capability_flag_for_all_providers_and_unknown() {
        for provider in SupportedProvider::ALL {
            let expected = provider.descriptor().capabilities.subagent_stop;
            assert_eq!(
                provider_allows_subagent_stop(provider.id(), true, false),
                expected,
                "{}",
                provider.id()
            );
            assert_eq!(
                provider_allows_subagent_stop(provider.id(), false, true),
                expected,
                "{}",
                provider.id()
            );
            assert!(
                !provider_allows_subagent_stop(provider.id(), false, false),
                "{}",
                provider.id()
            );
        }
        assert!(!provider_allows_subagent_stop("newcli", true, false));
        assert!(!provider_allows_subagent_stop("newcli", false, true));
    }
}
