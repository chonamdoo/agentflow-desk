use std::time::Duration;

use http::header::{AUTHORIZATION, HOST};
use reqwest::Client;
use serde::Serialize;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::Request;

use crate::config::{DeskConfig, host_header_for_url, parse_loopback_http_url};
use crate::error::DeskError;
use crate::inbox::{DismissInboxResponse, InboxItem, RuntimeResponse};
use crate::search::{TranscriptSearchQuery, TranscriptSearchResponse};
use crate::sessions::{
    ArchiveSessionRequest, ArchiveSessionResponse, StartSessionOutcome, StartSessionRequest,
};
use crate::transcript::{SendMessageResponse, SessionSnapshot, WhenBusy};
use crate::types::{DiffResult, DiffScope, HealthResponse, Snapshot};

#[derive(Serialize)]
struct SendMessageInput<'a> {
    text: &'a str,
    attachments: [(); 0],
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SendMessageBody<'a> {
    input: SendMessageInput<'a>,
    when_busy: WhenBusy,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct RespondBody<'a> {
    request_id: &'a str,
    response: &'a RuntimeResponse,
}

#[derive(Serialize)]
struct DismissInboxBody {
    ids: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    note: Option<String>,
}

const DEFAULT_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const DEFAULT_REQUEST_TIMEOUT: Duration = Duration::from_secs(30);
const HEALTH_PROBE_TIMEOUT: Duration = Duration::from_secs(2);

/// Authenticated loopback HTTP and WebSocket request builder for AgentFlow Desk.
#[derive(Debug, Clone)]
pub struct DeskClient {
    config: DeskConfig,
    http: Client,
}

impl DeskClient {
    /// Creates a new client bound to a validated loopback [`DeskConfig`].
    pub fn new(config: DeskConfig) -> Result<Self, DeskError> {
        let http = build_loopback_http_client()?;
        Ok(Self { config, http })
    }

    /// Probes `GET /api/health` on a loopback URL without reading or sending a bearer token.
    pub async fn probe_health(base_url: &str) -> Result<HealthResponse, DeskError> {
        let base = parse_loopback_http_url(base_url)?;
        let url = base
            .join("api/health")
            .map_err(|err| DeskError::InvalidConfig(format!("invalid health path: {err}")))?;
        let host = host_header_for_url(&base)?;
        let http =
            build_loopback_http_client_with_timeout(HEALTH_PROBE_TIMEOUT, HEALTH_PROBE_TIMEOUT)?;
        get_unauthenticated_json(&http, url, &host).await
    }

    /// Returns the validated configuration.
    pub fn config(&self) -> &DeskConfig {
        &self.config
    }

    /// Calls `GET /api/health` on the configured loopback server without sending `Authorization`.
    pub async fn health(&self) -> Result<HealthResponse, DeskError> {
        let url = self.config.http_url("api/health")?;
        let host = self.config.host_header_value()?;
        get_unauthenticated_json(&self.http, url, &host).await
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

    /// Calls `GET /api/sessions/:id/snapshot` with optional `?turns=N`.
    pub async fn get_session_snapshot(
        &self,
        session_id: &str,
        turns: Option<u32>,
    ) -> Result<SessionSnapshot, DeskError> {
        let mut url = self.session_url(session_id, "snapshot")?;
        if let Some(count) = turns {
            url.query_pairs_mut()
                .append_pair("turns", &count.to_string());
        }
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

    /// Calls `POST /api/sessions/:id/messages` to send, queue, or steer a user message.
    pub async fn send_session_message(
        &self,
        session_id: &str,
        text: &str,
        when_busy: WhenBusy,
    ) -> Result<SendMessageResponse, DeskError> {
        let url = self.session_url(session_id, "messages")?;
        let body = SendMessageBody {
            input: SendMessageInput {
                text,
                attachments: [],
            },
            when_busy,
        };
        let response = self
            .http
            .post(url)
            .header(AUTHORIZATION, self.config.bearer_header_value())
            .header(HOST, self.config.host_header_value()?)
            .json(&body)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        decode_json_response(response).await
    }

    /// Calls `POST /api/sessions/:id/interrupt` to interrupt an active turn.
    pub async fn interrupt_session(&self, session_id: &str) -> Result<(), DeskError> {
        let url = self.session_url(session_id, "interrupt")?;
        let response = self
            .http
            .post(url)
            .header(AUTHORIZATION, self.config.bearer_header_value())
            .header(HOST, self.config.host_header_value()?)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        let _: serde_json::Value = decode_json_response(response).await?;
        Ok(())
    }

    /// Calls `GET /api/inbox` to fetch open inbox items.
    pub async fn list_inbox(&self) -> Result<Vec<InboxItem>, DeskError> {
        self.get_json("api/inbox").await
    }

    /// Calls `POST /api/sessions/:id/respond` to answer an approval request or user question.
    pub async fn respond_session_request(
        &self,
        session_id: &str,
        request_id: &str,
        response_payload: RuntimeResponse,
    ) -> Result<(), DeskError> {
        if request_id.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "request_id must not be empty".to_string(),
            ));
        }
        let url = self.session_url(session_id, "respond")?;
        let body = RespondBody {
            request_id,
            response: &response_payload,
        };
        let response = self
            .http
            .post(url)
            .header(AUTHORIZATION, self.config.bearer_header_value())
            .header(HOST, self.config.host_header_value()?)
            .json(&body)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        let _: serde_json::Value = decode_json_response(response).await?;
        Ok(())
    }

    /// Calls `POST /api/inbox/:id/resolve`, preserving exact server errors (e.g. `af:` guard).
    pub async fn resolve_inbox_item(
        &self,
        item_id: &str,
        resolution: serde_json::Value,
    ) -> Result<InboxItem, DeskError> {
        if item_id.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "item_id must not be empty".to_string(),
            ));
        }
        let mut url = self.config.http_url("api/inbox")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(item_id)
            .push("resolve");

        let response = self
            .http
            .post(url)
            .header(AUTHORIZATION, self.config.bearer_header_value())
            .header(HOST, self.config.host_header_value()?)
            .json(&resolution)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        decode_json_response(response).await
    }

    /// Calls `POST /api/inbox/dismiss` for one or more non-`af:` inbox item ids.
    pub async fn dismiss_inbox_items(
        &self,
        ids: Vec<String>,
        note: Option<String>,
    ) -> Result<DismissInboxResponse, DeskError> {
        if ids.is_empty() {
            return Err(DeskError::InvalidConfig(
                "ids must contain at least one inbox item id".to_string(),
            ));
        }
        let url = self.config.http_url("api/inbox/dismiss")?;
        let body = DismissInboxBody { ids, note };
        let response = self
            .http
            .post(url)
            .header(AUTHORIZATION, self.config.bearer_header_value())
            .header(HOST, self.config.host_header_value()?)
            .json(&body)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        decode_json_response(response).await
    }

    /// Calls `POST /api/sessions` and handles both `200` and `409 Conflict` outcomes.
    pub async fn start_session(
        &self,
        req: &StartSessionRequest,
    ) -> Result<StartSessionOutcome, DeskError> {
        let url = self.config.http_url("api/sessions")?;
        let response = self
            .http
            .post(url)
            .header(AUTHORIZATION, self.config.bearer_header_value())
            .header(HOST, self.config.host_header_value()?)
            .json(req)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        let status = response.status();
        let bytes = response
            .bytes()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;
        if status.is_success() || status.as_u16() == 409 {
            return Ok(serde_json::from_slice(&bytes)?);
        }
        Err(DeskError::HttpStatus {
            status: status.as_u16(),
            message: String::from_utf8_lossy(&bytes).into_owned(),
        })
    }

    /// Calls `POST /api/sessions/:id/stop` to stop a running session.
    pub async fn stop_session(&self, session_id: &str) -> Result<(), DeskError> {
        let url = self.session_url(session_id, "stop")?;
        let response = self
            .http
            .post(url)
            .header(AUTHORIZATION, self.config.bearer_header_value())
            .header(HOST, self.config.host_header_value()?)
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        let _: serde_json::Value = decode_json_response(response).await?;
        Ok(())
    }

    /// Calls `POST /api/sessions/:id/archive` to archive a session and optionally force-remove its worktree.
    pub async fn archive_session(
        &self,
        session_id: &str,
        force: bool,
    ) -> Result<ArchiveSessionResponse, DeskError> {
        let url = self.session_url(session_id, "archive")?;
        let response = self
            .http
            .post(url)
            .header(AUTHORIZATION, self.config.bearer_header_value())
            .header(HOST, self.config.host_header_value()?)
            .json(&ArchiveSessionRequest { force })
            .send()
            .await
            .map_err(|err| DeskError::Transport(err.to_string()))?;

        decode_json_response(response).await
    }

    /// Calls `GET /api/search/transcripts` with validated search filters.
    pub async fn search_transcripts(
        &self,
        query: &TranscriptSearchQuery,
    ) -> Result<TranscriptSearchResponse, DeskError> {
        let mut url = self.config.http_url("api/search/transcripts")?;
        query.write_query_pairs(&mut url)?;
        self.get_url_json(url).await
    }

    fn session_url(&self, session_id: &str, suffix: &str) -> Result<url::Url, DeskError> {
        if session_id.trim().is_empty() {
            return Err(DeskError::InvalidConfig(
                "session_id must not be empty".to_string(),
            ));
        }
        let mut url = self.config.http_url("api/sessions")?;
        url.path_segments_mut()
            .map_err(|()| DeskError::InvalidConfig("base_url cannot be a base".to_string()))?
            .push(session_id)
            .push(suffix);
        Ok(url)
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
        self.get_url_json(url).await
    }

    async fn get_url_json<T: serde::de::DeserializeOwned>(
        &self,
        url: url::Url,
    ) -> Result<T, DeskError> {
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

fn build_loopback_http_client() -> Result<Client, DeskError> {
    build_loopback_http_client_with_timeout(DEFAULT_CONNECT_TIMEOUT, DEFAULT_REQUEST_TIMEOUT)
}

fn build_loopback_http_client_with_timeout(
    connect_timeout: Duration,
    request_timeout: Duration,
) -> Result<Client, DeskError> {
    Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(connect_timeout)
        .timeout(request_timeout)
        .build()
        .map_err(|err| DeskError::Transport(err.to_string()))
}

async fn get_unauthenticated_json<T: serde::de::DeserializeOwned>(
    http: &Client,
    url: url::Url,
    host: &str,
) -> Result<T, DeskError> {
    let response = http
        .get(url)
        .header(HOST, host)
        .send()
        .await
        .map_err(|err| DeskError::Transport(err.to_string()))?;

    decode_json_response(response).await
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
