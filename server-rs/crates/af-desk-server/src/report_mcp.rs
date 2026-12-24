use std::net::Ipv4Addr;
use std::sync::Arc;

use af_desk_db::DeskDb;
use http::{HeaderMap, HeaderValue, Method, header::AUTHORIZATION};
use tokio::net::TcpListener;
use tokio::task::JoinHandle;

use crate::features::realtime::mcp_endpoint;
use crate::readonly_brief_mcp::{MCP_PATH, accept_connections, handle_mcp_request};
use crate::routes_batch3::Batch3State;
use crate::routes_batch4::Batch4HttpContext;
use crate::session_state::ReportMcpHost;
use crate::work_items::{ReportServerGuard, ReportServerHost};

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
}

impl ReportServerHost for Arc<Batch3State> {
    async fn start_report_server(
        &self,
        db: Arc<DeskDb>,
        token: &str,
    ) -> Option<(String, ReportServerGuard)> {
        let host = Arc::clone(self.session.report_mcp_host.as_ref()?);
        let server = ReportMcpServer::start(db, Arc::clone(self), host, token)
            .await
            .ok()?;
        Some((server.url.clone(), Box::new(server)))
    }
}

impl ReportMcpServer {
    pub(crate) async fn start(
        db: Arc<DeskDb>,
        batch3: Arc<Batch3State>,
        host: Arc<ReportMcpHost>,
        token: &str,
    ) -> std::io::Result<Self> {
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
        });
        let accept_task = tokio::spawn(accept_connections(
            listener,
            turn,
            |request, turn| async move {
                let turn = turn.as_ref();
                handle_mcp_request(request, turn.port, &turn.token, |body| async move {
                    let ctx = Batch4HttpContext {
                        db: &turn.db,
                        realtime: &turn.host.realtime,
                        computer_use: &turn.host.realtime.computer_use,
                        batch3: &turn.batch3,
                        install_token: &turn.host.install_token,
                        version: &turn.host.version,
                        csp_host: None,
                        skip_csp: false,
                        raw_query: None,
                        headers: &turn.headers,
                        body: &body,
                    };
                    mcp_endpoint::handle(&Method::POST, &ctx).await
                })
                .await
            },
        ));
        Ok(Self {
            url: format!("http://127.0.0.1:{port}{MCP_PATH}"),
            accept_task,
        })
    }
}
