use std::time::Duration;

use http::Method;
use serde::Deserialize;
use serde_json::{Value, json};

use super::{Action, SemanticNode};
use crate::sandbox::{loopback_http, validate_loopback_url};

#[derive(Debug)]
pub enum ReplayError {
    Harness(String),
    Assertion(String),
}

impl std::fmt::Display for ReplayError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let message = match self {
            Self::Harness(message) | Self::Assertion(message) => message,
        };
        f.write_str(message)
    }
}

fn unreachable() -> ReplayError {
    ReplayError::Harness("UI_SURFACE_UNREACHABLE".into())
}

#[derive(Default, Deserialize)]
struct Observation {
    snapshot: String,
    nodes: Vec<SemanticNode>,
}

pub struct LiveSurfaceDriver {
    endpoint: Result<String, &'static str>,
    token: Option<String>,
    observed: Observation,
}

pub fn is_session_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
}

impl LiveSurfaceDriver {
    pub fn configured_for(session: Option<&str>) -> Self {
        let pinned = std::env::var("AFDESK_QA_SESSION_ID").ok();
        let mut driver = Self::new(
            std::env::var("AFDESK_QA_SERVER_URL").ok().as_deref(),
            pinned.as_deref().or(session),
            Some(
                std::env::var("AFDESK_QA_SURFACE_TOKEN")
                    .unwrap_or_else(|_| crate::sandbox::SANDBOX_TOKEN.into()),
            ),
        );
        if session.zip(pinned.as_deref()).is_some_and(|(a, b)| a != b) {
            driver.endpoint = Err("QA session differs from configured session");
        }
        driver
    }

    pub fn new(base: Option<&str>, session: Option<&str>, token: Option<String>) -> Self {
        let endpoint = base
            .and_then(|base| validate_loopback_url(base).ok())
            .filter(|base| {
                base.scheme() == "http"
                    && base.path() == "/"
                    && base.username().is_empty()
                    && base.password().is_none()
                    && base.query().is_none()
                    && base.fragment().is_none()
            })
            .ok_or("UI_SURFACE_UNREACHABLE")
            .and_then(|base| {
                let id = session.ok_or("UI_SURFACE_UNREACHABLE")?;
                if !is_session_id(id) {
                    return Err("invalid QA session_id");
                }
                Ok(format!("{base}api/qa/browser/sessions/{id}/surface"))
            });
        Self {
            endpoint,
            token,
            observed: Observation::default(),
        }
    }

    async fn request(&self, method: Method, body: Option<Value>) -> Result<Value, ReplayError> {
        let url = self
            .endpoint
            .as_deref()
            .map_err(|msg| ReplayError::Harness((*msg).into()))?;
        let (status, value) = tokio::time::timeout(
            Duration::from_secs(10),
            loopback_http(method, url, self.token.as_deref(), body),
        )
        .await
        .map_err(|_| unreachable())?
        .map_err(|_| unreachable())?;
        match status {
            status if status.is_success() => Ok(value),
            http::StatusCode::UNPROCESSABLE_ENTITY => Err(ReplayError::Assertion(
                "live page rejected observation".into(),
            )),
            http::StatusCode::NOT_FOUND
            | http::StatusCode::BAD_GATEWAY
            | http::StatusCode::GATEWAY_TIMEOUT
            | http::StatusCode::SERVICE_UNAVAILABLE => Err(unreachable()),
            _ => Err(ReplayError::Harness(format!(
                "UI_SURFACE_ERROR: HTTP {}",
                status.as_u16()
            ))),
        }
    }
}

pub trait UiSurfaceDriver {
    fn observe(&mut self) -> impl Future<Output = Result<&[SemanticNode], ReplayError>>;
    fn apply(
        &mut self,
        index: usize,
        action: &Action,
    ) -> impl Future<Output = Result<(), ReplayError>>;
}

impl UiSurfaceDriver for LiveSurfaceDriver {
    async fn observe(&mut self) -> Result<&[SemanticNode], ReplayError> {
        self.observed = serde_json::from_value(self.request(Method::GET, None).await?)
            .map_err(|_| unreachable())?;
        Ok(&self.observed.nodes)
    }

    async fn apply(&mut self, index: usize, action: &Action) -> Result<(), ReplayError> {
        let body = json!({"snapshot":self.observed.snapshot,"index":index,"action":action});
        let reply = self.request(Method::POST, Some(body)).await?;
        match reply["applied"].as_bool() {
            Some(true) => Ok(()),
            Some(false) => Err(ReplayError::Assertion("live target rejected action".into())),
            None => Err(unreachable()),
        }
    }
}
