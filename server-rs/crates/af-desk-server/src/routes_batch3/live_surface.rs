use af_desk_db::{DbError, DeskDb};
use af_protocol::live_surface::{
    CreateLiveSurfaceRequest, LIVE_SURFACE_ERROR_FORBIDDEN, LIVE_SURFACE_ERROR_INVALID_INPUT,
    LiveSurfaceKind,
};
use bytes::Bytes;
use http::header::ORIGIN;
use http::{HeaderMap, Method, Response, StatusCode};
use http_body_util::Full;
use serde_json::json;

use crate::auth::IngressMode;
use crate::batch1_context::db_error_response;
use crate::capability::{
    Capability, ProbeCtx, State as CapState, capability_state, unavailable_response,
    unavailable_response_with_message,
};
use crate::features::browser_live::LiveBrowserManager;
use crate::features::live_surface_bridges::{ios, validate};
use crate::features::read_api::registry::Registry;
use crate::http_primitives::run_db;
use crate::live_surface_sessions::{
    LIVE_SURFACE_ERROR_IN_USE, LIVE_SURFACE_IN_USE_MESSAGE,
    LIVE_SURFACE_READONLY_FORBIDDEN_MESSAGE, LiveSurfaceError, TicketBinding,
};
use crate::mobile_project_scope::session_in_scope;
use crate::qa_browser::{QaError, mobile as qa_mobile};
use crate::qa_tooling;
use std::sync::Arc;

use crate::routes_batch3::{Batch3Context, Batch3State, request_read_scope};
use crate::routes_wave0::{json_error_opts, json_response_opts};

pub async fn cleanup_session_detached(
    state: &Arc<Batch3State>,
    session_id: &str,
    reason_code: &'static str,
    message: &'static str,
) {
    let state = Arc::clone(state);
    let sid = session_id.to_owned();
    let task = tokio::spawn(async move {
        state
            .live_surfaces
            .cleanup_session_async(&sid, reason_code, message)
            .await;
        if let Some(browser) = state.live_browser() {
            browser.close_workbench_session_if_open(&sid).await;
        }
    });
    let _ = task.await;
}

impl crate::features::af_cli::context::ProjectArchiveCleanup for Batch3State {
    fn cleanup_archived_project<'a>(
        &'a self,
        db: Arc<DeskDb>,
        project_id: String,
        pre_sids: Vec<String>,
    ) -> crate::features::af_cli::context::ProjectArchiveCleanupFuture<'a> {
        let session = Arc::clone(&self.session);
        let live_surfaces = Arc::clone(&self.live_surfaces);
        let live_browser = self.live_browser();
        Box::pin(async move {
            let task = tokio::spawn(async move {
                let mut all_sids = pre_sids;
                let pid_query = project_id.clone();
                match run_db(&db, move |db| {
                    Ok(db
                        .list_sessions(Some(&pid_query), None, None, true)?
                        .into_iter()
                        .map(|s| s.id)
                        .collect::<Vec<_>>())
                })
                .await
                {
                    Ok(post_sids) => all_sids.extend(post_sids),
                    Err(err) => {
                        eprintln!(
                            "project archive: failed to post-list sessions for {project_id}: {err}"
                        );
                    }
                }
                all_sids.sort();
                all_sids.dedup();
                for sid in all_sids {
                    let lock = session.session_lock(&sid);
                    let _guard = lock.lock().await;
                    live_surfaces
                        .cleanup_session_async(
                            &sid,
                            "project_archived",
                            "Project archived; live surface closed.",
                        )
                        .await;
                    if let Some(ref browser) = live_browser {
                        browser.close_workbench_session_if_open(&sid).await;
                    }
                }
            });
            let _ = task.await;
        })
    }
}

pub async fn handle(
    method: &Method,
    trimmed_path: &str,
    headers: Option<&HeaderMap>,
    ctx: &Batch3Context<'_>,
) -> Option<Response<Full<Bytes>>> {
    if let Some(rest) = trimmed_path.strip_prefix("/sessions/")
        && let Some(session_id) = rest.strip_suffix("/live-surfaces")
        && !session_id.is_empty()
        && !session_id.contains('/')
    {
        return match *method {
            Method::GET | Method::HEAD => Some(handle_list(session_id, ctx).await),
            Method::POST => Some(handle_create(session_id, ctx).await),
            _ => None,
        };
    }

    let rest = trimmed_path.strip_prefix("/live-surfaces/")?;
    if let Some(surface_id) = rest.strip_suffix("/ticket") {
        if !surface_id.is_empty() && !surface_id.contains('/') && *method == Method::POST {
            return Some(handle_issue_ticket(surface_id, headers, ctx).await);
        }
        return None;
    }
    if !rest.is_empty() && !rest.contains('/') {
        return match *method {
            Method::GET | Method::HEAD => Some(handle_get(rest, ctx).await),
            Method::DELETE => Some(handle_delete(rest, ctx).await),
            _ => None,
        };
    }
    None
}

fn is_valid_id(raw: &str) -> bool {
    !raw.is_empty()
        && raw.len() <= 128
        && raw
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b':'))
}

fn caller_can_control(actor: &str) -> bool {
    actor != "mobile:readonly"
}

fn readonly_forbidden(ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    ctx.err(
        StatusCode::FORBIDDEN,
        LIVE_SURFACE_ERROR_FORBIDDEN,
        LIVE_SURFACE_READONLY_FORBIDDEN_MESSAGE,
    )
}

fn live_surface_error_response(
    err: LiveSurfaceError,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    json_error_opts(
        err.status,
        err.code,
        &err.message,
        ctx.csp_host,
        ctx.skip_csp,
    )
}

fn qa_error_response(err: QaError, ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    if let Some((capability, reason)) = err.capability {
        return unavailable_response_with_message(
            capability,
            reason,
            &err.message,
            ctx.csp_host,
            ctx.skip_csp,
        );
    }
    json_error_opts(
        err.status,
        err.code,
        &err.message,
        ctx.csp_host,
        ctx.skip_csp,
    )
}

enum SessionAccess {
    Missing,
    SessionArchived,
    ProjectArchived,
    Allowed,
}

async fn check_session_accessible(
    session_id: &str,
    ctx: &Batch3Context<'_>,
) -> Result<SessionAccess, Box<Response<Full<Bytes>>>> {
    let scope = request_read_scope(ctx);
    let sid = session_id.to_string();
    let db_res = run_db(ctx.db, move |db: &DeskDb| {
        let session = match db.get_session(&sid) {
            Ok(session) => session,
            Err(DbError::NotFound { .. }) => return Ok(SessionAccess::Missing),
            Err(err) => return Err(err),
        };
        if scope.is_restricted() {
            let aliases = Registry::aliases(db)?;
            if !session_in_scope(db, &aliases, &scope, &sid)? {
                return Ok(SessionAccess::Missing);
            }
        }
        if db.is_session_or_project_archived(&sid)? {
            if session.archived_at.is_some() || session.status.eq_ignore_ascii_case("archived") {
                return Ok(SessionAccess::SessionArchived);
            }
            return Ok(SessionAccess::ProjectArchived);
        }
        Ok(SessionAccess::Allowed)
    })
    .await;
    match db_res {
        Ok(access) => Ok(access),
        Err(err) => {
            let b1 = ctx.as_batch1();
            Err(Box::new(db_error_response(err, &b1)))
        }
    }
}

fn session_not_found(session_id: &str, ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    ctx.err(
        StatusCode::NOT_FOUND,
        "session_not_found",
        &format!("No such session {session_id}"),
    )
}

async fn surface_in_caller_scope(session_id: &str, ctx: &Batch3Context<'_>) -> bool {
    let scope = request_read_scope(ctx);
    if !scope.is_restricted() {
        return true;
    }
    let sid = session_id.to_string();
    run_db(ctx.db, move |db: &DeskDb| {
        let aliases = Registry::aliases(db)?;
        session_in_scope(db, &aliases, &scope, &sid)
    })
    .await
    .unwrap_or(false)
}

async fn handle_list(session_id: &str, ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    if !is_valid_id(session_id) {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            LIVE_SURFACE_ERROR_INVALID_INPUT,
            "Invalid session identifier",
        );
    }
    match check_session_accessible(session_id, ctx).await {
        Ok(
            SessionAccess::Allowed
            | SessionAccess::SessionArchived
            | SessionAccess::ProjectArchived,
        ) => {}
        Ok(SessionAccess::Missing) => {
            return session_not_found(session_id, ctx);
        }
        Err(resp) => return *resp,
    }
    let list = ctx
        .state
        .live_surfaces
        .list_surfaces(session_id, caller_can_control(ctx.actor));
    json_response_opts(StatusCode::OK, &list, ctx.csp_host, ctx.skip_csp)
}

async fn handle_create(session_id: &str, ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    if !caller_can_control(ctx.actor) {
        return readonly_forbidden(ctx);
    }
    if !is_valid_id(session_id) {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            LIVE_SURFACE_ERROR_INVALID_INPUT,
            "Invalid session identifier",
        );
    }
    let session_lock = ctx.state.session_lock(session_id);
    let _session_guard = session_lock.lock().await;
    match check_session_accessible(session_id, ctx).await {
        Ok(SessionAccess::Allowed) => {}
        Ok(SessionAccess::SessionArchived) => {
            return ctx.err(
                StatusCode::CONFLICT,
                "session_archived",
                "Session is archived; live surface cannot be created.",
            );
        }
        Ok(SessionAccess::ProjectArchived) => {
            return ctx.err(
                StatusCode::CONFLICT,
                "project_archived",
                "Project is archived; live surface cannot be created.",
            );
        }
        Ok(SessionAccess::Missing) => {
            return session_not_found(session_id, ctx);
        }
        Err(resp) => return *resp,
    }
    let mut req: CreateLiveSurfaceRequest = match serde_json::from_slice(ctx.body) {
        Ok(parsed) => parsed,
        Err(err) => {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                LIVE_SURFACE_ERROR_INVALID_INPUT,
                &format!("Invalid create live surface request: {err}"),
            );
        }
    };
    if let Err(msg) = req.validate() {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            LIVE_SURFACE_ERROR_INVALID_INPUT,
            &msg,
        );
    }
    let live_browser = ctx.state.live_browser();
    let chrome_available = live_browser
        .as_deref()
        .is_some_and(LiveBrowserManager::has_browser_binary);
    #[cfg(any(test, feature = "test-support"))]
    let android_available = ctx.state.live_surface_bridges.has_test_tool_override("adb")
        || qa_tooling::android_adb_tooling_present();
    #[cfg(not(any(test, feature = "test-support")))]
    let android_available = qa_tooling::android_adb_tooling_present();
    #[cfg(any(test, feature = "test-support"))]
    let ios_available = ctx
        .state
        .live_surface_bridges
        .has_test_tool_override("xcrun")
        || qa_tooling::ios_simctl_tooling_present_cached();
    #[cfg(not(any(test, feature = "test-support")))]
    let ios_available = qa_tooling::ios_simctl_tooling_present_cached();
    #[cfg(any(test, feature = "test-support"))]
    let idb_available = ctx.state.live_surface_bridges.has_test_tool_override("idb")
        || qa_tooling::idb_companion_present();
    #[cfg(not(any(test, feature = "test-support")))]
    let idb_available = qa_tooling::idb_companion_present();
    let probe = ProbeCtx::default()
        .with_live_browser_available(chrome_available)
        .with_live_android_available(android_available)
        .with_live_ios_available(ios_available)
        .with_live_idb_available(idb_available);
    let kind_cap = match req.kind {
        LiveSurfaceKind::Chrome => Capability::LiveChrome,
        LiveSurfaceKind::Ios => Capability::LiveIos,
        LiveSurfaceKind::Android => Capability::LiveAndroid,
        LiveSurfaceKind::Unknown => {
            return ctx.err(
                StatusCode::BAD_REQUEST,
                LIVE_SURFACE_ERROR_INVALID_INPUT,
                "kind must be android, ios, or chrome",
            );
        }
    };
    if let CapState::Unavailable(reason) = capability_state(Capability::LiveSurface, &probe) {
        return unavailable_response(Capability::LiveSurface, reason, ctx.csp_host, ctx.skip_csp);
    }
    if let CapState::Unavailable(reason) = capability_state(kind_cap, &probe) {
        return unavailable_response(kind_cap, reason, ctx.csp_host, ctx.skip_csp);
    }
    let is_project_scoped = request_read_scope(ctx).is_restricted();
    let mut wait_for_android_boot = false;
    let mut android_alias_target_id: Option<String> = None;
    match req.kind {
        LiveSurfaceKind::Chrome => {
            if let Some(raw_url) = req.url.take() {
                let Some(browser) = live_browser.as_deref() else {
                    return ctx.err(
                        StatusCode::SERVICE_UNAVAILABLE,
                        "browser_unavailable",
                        "Live browser manager unavailable",
                    );
                };
                match browser.validate_workbench_url(&raw_url) {
                    Ok(normalized) => req.url = Some(normalized),
                    Err(err) => {
                        return ctx.err(
                            StatusCode::BAD_REQUEST,
                            LIVE_SURFACE_ERROR_INVALID_INPUT,
                            &err.message,
                        );
                    }
                }
            }
        }
        LiveSurfaceKind::Android => {
            let Some(serial) = req.target_id.as_deref() else {
                return ctx.err(
                    StatusCode::BAD_REQUEST,
                    LIVE_SURFACE_ERROR_INVALID_INPUT,
                    "Android targetId is required.",
                );
            };
            #[cfg(any(test, feature = "test-support"))]
            let adb_path =
                crate::features::live_surface_bridges::LiveSurfaceBridgeManager::resolve_tool(
                    &ctx.state.live_surface_bridges.test_tool_overrides(),
                    "adb",
                );
            #[cfg(not(any(test, feature = "test-support")))]
            let adb_path = qa_tooling::tool_path("adb");
            if serial.starts_with("avd:") {
                if let Err(err) = qa_mobile::ensure_device_lifecycle_allowed(is_project_scoped) {
                    return qa_error_response(err, ctx);
                }
                let Some(avd) = qa_mobile::parse_android_avd_target(serial) else {
                    return ctx.err(
                        StatusCode::BAD_REQUEST,
                        LIVE_SURFACE_ERROR_INVALID_INPUT,
                        "Invalid Android AVD device ID",
                    );
                };
                if qa_mobile::is_android_avd_shutting_down(avd) {
                    return ctx.err(
                        StatusCode::CONFLICT,
                        "device_shutting_down",
                        "Android emulator is currently shutting down.",
                    );
                }
                let avd_claim_id = serial.to_owned();
                if ctx
                    .state
                    .live_surfaces
                    .has_device_claim(LiveSurfaceKind::Android, &avd_claim_id)
                {
                    return ctx.err(
                        StatusCode::CONFLICT,
                        LIVE_SURFACE_ERROR_IN_USE,
                        LIVE_SURFACE_IN_USE_MESSAGE,
                    );
                }
                match qa_mobile::find_running_android_avd_serial(avd, &adb_path).await {
                    Ok(Some((existing_serial, boot_completed))) => {
                        if qa_mobile::is_android_serial_shutting_down(&existing_serial) {
                            return ctx.err(
                                StatusCode::CONFLICT,
                                "device_shutting_down",
                                "Android emulator is currently shutting down.",
                            );
                        }
                        android_alias_target_id = Some(avd_claim_id);
                        req.target_id = Some(existing_serial);
                        wait_for_android_boot = !boot_completed;
                    }
                    Ok(None) => {
                        #[cfg(any(test, feature = "test-support"))]
                        let emulator_path = crate::features::live_surface_bridges::LiveSurfaceBridgeManager::resolve_tool(
                            &ctx.state.live_surface_bridges.test_tool_overrides(),
                            "emulator",
                        );
                        #[cfg(not(any(test, feature = "test-support")))]
                        let emulator_path = qa_tooling::tool_path("emulator");
                        if !emulator_path.is_file() {
                            return unavailable_response_with_message(
                                Capability::QaMobileTooling,
                                crate::capability_status::Reason::MissingDependency,
                                "Android emulator tooling is unavailable.",
                                ctx.csp_host,
                                ctx.skip_csp,
                            );
                        }
                        let avds = match qa_mobile::list_android_avds_with_emulator(&emulator_path)
                            .await
                        {
                            Ok(list) => list,
                            Err(err) => return qa_error_response(err, ctx),
                        };
                        if !avds.iter().any(|name| name == avd) {
                            return ctx.err(
                                StatusCode::NOT_FOUND,
                                "device_not_found",
                                "Android virtual device not found",
                            );
                        }
                        wait_for_android_boot = true;
                    }
                    Err(err) => return qa_error_response(err, ctx),
                }
            } else {
                if let Err(msg) = validate::validate_android_serial(serial) {
                    return ctx.err(
                        StatusCode::BAD_REQUEST,
                        LIVE_SURFACE_ERROR_INVALID_INPUT,
                        msg,
                    );
                }
                if serial.starts_with("emulator-")
                    && qa_mobile::is_android_serial_shutting_down(serial)
                {
                    return ctx.err(
                        StatusCode::CONFLICT,
                        "device_shutting_down",
                        "Android emulator is currently shutting down.",
                    );
                }
                if serial.starts_with("emulator-")
                    && ctx.state.live_surfaces.has_any_android_avd_claim()
                {
                    let Some(avd) = qa_mobile::avd_name_with_adb(serial, &adb_path).await else {
                        return ctx.err(
                            StatusCode::CONFLICT,
                            LIVE_SURFACE_ERROR_IN_USE,
                            LIVE_SURFACE_IN_USE_MESSAGE,
                        );
                    };
                    let avd_claim_id = format!("avd:{avd}");
                    if ctx
                        .state
                        .live_surfaces
                        .has_device_claim(LiveSurfaceKind::Android, &avd_claim_id)
                    {
                        return ctx.err(
                            StatusCode::CONFLICT,
                            LIVE_SURFACE_ERROR_IN_USE,
                            LIVE_SURFACE_IN_USE_MESSAGE,
                        );
                    }
                    android_alias_target_id = Some(avd_claim_id);
                }
            }
        }
        LiveSurfaceKind::Ios => {
            let raw_target = req.target_id.as_deref().unwrap_or("booted");
            if let Err(msg) = validate::validate_ios_udid(raw_target) {
                return ctx.err(
                    StatusCode::BAD_REQUEST,
                    LIVE_SURFACE_ERROR_INVALID_INPUT,
                    msg,
                );
            }
            if req.target_id.is_none() || raw_target.eq_ignore_ascii_case("booted") {
                if is_project_scoped {
                    return ctx.err(
                        StatusCode::FORBIDDEN,
                        qa_mobile::DEVICE_LIFECYCLE_FORBIDDEN_CODE,
                        "Project-scoped mobile sessions must specify an explicit booted iOS simulator UDID.",
                    );
                }
                #[cfg(any(test, feature = "test-support"))]
                let resolved = ios::resolve_booted_ios_udid(
                    &ctx.state.live_surface_bridges.test_tool_overrides(),
                )
                .await;
                #[cfg(not(any(test, feature = "test-support")))]
                let resolved = ios::resolve_booted_ios_udid().await;
                match resolved {
                    Ok(udid) => req.target_id = Some(udid),
                    Err(msg) => {
                        return ctx.err(
                            StatusCode::BAD_REQUEST,
                            LIVE_SURFACE_ERROR_INVALID_INPUT,
                            &msg,
                        );
                    }
                }
            }
        }
        LiveSurfaceKind::Unknown => {}
    }
    let target_id = req.target_id.clone();
    let initial_url = req.url.clone();
    match ctx.state.live_surfaces.create_surface_starting_with_alias(
        session_id,
        req,
        true,
        android_alias_target_id.as_deref(),
    ) {
        Ok(summary) => {
            ctx.state
                .live_surface_bridges
                .attach_surface_with_boot_wait(
                    &ctx.state.live_surfaces,
                    &summary.surface_id,
                    live_browser,
                    target_id,
                    initial_url,
                    wait_for_android_boot,
                );
            json_response_opts(StatusCode::CREATED, &summary, ctx.csp_host, ctx.skip_csp)
        }
        Err(err) => live_surface_error_response(err, ctx),
    }
}

async fn handle_get(surface_id: &str, ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    if !is_valid_id(surface_id) {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            LIVE_SURFACE_ERROR_INVALID_INPUT,
            "Invalid surface identifier",
        );
    }
    let Some(slot) = ctx.state.live_surfaces.get_slot(surface_id) else {
        return ctx.err(
            StatusCode::NOT_FOUND,
            "live_surface_not_found",
            "Live surface not found",
        );
    };
    if !surface_in_caller_scope(&slot.session_id, ctx).await {
        return ctx.err(
            StatusCode::NOT_FOUND,
            "live_surface_not_found",
            "Live surface not found",
        );
    }
    let summary = slot.summary(caller_can_control(ctx.actor));
    json_response_opts(StatusCode::OK, &summary, ctx.csp_host, ctx.skip_csp)
}

async fn handle_delete(surface_id: &str, ctx: &Batch3Context<'_>) -> Response<Full<Bytes>> {
    if !caller_can_control(ctx.actor) {
        return readonly_forbidden(ctx);
    }
    if !is_valid_id(surface_id) {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            LIVE_SURFACE_ERROR_INVALID_INPUT,
            "Invalid surface identifier",
        );
    }
    let Some(slot) = ctx.state.live_surfaces.get_slot(surface_id) else {
        return ctx.err(
            StatusCode::NOT_FOUND,
            "live_surface_not_found",
            "Live surface not found",
        );
    };
    if !surface_in_caller_scope(&slot.session_id, ctx).await {
        return ctx.err(
            StatusCode::NOT_FOUND,
            "live_surface_not_found",
            "Live surface not found",
        );
    }
    match ctx
        .state
        .live_surfaces
        .delete_surface_async(surface_id)
        .await
    {
        Ok(()) => json_response_opts(
            StatusCode::OK,
            &json!({ "deleted": true, "surfaceId": surface_id }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => live_surface_error_response(err, ctx),
    }
}

async fn handle_issue_ticket(
    surface_id: &str,
    headers: Option<&HeaderMap>,
    ctx: &Batch3Context<'_>,
) -> Response<Full<Bytes>> {
    if !is_valid_id(surface_id) {
        return ctx.err(
            StatusCode::BAD_REQUEST,
            LIVE_SURFACE_ERROR_INVALID_INPUT,
            "Invalid surface identifier",
        );
    }
    let Some(slot) = ctx.state.live_surfaces.get_slot(surface_id) else {
        return ctx.err(
            StatusCode::NOT_FOUND,
            "live_surface_not_found",
            "Live surface not found",
        );
    };
    if !surface_in_caller_scope(&slot.session_id, ctx).await {
        return ctx.err(
            StatusCode::NOT_FOUND,
            "live_surface_not_found",
            "Live surface not found",
        );
    }
    let (mobile_session_id, mobile_bound_host) = if ctx.actor.starts_with("mobile:") {
        let Some(verified) = ctx
            .bearer_token
            .and_then(|token| ctx.b2.verify_cds_token(token))
        else {
            return ctx.err(
                StatusCode::UNAUTHORIZED,
                "unauthorized",
                "Mobile session required.",
            );
        };
        (Some(verified.session_id), Some(verified.bound_host))
    } else {
        (None, None)
    };
    let binding = match ctx.ingress_mode {
        IngressMode::TailscaleServe { host } => TicketBinding::TailscaleServe {
            bound_host: host.clone(),
        },
        IngressMode::SshAttach { .. } => {
            let Some(origin) = headers
                .and_then(|h| h.get(ORIGIN))
                .and_then(|v| v.to_str().ok())
                .map(str::trim)
                .filter(|s| !s.is_empty())
            else {
                return ctx.err(
                    StatusCode::FORBIDDEN,
                    "forbidden_origin",
                    "Origin is required for ssh-attach live surface ticket issuance.",
                );
            };
            TicketBinding::SshAttach {
                bound_origin: origin.to_owned(),
            }
        }
        IngressMode::Local => TicketBinding::Local,
        IngressMode::EncryptedRemote { .. } => {
            return ctx.err(
                StatusCode::FORBIDDEN,
                "forbidden",
                "Encrypted remote live surface tickets require the E2EE tunnel.",
            );
        }
    };
    let can_control = caller_can_control(ctx.actor);
    match ctx.state.live_surfaces.issue_ticket(
        surface_id,
        ctx.actor,
        can_control,
        mobile_session_id,
        mobile_bound_host,
        binding,
    ) {
        Ok(ticket) => json_response_opts(StatusCode::OK, &ticket, ctx.csp_host, ctx.skip_csp),
        Err(err) => live_surface_error_response(err, ctx),
    }
}
