use std::time::Duration;

use http::header::{AUTHORIZATION, HOST};
use reqwest::Client;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::Request;

use crate::config::DeskConfig;
use crate::error::DeskError;
use crate::types::{DiffResult, DiffScope, HealthResponse, Snapshot};

/// Authenticated loopback HTTP and WebSocket request builder for AgentFlow Desk.
#[derive(Debug, Clone)]
pub struct DeskClient {
    config: DeskConfig,
    http: Client,
}

impl DeskClient {
    /// Creates a new client bound to a validated loopback [`DeskConfig`].
    pub fn new(config: DeskConfig) -> Result<Self, DeskError> {
        let http = Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(30))
            .build()
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        Ok(Self { config, http })
    }

    /// Returns the validated configuration.
    pub fn config(&self) -> &DeskConfig {
        &self.config
    }

    /// Calls `GET /api/health` on the configured loopback server.
    pub async fn health(&self) -> Result<HealthResponse, DeskError> {
        self.get_json("api/health").await
    }

    /// Calls `GET /api/snapshot` with `Authorization: Bearer <token>`.
    pub async fn get_snapshot(&self) -> Result<Snapshot, DeskError> {
        self.get_json("api/snapshot").await
    }

    /// Calls `POST /api/sessions/:id/diff` in read-only mode for the given scope.
    pub async fn post_session_diff(
        &self,
        session_id: &str,
        scope: &DiffScope,
    ) -> Result<DiffResult, DeskError> {
        if session_id.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "session_id must not be empty".to_string(),
            ));
        }
        let mut url = self.config.http_url("api/sessions")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(session_id)
            .push("diff");

        let response = self
            .http
            .post(url)
            .header(AUTHORIZATION, self.config.bearer_header_value())
            .header(HOST, self.config.host_header_value()?)
            .json(scope)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        decode_json_response(response).await
    }

    /// Builds an authenticated WebSocket upgrade request for a relative path and query.
    pub fn build_ws_request(&self, path_and_query: &str) -> Result<Request<()>, DeskError> {
        let relative = path_and_query.trim_start_matches('/');
        let ws_url = self.config.ws_url(relative)?;
        let mut request = ws_url
            .as_str()
            .into_client_request()
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        let bearer = self
            .config
            .bearer_header_value()
            .parse()
            .map_err(|err| DeskError::InvalidConfig(format!("invalid bearer header: {err}")))?;
        let host = self
            .config
            .host_header_value()?
            .parse()
            .map_err(|err| DeskError::InvalidConfig(format!("invalid host header: {err}")))?;
        request.headers_mut().insert(AUTHORIZATION, bearer);
        request.headers_mut().insert(HOST, host);
        Ok(request)
    }

    async fn get_json<T: serde::de::DeserializeOwned>(&self, path: &str) -> Result<T, DeskError> {
        let url = self.config.http_url(path)?;
        let response = self
            .http
            .get(url)
            .header(AUTHORIZATION, self.config.bearer_header_value())
            .header(HOST, self.config.host_header_value()?)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        decode_json_response(response).await
    }
}

async fn decode_json_response<T: serde::de::DeserializeOwned>(
    response: reqwest::Response,
) -> Result<T, DeskError> {
    let status = response.status();
    let bytes = response
        .bytes()
        .await
        .map_err(|err| DeskError::Transport(err.to_string()))?;
    if !status.is_success() {
        let message = String::from_utf8_lossy(&bytes).into_owned();
        return Err(DeskError::HttpStatus {
            status: status.as_u16(),
            message,
        });
    }
    Ok(serde_json::from_slice(&bytes)?)
}
