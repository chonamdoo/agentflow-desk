use std::net::Ipv4Addr;
use std::sync::Arc;

use af_desk_db::DeskDb;
use http::{HeaderMap, HeaderValue, Method, header::AUTHORIZATION};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use crate::event_hub::Batch4State;
use crate::features::realtime::mcp_endpoint;
pub use crate::readonly_brief_mcp::{MCP_PATH, accept_connections, handle_mcp_request_with_limit};
use crate::routes_batch3::Batch3State;
use crate::routes_batch4::Batch4HttpContext;
use crate::session_state::ReportServerStarter;
use crate::work_items::{ReportServerFuture, ReportServerGuard, SessionMcpScope};

pub(crate) struct ReportMcpHost {
    pub(crate) realtime: Arc<Batch4State>,
    pub(crate) data_dir: Option<std::path::PathBuf>,
    pub(crate) install_token: String,
    pub(crate) version: String,
    pub(crate) batch3: std::sync::OnceLock<std::sync::Weak<Batch3State>>,
}

pub(crate) struct ReportMcpServer {
    pub(crate) url: String,
    accept_task: JoinHandle<()>,
}

impl Drop for ReportMcpServer {
    fn drop(&mut self) {
        self.accept_task.abort();
    }
}

struct ReportTurn {
    db: Arc<DeskDb>,
    batch3: Arc<Batch3State>,
    host: Arc<ReportMcpHost>,
    headers: HeaderMap,
    token: String,
    port: u16,
    max_body_bytes: usize,
}

impl ReportServerStarter for ReportMcpHost {
    fn start_report_server(
        self: Arc<Self>,
        db: Arc<DeskDb>,
        token: String,
        scope: SessionMcpScope,
    ) -> ReportServerFuture {
        Box::pin(async move {
            let server = ReportMcpServer::start(db, self, &token, scope.max_request_body_bytes())
                .await
                .ok()?;
            let url = server.url.clone();
            Some((url, Box::new(server) as ReportServerGuard))
        })
    }
}

impl ReportMcpServer {
    pub async fn start(
        db: Arc<DeskDb>,
        host: Arc<ReportMcpHost>,
        token: &str,
        max_body_bytes: usize,
    ) -> std::io::Result<Self> {
        let batch3 = host
            .batch3
            .get()
            .and_then(std::sync::Weak::upgrade)
            .ok_or_else(|| std::io::Error::other("host state is gone"))?;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let port = listener.local_addr()?.port();
        let mut headers = HeaderMap::new();
        headers.insert(
            AUTHORIZATION,
            HeaderValue::from_str(&format!("Bearer {token}")).map_err(std::io::Error::other)?,
        );
        let turn = Arc::new(ReportTurn {
            db,
            batch3,
            host,
            headers,
            token: token.to_owned(),
            port,
            max_body_bytes,
        });
        let accept_task = tokio::spawn(accept_connections(
            listener,
            turn,
            |request, turn| async move {
                let turn = turn.as_ref();
                handle_mcp_request_with_limit(
                    request,
                    turn.port,
                    &turn.token,
                    turn.max_body_bytes,
                    |body| async move {
                        let ctx = Batch4HttpContext {
                            db: &turn.db,
                            realtime: &turn.host.realtime,
                            computer_use: &turn.host.realtime.computer_use,
                            batch3: &turn.batch3,
                            data_dir: turn.host.data_dir.as_deref(),
                            install_token: &turn.host.install_token,
                            version: &turn.host.version,
                            csp_host: None,
                            skip_csp: false,
                            raw_query: None,
                            headers: &turn.headers,
                            body: &body,
                        };
                        mcp_endpoint::handle(&Method::POST, &ctx).await
                    },
                )
                .await
            },
        ));
        Ok(Self {
            url: format!("http://127.0.0.1:{port}{MCP_PATH}"),
            accept_task,
        })
    }
}
