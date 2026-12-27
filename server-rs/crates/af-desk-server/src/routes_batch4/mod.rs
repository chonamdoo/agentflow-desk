pub mod live_surface_ws;
pub use crate::features::realtime::mcp_endpoint;
pub use crate::features::realtime::runner_hub;
pub use crate::features::realtime::sse_streams;
pub use crate::features::realtime::ws_hub;

use std::future::Future;
use std::path::Path;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;

use af_desk_db::DeskDb;
use bytes::Bytes;
use futures_util::StreamExt;
use http::header::{CONNECTION, SEC_WEBSOCKET_ACCEPT, SEC_WEBSOCKET_KEY, SET_COOKIE, UPGRADE};
use http::{HeaderValue, Method, Response, StatusCode};
use http_body_util::Full;
use hyper::upgrade::{OnUpgrade, Upgraded};
use hyper_util::rt::TokioIo;
use serde_json::json;
use tokio_tungstenite::WebSocketStream;
use tokio_tungstenite::tungstenite::Message;
use tokio_tungstenite::tungstenite::handshake::derive_accept_key;
use tokio_tungstenite::tungstenite::protocol::frame::coding::CloseCode;
use tokio_tungstenite::tungstenite::protocol::{CloseFrame, Role};

use crate::auth::SessionSubscription;

use crate::capability::{Capability, Reason, unavailable_response};
use crate::computer_use::ComputerUseManager;
use crate::config::HostMode;
use crate::event_hub::Batch4State;
use crate::features::browser_live::LiveBrowserManager;
use crate::http1::{BoxBody, empty_status_response};
use crate::routes_batch1::run_db;
use crate::routes_wave0::{HostRuntimeState, json_error_opts, json_response_opts};

pub type NativeWsFuture = Pin<Box<dyn Future<Output = ()> + Send>>;

/// Request context for the live `/readyz` readiness probe.
pub struct ReadyzContext<'a> {
    pub db: Option<&'a Arc<DeskDb>>,
    pub realtime: &'a Arc<Batch4State>,
    pub host_state: &'a HostRuntimeState,
    pub version: &'a str,
    pub instance_id: &'a str,
    pub csp_host: Option<&'a str>,
    pub skip_csp: bool,
}

/// Evaluates live SQLite readability and event-store readiness for `GET /readyz`.
pub async fn handle_readyz(ctx: &ReadyzContext<'_>) -> Response<Full<Bytes>> {
    let host_mode = ctx.host_state.current_mode();
    if host_mode == HostMode::BootHold {
        return json_response_opts(
            StatusCode::SERVICE_UNAVAILABLE,
            &json!({
                "ok": false,
                "ready": false,
                "reason": "boot_hold",
                "version": ctx.version,
                "instanceId": ctx.instance_id,
                "hostMode": host_mode.as_str(),
                "checks": {
                    "sqlite": false,
                    "eventStore": false
                }
            }),
            ctx.csp_host,
            ctx.skip_csp,
        );
    }

    let Some(db) = ctx.db else {
        return json_response_opts(
            StatusCode::SERVICE_UNAVAILABLE,
            &json!({
                "ok": false,
                "ready": false,
                "reason": "database_unavailable",
                "version": ctx.version,
                "instanceId": ctx.instance_id,
                "hostMode": host_mode.as_str(),
                "checks": {
                    "sqlite": false,
                    "eventStore": false
                }
            }),
            ctx.csp_host,
            ctx.skip_csp,
        );
    };

    match run_db(db, |d| d.check_realtime_readiness()).await {
        Ok(probe) => json_response_opts(
            StatusCode::OK,
            &json!({
                "ok": true,
                "ready": true,
                "version": ctx.version,
                "instanceId": ctx.instance_id,
                "hostMode": host_mode.as_str(),
                "estop": probe.estop,
                "checks": {
                    "sqlite": true,
                    "eventStore": true
                },
                "eventHeadSeq": probe.event_head_seq,
                "eventMinSeq": probe.event_min_seq,
                "lastBroadcastSeq": ctx.realtime.last_broadcast_seq.load(Ordering::Acquire)
            }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
        Err(err) => json_response_opts(
            StatusCode::SERVICE_UNAVAILABLE,
            &json!({
                "ok": false,
                "ready": false,
                "reason": "database_not_ready",
                "error": err.to_string(),
                "version": ctx.version,
                "instanceId": ctx.instance_id,
                "hostMode": host_mode.as_str(),
                "checks": {
                    "sqlite": false,
                    "eventStore": false
                }
            }),
            ctx.csp_host,
            ctx.skip_csp,
        ),
    }
}

pub struct Batch4HttpContext<'a> {
    pub db: &'a Arc<DeskDb>,
    pub realtime: &'a Arc<Batch4State>,
    pub computer_use: &'a Arc<ComputerUseManager>,
    pub batch3: &'a crate::routes_batch3::Batch3State,
    pub data_dir: Option<&'a Path>,
    pub install_token: &'a str,
    pub version: &'a str,
    pub csp_host: Option<&'a str>,
    pub skip_csp: bool,
    pub raw_query: Option<&'a str>,
    pub headers: &'a http::HeaderMap,
    pub body: &'a [u8],
}

pub enum Batch4HttpOutcome {
    Buffered(Response<Full<Bytes>>),
    Streaming(Response<BoxBody>),
}

pub async fn try_handle_batch4_http(
    method: &Method,
    decoded_path: &str,
    ctx: &Batch4HttpContext<'_>,
) -> Option<Batch4HttpOutcome> {
    let computer_ctx = crate::computer_use::routes::ComputerHttpContext {
        db: ctx.db,
        realtime: ctx.realtime,
        computer_use: ctx.computer_use,
        csp_host: ctx.csp_host,
        skip_csp: ctx.skip_csp,
        body: ctx.body,
    };
    if let Some(resp) =
        crate::computer_use::routes::try_handle_computer_http(method, decoded_path, &computer_ctx)
            .await
    {
        return Some(Batch4HttpOutcome::Buffered(resp));
    }
    if decoded_path == "/mcp" {
        return Some(Batch4HttpOutcome::Buffered(
            mcp_endpoint::handle(method, ctx).await,
        ));
    }
    if decoded_path == "/runner/status" && *method == Method::GET {
        return Some(Batch4HttpOutcome::Buffered(
            runner_hub::handle_status(ctx).await,
        ));
    }
    if *method == Method::GET {
        if let Some(rest) = decoded_path.strip_prefix("/api/ag-ui/bots/")
            && let Some(bot_id) = rest.strip_suffix("/stream")
            && !bot_id.is_empty()
        {
            return Some(sse_streams::handle_ag_ui_stream(bot_id, ctx).await);
        }
        if let Some(rest) = decoded_path.strip_prefix("/api/bots/")
            && let Some(bot_id) = rest.strip_suffix("/computer/stream")
            && !bot_id.is_empty()
        {
            return Some(sse_streams::handle_computer_stream(bot_id, ctx).await);
        }
    }
    None
}

const SESSION_REVOKED_CLOSE_CODE: u16 = 4001;
const SESSION_REVOKED_CLOSE_REASON: &str = "session_revoked";
const SESSION_REVOKED_CLOSE_TIMEOUT: Duration = Duration::from_secs(1);

async fn wait_session_end(session: Option<SessionSubscription>) {
    match session {
        Some(mut sub) => {
            if sub.is_active() {
                let _ = sub.wait_revoked().await;
            }
        }
        None => std::future::pending::<()>().await,
    }
}

async fn close_revoked_ws(ws: &mut WebSocketStream<TokioIo<Upgraded>>) {
    let _ = tokio::time::timeout(SESSION_REVOKED_CLOSE_TIMEOUT, async {
        let _ = ws
            .close(Some(CloseFrame {
                code: CloseCode::Library(SESSION_REVOKED_CLOSE_CODE),
                reason: SESSION_REVOKED_CLOSE_REASON.into(),
            }))
            .await;
        while let Some(Ok(msg)) = ws.next().await {
            if matches!(msg, Message::Close(_)) {
                break;
            }
        }
    })
    .await;
}

pub struct Batch4WsParams<'a> {
    pub(crate) session: Option<SessionSubscription>,
    pub personal: Option<crate::personal_access::PersonalSocket>,
    pub subagent_control: Option<Arc<crate::subagent_control::WsSubagentControl>>,
    pub project_scope: crate::approved_recall::RecallProjectScope,
    pub owner: bool,
    pub(crate) viewer: crate::mobile_project_scope::WsEventViewer,
    pub parts: &'a http::request::Parts,
    pub decoded_path: &'a str,
    pub set_cookie: Option<&'a str>,
    pub csp_host: Option<&'a str>,
    pub skip_csp: bool,
    pub db: &'a Arc<DeskDb>,
    pub realtime: &'a Arc<Batch4State>,
    pub live_browser: Option<&'a Arc<LiveBrowserManager>>,
    pub session_locker: crate::features::browser_live::SessionLocker,
    pub live_surfaces: &'a Arc<crate::live_surface_sessions::LiveSurfaceSessionManager>,
    pub live_surface_ticket: Option<crate::live_surface_sessions::VerifiedLiveSurfaceTicket>,
    pub live_surface_subscription: Option<crate::auth::SessionSubscription>,
    pub live_surface_allowed_projects: Option<live_surface_ws::AllowedProjectsResolver>,
    pub data_dir: Option<&'a Path>,
    pub server_version: &'a str,
    pub on_upgrade: Option<OnUpgrade>,
}

pub fn try_handle_batch4_ws(
    params: Batch4WsParams<'_>,
) -> Option<(Response<BoxBody>, Option<NativeWsFuture>)> {
    if params.decoded_path == "/ws/browser-host" {
        let resp = unavailable_response(
            Capability::WorkbenchBrowser,
            Reason::NotBuilt,
            params.csp_host,
            params.skip_csp,
        );
        return Some((crate::http1::boxed_response(resp), None));
    }
    if !matches!(
        params.decoded_path,
        "/ws" | "/ws/pty" | "/ws/browser" | "/ws/live-surface" | "/runner"
    ) {
        return None;
    }

    let ws_key = params
        .parts
        .headers
        .get(SEC_WEBSOCKET_KEY)
        .and_then(|v| v.to_str().ok())
        .map(str::trim)
        .filter(|s| !s.is_empty());

    let Some(key) = ws_key else {
        let resp = json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_websocket_upgrade",
            "Missing Sec-WebSocket-Key header",
            params.csp_host,
            params.skip_csp,
        );
        return Some((crate::http1::boxed_response(resp), None));
    };

    let Some(on_upgrade) = params.on_upgrade else {
        let resp = json_error_opts(
            StatusCode::BAD_REQUEST,
            "invalid_websocket_upgrade",
            "WebSocket upgrade handle unavailable",
            params.csp_host,
            params.skip_csp,
        );
        return Some((crate::http1::boxed_response(resp), None));
    };

    let accept = derive_accept_key(key.as_bytes());
    let mut builder = Response::builder()
        .status(StatusCode::SWITCHING_PROTOCOLS)
        .header(UPGRADE, "websocket")
        .header(CONNECTION, "Upgrade")
        .header(SEC_WEBSOCKET_ACCEPT, accept);
    if let Some(cookie) = params.set_cookie
        && let Ok(val) = HeaderValue::from_str(cookie)
    {
        builder = builder.header(SET_COOKIE, val);
    }
    let resp = builder
        .body(empty_status_response(StatusCode::SWITCHING_PROTOCOLS).into_body())
        .unwrap_or_else(|_| empty_status_response(StatusCode::INTERNAL_SERVER_ERROR));

    let path = params.decoded_path.to_string();
    let db = Arc::clone(params.db);
    let realtime = Arc::clone(params.realtime);
    let live_browser = params.live_browser.map(Arc::clone);
    let session_locker = params.session_locker;
    let live_surfaces = Arc::clone(params.live_surfaces);
    let live_surface_ticket = params.live_surface_ticket;
    let live_surface_subscription = params.live_surface_subscription;
    let live_surface_allowed_projects = params.live_surface_allowed_projects;
    let raw_query = params.parts.uri.query().map(ToString::to_string);
    let data_dir = params.data_dir.map(Path::to_path_buf);
    let server_version = params.server_version.to_string();
    let owner = params.owner;
    let viewer = params.viewer;
    let project_scope = params.project_scope;
    let personal = params.personal;
    let subagent_control = params.subagent_control;
    let session = params.session;
    let fut: NativeWsFuture = Box::pin(async move {
        let Ok(upgraded) = on_upgrade.await else {
            return;
        };
        if path == "/runner" {
            tokio::select! {
                biased;
                () = wait_session_end(session) => {}
                () = runner_hub::serve_runner_ws(upgraded, db, realtime) => {}
            }
            return;
        }
        if path == "/ws/live-surface" {
            if let Some(ticket) = live_surface_ticket {
                live_surface_ws::serve_live_surface_ws(
                    upgraded,
                    live_surface_ws::LiveSurfaceWsContext {
                        db,
                        manager: live_surfaces,
                        ticket,
                        project_scope,
                        session_subscription: live_surface_subscription,
                        allowed_projects: live_surface_allowed_projects,
                    },
                )
                .await;
            }
            return;
        }
        let mut ws =
            WebSocketStream::from_raw_socket(TokioIo::new(upgraded), Role::Server, None).await;
        let revoked = {
            let serve = async {
                if path == "/ws/browser" {
                    crate::features::browser_live::workbench_ws::serve_workbench_browser_ws(
                        &mut ws,
                        owner,
                        project_scope,
                        db,
                        live_browser,
                        session_locker,
                        raw_query,
                    )
                    .await;
                } else {
                    ws_hub::serve_socket(
                        path,
                        &mut ws,
                        db,
                        realtime,
                        server_version,
                        raw_query,
                        ws_hub::SocketContext {
                            data_dir,
                            personal,
                            subagent_control,
                            project_scope,
                            viewer,
                        },
                    )
                    .await;
                }
            };
            tokio::select! {
                biased;
                () = wait_session_end(session) => true,
                () = serve => false,
            }
        };
        if revoked {
            close_revoked_ws(&mut ws).await;
        }
    });
    Some((resp, Some(fut)))
}
